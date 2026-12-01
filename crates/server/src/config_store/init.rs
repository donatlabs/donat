//! The documents of a deployment's first release.
//!
//! A deployment configured from its own database starts with one deploy-time
//! step, as its first person is made by `donat auth user`: somebody holding
//! the database access names the role that edits the configuration. Everything
//! after that is written by that role, not by a file.

use anyhow::anyhow;

use super::Document;

/// Whether `name` can be a role: lower-case letters, digits and underscores,
/// starting with a letter.
pub fn is_role_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The first release: the metadata version, the editor, the permission
/// bounds every new deployment declares, and one Postgres source — this
/// database — with no tables tracked yet.
pub fn first_release(editor: &str, source: &str) -> anyhow::Result<Vec<Document>> {
    if !is_role_name(editor) {
        return Err(anyhow!(
            "`{editor}` is not a role name: lower-case letters, digits and `_`, starting with a letter"
        ));
    }
    if !is_role_name(source) {
        return Err(anyhow!(
            "`{source}` is not a source name: lower-case letters, digits and `_`, starting with a letter"
        ));
    }
    let doc = |path: String, content: String| Document { path, content };
    Ok(vec![
        doc("version.yaml".into(), "version: 3\n".into()),
        doc(
            "configuration.yaml".into(),
            format!(
                "# Who edits this deployment's configuration, from its panel and its\n\
                 # MCP tools (knowledgebase/platform/decisions/010).\n\
                 editors: [{editor}]\n"
            ),
        ),
        doc(
            "permissions.yaml".into(),
            "# Every permission that admits rows it does not bound to the caller says why.\n\
             unbounded_permissions: declared\n"
                .into(),
        ),
        doc(
            "databases/databases.yaml".into(),
            format!(
                "- name: {source}\n  kind: postgres\n  configuration:\n    connection_info:\n      \
                 database_url:\n        from_env: DONAT_DATABASE_URL\n  \
                 tables: \"!include {source}/tables/tables.yaml\"\n"
            ),
        ),
        doc(
            format!("databases/{source}/tables/tables.yaml"),
            "[]\n".into(),
        ),
    ])
}

/// The editors a release's `configuration.yaml` names; none when it has none.
pub fn editors(documents: &[Document]) -> anyhow::Result<Vec<String>> {
    // Only `editors` is read here; the file may say more than this phase knows.
    #[derive(serde::Deserialize)]
    struct Configuration {
        #[serde(default)]
        editors: Vec<String>,
    }
    let Some(document) = documents.iter().find(|d| d.path == "configuration.yaml") else {
        return Ok(Vec::new());
    };
    let configuration: Configuration = serde_yaml::from_str(&document.content)
        .map_err(|error| anyhow!("configuration.yaml: {error}"))?;
    Ok(configuration.editors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_store::{PrivateDir, write_dir};

    #[test]
    fn the_first_release_loads_as_metadata_and_names_its_editor() {
        let documents = first_release("owner", "default").unwrap();
        let dir = PrivateDir::new("donat-test-first-release").unwrap();
        write_dir(dir.path(), &documents).unwrap();
        let metadata =
            donat_metadata::load_metadata_dir(dir.path()).expect("the first release loads");
        assert_eq!(metadata.sources.len(), 1);
        assert_eq!(metadata.sources[0].name, "default");
        assert_eq!(editors(&documents).unwrap(), ["owner"]);
    }

    #[test]
    fn a_name_that_is_not_a_role_is_refused() {
        for name in ["Owner", "owner; drop", "", "1owner", "own-er"] {
            assert!(first_release(name, "default").is_err(), "{name}");
        }
        assert!(first_release("owner", "../x").is_err());
    }
}
