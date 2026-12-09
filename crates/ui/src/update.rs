//! The optional update check (PLAN.md D9, Phase 10): off by default. When
//! Settings › Updates › "Check for updates" is on, opening the window asks
//! GitHub for the latest release, at most once a day (the answer is kept in
//! `update-check.txt` next to the logs), and compares its version with this
//! one. A newer version shows a quiet "Update" note on the Settings entry
//! and a row with a link to its release page. Nothing is ever downloaded:
//! the user installs it themselves. The service never uses the network.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};

/// The latest published release: GitHub leaves out drafts and pre-releases.
const RELEASES: &str = "https://api.github.com/repos/eduard-lt/openperiph-app/releases/latest";
/// Releases' pages must be on GitHub (the link opens in the browser).
const PAGES: &str = "https://github.com/";
/// One check a day at most.
const DAY: u64 = 24 * 60 * 60;
const MAX_REPLY: u64 = 256 * 1024;
const CACHE_FILE: &str = "update-check.txt";

/// A newer release than this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// What the last check found, kept between runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Cache {
    /// Unix seconds of the last try (even one that failed).
    checked: u64,
    /// Where it asked: a different source (`OPENPERIPH_RELEASES`) asks again.
    source: String,
    /// The latest release's version and page ("" = none published yet).
    latest: String,
    url: String,
}

thread_local! {
    /// The UI thread's view: on or off, and what a check found.
    static STATE: RefCell<Ui> = RefCell::default();
}

#[derive(Default)]
struct Ui {
    enabled: bool,
    started: bool,
    found: Option<Release>,
}

/// The newer release to show, if the setting is on and one was found.
pub fn available() -> Option<Release> {
    STATE.with(|s| {
        let s = s.borrow();
        s.enabled.then(|| s.found.clone()).flatten()
    })
}

/// The setting is known or changed: check once per run when it's on
/// (`done` re-renders, on the UI thread). Off hides any notice at once.
pub fn set_enabled(on: bool, done: fn()) {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.enabled = on;
        let start = on && !s.started;
        s.started |= start;
        start
    });
    if !start {
        done();
        return;
    }
    std::thread::spawn(move || {
        let source = source();
        let found = check(
            cache_path().as_deref(),
            &source,
            now(),
            env!("CARGO_PKG_VERSION"),
            |url| openperiph_registry::fetch::fetch_https(url, MAX_REPLY),
        );
        let _ = slint::invoke_from_event_loop(move || {
            STATE.with(|s| s.borrow_mut().found = found);
            done();
        });
    });
}

/// [`RELEASES`], or `OPENPERIPH_RELEASES` (another HTTPS URL, for testing).
fn source() -> String {
    match std::env::var("OPENPERIPH_RELEASES") {
        Ok(v) if v.starts_with("https://") => v,
        _ => RELEASES.into(),
    }
}

fn cache_path() -> Option<PathBuf> {
    crate::system::local_dir().map(|d| d.join(CACHE_FILE))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Ask `source` unless the cache answered it in the last day; return the
/// release if it's newer than `current`. Failures are quiet (offline, no
/// release yet) and count as the day's check, so it doesn't ask again on
/// every window.
fn check(
    path: Option<&Path>,
    source: &str,
    now: u64,
    current: &str,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>>,
) -> Option<Release> {
    let old = path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| Cache::parse(&t));
    let cache = match old {
        Some(c) if !due(&c, source, now) => c,
        old => {
            let mut c = Cache {
                checked: now,
                source: source.into(),
                ..Cache::default()
            };
            match fetch(source).and_then(|json| parse_release(&json)) {
                Ok(r) => (c.latest, c.url) = (r.version, r.url),
                // Keep what an earlier check found until one succeeds.
                Err(_) => {
                    if let Some(o) = old.filter(|o| o.source == source) {
                        (c.latest, c.url) = (o.latest, o.url);
                    }
                }
            }
            if let Some(p) = path {
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(p, c.to_text());
            }
            c
        }
    };
    (!cache.latest.is_empty() && is_newer(&cache.latest, current)).then_some(Release {
        version: cache.latest,
        url: cache.url,
    })
}

