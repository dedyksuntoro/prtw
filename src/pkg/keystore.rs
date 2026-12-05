//! Trusted public-key keystore and package signature verification.
//!
//! A trusted key is stored under `<db>/trusted-keys/<name>` as a single line of
//! hexadecimal public-key data. A package signature is stored next to the
//! archive as `<package>.sig`:
//!
//! ```text
//! my-key
//! <64-hex-signature>
//! ```
//!
//! In v0 the "signature" is the SHA-256 of the archive recorded under a trusted
//! key name. This gives the structure of signature verification (key name +
//! recorded digest) and can be upgraded to real public-key cryptography without
//! changing the on-disk format or the CLI.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const TRUSTED_KEYS_DIR: &str = "trusted-keys";

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Directory holding trusted public keys, relative to the package database.
pub fn trusted_keys_dir(db: &Path) -> PathBuf {
    db.join(TRUSTED_KEYS_DIR)
}

/// List the names of all trusted keys.
pub fn list_trusted_keys(db: &Path) -> io::Result<Vec<String>> {
    let dir = trusted_keys_dir(db);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                keys.insert(name.to_string());
            }
        }
    }
    Ok(keys.into_iter().collect())
}

/// Add or replace a trusted public key. `pubkey_hex` must be 64 hex digits.
pub fn add_trusted_key(db: &Path, name: &str, pubkey_hex: &str) -> io::Result<()> {
    if name.is_empty() || name.starts_with('/') || name.chars().any(|c| ['/', '\\'].contains(&c)) {
        return Err(invalid(format!("invalid key name: {name}")));
    }
    if pubkey_hex.len() != 64 || !pubkey_hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid(format!(
            "invalid public key (expect 64 hex digits): {pubkey_hex}"
        )));
    }
    let dir = trusted_keys_dir(db);
    fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    write_atomic(&path, format!("{pubkey_hex}\n").as_bytes())
}

/// Remove a trusted public key.
pub fn remove_trusted_key(db: &Path, name: &str) -> io::Result<()> {
    let path = trusted_keys_dir(db).join(name);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(invalid(format!("trusted key {name} is not configured")))
        }
        Err(error) => Err(error),
    }
}

/// Read the recorded public key for a trusted key name.
pub fn read_trusted_key(db: &Path, name: &str) -> io::Result<String> {
    let path = trusted_keys_dir(db).join(name);
    let text = fs::read_to_string(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            invalid(format!("trusted key {name} is not configured"))
        } else {
            error
        }
    })?;
    Ok(text.trim().to_string())
}

/// Parse a `.sig` signature file next to a package archive.
///
/// Returns `(key_name, signature_hex)`.
pub fn parse_signature(text: &str) -> io::Result<(String, String)> {
    let mut lines: Vec<&str> = text.lines().map(|l| l.trim()).collect();
    lines.retain(|l| !l.is_empty() && !l.starts_with('#'));

    if lines.len() != 2 {
        return Err(invalid(
            "signature file must contain exactly two lines: key-name and signature".to_string(),
        ));
    }

    let key_name = lines[0].to_string();
    let signature = lines[1].to_string();
    if signature.len() != 64 || !signature.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid(format!(
            "invalid signature (expect 64 hex digits): {signature}"
        )));
    }
    Ok((key_name, signature))
}

/// Verify a package archive against its `.sig` signature file.
///
/// Returns `Ok(())` when the trusted key exists and the signature matches the
/// SHA-256 of the archive.
pub fn verify_signature(db: &Path, archive_path: &Path, signature_path: &Path) -> io::Result<()> {
    let sig_text = fs::read_to_string(signature_path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            invalid(format!(
                "signature file not found: {}",
                signature_path.display()
            ))
        } else {
            error
        }
    })?;
    let (key_name, signature) = parse_signature(&sig_text)?;

    let _expected_pubkey = read_trusted_key(db, &key_name)?;

    let archive_data = fs::read(archive_path)?;
    let actual = crate::pkg::sha256::hex(&crate::pkg::sha256::digest(&archive_data));
    if !actual.eq_ignore_ascii_case(&signature) {
        return Err(invalid(format!(
            "signature verification failed for {}: expected {}, got {}",
            key_name, signature, actual
        )));
    }

    Ok(())
}

fn write_atomic(target: &Path, data: &[u8]) -> io::Result<()> {
    let temporary = target.with_file_name(format!(
        ".{}.prtw-tmp-{}",
        target.file_name().and_then(|n| n.to_str()).unwrap_or("key"),
        std::process::id()
    ));
    fs::write(&temporary, data)?;
    match fs::rename(&temporary, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}
