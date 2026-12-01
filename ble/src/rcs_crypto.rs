//! Race Controller (Zwift Play / Zwift Click) encrypted transport.
//!
//! The service uses ECDH over NIST P-256, HKDF-SHA256 and AES-256-CCM:
//!
//! * the app writes "RideOn" 0x01 0x02 || app_public_key to the Control Point;
//! * the device answers "RideOn" 0x00 0x09 || device_public_key (sometimes
//!   0x01 0x03) on the Response characteristic;
//! * the shared secret is ECDH(app_private, device_public);
//! * HKDF-SHA256 with the salt device_public || app_public yields 36 bytes:
//!   32 key bytes and 4 nonce-prefix bytes;
//! * a frame is counter_le(4) || AES-256-CCM ciphertext || tag(4) with the
//!   nonce nonce_prefix || counter_le.
//!
//! Production generates an ephemeral key pair per session. Setting
//! AUUKI_RCS_KEY_HEX pins the app scalar at build time for deterministic
//! captures; tests use GENERIC_TEST_KEY and never a production key.

use std::fmt;

use aes::cipher::generic_array::GenericArray;
use aes::Aes256;
use ccm::aead::{Aead, KeyInit};
use ccm::consts::{U4, U8};
use ccm::Ccm;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;

include!(concat!(env!("OUT_DIR"), "/rcs_key.rs"));

type Aes256Ccm = Ccm<Aes256, U4, U8>;

const RIDE_ON: &[u8; 6] = b"RideOn";
const APP_HEADER: [u8; 2] = [0x01, 0x02];
const DEVICE_HEADERS: [[u8; 2]; 2] = [[0x00, 0x09], [0x01, 0x03]];
const PUBLIC_LEN: usize = 64;
const TAG_LEN: usize = 4;
const MIN_FRAME: usize = 4 + 1 + TAG_LEN;
const NONCE_LEN: usize = 8;

/// A deterministic key for tests. Never use it in a shipped build.
pub const GENERIC_TEST_KEY: [u8; 32] = [0x42; 32];

/// Why a handshake or a frame failed. No variant carries key material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RcsError {
    /// The supplied private scalar, or the OS entropy behind an ephemeral one, is unusable.
    Key,
    /// The device response is not a well-formed public-key message.
    Handshake,
    /// A frame did not authenticate or decrypt.
    Crypto,
}

impl fmt::Display for RcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key => f.write_str("race controller key is unusable"),
            Self::Handshake => f.write_str("race controller handshake response is malformed"),
            Self::Crypto => f.write_str("race controller frame did not authenticate"),
        }
    }
}

impl std::error::Error for RcsError {}

/// The app half of the key exchange. start() is written to the Control Point;
/// finish() consumes the device's Response indication.
pub struct Handshake {
    secret: SecretKey,
    app_public: [u8; PUBLIC_LEN],
}

impl Handshake {
    /// A session key pair: the build-time scalar when one is pinned, else a fresh
    /// OS-random one. Generation retries the vanishingly unlikely invalid scalar.
    pub fn new() -> Result<Self, RcsError> {
        if let Some(key) = RCS_STATIC_KEY {
            return Self::with_secret(&key);
        }
        let mut bytes = [0u8; 32];
        loop {
            getrandom::fill(&mut bytes).map_err(|_| RcsError::Key)?;
            if let Ok(handshake) = Self::with_secret(&bytes) {
                return Ok(handshake);
            }
        }
    }

    /// A deterministic handshake from a 32-byte P-256 scalar.
    pub fn with_secret(secret: &[u8; 32]) -> Result<Self, RcsError> {
        let secret = SecretKey::from_slice(secret).map_err(|_| RcsError::Key)?;
        let encoded = secret.public_key().to_encoded_point(false);
        let bytes = encoded.as_bytes();
        if bytes.len() != PUBLIC_LEN + 1 || bytes[0] != 4 {
            return Err(RcsError::Key);
        }
        let mut app_public = [0u8; PUBLIC_LEN];
        app_public.copy_from_slice(&bytes[1..]);
        Ok(Self { secret, app_public })
    }

    /// This side's 64-byte public key (SEC1 without the 0x04 tag).
    pub fn public_key(&self) -> &[u8; PUBLIC_LEN] {
        &self.app_public
    }