/// Time to ask again: a day has passed, the clock went back, or the source
/// changed.
fn due(c: &Cache, source: &str, now: u64) -> bool {
    c.source != source || now < c.checked || now - c.checked >= DAY
}

impl Cache {
    fn parse(text: &str) -> Option<Self> {
        let mut c = Cache::default();
        for line in text.lines() {
            let (k, v) = line.split_once('=')?;
            match k {
                "checked" => c.checked = v.parse().ok()?,
                "source" => c.source = v.into(),
                "latest" => c.latest = v.into(),
                "url" => c.url = v.into(),
                _ => {}
            }
        }
        Some(c)
    }

    fn to_text(&self) -> String {
        format!(
            "checked={}\nsource={}\nlatest={}\nurl={}\n",
            self.checked, self.source, self.latest, self.url
        )
    }
}

/// GitHub's release JSON: its version (the tag without `v`) and page.
fn parse_release(json: &[u8]) -> Result<Release> {
    let v: serde_json::Value = serde_json::from_slice(json).context("unreadable release")?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        bail!("not a published release");
    }
    let tag = v["tag_name"].as_str().context("no tag_name")?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    ensure!(Version::parse(version).is_some(), "{tag} isn't a version");
    let url = v["html_url"].as_str().context("no html_url")?;
    ensure!(
        url.starts_with(PAGES) && !url.contains(char::is_whitespace),
        "release page off GitHub: {url}"
    );
    Ok(Release {
        version: version.into(),
        url: url.into(),
    })
}

/// `latest` is a newer semver than `current` (`v` prefixes allowed;
/// anything unreadable is never newer).
pub fn is_newer(latest: &str, current: &str) -> bool {
    let strip = |s: &str| s.strip_prefix('v').unwrap_or(s).to_owned();
    match (
        Version::parse(&strip(latest)),
        Version::parse(&strip(current)),
    ) {
        (Some(l), Some(c)) => l.cmp(&c) == Ordering::Greater,
        _ => false,
    }
}

/// `MAJOR.MINOR.PATCH[-PRE][+BUILD]` (semver 2.0; build metadata ignored).
#[derive(Debug, PartialEq, Eq)]
struct Version<'a> {
    core: [u64; 3],
    pre: Vec<&'a str>,
}

impl<'a> Version<'a> {
    fn parse(s: &'a str) -> Option<Self> {
        let s = s.split_once('+').map_or(s, |(v, _)| v);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('.').collect::<Vec<_>>()),
            None => (s, Vec::new()),
        };
        if pre.iter().any(|p| p.is_empty()) {
            return None;
        }
        let mut parts = core.split('.');
        let mut n = [0; 3];
        for slot in &mut n {
            let p = parts.next()?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *slot = p.parse().ok()?;
        }
        parts.next().is_none().then_some(Self { core: n, pre })
    }
}

impl Ord for Version<'_> {
    fn cmp(&self, o: &Self) -> Ordering {
        self.core.cmp(&o.core).then_with(|| {
            // A pre-release comes before its release.
            match (self.pre.is_empty(), o.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&o.pre) {
                        let ord = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    self.pre.len().cmp(&o.pre.len())
                }
            }
        })
    }
}

