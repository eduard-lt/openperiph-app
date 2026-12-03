//! Signatures (minisign, Ed25519).
//!
//! A module's signature is over its `module.wasm`. Its trusted comment (also
//! signed) ties that to the rest of the package:
//!
//! ```text
//! openperiph-module 1 id=razer version=0.1.0 tier=verified toml=<sha256 of module.toml>
//! ```
//!
//! so neither the permissions in `module.toml` nor the tier can be swapped.
//! The index is signed with the trusted comment `openperiph-index 1`.

use anyhow::{anyhow, bail, Context, Result};
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};

use crate::index::{Index, Tier};

/// A public key the app trusts.
#[derive(Clone)]
pub struct Key(PublicKey);

impl Key {
    /// A key as minisign prints it (the base64 line of a `.pub` file).
    pub fn from_base64(s: &str) -> Result<Self> {
        PublicKey::from_base64(s.trim())
            .map(Key)
            .map_err(|e| anyhow!("not a minisign public key: {e}"))
    }

    /// The registry's key, built into the app.
    pub fn official() -> Self {
        Self::from_base64(crate::PUBLIC_KEY).expect("the built-in registry key is valid")
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

/// What a valid module signature vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub id: String,
    pub version: String,
    pub tier: Tier,
    /// sha256 of the signed `module.wasm`, hex.
    pub wasm_sha256: String,
}

const MODULE_TAG: &str = "openperiph-module 1";
pub const INDEX_COMMENT: &str = "openperiph-index 1";

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The trusted comment a module's signature carries.
pub fn module_comment(id: &str, version: &str, tier: Tier, toml: &[u8]) -> String {
    format!(
        "{MODULE_TAG} id={id} version={version} tier={} toml={}",
        tier.as_str(),
        sha256_hex(toml)
    )
}

fn check(keys: &[Key], data: &[u8], signature: &str) -> Result<String> {
    let sig = Signature::decode(signature).map_err(|e| anyhow!("unreadable signature: {e}"))?;
    if !keys.iter().any(|k| k.0.verify(data, &sig, false).is_ok()) {
        bail!(
            "the signature doesn't match (not signed by the OpenPeriph registry, or changed since)"
        );
    }
    Ok(sig.trusted_comment().to_owned())
}

/// Check a module package: `wasm` signed by one of `keys`, and `toml` the
/// one signed with it. Says nothing about whether `toml` parses.
pub fn verify_module(keys: &[Key], toml: &[u8], wasm: &[u8], signature: &str) -> Result<Signed> {
    let comment = check(keys, wasm, signature)?;
    let fields = comment
        .strip_prefix(MODULE_TAG)
        .context("the signature isn't for an OpenPeriph module")?;
    let field = |name: &str| {
        fields
            .split_whitespace()
            .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
            .with_context(|| format!("the signature has no {name}"))
    };
    if field("toml")? != sha256_hex(toml) {
        bail!("module.toml isn't the one that was signed");
    }
    Ok(Signed {
        id: field("id")?.to_owned(),
        version: field("version")?.to_owned(),
        tier: Tier::parse(field("tier")?)?,
        wasm_sha256: sha256_hex(wasm),
    })
}

/// Check and parse a signed `index.json`.
pub fn verify_index(keys: &[Key], json: &[u8], signature: &str) -> Result<Index> {
    let comment = check(keys, json, signature).context("checking the registry index")?;
    if comment.trim() != INDEX_COMMENT {
        bail!("the registry index signature isn't for an index");
    }
    Index::parse(json)
}

/// What `module.approved` holds for a module the user installed from a
/// file: the hashes of the exact files they approved.
pub fn approval(toml: &[u8], wasm: &[u8]) -> String {
    format!("toml={} wasm={}\n", sha256_hex(toml), sha256_hex(wasm))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use minisign::KeyPair;
    use std::io::Cursor;

    pub struct TestKey {
        pub pair: KeyPair,
    }

    impl TestKey {
        pub fn new() -> Self {
            Self {
                pair: KeyPair::generate_unencrypted_keypair().unwrap(),
            }
        }
        pub fn key(&self) -> Key {
            Key::from_base64(&self.pair.pk.to_base64()).unwrap()
        }
        pub fn sign(&self, data: &[u8], comment: &str) -> String {
            minisign::sign(
                Some(&self.pair.pk),
                &self.pair.sk,
                Cursor::new(data),
                Some(comment),
                None,
            )
            .unwrap()
            .into_string()
        }
    }

    const TOML: &[u8] = b"id = \"razer\"\n";
    const WASM: &[u8] = b"\0asm module bytes";

    #[test]
    fn a_signed_module_checks_out() {
        let k = TestKey::new();
        let sig = k.sign(
            WASM,
            &module_comment("razer", "0.1.0", Tier::Verified, TOML),
        );
        let s = verify_module(&[k.key()], TOML, WASM, &sig).unwrap();
        assert_eq!(
            (s.id.as_str(), s.version.as_str(), s.tier),
            ("razer", "0.1.0", Tier::Verified)
        );
        assert_eq!(s.wasm_sha256, sha256_hex(WASM));
        // Any of several keys will do.
        assert!(verify_module(&[TestKey::new().key(), k.key()], TOML, WASM, &sig).is_ok());
    }

    #[test]
    fn tampering_is_refused() {
        let k = TestKey::new();
        let comment = module_comment("razer", "0.1.0", Tier::Community, TOML);
        let sig = k.sign(WASM, &comment);
        let err = |r: Result<Signed>| format!("{:#}", r.unwrap_err());

        assert!(err(verify_module(&[k.key()], TOML, b"\0asm evil", &sig)).contains("doesn't match"));
        assert!(err(verify_module(
            &[k.key()],
            b"id = \"razer\"\n[[hid]]\nvendor_id = 1\n",
            WASM,
            &sig
        ))
        .contains("module.toml"));
        assert!(
            err(verify_module(&[TestKey::new().key()], TOML, WASM, &sig)).contains("doesn't match")
        );
        assert!(err(verify_module(&[k.key()], TOML, WASM, "")).contains("unreadable"));
        // Promoting itself to Verified breaks the signature over the comment.
        let promoted = sig.replace("tier=community", "tier=verified");
        assert!(verify_module(&[k.key()], TOML, WASM, &promoted).is_err());
        // A signature over something else (the index) isn't a module's.
        let other = k.sign(WASM, INDEX_COMMENT);
        assert!(err(verify_module(&[k.key()], TOML, WASM, &other)).contains("isn't for"));
    }

    #[test]
    fn the_index_is_signed_too() {
        let k = TestKey::new();
        let json = br#"{"format":1,"modules":[]}"#;
        let sig = k.sign(json, INDEX_COMMENT);
        assert!(verify_index(&[k.key()], json, &sig)
            .unwrap()
            .modules
            .is_empty());
        assert!(verify_index(&[k.key()], br#"{"format":1,"modules":[ ]}"#, &sig).is_err());
        let module_sig = k.sign(json, &module_comment("x", "1.0.0", Tier::Verified, b""));
        assert!(verify_index(&[k.key()], json, &module_sig).is_err());
    }

    #[test]
    fn approvals_name_both_files() {
        assert_ne!(approval(TOML, WASM), approval(TOML, b"other"));
        assert_ne!(approval(TOML, WASM), approval(b"other", WASM));
    }
}
