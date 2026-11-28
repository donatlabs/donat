//! From what a provider says about somebody to who they are here.
//!
//! Everything in this module is a pure function of the provider's answer and
//! the configuration: no request, no database. That is what lets the rules
//! that decide an identity and a role be read, and tested, on their own.

use serde_json::Value as Json;

use super::config::{Attributes, RoleMappings};

/// The value at a dot path: `realm.groups` walks nested objects, and `\.`
/// is a literal dot for a claim whose own name contains one
/// (`https://example\.com/roles`). There is no array indexing — a path names
/// a claim, not an element of one.
pub fn at_path<'a>(claims: &'a Json, path: &str) -> Option<&'a Json> {
    let mut current = claims;
    for segment in split_path(path) {
        current = current.as_object()?.get(&segment)?;
    }
    Some(current)
}

fn split_path(path: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut segment = String::new();
    let mut characters = path.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.peek() == Some(&'.') => {
                characters.next();
                segment.push('.');
            }
            '.' => segments.push(std::mem::take(&mut segment)),
            other => segment.push(other),
        }
    }
    segments.push(segment);
    segments
}

/// A claim read as text: a string as it is, a number or boolean as it prints.
/// Blank is absent — a provider that sends `""` has said nothing.
fn text(claims: &Json, path: &str) -> Option<String> {
    let value = match at_path(claims, path)? {
        Json::String(value) => value.trim().to_string(),
        Json::Number(value) => value.to_string(),
        Json::Bool(value) => value.to_string(),
        _ => return None,
    };
    (!value.is_empty()).then_some(value)
}

/// An address, lower-cased and trimmed — or nothing, when what was given is
/// not shaped like one.
///
/// Not a test of deliverability: only enough that what is stored and compared
/// is one address and not a sentence. The table holds the same shape as a
/// constraint (`auth_user_email_is_an_address`), so everything that writes an
/// address goes through here first and is refused with a sentence rather than
/// by the database.
pub fn email_address(raw: &str) -> Option<String> {
    let email = raw.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;
    let well_formed = !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && email.len() <= 254
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    well_formed.then_some(email)
}

/// Who the provider says somebody is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The provider's identifier for the person.
    pub id: String,
    /// Lower-cased.
    pub email: Option<String>,
    /// What the provider says about the address. `None` when it says nothing,
    /// which is not the same as `Some(false)`.
    pub email_verified: Option<bool>,
    /// A name to show, when the provider gives one that is not just the id.
    pub alias: Option<String>,
}

/// Why the provider's answer does not identify anybody.
#[derive(Debug, PartialEq, Eq)]
pub struct NoIdentity {
    /// The claim that was expected to carry the identifier.
    pub attribute: String,
}