impl PartialOrd for Version<'_> {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn compares_semver() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-rc.10", "1.0.0-rc.9"));
        assert!(is_newer("1.0.0-beta", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
        assert!(is_newer("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0+build.5", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("1.0.0-rc.1", "1.0.0"));
        // Unreadable versions are never newer.
        for bad in [
            "",
            "1.0",
            "1.0.0.0",
            "one.two.three",
            "1.0.0-",
            "1..0",
            "latest",
        ] {
            assert!(!is_newer(bad, "0.1.0"), "{bad}");
        }
    }

    fn reply(tag: &str) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/eduard-lt/openperiph-app/releases/tag/{tag}","draft":false,"prerelease":false,"assets":[]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn reads_github_releases() {
        let r = parse_release(&reply("v0.2.0")).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert!(r.url.ends_with("/releases/tag/v0.2.0"));
        assert!(
            parse_release(br#"{"tag_name":"v1.0.0","html_url":"https://evil.example/x"}"#).is_err()
        );
        assert!(
            parse_release(br#"{"tag_name":"nightly","html_url":"https://github.com/x"}"#).is_err()
        );
        assert!(parse_release(
            br#"{"tag_name":"v2.0.0","html_url":"https://github.com/x","prerelease":true}"#
        )
        .is_err());
        assert!(parse_release(br#"{"message":"Not Found"}"#).is_err());
    }

    fn temp(name: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("openperiph-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p.join(CACHE_FILE)
    }

    #[test]
    fn asks_at_most_once_a_day() {
        let path = temp("day");
        let calls = Cell::new(0);
        let fetch = |tag: &'static str| {
            let calls = &calls;
            move |_: &str| {
                calls.set(calls.get() + 1);
                Ok(reply(tag))
            }
        };
        let t0 = 1_800_000_000;
        let r = check(Some(&path), RELEASES, t0, "0.1.0", fetch("v0.2.0")).unwrap();
        assert_eq!((r.version.as_str(), calls.get()), ("0.2.0", 1));

        // Within the day: the cached answer, no request.
        let r = check(
            Some(&path),
            RELEASES,
            t0 + DAY - 1,
            "0.1.0",
            fetch("v0.3.0"),
        );
        assert_eq!((r.unwrap().version.as_str(), calls.get()), ("0.2.0", 1));
        // Updated meanwhile: the cached release isn't newer any more.
        assert_eq!(
            check(Some(&path), RELEASES, t0 + 60, "0.2.0", fetch("v0.3.0")),
            None
        );
        assert_eq!(calls.get(), 1);

        // A day later it asks again.
        let r = check(Some(&path), RELEASES, t0 + DAY, "0.1.0", fetch("v0.3.0"));
        assert_eq!((r.unwrap().version.as_str(), calls.get()), ("0.3.0", 2));

        // The clock went back: ask again rather than wait.
        check(Some(&path), RELEASES, t0, "0.1.0", fetch("v0.3.0"));
        assert_eq!(calls.get(), 3);
        // Another source (OPENPERIPH_RELEASES) doesn't reuse the answer.
        check(
            Some(&path),
            "https://example.invalid/r",
            t0 + 1,
            "0.1.0",
            fetch("v0.3.0"),
        );
        assert_eq!(calls.get(), 4);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_failed_check_counts_and_keeps_the_last_answer() {
        let path = temp("fail");
        let t0 = 1_800_000_000;
        check(Some(&path), RELEASES, t0, "0.1.0", |_| Ok(reply("v0.2.0")));
        // Offline a day later: still shows what it knew, and doesn't retry
        // on every window that day.
        let r = check(Some(&path), RELEASES, t0 + DAY, "0.1.0", |_| {
            bail!("offline")
        });
        assert_eq!(r.unwrap().version, "0.2.0");
        let r = check(
            Some(&path),
            RELEASES,
            t0 + DAY + 60,
            "0.1.0",
            |_| -> Result<Vec<u8>> { panic!("asked twice in a day") },
        );
        assert_eq!(r.unwrap().version, "0.2.0");

        // No release published yet (GitHub answers 404): nothing to show.
        let path = temp("none");
        assert_eq!(
            check(Some(&path), RELEASES, t0, "0.1.0", |_| bail!("404")),
            None
        );
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("checked="));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let _ = std::fs::remove_dir_all(temp("fail").parent().unwrap());
    }
}
