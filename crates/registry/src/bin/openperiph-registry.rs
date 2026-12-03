//! `openperiph-registry`: builds, signs and checks the module registry. Run
//! by CI in `github.com/eduard-lt/openperiph-modules`.
//!
//! ```text
//! openperiph-registry keygen <dir>
//!     a key pair: <dir>/openperiph-registry.key (secret) and .pub
//! openperiph-registry build <modules dir> <out dir> [--check-reproducible]
//!     for each <modules dir>/<id>/registry.toml: fetch the pinned source,
//!     build it to wasm32-wasip2 into <out dir>/<id>/module.{wasm,toml}
//! openperiph-registry publish <modules dir> <built dir> <out dir> <base url>
//!     sign every built module and write index.json (+ .minisig); the
//!     secret key comes from the MINISIGN_SECRET_KEY environment variable
//! openperiph-registry verify <dir> <public key>
//!     check a published folder the way the app will
//! ```
//!
//! A module's `registry.toml`:
//!
//! ```toml
//! tier = "verified"          # or "community"; maintainers decide
//! [source]
//! git = "https://github.com/eduard-lt/openperiph-app"
//! rev = "<full commit hash>" # never a branch: builds must be repeatable
//! path = "modules/razer"     # the folder with Cargo.toml and module.toml
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, ensure, Context, Result};
use openperiph_registry::index::{Entry, File, Index, Tier, FORMAT};
use openperiph_registry::verify::{self, sha256_hex, Key};
use openperiph_registry::{files, ModuleToml};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryToml {
    tier: String,
    source: Source,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    git: String,
    rev: String,
    path: String,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("openperiph-registry: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["keygen", dir] => keygen(Path::new(dir)),
        ["build", modules, out, rest @ ..] => build(
            Path::new(modules),
            Path::new(out),
            rest.contains(&"--check-reproducible"),
        ),
        ["publish", modules, built, out, base] => {
            publish(Path::new(modules), Path::new(built), Path::new(out), base)
        }
        ["verify", dir, key] => check(Path::new(dir), &Key::from_base64(key)?),
        _ => bail!("usage: keygen <dir> | build <modules> <out> [--check-reproducible] | publish <modules> <built> <out> <base url> | verify <dir> <public key>"),
    }
}

fn keygen(dir: &Path) -> Result<()> {
    let pair = minisign::KeyPair::generate_unencrypted_keypair()?;
    fs::create_dir_all(dir)?;
    let secret = dir.join("openperiph-registry.key");
    ensure!(!secret.exists(), "{} already exists", secret.display());
    fs::write(
        &secret,
        pair.sk
            .to_box(Some("OpenPeriph registry secret key"))?
            .into_string(),
    )?;
    fs::write(
        dir.join("openperiph-registry.pub"),
        pair.pk.to_box()?.into_string(),
    )?;
    println!("{}", pair.pk.to_base64());
    Ok(())
}

/// Every `<id>/registry.toml` under `modules`, by id.
fn registry(modules: &Path) -> Result<BTreeMap<String, RegistryToml>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(modules).with_context(|| format!("reading {}", modules.display()))? {
        let dir = e?.path();
        let file = dir.join("registry.toml");
        if !file.is_file() {
            continue;
        }
        let id = dir.file_name().unwrap().to_string_lossy().into_owned();
        let r: RegistryToml = toml::from_str(&fs::read_to_string(&file)?)
            .with_context(|| format!("reading {}", file.display()))?;
        Tier::parse(&r.tier).with_context(|| format!("{id}"))?;
        ensure!(
            r.source.rev.len() == 40 && r.source.rev.bytes().all(|b| b.is_ascii_hexdigit()),
            "{id}: source.rev must be a full commit hash"
        );
        out.insert(id, r);
    }
    Ok(out)
}

fn sh(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("running {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} failed");
    Ok(())
}

fn build(modules: &Path, out: &Path, reproducible: bool) -> Result<()> {
    let work = std::env::temp_dir().join("openperiph-registry-build");
    fs::create_dir_all(&work)?;
    for (id, r) in registry(modules)? {
        let src = work.join(&r.source.rev);
        if !src.join(".git").is_dir() {
            let _ = fs::remove_dir_all(&src);
            sh(Command::new("git")
                .args(["clone", "--quiet", &r.source.git])
                .arg(&src))?;
        }
        sh(Command::new("git").arg("-C").arg(&src).args([
            "checkout",
            "--quiet",
            "--detach",
            &r.source.rev,
        ]))?;
        let crate_dir = src.join(&r.source.path);
        let toml_text = fs::read_to_string(crate_dir.join(files::TOML))
            .with_context(|| format!("{id}: no module.toml in {}", r.source.path))?;
        let m = ModuleToml::parse(&toml_text)?;
        ensure!(m.id == id, "{id}: module.toml says id '{}'", m.id);

        let first = compile(&src, &crate_dir, &work.join("target-a"))?;
        if reproducible {
            let second = compile(&src, &crate_dir, &work.join("target-b"))?;
            ensure!(
                sha256_hex(&first) == sha256_hex(&second),
                "{id}: two builds of the same source differ; the build isn't reproducible"
            );
        }
        let dest = out.join(&id);
        fs::create_dir_all(&dest)?;
        fs::write(dest.join(files::WASM), &first)?;
        fs::write(dest.join(files::TOML), &toml_text)?;
        println!(
            "{id:<16} {:>8} bytes  sha256 {}",
            first.len(),
            sha256_hex(&first)
        );
    }
    Ok(())
}