/// Read an identity out of the provider's claims.
///
/// The identifier must be there. Deriving one from a name or an address when
/// it is missing would link a row by something the person — or somebody else
/// with the same name — can choose.
pub fn identity(claims: &Json, attributes: &Attributes) -> Result<Identity, NoIdentity> {
    let Some(id) = text(claims, &attributes.user_id) else {
        return Err(NoIdentity {
            attribute: attributes.user_id.clone(),
        });
    };
    let display_name = text(claims, &attributes.display_name);
    let full_name = [
        text(claims, &attributes.first_name),
        text(claims, &attributes.last_name),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let alias = match display_name {
        Some(name) if name != id => Some(name),
        _ => (!full_name.is_empty()).then_some(full_name),
    };
    Ok(Identity {
        // Something a provider calls an address and that is not shaped like
        // one is no address: it is not recorded, not matched, and does not
        // satisfy a domain restriction.
        email: text(claims, &attributes.email)
            .and_then(|email| email_address(&email))
            .or_else(|| {
                attributes
                    .email_fallback
                    .as_deref()
                    .and_then(|path| text(claims, path))
                    .and_then(|email| email_address(&email))
            }),
        // Always the top-level standard claim: it is a statement about the
        // address the provider makes, not a fact a deployment relocates.
        email_verified: match claims.get("email_verified") {
            Some(Json::Bool(value)) => Some(*value),
            Some(Json::String(value)) if value.eq_ignore_ascii_case("true") => Some(true),
            Some(Json::String(value)) if value.eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        },
        alias,
        id,
    })
}

/// Why somebody may not sign in at all, decided before anything is written.
#[derive(Debug, PartialEq, Eq)]
pub enum NotAdmitted {
    /// Domains are restricted and the provider gave no address to check.
    NoEmail,
    /// The address is outside the allowed domains.
    Domain(String),
}

/// Check an identity against the allowed email domains, when there are any.
pub fn admit(identity: &Identity, allowed_domains: Option<&[String]>) -> Result<(), NotAdmitted> {
    email_admitted(identity.email.as_deref(), allowed_domains)
}

/// Check an address against the allowed email domains, when there are any.
///
/// With a restriction configured, no address is a refusal: "only these
/// domains" cannot be satisfied by saying nothing.
pub fn email_admitted(
    email: Option<&str>,
    allowed_domains: Option<&[String]>,
) -> Result<(), NotAdmitted> {
    let Some(allowed) = allowed_domains else {
        return Ok(());
    };
    let Some(email) = email else {
        return Err(NotAdmitted::NoEmail);
    };
    let domain = email
        .rsplit_once('@')
        .map(|(_, domain)| domain)
        .unwrap_or("");
    if allowed.iter().any(|candidate| candidate == domain) {
        Ok(())
    } else {
        Err(NotAdmitted::Domain(domain.to_string()))
    }
}

/// Everything a provider said about one sign-in, in the order it is believed.
///
/// All of it arrived over connections this engine opened to the provider —
/// the userinfo answer and the tokens of the code exchange — never through
/// the browser.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    /// Who signed in: the userinfo answer, or the id token's claims when the
    /// provider has no readable userinfo.
    pub profile: Json,
    /// Further claims to look for a role or groups in when the profile says
    /// nothing: the id token's and the access token's, for a provider that
    /// puts them there.
    pub tokens: Vec<Json>,
    /// Groups looked up out of band, for a provider that does not put them in
    /// a claim at all. When present they are the groups, whatever any claim
    /// says.
    pub groups: Option<Vec<String>>,
}

impl Answer {
    fn sources(&self) -> impl Iterator<Item = &Json> {
        std::iter::once(&self.profile).chain(self.tokens.iter())
    }
}

/// A list of names, however a provider spells one: an array, one
/// comma-separated string, or a single value.
fn names(value: &Json) -> Vec<String> {
    match value {
        Json::Array(values) => values
            .iter()
            .filter_map(|value| match value {
                Json::String(value) => Some(value.trim().to_string()),
                Json::Number(value) => Some(value.to_string()),
                _ => None,
            })
            .filter(|name| !name.is_empty())
            .collect(),
        Json::String(value) => value
            .split(',')
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect(),
        Json::Number(value) => vec![value.to_string()],
        _ => Vec::new(),
    }
}

/// The groups somebody is in: the ones looked up out of band when there are
/// any, else the first place the group claim is found non-empty.
pub fn groups(answer: &Answer, group_claim: Option<&str>) -> Vec<String> {
    if let Some(groups) = &answer.groups {
        return groups.clone();
    }
    let Some(group_claim) = group_claim else {
        return Vec::new();
    };
    answer
        .sources()
        .filter_map(|claims| at_path(claims, group_claim))
        .map(names)
        .find(|groups| !groups.is_empty())
        .unwrap_or_default()
}

