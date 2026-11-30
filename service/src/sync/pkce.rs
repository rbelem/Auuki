//! PKCE and CSRF values for an OAuth authorization.
//!
//! The verifier is 32 random bytes in base64url without padding (43 characters, inside RFC
//! 7636's 43..=128 range), and the challenge is SHA-256 of the verifier encoded the same way.
//! Randomness comes from the OS, so a restarted process never repeats a verifier.
//!
//! This module produces values only. The state triplet [PkcePair] and the checked state
//! parameter live in the Strava OAuth machine.

use std::fmt;

use sha2::Digest;

use crate::sync::error::SyncError;
use crate::sync::http::base64_encode;

/// Entropy per code verifier and per state parameter.
pub const VERIFIER_BYTES: usize = 32;
pub const STATE_BYTES: usize = 16;

/// A code verifier and its S256 challenge. Debug redacts the verifier: it is a secret the
/// token endpoint checks, so it must not reach a log.
#[derive(Clone, PartialEq, Eq)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

impl PkcePair {
    /// Generate a verifier from OS entropy and derive its challenge.
    pub fn generate() -> Result<Self, SyncError> {
        let verifier = verifier()?;
        let challenge = challenge(&verifier);
        Ok(Self {
            verifier,
            challenge,
        })
    }

    /// Build a pair for a verifier supplied by the caller, such as a fixture.
    pub fn from_verifier(verifier: impl Into<String>) -> Self {
        let verifier = verifier.into();
        let challenge = challenge(&verifier);
        Self {
            verifier,
            challenge,
        }
    }
}

impl fmt::Debug for PkcePair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkcePair")
            .field("verifier", &"<redacted>")
            .field("challenge", &self.challenge)
            .finish()
    }
}

/// A fresh code verifier.
pub fn verifier() -> Result<String, SyncError> {
    random_token(VERIFIER_BYTES)
}

/// The S256 challenge for a verifier: base64url(sha256(verifier)) without padding.
pub fn challenge(verifier: &str) -> String {
    let digest = sha2::Sha256::digest(verifier.as_bytes());
    base64url(digest.as_slice())
}

/// A fresh CSRF state value for the authorization request.
pub fn state() -> Result<String, SyncError> {
    random_token(STATE_BYTES)
}

/// OS entropy encoded as base64url without padding.
pub fn random_token(bytes: usize) -> Result<String, SyncError> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|error| SyncError::Entropy {
        message: error.to_string(),
    })?;
    Ok(base64url(&buffer))
}

fn base64url(bytes: &[u8]) -> String {
    base64_encode(bytes)
        .replace('+', "-")
        .replace('/', "_")
        .trim_end_matches('=')
        .to_owned()
}
