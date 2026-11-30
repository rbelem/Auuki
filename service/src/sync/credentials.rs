//! Platform-protected credential storage.
//!
//! A token or API key lives behind a [CredentialStore], never in the sync state, the wire
//! snapshot, or a log line. The store is the only module that reads or writes a secret, and
//! its [FileCredentialStore] refuses a file another process could read: the file is created
//! 0600 inside a 0700 directory, and a load rejects one whose permission bits widened.
//!
//! On Android the host points `AUUKI_CREDENTIALS_DIR` at the app's private files directory
//! (`filesDir/credentials`). That directory is owned by the app's UID, so another app cannot
//! read it even on a rooted-looking filesystem. [ADR-0003] records why this satisfies the
//! ticket without a Keystore adapter, and an adapter can implement the same trait later
//! without the shell noticing.
//!
//! [ADR-0003]: https://github.com/rbelem/Auuki/blob/master/docs/adr/0003-protected-credential-storage.md

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::sync::strava::TokenBundle;
use crate::sync::Service;

/// One service's stored credentials. The Debug view names the service and account and
/// redacts every secret, so an accidental log line cannot leak one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "service", rename_all = "snake_case")]
pub enum Credentials {
    Strava { tokens: TokenBundle },
    IntervalsIcu { athlete_id: String, api_key: String },
}

impl Credentials {
    pub fn service(&self) -> Service {
        match self {
            Credentials::Strava { .. } => Service::Strava,
            Credentials::IntervalsIcu { .. } => Service::IntervalsIcu,
        }
    }

    pub fn strava_tokens(&self) -> Option<&TokenBundle> {
        match self {
            Credentials::Strava { tokens } => Some(tokens),
            Credentials::IntervalsIcu { .. } => None,
        }
    }

    pub fn intervals_key(&self) -> Option<(&str, &str)> {
        match self {
            Credentials::IntervalsIcu {
                athlete_id,
                api_key,
            } => Some((athlete_id, api_key)),
            Credentials::Strava { .. } => None,
        }
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Credentials::Strava { tokens } => {
                f.debug_struct("Strava").field("tokens", tokens).finish()
            }
            Credentials::IntervalsIcu { athlete_id, .. } => f
                .debug_struct("IntervalsIcu")
                .field("athlete_id", athlete_id)
                .field("api_key", &"<redacted>")
                .finish(),
        }
    }
}

/// Why a credential operation failed. No variant carries secret bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialError {
    Io {
        path: PathBuf,
        message: String,
    },
    /// The file's mode grants access to a group or other user. Refuse to trust it.
    InsecurePermissions {
        path: PathBuf,
        mode: u32,
    },
    Malformed {
        path: PathBuf,
        message: String,
    },
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialError::Io { path, message } => {
                write!(f, "credential storage {}: {message}", path.display())
            }
            CredentialError::InsecurePermissions { path, mode } => write!(
                f,
                "credential file {} has mode {mode:o}; expected 0600",
                path.display()
            ),
            CredentialError::Malformed { path, message } => {
                write!(
                    f,
                    "credential file {} is unreadable: {message}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for CredentialError {}

/// The one seam the shell uses to persist credentials. Implementations own how a secret is
/// protected; callers never choose a path or a file format.
pub trait CredentialStore {
    fn save(&self, credentials: &Credentials) -> Result<(), CredentialError>;
    fn load(&self, service: Service) -> Result<Option<Credentials>, CredentialError>;
    fn forget(&self, service: Service) -> Result<(), CredentialError>;
}

/// Credentials in one file per service inside a private directory.
///
/// A save writes a sibling temp file with the same mode and renames it over the target, so a
/// crash leaves either the old bundle or the new one, never a half-written secret.
pub struct FileCredentialStore {
    dir: PathBuf,
}

impl FileCredentialStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, service: Service) -> PathBuf {
        let name = match service {
            Service::Strava => "strava.credentials",
            Service::IntervalsIcu => "intervals-icu.credentials",
        };
        self.dir.join(name)
    }

    fn prepare_dir(&self) -> Result<(), CredentialError> {
        fs::create_dir_all(&self.dir).map_err(|error| self.io_error(&self.dir, error))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))
                .map_err(|error| self.io_error(&self.dir, error))?;
        }
        Ok(())
    }

    fn io_error(&self, path: &Path, error: io::Error) -> CredentialError {
        CredentialError::Io {
            path: path.to_path_buf(),
            message: error.to_string(),
        }
    }
}