/// The role the provider's answer resolves to, if it resolves to one.
///
/// A declared mapping is asked first: the first role, in declaration order,
/// one of whose groups the person is in — or the mapping's default when none
/// matches. Then the role claim itself, which may be one role or a list (the
/// first usable entry wins), wherever in the answer it is first found.
///
/// `is_role` decides what counts as a role at all. A name it does not
/// recognise is skipped rather than trusted, at every step: a provider does
/// not get to invent a role by naming it.
pub fn provider_role(
    answer: &Answer,
    attributes: &Attributes,
    mappings: Option<&RoleMappings>,
    is_role: &dyn Fn(&str) -> bool,
) -> Option<String> {
    if let Some(mappings) = mappings {
        let held = groups(answer, Some(&mappings.group_claim));
        let mapped = mappings
            .roles
            .iter()
            .find(|(role, groups)| is_role(role) && groups.iter().any(|group| held.contains(group)))
            .map(|(role, _)| role.as_str())
            .or(mappings
                .default_role
                .as_deref()
                .filter(|role| is_role(role)));
        if let Some(role) = mapped {
            return Some(role.to_string());
        }
    }
    let role_claim = attributes.role.as_deref()?;
    answer
        .sources()
        .filter_map(|claims| at_path(claims, role_claim))
        .find_map(|value| names_in_order(value).into_iter().find(|role| is_role(role)))
}

/// A role claim's candidates. Unlike a list of groups, a string here is one
/// role name: a role is not split on commas.
fn names_in_order(value: &Json) -> Vec<String> {
    match value {
        Json::String(role) => vec![role.trim().to_string()],
        Json::Array(_) => names(value),
        _ => Vec::new(),
    }
}

/// Whether somebody is in the one group a deployment requires, when it
/// requires one.
pub fn in_required_group(held: &[String], required: Option<&str>) -> bool {
    match required {
        Some(required) => held.iter().any(|group| group == required),
        None => true,
    }
}