/// Build one module and return its `.wasm`. Paths are remapped so the
/// output doesn't depend on where the source or the target dir are.
fn compile(src: &Path, crate_dir: &Path, target: &Path) -> Result<Vec<u8>> {
    let package = package_name(crate_dir)?;
    let cargo_home = std::env::var("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|_| {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .map(|h| PathBuf::from(h).join(".cargo"))
        })
        .unwrap_or_default();
    let flags = [
        format!("--remap-path-prefix={}=/src", src.display()),
        format!("--remap-path-prefix={}=/cargo", cargo_home.display()),
        format!("--remap-path-prefix={}=/target", target.display()),
        // A 64 KB stack: each device's store commits it (see openperiph-app's
        // scripts/build-modules.ps1).
        "-Clink-arg=-zstack-size=65536".into(),
    ];
    // The cargo running this tool if any (`cargo run`), else the one on PATH.
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    sh(Command::new(cargo)
        .args([
            "rustc",
            "--locked",
            "--release",
            "--target",
            "wasm32-wasip2",
        ])
        .args(["--crate-type", "cdylib", "-p", &package])
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target)
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .env_remove("RUSTFLAGS"))?;
    let wasm = target
        .join("wasm32-wasip2/release")
        .join(format!("{}.wasm", package.replace('-', "_")));
    fs::read(&wasm).with_context(|| format!("reading {}", wasm.display()))
}

fn package_name(crate_dir: &Path) -> Result<String> {
    #[derive(Deserialize)]
    struct Manifest {
        package: Package,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
    }
    let text = fs::read_to_string(crate_dir.join("Cargo.toml"))?;
    Ok(toml::from_str::<Manifest>(&text)?.package.name)
}

fn publish(modules: &Path, built: &Path, out: &Path, base: &str) -> Result<()> {
    let secret = std::env::var("MINISIGN_SECRET_KEY").context("MINISIGN_SECRET_KEY is not set")?;
    let sk = minisign::SecretKeyBox::from_string(&secret)?.into_unencrypted_secret_key()?;
    let pk = minisign::PublicKey::from_secret_key(&sk)?;
    let sign = |data: &[u8], comment: &str| -> Result<String> {
        Ok(minisign::sign(Some(&pk), &sk, Cursor::new(data), Some(comment), None)?.into_string())
    };
    let base = base.trim_end_matches('/');
    fs::create_dir_all(out)?;

    let mut index = Index {
        format: FORMAT,
        modules: Vec::new(),
    };
    for (id, r) in registry(modules)? {
        let dir = built.join(&id);
        let toml_bytes = fs::read(dir.join(files::TOML))
            .with_context(|| format!("{id} wasn't built (no {})", dir.display()))?;
        let wasm = fs::read(dir.join(files::WASM))?;
        let m = ModuleToml::parse(std::str::from_utf8(&toml_bytes)?)?;
        ensure!(m.id == id, "{id}: module.toml says id '{}'", m.id);
        let tier = Tier::parse(&r.tier)?;

        let stem = format!("{id}-{}", m.version);
        let signature = sign(
            &wasm,
            &verify::module_comment(&id, &m.version, tier, &toml_bytes),
        )?;
        fs::write(out.join(format!("{stem}.toml")), &toml_bytes)?;
        fs::write(out.join(format!("{stem}.wasm")), &wasm)?;
        fs::write(out.join(format!("{stem}.minisig")), &signature)?;
        let file = |ext: &str, data: &[u8]| File {
            url: format!("{base}/{stem}.{ext}"),
            sha256: sha256_hex(data),
            size: data.len() as u64,
        };
        index.modules.push(Entry {
            id: id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            description: m.description.clone(),
            authors: m.authors.clone(),
            licence: m.licence.clone(),
            tier,
            min_host: m.min_host.clone(),
            hid: m.hid.clone(),
            toml: file("toml", &toml_bytes),
            wasm: file("wasm", &wasm),
            signature: format!("{base}/{stem}.minisig"),
        });
        println!("{stem:<24} {}", tier.as_str());
    }
    let json = serde_json::to_vec_pretty(&index)?;
    Index::parse(&json)?;
    fs::write(out.join("index.json"), &json)?;
    fs::write(
        out.join("index.json.minisig"),
        sign(&json, verify::INDEX_COMMENT)?,
    )?;
    println!("index.json: {} modules", index.modules.len());
    Ok(())
}

/// Check a published folder: the signed index, and every module in it.
fn check(dir: &Path, key: &Key) -> Result<()> {
    let keys = [key.clone()];
    let local = |url: &str| dir.join(url.rsplit('/').next().unwrap_or(url));
    let json = fs::read(dir.join("index.json"))?;
    let index = verify::verify_index(
        &keys,
        &json,
        &fs::read_to_string(dir.join("index.json.minisig"))?,
    )?;
    for e in &index.modules {
        let toml = fs::read(local(&e.toml.url))?;
        let wasm = fs::read(local(&e.wasm.url))?;
        ensure!(
            sha256_hex(&wasm) == e.wasm.sha256 && sha256_hex(&toml) == e.toml.sha256,
            "{}: hashes differ from the index",
            e.id
        );
        let s = verify::verify_module(
            &keys,
            &toml,
            &wasm,
            &fs::read_to_string(local(&e.signature))?,
        )?;
        ensure!(
            s.id == e.id && s.tier == e.tier && s.version == e.version,
            "{}: signature and index disagree",
            e.id
        );
        let m = ModuleToml::parse(std::str::from_utf8(&toml)?)?;
        ensure!(
            m.hid == e.hid,
            "{}: permissions differ from the index",
            e.id
        );
        println!("{:<16} {:<9} ok", e.id, e.tier.as_str());
    }
    Ok(())
}
