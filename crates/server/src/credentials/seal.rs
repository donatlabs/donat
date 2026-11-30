//! Sealing a token before it reaches a column.

#[cfg(test)]
mod tests {
    use super::super::{CredentialIdentity, SealError, SealingKey};

    const SENTINEL: &str = "sentinel-refresh-token-do-not-log-5f3a";

    fn identity() -> CredentialIdentity {
        CredentialIdentity {
            source: "default".to_owned(),
            connector: "acme".to_owned(),
            instance: "acme-main".to_owned(),
            subject: "acct_123".to_owned(),
            token_origin: "https://provider.example/oauth/token".to_owned(),
            holder_tenant: String::new(),
            holder: String::new(),
        }
    }

    fn person(tenant: &str, holder: &str) -> CredentialIdentity {
        CredentialIdentity {
            connector: "mcp".to_owned(),
            instance: "jira".to_owned(),
            holder_tenant: tenant.to_owned(),
            holder: holder.to_owned(),
            ..identity()
        }
    }

    /// The AAD every row was sealed under before per-person credentials,
    /// spelled out here independently of `CredentialIdentity::aad`.
    fn legacy_aad(identity: &CredentialIdentity) -> Vec<u8> {
        let mut framed = Vec::new();
        for field in [
            b"donat.connector_credential.v1".as_slice(),
            identity.source.as_bytes(),
            identity.connector.as_bytes(),
            identity.instance.as_bytes(),
            identity.subject.as_bytes(),
            identity.token_origin.as_bytes(),
        ] {
            framed.extend_from_slice(&(field.len() as u32).to_be_bytes());
            framed.extend_from_slice(field);
        }
        framed
    }

    /// A row a deployment stored before the holder columns existed still
    /// opens: its AAD is byte-identical, and bytes sealed under the old
    /// layout — by AES-256-GCM directly, with no code of this module — open
    /// under the deployment's identity.
    #[test]
    fn a_row_sealed_before_holders_existed_still_opens() {
        use base64::Engine as _;
        use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};

        let identity = identity();
        assert_eq!(identity.aad(), legacy_aad(&identity));
        assert_eq!(
            &identity.aad()[..33],
            b"\0\0\0\x1ddonat.connector_credential.v1",
            "the domain tag leads, length-framed"
        );