/// The role a session is issued for.
///
/// What the provider says now outranks what the row held, which outranks the
/// deployment's default. Every candidate has to be a role; `None` means the
/// sign-in resolves to nothing and must be refused.
pub fn session_role(
    from_provider: Option<&str>,
    stored: Option<&str>,
    default_role: Option<&str>,
    is_role: &dyn Fn(&str) -> bool,
) -> Option<String> {
    [from_provider, stored, default_role]
        .into_iter()
        .flatten()
        .find(|role| is_role(role))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attributes() -> Attributes {
        Attributes {
            user_id: "sub".to_string(),
            email: "email".to_string(),
            email_fallback: None,
            display_name: "name".to_string(),
            first_name: "given_name".to_string(),
            last_name: "family_name".to_string(),
            role: Some("role".to_string()),
        }
    }

    fn profile(claims: Json) -> Answer {
        Answer {
            profile: claims,
            ..Answer::default()
        }
    }

    fn declared(role: &str) -> bool {
        matches!(role, "operator" | "auditor" | "viewer")
    }

    #[test]
    fn a_path_walks_nested_objects_and_escapes_a_literal_dot() {
        let claims = json!({
            "realm": { "groups": ["a"] },
            "https://example.com/roles": "operator",
            "a.b": { "c": 1 }
        });
        assert_eq!(at_path(&claims, "realm.groups"), Some(&json!(["a"])));
        assert_eq!(
            at_path(&claims, r"https://example\.com/roles"),
            Some(&json!("operator"))
        );
        assert_eq!(at_path(&claims, r"a\.b.c"), Some(&json!(1)));
        assert_eq!(at_path(&claims, "realm.missing"), None);
        // A scalar on the way is not something to walk into.
        assert_eq!(at_path(&claims, "realm.groups.first"), None);
    }

    #[test]
    fn an_identity_takes_the_subject_a_lower_cased_address_and_a_name_to_show() {
        let claims = json!({
            "sub": "subject-1",
            "email": " Ada@Example.Test ",
            "email_verified": "true",
            "given_name": "Ada",
            "family_name": "Lovelace"
        });
        assert_eq!(
            identity(&claims, &attributes()),
            Ok(Identity {
                id: "subject-1".to_string(),
                email: Some("ada@example.test".to_string()),
                email_verified: Some(true),
                alias: Some("Ada Lovelace".to_string()),
            })
        );
    }

    #[test]
    fn a_display_name_is_used_unless_it_is_only_the_identifier() {
        let alias = |claims: Json| identity(&claims, &attributes()).expect("identified").alias;
        assert_eq!(
            alias(
                json!({ "sub": "subject-1", "name": "Countess of Lovelace", "given_name": "Ada" })
            ),
            Some("Countess of Lovelace".to_string())
        );
        // A provider that echoes the identifier as the name has given no name:
        // fall through to the given names, and to nothing when there are none.
        assert_eq!(
            alias(json!({ "sub": "subject-1", "name": "subject-1", "given_name": "Ada" })),
            Some("Ada".to_string())
        );
        assert_eq!(alias(json!({ "sub": "subject-1" })), None);
    }

    #[test]
    fn a_second_claim_can_carry_the_address_when_the_first_is_empty() {
        let mut graph = attributes();
        graph.email = "userPrincipalName".to_string();
        graph.email_fallback = Some("mail".to_string());
        let email = |claims: Json| identity(&claims, &graph).expect("identified").email;
        assert_eq!(
            email(json!({ "sub": "s", "userPrincipalName": "Ada@Corp.Example", "mail": "x@y.z" })),
            Some("ada@corp.example".to_string())
        );
        assert_eq!(
            email(json!({ "sub": "s", "userPrincipalName": null, "mail": "Ada@Corp.Example" })),
            Some("ada@corp.example".to_string())
        );
        assert_eq!(email(json!({ "sub": "s" })), None);
    }

    #[test]
    fn an_address_is_normalised_or_it_is_not_one() {
        assert_eq!(
            email_address("  Ada@Example.Test "),
            Some("ada@example.test".to_string())
        );
        for not_an_address in [
            "",
            "ada",
            "@example.test",
            "ada@",
            "ada@localhost",
            "ada@.test",
            "ada@example.",
            "ada@@example.test",
            "ada lovelace@example.test",
            "ada@exa\nmple.test",
        ] {
            assert_eq!(email_address(not_an_address), None, "{not_an_address:?}");
        }
        let long = format!("{}@example.test", "a".repeat(250));
        assert_eq!(email_address(&long), None);
    }

    #[test]
    fn what_a_provider_calls_an_address_and_is_not_one_is_no_address() {
        let email = |claims: Json| identity(&claims, &attributes()).expect("identified").email;
        assert_eq!(email(json!({ "sub": "s", "email": "ada" })), None);
        assert_eq!(email(json!({ "sub": "s", "email": "ada@corp" })), None);
        assert_eq!(
            email(json!({ "sub": "s", "email": "ada@corp.example" })),
            Some("ada@corp.example".to_string())
        );
    }

    #[test]
    fn a_numeric_identifier_is_an_identifier() {
        let claims = json!({ "sub": 4217 });
        assert_eq!(
            identity(&claims, &attributes()).expect("identified").id,
            "4217"
        );
    }

    #[test]
    fn an_answer_without_the_identifier_identifies_nobody() {
        // Not the name, not the address: neither is the person's to keep.
        for claims in [
            json!({ "email": "ada@example.test", "given_name": "Ada", "family_name": "Lovelace" }),
            json!({ "sub": "" }),
            json!({ "sub": null }),
            json!({ "sub": ["subject-1"] }),
        ] {
            assert_eq!(
                identity(&claims, &attributes()),
                Err(NoIdentity {
                    attribute: "sub".to_string()
                }),
                "{claims}"
            );
        }
    }

    #[test]
    fn email_verified_distinguishes_unsaid_from_false() {
        let verified = |claims: Json| {
            identity(&claims, &attributes())
                .expect("identified")
                .email_verified
        };
        assert_eq!(verified(json!({ "sub": "s" })), None);
        assert_eq!(
            verified(json!({ "sub": "s", "email_verified": false })),
            Some(false)
        );
        assert_eq!(
            verified(json!({ "sub": "s", "email_verified": "FALSE" })),
            Some(false)
        );
        assert_eq!(
            verified(json!({ "sub": "s", "email_verified": true })),
            Some(true)
        );
        assert_eq!(
            verified(json!({ "sub": "s", "email_verified": "maybe" })),
            None
        );
    }

    fn person(email: Option<&str>) -> Identity {
        Identity {
            id: "s".to_string(),
            email: email.map(str::to_string),
            email_verified: None,
            alias: None,
        }
    }

    #[test]
    fn without_a_restriction_everybody_is_admitted() {
        assert_eq!(admit(&person(None), None), Ok(()));
        assert_eq!(admit(&person(Some("ada@anywhere.test")), None), Ok(()));
    }

    #[test]
    fn a_restriction_admits_only_its_domains_and_never_a_missing_address() {
        let allowed = vec!["example.test".to_string()];
        assert_eq!(
            admit(&person(Some("ada@example.test")), Some(&allowed)),
            Ok(())
        );
        assert_eq!(
            admit(&person(Some("ada@sub.example.test")), Some(&allowed)),
            Err(NotAdmitted::Domain("sub.example.test".to_string())),
            "a subdomain is a different domain"
        );
        assert_eq!(
            admit(&person(Some("example.test@evil.test")), Some(&allowed)),
            Err(NotAdmitted::Domain("evil.test".to_string())),
            "the domain is what follows the last @"
        );
        assert_eq!(
            admit(&person(None), Some(&allowed)),
            Err(NotAdmitted::NoEmail)
        );
    }

    #[test]
    fn groups_are_read_from_a_list_a_comma_separated_string_or_one_value() {
        let held = |claims: Json| groups(&profile(claims), Some("g"));
        assert_eq!(held(json!({ "g": ["a", " b ", 7, null] })), ["a", "b", "7"]);
        assert_eq!(held(json!({ "g": "a, b ,,c" })), ["a", "b", "c"]);
        assert_eq!(held(json!({ "g": 7 })), ["7"]);
        assert!(held(json!({ "g": { "nested": true } })).is_empty());
        assert!(held(json!({})).is_empty());
        assert!(groups(&profile(json!({ "g": ["a"] })), None).is_empty());
    }

    #[test]
    fn groups_are_found_in_a_token_when_the_profile_has_none() {
        let answer = Answer {
            profile: json!({ "sub": "s" }),
            tokens: vec![
                json!({ "aud": "client" }),
                json!({ "g": ["from-access-token"] }),
            ],
            groups: None,
        };
        assert_eq!(groups(&answer, Some("g")), ["from-access-token"]);
    }

    #[test]
    fn groups_looked_up_out_of_band_are_the_groups() {
        let answer = Answer {
            profile: json!({ "g": ["claimed"] }),
            tokens: Vec::new(),
            groups: Some(vec!["looked-up".to_string()]),
        };
        assert_eq!(groups(&answer, Some("g")), ["looked-up"]);
        assert_eq!(groups(&answer, None), ["looked-up"]);
    }

    fn mappings(default_role: Option<&str>) -> RoleMappings {
        RoleMappings {
            group_claim: "groups".to_string(),
            default_role: default_role.map(str::to_string),
            roles: vec![
                (
                    "undeclared".to_string(),
                    vec!["ghosts".to_string(), "ops".to_string()],
                ),
                ("operator".to_string(), vec!["ops".to_string()]),
                ("auditor".to_string(), vec!["everyone".to_string()]),
            ],
        }
    }

    #[test]
    fn the_first_declared_role_with_a_matching_group_wins() {
        let role = |claims: Json, default: Option<&str>| {
            provider_role(
                &profile(claims),
                &attributes(),
                Some(&mappings(default)),
                &declared,
            )
        };
        assert_eq!(
            role(json!({ "groups": ["everyone", "ops"] }), None),
            Some("operator".to_string()),
            "declaration order, not the order the provider lists groups in — and a mapping \
             onto a role nothing declares is passed over"
        );
        assert_eq!(
            role(json!({ "groups": ["everyone"] }), None),
            Some("auditor".to_string())
        );
        assert_eq!(role(json!({ "groups": ["strangers"] }), None), None);
        assert_eq!(
            role(json!({ "groups": ["strangers"] }), Some("viewer")),
            Some("viewer".to_string()),
            "the mapping's default answers for no match"
        );
        assert_eq!(
            role(json!({ "groups": ["ghosts"] }), Some("also-undeclared")),
            None,
            "neither a mapped role nor a default that nothing declares is a role"
        );
    }

    #[test]
    fn the_role_claim_answers_when_no_mapping_does() {
        let role = |claims: Json| {
            provider_role(
                &profile(claims),
                &attributes(),
                Some(&mappings(None)),
                &declared,
            )
        };
        assert_eq!(
            role(json!({ "groups": ["strangers"], "role": "auditor" })),
            Some("auditor".to_string())
        );
        assert_eq!(
            role(json!({ "groups": ["ops"], "role": "auditor" })),
            Some("operator".to_string()),
            "a mapping that matches outranks the claim"
        );
    }

    #[test]
    fn a_role_claim_is_one_role_or_the_first_usable_of_a_list() {
        let role = |claims: Json| provider_role(&profile(claims), &attributes(), None, &declared);
        assert_eq!(
            role(json!({ "role": "operator" })),
            Some("operator".to_string())
        );
        assert_eq!(
            role(json!({ "role": ["made-up", "auditor", "operator"] })),
            Some("auditor".to_string())
        );
        assert_eq!(
            role(json!({ "role": "made-up" })),
            None,
            "a provider cannot invent a role"
        );
        assert_eq!(
            role(json!({ "role": "operator,auditor" })),
            None,
            "a role name is not split on commas"
        );
        assert_eq!(role(json!({ "role": 7 })), None);
        assert_eq!(role(json!({})), None);
    }

    #[test]
    fn a_role_is_found_in_a_token_when_the_profile_names_none() {
        let answer = Answer {
            profile: json!({ "sub": "s", "role": "made-up" }),
            tokens: vec![json!({ "role": ["operator"] })],
            groups: None,
        };
        assert_eq!(
            provider_role(&answer, &attributes(), None, &declared),
            Some("operator".to_string())
        );
    }

    #[test]
    fn a_provider_that_names_no_role_resolves_to_none() {
        let mut no_role = attributes();
        no_role.role = None;
        assert_eq!(
            provider_role(
                &profile(json!({ "role": "operator" })),
                &no_role,
                None,
                &declared
            ),
            None
        );
    }

    #[test]
    fn a_required_group_admits_only_its_members() {
        let held = vec!["staff".to_string(), "ops".to_string()];
        assert!(in_required_group(&held, None));
        assert!(in_required_group(&held, Some("ops")));
        assert!(!in_required_group(&held, Some("board")));
        assert!(!in_required_group(&[], Some("ops")));
    }

    #[test]
    fn the_provider_outranks_the_row_which_outranks_the_default() {
        let role = |provider, stored, default| session_role(provider, stored, default, &declared);
        assert_eq!(
            role(Some("operator"), Some("auditor"), Some("viewer")),
            Some("operator".to_string())
        );
        assert_eq!(
            role(None, Some("auditor"), Some("viewer")),
            Some("auditor".to_string())
        );
        assert_eq!(role(None, None, Some("viewer")), Some("viewer".to_string()));
        assert_eq!(role(None, None, None), None);
        // A row holding a role that is no longer declared does not keep
        // somebody in under it, and a default nothing declares lets nobody in.
        assert_eq!(
            role(None, Some("retired"), Some("viewer")),
            Some("viewer".to_string())
        );
        assert_eq!(role(None, Some("retired"), Some("also-retired")), None);
    }
}