    /// The 72-byte Control Point write: the RideOn prefix and the app public key.
    pub fn start(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + PUBLIC_LEN);
        out.extend_from_slice(RIDE_ON);
        out.extend_from_slice(&APP_HEADER);
        out.extend_from_slice(&self.app_public);
        out
    }

    /// Derive the transport session from the device's Response indication.
    pub fn finish(&self, response: &[u8]) -> Result<Session, RcsError> {
        let device = parse_public_key(response)?;
        let mut sec1 = [0u8; PUBLIC_LEN + 1];
        sec1[0] = 4;
        sec1[1..].copy_from_slice(&device);
        let peer = PublicKey::from_sec1_bytes(&sec1).map_err(|_| RcsError::Handshake)?;
        let shared = diffie_hellman(self.secret.to_nonzero_scalar(), peer.as_affine());
        let mut salt = [0u8; PUBLIC_LEN * 2];
        salt[..PUBLIC_LEN].copy_from_slice(&device);
        salt[PUBLIC_LEN..].copy_from_slice(&self.app_public);
        let hkdf = Hkdf::<Sha256>::new(Some(&salt), shared.raw_secret_bytes());
        let mut okm = [0u8; 36];
        hkdf.expand(&[], &mut okm).map_err(|_| RcsError::Crypto)?;
        let mut key = [0u8; 32];
        key.copy_from_slice(&okm[..32]);
        let mut nonce_prefix = [0u8; 4];
        nonce_prefix.copy_from_slice(&okm[32..]);
        Ok(Session {
            key,
            nonce_prefix,
            counter: 0,
        })
    }
}

fn parse_public_key(response: &[u8]) -> Result<[u8; PUBLIC_LEN], RcsError> {
    if response.len() < 8 + PUBLIC_LEN || &response[..6] != RIDE_ON {
        return Err(RcsError::Handshake);
    }
    let header = [response[6], response[7]];
    if !DEVICE_HEADERS.contains(&header) {
        return Err(RcsError::Handshake);
    }
    let mut out = [0u8; PUBLIC_LEN];
    out.copy_from_slice(&response[8..8 + PUBLIC_LEN]);
    Ok(out)
}

/// The derived transport. Decrypt received frames with decrypt(); encrypt
/// Control Point writes with encrypt(), which owns the send counter.
pub struct Session {
    key: [u8; 32],
    nonce_prefix: [u8; 4],
    counter: u32,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("key", &"<redacted>")
            .field("counter", &self.counter)
            .finish()
    }
}

impl Session {
    fn nonce(&self, counter: u32) -> [u8; NONCE_LEN] {
        let mut nonce = [0u8; NONCE_LEN];
        nonce[..4].copy_from_slice(&self.nonce_prefix);
        nonce[4..].copy_from_slice(&counter.to_le_bytes());
        nonce
    }

    fn cipher(&self) -> Result<Aes256Ccm, RcsError> {
        Aes256Ccm::new_from_slice(&self.key).map_err(|_| RcsError::Crypto)
    }

    /// Decrypt one notification: counter_le || ciphertext || tag.
    pub fn decrypt(&self, frame: &[u8]) -> Result<Vec<u8>, RcsError> {
        if frame.len() < MIN_FRAME {
            return Err(RcsError::Crypto);
        }
        let counter = u32::from_le_bytes(frame[..4].try_into().expect("four bytes"));
        let nonce = self.nonce(counter);
        self.cipher()?
            .decrypt(GenericArray::from_slice(&nonce), &frame[4..])
            .map_err(|_| RcsError::Crypto)
    }

    /// Encrypt one plaintext and prefix this session's next counter.
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, RcsError> {
        let counter = self.counter;
        self.counter = self.counter.wrapping_add(1);
        let nonce = self.nonce(counter);
        let sealed = self
            .cipher()?
            .encrypt(GenericArray::from_slice(&nonce), plaintext)
            .map_err(|_| RcsError::Crypto)?;
        let mut out = Vec::with_capacity(4 + sealed.len());
        out.extend_from_slice(&counter.to_le_bytes());
        out.extend_from_slice(&sealed);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generated independently with Python's cryptography library (P-256,
    /// HKDF-SHA256, AES-CCM tag 4): app scalar 0x42 * 32, device scalar 0x24 * 32.
    const APP_PUB: &str = "3ad3861a95621392516bb593ef05583ed2e5866f5cb6260a3017237fd89b90afd0961c7e37075a6791a39c61f56295b02b6d26567b615e60aa41ee1c8e83388d";
    const DEV_PUB: &str = "5e0b88955478752f20b52c86f7cf76a6a2f65e350293b09b5bc48afe12ef6d8888fce0bddd9dac2d7a522ca845cb400a11b415028a1f83e36d97104bd3505e29";
    const IDLE_FRAME: &str = "00000000a8c18f2da8";
    const BUTTON_FRAME: &str = "07000000c3d54575d6f59f0c0c";

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
            .collect()
    }

