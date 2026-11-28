//! Passwords: how one is stored, checked, and refused.
//!
//! PBKDF2-HMAC-SHA256, from the cryptography library this engine already
//! links. A stored value is `pbkdf2-sha256$<iterations>$<salt>$<hash>` with
//! the two binary parts in unpadded base64 — the iteration count travels with
//! the hash, so raising it later is a change to [`ITERATIONS`] and nothing
//! else: old hashes keep verifying under the count they were made with.

use std::num::NonZeroU32;

use base64::Engine as _;
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};

use super::config::{PASSWORD_MAX_LENGTH, PasswordPolicy};

const SCHEME: &str = "pbkdf2-sha256";

/// The work factor for a new hash. OWASP's current floor for
/// PBKDF2-HMAC-SHA256.
const ITERATIONS: u32 = 600_000;

/// A stored hash naming fewer iterations than this is not checked at all: it
/// would be a hash this engine never wrote.
const MIN_ITERATIONS: u32 = 100_000;
/// And one naming more is refused before any work is done, so a row somebody
/// tampered with cannot be used to stall a login.
const MAX_ITERATIONS: u32 = 10_000_000;

const SALT_BYTES: usize = 16;
const HASH_BYTES: usize = 32;

static ALGORITHM: pbkdf2::Algorithm = pbkdf2::PBKDF2_HMAC_SHA256;

fn base64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD_NO_PAD
}

/// Hash a password for storage.
pub fn hash(password: &str) -> String {
    hash_with(password, ITERATIONS)
}

fn hash_with(password: &str, iterations: u32) -> String {
    let mut salt = [0u8; SALT_BYTES];
    SystemRandom::new()
        .fill(&mut salt)
        .expect("the system random source produces a salt");
    let mut derived = [0u8; HASH_BYTES];
    pbkdf2::derive(
        ALGORITHM,
        NonZeroU32::new(iterations).expect("a positive iteration count"),
        &salt,
        password.as_bytes(),
        &mut derived,
    );
    format!(
        "{SCHEME}${iterations}${}${}",
        base64().encode(salt),
        base64().encode(derived)
    )
}

/// Whether `password` is the one `stored` was made from.
///
/// Anything that is not a hash this module could have written verifies as
/// false rather than failing: a row with a malformed value is a row nobody
/// can sign in to with a password, which is the safe reading.
pub fn verify(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some(scheme), Some(iterations), Some(salt), Some(expected), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    if scheme != SCHEME || password.len() > PASSWORD_MAX_LENGTH {
        return false;
    }
    let Some(iterations) = iterations
        .parse::<u32>()
        .ok()
        .filter(|count| (MIN_ITERATIONS..=MAX_ITERATIONS).contains(count))
        .and_then(NonZeroU32::new)
    else {
        return false;
    };
    let (Ok(salt), Ok(expected)) = (base64().decode(salt), base64().decode(expected)) else {
        return false;
    };
    // Constant-time over the derived bytes.
    pbkdf2::verify(ALGORITHM, iterations, &salt, password.as_bytes(), &expected).is_ok()
}

/// Spend the time a real check would, for a login that has no hash to check.
///
/// Without this, an address with no account answers faster than one with a
/// wrong password, and the difference is a list of who has an account.
pub fn verify_nothing(password: &str) {
    static DECOY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let decoy = DECOY.get_or_init(|| hash("a password nobody has"));
    let _ = verify(password, decoy);
}

/// Why a password cannot be set.
#[derive(Debug, PartialEq, Eq)]
pub enum Unacceptable {
    TooShort { min_length: usize },
    TooLong,
}

impl Unacceptable {
    pub fn message(&self) -> String {
        match self {
            Unacceptable::TooShort { min_length } => {
                format!("the password must be at least {min_length} characters long")
            }
            Unacceptable::TooLong => {
                format!("the password must be at most {PASSWORD_MAX_LENGTH} bytes long")
            }
        }
    }
}

/// Check a new password against the deployment's policy.
///
/// Length, and nothing else: composition rules make passwords predictable
/// rather than strong, and a long passphrase is the thing worth allowing.
pub fn acceptable(password: &str, policy: &PasswordPolicy) -> Result<(), Unacceptable> {
    if password.chars().count() < policy.min_length {
        return Err(Unacceptable::TooShort {
            min_length: policy.min_length,
        });
    }
    if password.len() > PASSWORD_MAX_LENGTH {
        return Err(Unacceptable::TooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The real work factor makes a debug-build test take seconds; the format
    // and the checks are the same at the lowest count `verify` accepts.
    fn quick(password: &str) -> String {
        hash_with(password, MIN_ITERATIONS)
    }

    #[test]
    fn a_password_verifies_against_its_own_hash_and_no_other() {
        let stored = quick("correct horse battery staple");
        assert!(verify("correct horse battery staple", &stored));
        assert!(!verify("correct horse battery stable", &stored));
        assert!(!verify("", &stored));
    }

    #[test]
    fn the_same_password_never_hashes_to_the_same_value() {
        assert_ne!(quick("same"), quick("same"), "every hash has its own salt");
    }

    #[test]
    fn a_new_hash_carries_its_scheme_and_work_factor() {
        let stored = hash("correct horse battery staple");
        let parts: Vec<&str> = stored.split('$').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], "pbkdf2-sha256");
        assert_eq!(parts[1], "600000");
        assert!(!stored.contains("correct horse"), "never the password");
        assert!(verify("correct horse battery staple", &stored));
    }

    #[test]
    fn anything_that_is_not_one_of_our_hashes_verifies_as_false() {
        let stored = quick("password");
        let parts: Vec<&str> = stored.split('$').collect();
        for malformed in [
            String::new(),
            "password".to_string(),
            // Another scheme, a missing part, an extra part.
            format!("argon2id${}${}${}", parts[1], parts[2], parts[3]),
            format!("{}${}${}", parts[0], parts[1], parts[2]),
            format!("{stored}$extra"),
            // A work factor nobody wrote, in either direction.
            format!("{}$1${}${}", parts[0], parts[2], parts[3]),
            format!("{}$4000000000${}${}", parts[0], parts[2], parts[3]),
            format!("{}$many${}${}", parts[0], parts[2], parts[3]),
            // Parts that are not base64.
            format!("{}${}$***${}", parts[0], parts[1], parts[3]),
            format!("{}${}${}$***", parts[0], parts[1], parts[2]),
        ] {
            assert!(!verify("password", &malformed), "{malformed:?}");
        }
    }

    #[test]
    fn a_password_longer_than_the_limit_is_not_even_hashed() {
        let long = "x".repeat(PASSWORD_MAX_LENGTH + 1);
        assert!(!verify(&long, &quick("password")));
    }

    #[test]
    fn the_policy_is_a_minimum_length_counted_in_characters() {
        let policy = PasswordPolicy { min_length: 8 };
        assert_eq!(acceptable("12345678", &policy), Ok(()));
        assert_eq!(
            acceptable("1234567", &policy),
            Err(Unacceptable::TooShort { min_length: 8 })
        );
        // Eight characters, sixteen bytes: a passphrase in any script counts
        // by what the person typed.
        assert_eq!(acceptable("пароль12", &policy), Ok(()));
        assert_eq!(
            acceptable(&"x".repeat(PASSWORD_MAX_LENGTH + 1), &policy),
            Err(Unacceptable::TooLong)
        );
        assert!(
            Unacceptable::TooShort { min_length: 8 }
                .message()
                .contains("at least 8")
        );
    }
}
