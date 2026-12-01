//! Build-time provisioning for the Race Controller (Zwift Play) handshake.
//!
//! Production uses an ephemeral P-256 key pair generated per session. Setting
//! `AUUKI_RCS_KEY_HEX` to 64 hex characters pins the app's private scalar at
//! compile time, which makes packet captures and tests reproducible. A generic
//! test key belongs in tests, not in a release build.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=AUUKI_RCS_KEY_HEX");
    let value = match env::var("AUUKI_RCS_KEY_HEX") {
        Ok(raw) if !raw.trim().is_empty() => {
            let key = parse_key(raw.trim()).unwrap_or_else(|error| {
                panic!("AUUKI_RCS_KEY_HEX: {error}");
            });
            format!("Some({key:?})")
        }
        _ => "None".to_owned(),
    };
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("rcs_key.rs");
    fs::write(
        out,
        format!("/// App private scalar pinned at build time, if any.\npub const RCS_STATIC_KEY: Option<[u8; 32]> = {value};\n"),
    )
    .expect("write rcs_key.rs");
}

fn parse_key(hex: &str) -> Result<[u8; 32], String> {
    if hex.len() != 64 {
        return Err(format!("expected 64 hex characters, got {}", hex.len()));
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        let pair = &hex[index * 2..index * 2 + 2];
        *byte =
            u8::from_str_radix(pair, 16).map_err(|_| format!("not hex at byte {index}: {pair}"))?;
    }
    Ok(key)
}