impl CredentialStore for FileCredentialStore {
    fn save(&self, credentials: &Credentials) -> Result<(), CredentialError> {
        self.prepare_dir()?;
        let path = self.path(credentials.service());
        let encoded =
            serde_json::to_vec(credentials).map_err(|error| CredentialError::Malformed {
                path: path.clone(),
                message: error.to_string(),
            })?;
        let temp = path.with_extension("credentials.tmp");
        let result = (|| {
            let mut file = create_private(&temp).map_err(|error| self.io_error(&temp, error))?;
            file.write_all(&encoded)
                .map_err(|error| self.io_error(&temp, error))?;
            file.sync_all()
                .map_err(|error| self.io_error(&temp, error))?;
            drop(file);
            fs::rename(&temp, &path).map_err(|error| self.io_error(&path, error))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn load(&self, service: Service) -> Result<Option<Credentials>, CredentialError> {
        let path = self.path(service);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.io_error(&path, error)),
        };
        check_private(&path, &metadata)?;
        let bytes = fs::read(&path).map_err(|error| self.io_error(&path, error))?;
        let credentials =
            serde_json::from_slice(&bytes).map_err(|error| CredentialError::Malformed {
                path: path.clone(),
                message: error.to_string(),
            })?;
        Ok(Some(credentials))
    }

    fn forget(&self, service: Service) -> Result<(), CredentialError> {
        let path = self.path(service);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(self.io_error(&path, error)),
        }
    }
}

#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // mode applies only when the file is created, so tighten an existing temp file too.
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

#[cfg(not(unix))]
fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
}

#[cfg(unix)]
fn check_private(path: &Path, metadata: &fs::Metadata) -> Result<(), CredentialError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = metadata.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(CredentialError::InsecurePermissions {
            path: path.to_path_buf(),
            mode,
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private(_path: &Path, _metadata: &fs::Metadata) -> Result<(), CredentialError> {
    Ok(())
}

/// A shared store is a store. The host may hand the same protected storage to several
/// components without each one owning it.
impl<C: CredentialStore + ?Sized> CredentialStore for std::sync::Arc<C> {
    fn save(&self, credentials: &Credentials) -> Result<(), CredentialError> {
        (**self).save(credentials)
    }

    fn load(&self, service: Service) -> Result<Option<Credentials>, CredentialError> {
        (**self).load(service)
    }

    fn forget(&self, service: Service) -> Result<(), CredentialError> {
        (**self).forget(service)
    }
}

/// An in-memory store for tests and for a host that supplies its own protected storage.
#[derive(Default)]
pub struct MemoryCredentialStore {
    slots: Mutex<[Option<Credentials>; 2]>,
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn index(service: Service) -> usize {
        match service {
            Service::Strava => 0,
            Service::IntervalsIcu => 1,
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, [Option<Credentials>; 2]>, CredentialError> {
        self.slots.lock().map_err(|_| CredentialError::Io {
            path: PathBuf::from("<memory>"),
            message: "credential lock is poisoned".to_owned(),
        })
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn save(&self, credentials: &Credentials) -> Result<(), CredentialError> {
        let mut slots = self.lock()?;
        slots[Self::index(credentials.service())] = Some(credentials.clone());
        Ok(())
    }

    fn load(&self, service: Service) -> Result<Option<Credentials>, CredentialError> {
        Ok(self.lock()?[Self::index(service)].clone())
    }

    fn forget(&self, service: Service) -> Result<(), CredentialError> {
        self.lock()?[Self::index(service)] = None;
        Ok(())
    }
}
