//! PKCE values: the RFC 7636 vector, the base64url shape, and OS-fresh randomness.

use auuki_service::sync::pkce::{challenge, state, verifier, PkcePair};

#[test]
fn the_rfc_7636_s256_vector_matches() {
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        challenge(verifier),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn a_generated_verifier_has_the_rfc_length_and_alphabet() {
    let verifier = verifier().expect("verifier");

    assert_eq!(verifier.len(), 43);
    assert!(
        verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "unexpected character in {verifier}"
    );
}

#[test]
fn a_pair_derives_its_challenge_and_redacts_the_verifier() {
    let pair = PkcePair::generate().expect("pair");

    assert_eq!(pair.challenge, challenge(&pair.verifier));
    assert!(!format!("{pair:?}").contains(&pair.verifier));
    assert!(format!("{pair:?}").contains("<redacted>"));
}

#[test]
fn state_values_are_unique_and_two_values_per_authorization() {
    let first = state().expect("state");
    let second = state().expect("state");

    assert_ne!(first, second);
    assert_eq!(first.len(), 22);
}