        let raw = [7u8; 32];
        let old = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &raw).unwrap());
        let nonce = [3u8; NONCE_LEN];
        let mut sealed = nonce.to_vec();
        let mut body = SENTINEL.as_bytes().to_vec();
        let tag = old
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(legacy_aad(&identity)),
                &mut body,
            )
            .unwrap();
        sealed.extend_from_slice(&body);
        sealed.extend_from_slice(tag.as_ref());

        let key = SealingKey::from_base64(&base64::engine::general_purpose::STANDARD.encode(raw))
            .unwrap();
        assert_eq!(
            key.open(&identity, &sealed)
                .expect("an old row opens")
                .expose(),
            SENTINEL.as_bytes()
        );
        // Under a person's identity the same bytes are not a credential.
        assert!(key.open(&person("", "alice"), &sealed).is_err());
    }

    /// A person's token is bound to that person and their tenant: lifted into
    /// another person's row, another tenant's, or the deployment's, it does
    /// not open.
    #[test]
    fn a_persons_token_opens_only_in_that_persons_row() {
        let key = key();
        let alice = person("acme", "alice");
        let sealed = key.seal(&alice, SENTINEL.as_bytes());
        assert_eq!(
            key.open(&alice, &sealed).expect("opens").expose(),
            SENTINEL.as_bytes()
        );
        for foreign in [
            person("acme", "bob"),
            person("globex", "alice"),
            person("", "alice"),
            CredentialIdentity {
                holder_tenant: String::new(),
                holder: String::new(),
                ..alice.clone()
            },
            // The two holder fields cannot be slid into each other either.
            person("acmea", "lice"),
        ] {
            assert!(
                matches!(key.open(&foreign, &sealed), Err(SealError::Unopenable)),
                "{foreign:?}"
            );
        }
        let deployment = person("", "");
        let sealed = key.seal(&deployment, SENTINEL.as_bytes());
        assert!(key.open(&alice, &sealed).is_err());
        assert_ne!(alice.aad(), legacy_aad(&alice));
    }

    fn key() -> SealingKey {
        SealingKey::from_base64(&SealingKey::generate_base64_for_tests())
            .expect("a generated key is well formed")
    }

    #[test]
    fn a_key_is_thirty_two_bytes_of_base64_and_says_only_its_variable_name() {
        let too_short = SealingKey::from_base64("c2hvcnQ=").expect_err("8 bytes is not a key");
        assert!(too_short.to_string().contains("DONAT_CREDENTIAL_KEY"));
        assert!(!too_short.to_string().contains("c2hvcnQ"));

        let not_base64 =
            SealingKey::from_base64("not base64 !!").expect_err("garbage is not a key");
        assert!(not_base64.to_string().contains("DONAT_CREDENTIAL_KEY"));
        assert!(!not_base64.to_string().contains("not base64"));

        let empty = SealingKey::from_base64("   ").expect_err("an empty value is not a key");
        assert!(empty.to_string().contains("DONAT_CREDENTIAL_KEY"));
    }

    #[test]
    fn two_writes_of_one_plaintext_produce_different_ciphertext() {
        let key = key();
        let identity = identity();
        let first = key.seal(&identity, SENTINEL.as_bytes());
        let second = key.seal(&identity, SENTINEL.as_bytes());
        assert_ne!(first, second, "each write must use a fresh nonce");
        assert!(
            !first
                .windows(SENTINEL.len())
                .any(|w| w == SENTINEL.as_bytes())
        );
        assert_eq!(
            key.open(&identity, &first)
                .expect("sealed bytes open")
                .expose(),
            SENTINEL.as_bytes()
        );
        assert_eq!(
            key.open(&identity, &second)
                .expect("sealed bytes open")
                .expose(),
            SENTINEL.as_bytes()
        );
    }

    /// The whole point of the AAD: a row lifted into another identity is not a
    /// credential any more, it is unopenable bytes.
    #[test]
    fn a_sealed_row_cannot_be_replayed_under_another_identity() {
        let key = key();
        let sealed = key.seal(&identity(), SENTINEL.as_bytes());

        for foreign in [
            CredentialIdentity {
                source: "other".to_owned(),
                ..identity()
            },
            CredentialIdentity {
                connector: "other".to_owned(),
                ..identity()
            },
            CredentialIdentity {
                instance: "other".to_owned(),
                ..identity()
            },
            CredentialIdentity {
                subject: "other".to_owned(),
                ..identity()
            },
            CredentialIdentity {
                token_origin: "https://attacker.example/token".to_owned(),
                ..identity()
            },
        ] {
            let error = key
                .open(&foreign, &sealed)
                .expect_err("a foreign identity must not open the row");
            assert!(matches!(error, SealError::Unopenable));
        }
    }

    /// Concatenating the five fields without framing would make
    /// `("ab", "c")` and `("a", "bc")` the same AAD, and two different rows
    /// interchangeable.
    #[test]
    fn the_aad_fields_cannot_be_slid_into_each_other() {
        let key = key();
        let left = CredentialIdentity {
            connector: "ab".to_owned(),
            instance: "c".to_owned(),
            ..identity()
        };
        let right = CredentialIdentity {
            connector: "a".to_owned(),
            instance: "bc".to_owned(),
            ..identity()
        };
        let sealed = key.seal(&left, SENTINEL.as_bytes());
        assert!(key.open(&right, &sealed).is_err());
    }

    #[test]
    fn a_truncated_or_tampered_row_does_not_open() {
        let key = key();
        let identity = identity();
        let sealed = key.seal(&identity, SENTINEL.as_bytes());

        assert!(key.open(&identity, &sealed[..sealed.len() - 1]).is_err());
        assert!(key.open(&identity, &[]).is_err());
        assert!(key.open(&identity, &sealed[..8]).is_err());

        let mut flipped = sealed.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        assert!(key.open(&identity, &flipped).is_err());

        let mut nonce_changed = sealed.clone();
        nonce_changed[0] ^= 0x01;
        assert!(key.open(&identity, &nonce_changed).is_err());
    }

    #[test]
    fn a_different_key_does_not_open_the_row() {
        let sealed = key().seal(&identity(), SENTINEL.as_bytes());
        assert!(key().open(&identity(), &sealed).is_err());
    }

    /// Neither the key nor a token may be printable, in any form, from any
    /// type this module hands out.
    #[test]
    fn nothing_here_renders_a_secret() {
        let key = key();
        let identity = identity();
        assert!(!format!("{key:?}").contains("SealingKey { key:"));
        assert_eq!(format!("{key:?}"), "SealingKey(redacted)");

        let opened = key
            .open(&identity, &key.seal(&identity, SENTINEL.as_bytes()))
            .expect("sealed bytes open");
        assert!(!format!("{opened:?}").contains(SENTINEL));
        assert_eq!(format!("{opened:?}"), "SecretBytes(redacted)");

        let error = SealError::Unopenable;
        assert!(!format!("{error} {error:?}").contains(SENTINEL));
    }
}