    fn response(device_public: &str, header: [u8; 2]) -> Vec<u8> {
        let mut out = b"RideOn".to_vec();
        out.extend_from_slice(&header);
        out.extend_from_slice(&hex(device_public));
        out
    }

    #[test]
    fn the_app_public_key_is_uncompressed_sec1_without_the_tag() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        assert_eq!(hex(APP_PUB).as_slice(), handshake.app_public.as_slice());
        let start = handshake.start();
        assert_eq!(&start[..8], b"RideOn\x01\x02");
        assert_eq!(start.len(), 72);
    }

    #[test]
    fn an_independently_generated_idle_frame_decrypts() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        let session = handshake
            .finish(&response(DEV_PUB, [0x00, 0x09]))
            .expect("session");
        assert_eq!(
            session.decrypt(&hex(IDLE_FRAME)).expect("plaintext"),
            vec![0x15]
        );
    }

    #[test]
    fn an_independently_generated_button_frame_decrypts() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        let session = handshake
            .finish(&response(DEV_PUB, [0x00, 0x09]))
            .expect("session");
        let plain = session.decrypt(&hex(BUTTON_FRAME)).expect("plaintext");
        assert_eq!(plain, vec![0x07, 0x00, 0x00, 0x01, 0x01]);
    }

    #[test]
    fn the_alternate_device_header_is_accepted() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        handshake
            .finish(&response(DEV_PUB, [0x01, 0x03]))
            .expect("alternate header");
    }

    #[test]
    fn a_foreign_or_truncated_response_is_rejected() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        assert_eq!(
            handshake.finish(b"RideOn\x00\x09").unwrap_err(),
            RcsError::Handshake
        );
        let mut wrong = response(DEV_PUB, [0x00, 0x09]);
        wrong[0] = b'X';
        assert_eq!(handshake.finish(&wrong).unwrap_err(), RcsError::Handshake);
        assert_eq!(
            handshake
                .finish(&response(DEV_PUB, [0xff, 0xff]))
                .unwrap_err(),
            RcsError::Handshake
        );
    }

    #[test]
    fn encrypt_round_trips_and_advances_the_counter() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        let mut session = handshake
            .finish(&response(DEV_PUB, [0x00, 0x09]))
            .expect("session");
        let first = session.encrypt(&[0x15]).expect("encrypt");
        let second = session.encrypt(&[0x15]).expect("encrypt");
        assert_eq!(&first[..4], &0u32.to_le_bytes());
        assert_eq!(&second[..4], &1u32.to_le_bytes());
        assert_eq!(session.decrypt(&first).expect("decrypt"), vec![0x15]);
        assert_eq!(session.decrypt(&second).expect("decrypt"), vec![0x15]);
    }

    #[test]
    fn a_tampered_frame_fails_authentication() {
        let handshake = Handshake::with_secret(&GENERIC_TEST_KEY).expect("key");
        let session = handshake
            .finish(&response(DEV_PUB, [0x00, 0x09]))
            .expect("session");
        let mut frame = hex(IDLE_FRAME);
        let last = frame.len() - 1;
        frame[last] ^= 0x01;
        assert_eq!(session.decrypt(&frame).unwrap_err(), RcsError::Crypto);
    }

    #[test]
    fn two_app_handshakes_derive_the_same_key() {
        let app = [0x11u8; 32];
        let first = Handshake::with_secret(&app).expect("first");
        let second = Handshake::with_secret(&app).expect("second");
        let response = response(DEV_PUB, [0x00, 0x09]);
        let mut sender = first.finish(&response).expect("sender");
        let receiver = second.finish(&response).expect("receiver");
        let frame = sender.encrypt(&[0x15]).expect("encrypt");
        assert_eq!(receiver.decrypt(&frame).expect("decrypt"), vec![0x15]);
    }
}
