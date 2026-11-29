//! Passwords: how one is stored, checked, and refused.
//!
//! PBKDF2-HMAC-SHA256, from the cryptography library this engine already
//! links. A stored value is `pbkdf2-sha256$<iterations>$<salt>$<hash>` with
//! the two binary parts in unpadded base64 — the iteration count travels with
//! the hash, so raising it later is a change to [`ITERATIONS`] and nothing
//! else: old hashes keep verifying under the count they were made with.
//!
//! What a new password must be is the deployment's policy: a minimum length,
//! always; the kinds of character it must include, only where a deployment
//! names them; and not one known from a breach, only where a deployment turns
//! the screening on ([`screen`]).
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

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

/// A kind of character a deployment can require a password to include.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharacterClass {
    Uppercase,
    Lowercase,
    Digit,
    Special,
}

impl CharacterClass {
    /// What a person is told to add, after "the password must include".
    fn phrase(self) -> &'static str {
        match self {
            CharacterClass::Uppercase => "an uppercase letter",
            CharacterClass::Lowercase => "a lowercase letter",
            CharacterClass::Digit => "a number",
            CharacterClass::Special => "a special character",
        }
    }

    /// Whether `password` has a character of this kind.
    ///
    /// In any script, not only ASCII: an accented or Cyrillic letter is a
    /// letter, so it is never miscounted as the special character the way an
    /// `[^A-Za-z0-9]` test would count it.
    fn present_in(self, password: &str) -> bool {
        match self {
            CharacterClass::Uppercase => password.chars().any(char::is_uppercase),
            CharacterClass::Lowercase => password.chars().any(char::is_lowercase),
            CharacterClass::Digit => password.chars().any(char::is_numeric),
            CharacterClass::Special => password.chars().any(|c| !c.is_alphanumeric()),
        }
    }
}

