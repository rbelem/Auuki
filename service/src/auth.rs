//! The loopback secret every RPC client must present.
//!
//! Loopback is reachable by every app on the device, so an open port is not private to the
//! Auuki UI. The service generates a fresh 128-bit token on every start, writes it to a file
//! only this UID can read, and refuses a connection whose first frame does not carry it.
//!
//! The token is a value, not a global: the acceptor owns one and hands clones to client
//! threads. That keeps the secret out of the session core, which never needs to know about
//! authentication.

use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use auuki_protocol::{default_token_path, TOKEN_PATH_ENV};

/// A per-process shared secret, hex encoded. Deliberately not `Debug`: a secret in a log is
/// a leaked secret.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthToken(String);

impl AuthToken {
    /// 128 bits from the OS, or a process-seeded fallback if `/dev/urandom` is unavailable.
    pub fn generate() -> Self {
        match random_bytes() {
            Ok(bytes) => Self(hex(&bytes)),
            Err(error) => {
                eprintln!("auth: /dev/urandom unavailable ({error}); using a process-seeded token");
                Self(seeded_hex())
            }
        }
    }

    /// The token value, for the writer's file and for tests.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Constant-time comparison, so a probe cannot learn the token one byte at a time.
    pub fn matches(&self, presented: &str) -> bool {
        let expected = self.0.as_bytes();
        let presented = presented.as_bytes();
        if expected.len() != presented.len() {
            return false;
        }
        let mut diff = 0u8;
        for (a, b) in expected.iter().zip(presented) {
            diff |= a ^ b;
        }
        diff == 0
    }

    /// Write the token to `path`, owner read/write only.
    ///
    /// A symlink at the path is refused rather than followed: a shared temp directory lets
    /// another local user plant one, which would hand them the secret.
    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{} is a symlink", path.display()),
                ));
            }
            Ok(_) => std::fs::remove_file(path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }

        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(self.0.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()
    }
}

impl fmt::Debug for AuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthToken(<redacted>)")
    }
}

/// The configured token path, or the platform default for `port`.
pub fn token_path(port: u16) -> PathBuf {
    std::env::var_os(TOKEN_PATH_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| default_token_path(port))
}

fn random_bytes() -> io::Result<[u8; 16]> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Fallback only. `RandomState` is seeded from the OS per process, so the result is not
/// predictable, but this path exists so a missing `/dev/urandom` degrades instead of panics.
fn seeded_hex() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut out = String::with_capacity(32);
    for round in 0u64..2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(round);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}