/// Why a password cannot be set.
#[derive(Debug, PartialEq, Eq)]
pub enum Unacceptable {
    TooShort {
        min_length: usize,
    },
    TooLong,
    /// The kinds of character the deployment requires that it lacks, in the
    /// order they are named to the person.
    Missing(Vec<CharacterClass>),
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
            Unacceptable::Missing(classes) => format!(
                "the password must include {}",
                classes
                    .iter()
                    .map(|class| class.phrase())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Check a new password against the deployment's policy.
///
/// Length by default, and nothing else: composition rules tend to make
/// passwords predictable rather than strong, and a long passphrase is the
/// thing worth allowing. A deployment that is held to a rule saying otherwise
/// names the kinds of character it requires (`DONAT_AUTH_PASSWORD_REQUIRE`),
/// and only then are they asked for.
pub fn acceptable(password: &str, policy: &PasswordPolicy) -> Result<(), Unacceptable> {
    if password.chars().count() < policy.min_length {
        return Err(Unacceptable::TooShort {
            min_length: policy.min_length,
        });
    }
    if password.len() > PASSWORD_MAX_LENGTH {
        return Err(Unacceptable::TooLong);
    }
    let require = &policy.require;
    let missing: Vec<CharacterClass> = [
        (require.uppercase, CharacterClass::Uppercase),
        (require.lowercase, CharacterClass::Lowercase),
        (require.digit, CharacterClass::Digit),
        (require.special, CharacterClass::Special),
    ]
    .into_iter()
    .filter(|(required, class)| *required && !class.present_in(password))
    .map(|(_, class)| class)
    .collect();
    if !missing.is_empty() {
        return Err(Unacceptable::Missing(missing));
    }
    Ok(())
}

// ------------------------------------------------------- breach screening

/// How long one lookup may take before the screening gives up on it.
const SCREENING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The refusal for a password found in a breach, as a person reads it.
pub const BREACHED_MESSAGE: &str =
    "this password appears in known data breaches and cannot be used; choose a different one";

/// Upper-case hex SHA-1 of `password`: the key the range service is asked by.
///
/// SHA-1 only because that is how the breach corpus is indexed; nothing
/// rests on it being a strong hash, and it is never stored.
fn sha1_hex(password: &str) -> String {
    use std::fmt::Write as _;
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes());
    digest
        .as_ref()
        .iter()
        .fold(String::with_capacity(40), |mut hex, byte| {
            let _ = write!(hex, "{byte:02X}");
            hex
        })
}

/// Whether a range answer lists `suffix` with a count above zero.
///
/// Lines are `SUFFIX:COUNT`, compared without regard to case. A padding line
/// has a count of zero and is not a finding; a count that is not a number is
/// not one either.
fn range_lists(body: &str, suffix: &str) -> bool {
    body.lines().any(|line| {
        let (entry, count) = line.trim().split_once(':').unwrap_or((line.trim(), ""));
        entry.eq_ignore_ascii_case(suffix) && count.trim().parse::<u64>().is_ok_and(|n| n > 0)
    })
}

/// Screen `password` against known breaches at the range service `api`.
///
/// k-anonymity: only the first five characters of the password's SHA-1 leave
/// the engine, the service answers with every suffix it knows under them
/// (padded, so the size of the answer says nothing either), and the match is
/// made here.
///
/// `Some(true)` breached, `Some(false)` not listed, and `None` when the
/// service could not be asked or did not answer properly. Every caller reads
/// `None` as "not breached": the screening fails open, so a service having a
/// bad day never stops anybody from choosing a password or signing in.
pub async fn screen(http: &reqwest::Client, api: &str, password: &str) -> Option<bool> {
    let hash = sha1_hex(password);
    let (prefix, suffix) = hash.split_at(5);
    let url = format!("{}/{prefix}", api.trim_end_matches('/'));
    let answer = async {
        let response = http
            .get(&url)
            .header("Add-Padding", "true")
            .header(
                reqwest::header::USER_AGENT,
                concat!("donat/", env!("CARGO_PKG_VERSION")),
            )
            .timeout(SCREENING_TIMEOUT)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("the service answered {status}"));
        }
        crate::upstream::read_bytes(response, crate::upstream::MAX_CONTROL_BODY_BYTES)
            .await
            .map_err(|error| error.to_string())
    }
    .await;
    match answer {
        Ok(body) => Some(range_lists(&String::from_utf8_lossy(&body), suffix)),
        Err(error) => {
            tracing::warn!(
                target: "donat::auth",
                "a password was not screened for breaches, the lookup failed: {error}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::config::Composition;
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
        let policy = PasswordPolicy::length(8);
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

    fn requiring(require: Composition) -> PasswordPolicy {
        PasswordPolicy {
            require,
            ..PasswordPolicy::length(8)
        }
    }

    const EVERYTHING: Composition = Composition {
        uppercase: true,
        lowercase: true,
        digit: true,
        special: true,
    };

    #[test]
    fn by_default_no_kind_of_character_is_required() {
        let policy = PasswordPolicy::length(8);
        for password in ["onlylowercase", "ONLYUPPERCASE", "1234567890", "!!!!!!!!"] {
            assert_eq!(acceptable(password, &policy), Ok(()), "{password}");
        }
    }

    #[test]
    fn a_required_kind_of_character_that_is_missing_is_named() {
        let policy = requiring(EVERYTHING);
        assert_eq!(acceptable("Has 1 of each!", &policy), Ok(()));
        assert_eq!(
            acceptable("onlylowercase", &policy),
            Err(Unacceptable::Missing(vec![
                CharacterClass::Uppercase,
                CharacterClass::Digit,
                CharacterClass::Special,
            ]))
        );
        assert_eq!(
            Unacceptable::Missing(vec![CharacterClass::Uppercase, CharacterClass::Digit]).message(),
            "the password must include an uppercase letter, a number"
        );
        assert_eq!(
            Unacceptable::Missing(vec![CharacterClass::Lowercase, CharacterClass::Special])
                .message(),
            "the password must include a lowercase letter, a special character"
        );
        // Length is said first: a short password is told what it is short of.
        assert_eq!(
            acceptable("aB1!", &policy),
            Err(Unacceptable::TooShort { min_length: 8 })
        );
    }

    #[test]
    fn character_classes_are_read_in_any_script() {
        let special = requiring(Composition {
            special: true,
            ..Composition::default()
        });
        // The accented letter is a letter, not the special character.
        assert_eq!(
            acceptable("Passwörd1234", &special),
            Err(Unacceptable::Missing(vec![CharacterClass::Special]))
        );
        assert_eq!(
            acceptable("пароль12", &special),
            Err(Unacceptable::Missing(vec![CharacterClass::Special]))
        );
        // A space or punctuation is.
        assert_eq!(acceptable("пароль 12", &special), Ok(()));
        let cases = requiring(Composition {
            uppercase: true,
            lowercase: true,
            ..Composition::default()
        });
        assert_eq!(acceptable("ПАРОЛЬпароль", &cases), Ok(()));
        assert_eq!(
            acceptable("парольпароль", &cases),
            Err(Unacceptable::Missing(vec![CharacterClass::Uppercase]))
        );
    }

    #[test]
    fn the_breach_key_is_the_upper_case_sha1_of_the_password() {
        assert_eq!(
            sha1_hex("correct horse battery staple"),
            "ABF7AAD6438836DBE526AA231ABDE2D0EEF74D42"
        );
        assert_eq!(sha1_hex(""), "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709");
    }

    #[test]
    fn a_range_answer_lists_a_suffix_only_with_a_count_above_zero() {
        let body = "0018A45C4D1DEF81644B54AB7F969B88D65:1\r\n\
                    ad6438836dbe526aa231abde2d0eef74d42:3730471\r\n\
                    00D4F6E8FA6EECAD2A3AA415EEC418D38EC:0\r\n\
                    011053FD0102E94D6AE2F8B83D76FAF94F6:many";
        assert!(range_lists(body, "AD6438836DBE526AA231ABDE2D0EEF74D42"));
        // Padding is listed with a count of zero, and is not a finding.
        assert!(!range_lists(body, "00D4F6E8FA6EECAD2A3AA415EEC418D38EC"));
        // Nor is a count that is not a number, or a suffix not listed at all.
        assert!(!range_lists(body, "011053FD0102E94D6AE2F8B83D76FAF94F6"));
        assert!(!range_lists(body, "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"));
        assert!(!range_lists("", "AD6438836DBE526AA231ABDE2D0EEF74D42"));
        // A prefix of a listed suffix is not that suffix.
        assert!(!range_lists(body, "AD6438836DBE526AA231ABDE2D0EEF74D4"));
    }
}
