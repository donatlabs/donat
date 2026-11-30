//! Skills: playbooks a deployment gives its agents, one directory each under
//! `knowledge/skills/` (spec 016, ADR 027).
//!
//! A skill is an Agent Skill — `SKILL.md` with its front matter, and the text
//! files it links to — so it is served verbatim, over MCP's Skills extension
//! or through the engine's `list_skills` and `read_skill_file` tools. The
//! roles that get it and the tools it uses are in its own front matter
//! (`metadata.donat-roles`, `metadata.donat-tools`), where an analyst reads
//! them. Every file is read whole at load, hashed over its stored bytes, and
//! refused — naming the file — for anything a reviewer could not see or a
//! client should not run.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::LoadError;
use crate::knowledge::{
    ceiling, file_name, hidden_in, is_hidden_character, is_line_ending, is_visible_character,
    refused, sorted_entries, split_front_matter,
};

/// The file a skill is.
pub const SKILL_FILE: &str = "SKILL.md";
/// Where a skill says which roles get it.
pub const ROLES_KEY: &str = "donat-roles";
/// Where a skill says which tools it uses.
pub const TOOLS_KEY: &str = "donat-tools";
/// The two engine tools that serve skills in every protocol era.
pub const LIST_SKILLS: &str = "list_skills";
pub const READ_SKILL_FILE: &str = "read_skill_file";
pub const SKILL_TOOL_NAMES: [&str; 2] = [LIST_SKILLS, READ_SKILL_FILE];

pub const MAX_SKILL_MD_BYTES: usize = 65_536;
pub const MAX_SKILL_FILE_BYTES: usize = 131_072;
pub const MAX_FILES_PER_SKILL: usize = 64;
pub const MAX_BYTES_PER_SKILL: usize = 2 * 1024 * 1024;
pub const MAX_SKILLS: usize = 100;
pub const MAX_SKILLS_BYTES: usize = 8 * 1024 * 1024;
const MAX_DEPTH: usize = 3;
const FRONT_MATTER_KEYS: [&str; 5] = [
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
];

/// One skill, as read.
#[derive(Debug, Clone)]
pub struct KnowledgeSkill {
    pub name: String,
    /// The skill's directory, for messages.
    pub path: PathBuf,
    /// The front matter exactly as the file declares it.
    pub frontmatter: serde_json::Map<String, serde_json::Value>,
    pub description: String,
    pub roles: Vec<String>,
    pub tools: Vec<String>,
    /// `SKILL.md` first, then by path.
    pub files: Vec<SkillFile>,
}

impl KnowledgeSkill {
    /// The skill's own URI: `skill://<name>/SKILL.md`.
    pub fn uri(&self) -> String {
        format!("skill://{}/{SKILL_FILE}", self.name)
    }

    /// Every file's size, together.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// The file at `rel`, when the skill has it.
    pub fn file(&self, rel: &str) -> Option<&SkillFile> {
        self.files.iter().find(|file| file.rel == rel)
    }
}

/// One file of a skill: its text as stored, and what a client checks it by.
#[derive(Debug, Clone)]
pub struct SkillFile {
    /// `SKILL.md`, `references/what-a-sale-needs.md`.
    pub rel: String,
    pub text: Arc<str>,
    /// `sha256:<64 lowercase hex>` over the stored bytes.
    pub digest: String,
    pub size: u64,
    pub mime: &'static str,
}

/// Read `knowledge/skills/`: every directory a skill, in name order.
pub(crate) fn load_skills(dir: &Path) -> Result<Vec<KnowledgeSkill>, LoadError> {
    let mut skills = Vec::new();
    let mut total = 0usize;
    for path in sorted_entries(dir)? {
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        if !path.is_dir() {
            return Err(refused(
                &path,
                "unexpected file: only skill directories belong under knowledge/skills/",
            ));
        }
        let skill = load_skill(&path, &name)?;
        total = total.saturating_add(skill.bytes() as usize);
        skills.push(skill);
        if skills.len() > MAX_SKILLS {
            return Err(refused(
                dir,
                &format!("at most {MAX_SKILLS} skills are allowed"),
            ));
        }
    }
    ceiling("the skills", total, MAX_SKILLS_BYTES).map_err(|message| refused(dir, &message))?;
    Ok(skills)
}

fn load_skill(dir: &Path, name: &str) -> Result<KnowledgeSkill, LoadError> {
    let fail = |path: &Path, message: String| LoadError::Knowledge {
        path: path.to_path_buf(),
        message,
    };
    if !is_skill_name(name) {
        return Err(fail(
            dir,
            "skill directory name must be 1-64 lowercase letters, digits and single hyphens, not starting or ending with a hyphen".to_string(),
        ));
    }
    let skill_md = dir.join(SKILL_FILE);
    if !skill_md.is_file() {
        return Err(fail(
            dir,
            "a skill directory must contain SKILL.md".to_string(),
        ));
    }
    let mut rels = Vec::new();
    collect_files(dir, dir, 0, &mut rels)?;
    if rels.len() > MAX_FILES_PER_SKILL {
        return Err(fail(
            dir,
            format!("a skill holds at most {MAX_FILES_PER_SKILL} files"),
        ));
    }
    // SKILL.md first, then by path.
    rels.sort_by(|a, b| (a != SKILL_FILE, a).cmp(&(b != SKILL_FILE, b)));
    let mut files = Vec::with_capacity(rels.len());
    let mut bytes = 0usize;
    for rel in &rels {
        let path = dir.join(rel);
        let raw = std::fs::read(&path).map_err(|source| LoadError::Io {
            path: path.clone(),
            source,
        })?;
        let max = if rel == SKILL_FILE {
            MAX_SKILL_MD_BYTES
        } else {
            MAX_SKILL_FILE_BYTES
        };
        ceiling(rel, raw.len(), max).map_err(|message| fail(&path, message))?;
        bytes += raw.len();
        let text = String::from_utf8(raw.clone())
            .map_err(|_| fail(&path, format!("{rel} is not UTF-8 text")))?;
        hidden_line(rel, &text).map_err(|message| fail(&path, message))?;
        let digest = format!("sha256:{}", hex(&Sha256::digest(&raw)));
        files.push(SkillFile {
            rel: rel.clone(),
            text: Arc::from(text),
            digest,
            size: raw.len() as u64,
            mime: mime_of(rel),
        });
    }
    ceiling("the skill", bytes, MAX_BYTES_PER_SKILL).map_err(|message| fail(dir, message))?;
    let (frontmatter, description, roles, tools) =
        front_matter(name, &files[0].text).map_err(|message| fail(&skill_md, message))?;
    Ok(KnowledgeSkill {
        name: name.to_string(),
        path: dir.to_path_buf(),
        frontmatter,
        description,
        roles,
        tools,
        files,
    })
}

/// Every file below `dir`, as paths relative to `root`, each name checked.
fn collect_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    rels: &mut Vec<String>,
) -> Result<(), LoadError> {
    for path in sorted_entries(dir)? {
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .expect("an entry is below its root")
            .to_string_lossy()
            .replace('\\', "/");
        if !is_path_segment(&name) || depth >= MAX_DEPTH + usize::from(!path.is_dir()) {
            return Err(refused(
                &path,
                &format!(
                    "file path {rel} must be at most {MAX_DEPTH} directories deep, each name letters, digits, '.', '_' or '-'"
                ),
            ));
        }
        if path.is_dir() {
            collect_files(root, &path, depth + 1, rels)?;
            continue;
        }
        if name == SKILL_FILE && depth > 0 {
            return Err(refused(
                &path,
                &format!("a skill cannot hold another skill: {rel}"),
            ));
        }
        if rel != SKILL_FILE && !has_text_extension(&name) {
            return Err(refused(
                &path,
                &format!("a skill served over MCP carries no code and no binary: {rel}"),
            ));
        }
        rels.push(rel);
    }
    Ok(())
}

type FrontMatterParts = (
    serde_json::Map<String, serde_json::Value>,
    String,
    Vec<String>,
    Vec<String>,
);

/// `SKILL.md`'s front matter: pure Agent Skills, with the roles and tools in
/// `metadata`.
fn front_matter(name: &str, text: &str) -> Result<FrontMatterParts, String> {
    let split = split_front_matter(text).map_err(str::to_string)?;
    let yaml: serde_yaml::Value = serde_yaml::from_str(&split.yaml)
        .map_err(|_| "front matter is not valid YAML".to_string())?;
    let json =
        serde_json::to_value(&yaml).map_err(|_| "front matter is not valid YAML".to_string())?;
    let Some(map) = json.as_object().cloned() else {
        return Err("front matter must be a mapping".to_string());
    };
    for key in map.keys() {
        if key == "allowed-tools" {
            return Err("allowed-tools asks the client for its own tools, which a client must ignore for a skill it got over MCP; name this deployment's tools in metadata.donat-tools".to_string());
        }
        if !FRONT_MATTER_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown front-matter key `{key}`: a skill's front matter holds name, description, license, compatibility and metadata"
            ));
        }
    }
    let declared = map
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if declared != name {
        return Err(format!(
            "name `{declared}` must equal the directory name `{name}`"
        ));
    }
    let description = map
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let chars = description.chars().count();
    if chars == 0 || chars > 1024 || !description.chars().any(is_visible_character) {
        return Err("description must be 1 to 1024 characters".to_string());
    }
    if let Some(compatibility) = map.get("compatibility") {
        let chars = compatibility.as_str().map(|text| text.chars().count());
        if !matches!(chars, Some(1..=500)) {
            return Err("compatibility must be 1 to 500 characters".to_string());
        }
    }
    if let Some(license) = map.get("license") {
        let ok = license.as_str().is_some_and(|text| {
            !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(is_line_ending)
        });
        if !ok {
            return Err("license must be one line of at most 256 bytes".to_string());
        }
    }
    let metadata = match map.get("metadata") {
        None => serde_json::Map::new(),
        Some(value) => {
            let malformed = || {
                "metadata must map names to strings (at most 32, each at most 1024 bytes)"
                    .to_string()
            };
            let Some(entries) = value.as_object() else {
                return Err(malformed());
            };
            if entries.len() > 32
                || entries
                    .values()
                    .any(|value| value.as_str().is_none_or(|text| text.len() > 1024))
            {
                return Err(malformed());
            }
            if let Some(key) = entries
                .keys()
                .find(|key| key.starts_with("io.modelcontextprotocol/"))
            {
                return Err(format!(
                    "metadata key `{key}` is reserved for MCP extensions"
                ));
            }
            entries.clone()
        }
    };
    let words = |key: &str| -> Vec<String> {
        metadata
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let roles = words(ROLES_KEY);
    if roles.is_empty() {
        return Err("metadata.donat-roles must name at least one role".to_string());
    }
    if !split.body.chars().any(is_visible_character) {
        return Err("the skill's body must not be empty".to_string());
    }
    Ok((map, description, roles, words(TOOLS_KEY)))
}

/// The roles an engine-owned tool is published to, when `name` is one: the
/// rule each tool's own section declares. `None` for a name the engine does
/// not own. One definition, so that loading a skill and serving it judge its
/// tools alike.
pub fn engine_tool_roles(metadata: &crate::Metadata, name: &str) -> Option<Vec<String>> {
    let mcp = &metadata.mcp;
    let context = || {
        mcp.context
            .as_ref()
            .map(|context| context.permissions.clone())
            .unwrap_or_default()
    };
    if crate::knowledge::is_context_tool_name(name) {
        return Some(context());
    }
    if crate::cubes::METRIC_TOOL_NAMES.contains(&name) {
        return Some(
            mcp.metrics
                .as_ref()
                .map(|m| m.permissions.clone())
                .unwrap_or_default(),
        );
    }
    if crate::journal::JOURNAL_TOOL_NAMES.contains(&name) {
        return Some(
            mcp.journal
                .as_ref()
                .map(|journal| {
                    journal
                        .permissions
                        .iter()
                        .map(|reader| reader.role.clone())
                        .collect()
                })
                .unwrap_or_default(),
        );
    }
    let unanswered = mcp
        .context
        .as_ref()
        .and_then(|context| context.unanswered.as_ref());
    match name {
        crate::unanswered::REPORT_UNANSWERED => {
            return Some(sorted(
                unanswered
                    .map(|block| block.roles.clone())
                    .unwrap_or_default(),
            ));
        }
        crate::unanswered::LIST_UNANSWERED | crate::unanswered::UNANSWERED_TOTALS => {
            return Some(sorted(
                unanswered
                    .map(|block| block.readers.clone())
                    .unwrap_or_default(),
            ));
        }
        _ => {}
    }
    let supervised = || crate::supervision::supervised_tools(mcp);
    let roles = match name {
        crate::supervision::PREVIEW_CALL => mcp
            .preview
            .as_ref()
            .map(|preview| preview.permissions.clone())
            .unwrap_or_default(),
        crate::supervision::LIST_MY_CALLS => supervised()
            .flat_map(|(_, permissions, _)| permissions.iter().cloned())
            .collect(),
        crate::supervision::LIST_PENDING_CALLS
        | crate::supervision::APPROVE_CALL
        | crate::supervision::REJECT_CALL => supervised()
            .flat_map(|(_, _, approval)| approval.by.iter().cloned())
            .collect(),
        _ => return None,
    };
    Some(sorted(roles))
}

fn sorted(mut roles: Vec<String>) -> Vec<String> {
    roles.sort();
    roles.dedup();
    roles
}

/// The tool names a skill's Markdown puts in code spans: every inline code
/// span whose whole content is a GraphQL name, with the 1-based line it is on.
pub fn code_span_names(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut parts = line.split('`');
        // Text, then alternately a code span and text.
        parts.next();
        while let (Some(span), Some(_)) = (parts.next(), parts.next()) {
            if is_graphql_name(span) {
                found.push((index + 1, span.to_string()));
            }
        }
    }
    found
}

fn is_graphql_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

/// A hidden character, named by its line. A CR is allowed only directly
/// before a LF.
fn hidden_line(rel: &str, text: &str) -> Result<(), String> {
    for (index, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = if index == 0 {
            line.trim_start_matches('\u{feff}')
        } else {
            line
        };
        if let Some(ch) = line.chars().find(|&ch| is_hidden_character(ch)) {
            return Err(hidden_in(&format!("{rel} line {}", index + 1), ch));
        }
    }
    Ok(())
}

/// Agent Skills' name rule: 1-64 of `a-z0-9-`, no leading, trailing or
/// doubled hyphen.
fn is_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

fn is_path_segment(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn has_text_extension(name: &str) -> bool {
    ["md", "txt", "csv", "json", "yaml", "yml"]
        .iter()
        .any(|ext| {
            name.rsplit_once('.')
                .is_some_and(|(_, found)| found == *ext)
        })
}

fn mime_of(rel: &str) -> &'static str {
    match rel.rsplit_once('.').map(|(_, ext)| ext) {
        Some("md") => "text/markdown",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("yaml" | "yml") => "application/yaml",
        _ => "text/plain",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKILL: &str = "---\nname: sell-a-pet\ndescription: Sell a pet to a customer.\nmetadata:\n  donat-roles: staff\n  donat-tools: catalogue_search mark_pet_sold\n---\n# Selling a pet\n\n1. Find it with `catalogue_search`.\n";

    fn dir_with(files: &[(&str, &str)]) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "donat_skills_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        for (rel, text) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        root
    }

    fn message(result: Result<Vec<KnowledgeSkill>, LoadError>) -> String {
        match result {
            Err(LoadError::Knowledge { message, .. }) => message,
            Err(other) => other.to_string(),
            Ok(_) => "loaded".to_string(),
        }
    }

    #[test]
    fn a_skill_is_read_with_its_roles_tools_and_digests() {
        let root = dir_with(&[
            ("sell-a-pet/SKILL.md", SKILL),
            (
                "sell-a-pet/references/what-a-sale-needs.md",
                "A sale needs a price.\n",
            ),
        ]);
        let skills = load_skills(&root).unwrap();
        let skill = &skills[0];
        assert_eq!(skill.name, "sell-a-pet");
        assert_eq!(skill.roles, ["staff"]);
        assert_eq!(skill.tools, ["catalogue_search", "mark_pet_sold"]);
        assert_eq!(
            skill
                .files
                .iter()
                .map(|f| f.rel.as_str())
                .collect::<Vec<_>>(),
            ["SKILL.md", "references/what-a-sale-needs.md"]
        );
        assert_eq!(skill.files[0].size, SKILL.len() as u64);
        assert_eq!(
            skill.files[0].digest,
            format!("sha256:{}", hex(&Sha256::digest(SKILL.as_bytes())))
        );
        assert_eq!(skill.files[1].mime, "text/markdown");
        assert_eq!(skill.uri(), "skill://sell-a-pet/SKILL.md");
    }

    #[test]
    fn what_a_skill_may_not_be_is_refused_by_name() {
        let cases: &[(&[(&str, &str)], &str)] = &[
            (
                &[("Bad--Name/SKILL.md", SKILL)],
                "skill directory name must be",
            ),
            (
                &[("sell-a-pet/notes.md", "x")],
                "a skill directory must contain SKILL.md",
            ),
            (
                &[("loose.md", "x")],
                "only skill directories belong under knowledge/skills/",
            ),
            (
                &[("other/SKILL.md", SKILL)],
                "name `sell-a-pet` must equal the directory name `other`",
            ),
            (
                &[
                    ("sell-a-pet/SKILL.md", SKILL),
                    ("sell-a-pet/run.sh", "echo"),
                ],
                "carries no code and no binary: run.sh",
            ),
            (
                &[
                    ("sell-a-pet/SKILL.md", SKILL),
                    ("sell-a-pet/sub/SKILL.md", SKILL),
                ],
                "a skill cannot hold another skill: sub/SKILL.md",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\nallowed-tools: Bash\nmetadata:\n  donat-roles: staff\n---\nBody\n",
                )],
                "allowed-tools asks the client",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\nroles: [staff]\n---\nBody\n",
                )],
                "unknown front-matter key `roles`",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\n---\nBody\n",
                )],
                "metadata.donat-roles must name at least one role",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\nmetadata:\n  donat-roles: staff\n---\n\n",
                )],
                "the skill's body must not be empty",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\nmetadata:\n  io.modelcontextprotocol/x: y\n  donat-roles: staff\n---\nBody\n",
                )],
                "is reserved for MCP extensions",
            ),
            (
                &[(
                    "sell-a-pet/SKILL.md",
                    "---\nname: sell-a-pet\ndescription: x\nmetadata:\n  donat-roles: staff\n---\nBody \u{202e}reversed\n",
                )],
                "SKILL.md line 7 contains a control or bidirectional formatting character",
            ),
        ];
        for (files, expected) in cases {
            let said = message(load_skills(&dir_with(files)));
            assert!(said.contains(expected), "{expected}\n---\n{said}");
        }
    }

    #[test]
    fn code_spans_that_are_names_are_found_with_their_lines() {
        assert_eq!(
            code_span_names("Use `mark_pet_sold`.\nNot `a b` nor `x.y`; `list_my_calls` too."),
            [
                (1, "mark_pet_sold".to_string()),
                (2, "list_my_calls".to_string())
            ]
        );
    }
}

#[cfg(test)]
mod reference_tests {

    const DATABASES: &str = "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: { schema: public, name: pet }\n      select_permissions:\n        - role: staff\n          permission: { columns: '*', filter: {} }\n        - role: customer\n          permission: { columns: '*', filter: {} }\n";
    const MCP: &str = "table_tools:\n  - table: { schema: public, name: pet }\n    operations:\n      - { operation: query, name: pets_lookup, description: Search pets., permissions: [staff] }\ncontext:\n  permissions: [staff, customer]\n";

    fn deployment(skill: &str) -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "donat_skill_refs_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        for (rel, text) in [
            ("version.yaml", "version: 3\n"),
            ("databases/databases.yaml", DATABASES),
            ("mcp.yaml", MCP),
            ("knowledge/skills/find-a-pet/SKILL.md", skill),
        ] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        match crate::load_metadata_dir(&root) {
            Ok(_) => "loaded".to_string(),
            Err(error) => error.to_string(),
        }
    }

    fn skill(roles: &str, tools: &str, body: &str) -> String {
        let tools = if tools.is_empty() {
            String::new()
        } else {
            format!("  donat-tools: {tools}\n")
        };
        format!(
            "---\nname: find-a-pet\ndescription: Find a pet.\nmetadata:\n  donat-roles: {roles}\n{tools}---\n{body}\n"
        )
    }

    #[test]
    fn a_skill_names_only_tools_its_roles_are_published() {
        assert_eq!(
            deployment(&skill("staff", "pets_lookup", "Use `pets_lookup`.")),
            "loaded"
        );
        let said = deployment(&skill("customer", "pets_lookup", "Use it."));
        assert!(
            said.contains("tool `pets_lookup` is not published to role `customer`"),
            "{said}"
        );
        let said = deployment(&skill("staff", "nothing_like_it", "Use it."));
        assert!(
            said.contains("tool `nothing_like_it` is not published in mcp.yaml"),
            "{said}"
        );
        // A code span naming a tool the role does not get is refused with its line.
        let said = deployment(&skill(
            "customer",
            "",
            "Look it up.\nThen call `pets_lookup`.",
        ));
        assert!(
            said.contains("invalid knowledge file find-a-pet/SKILL.md: line 8 names tool `pets_lookup`, which is not published to role `customer`"),
            "{said}"
        );
        // A code span that is no tool is a column, or anything else.
        assert_eq!(
            deployment(&skill("customer", "", "Read the `status` column.")),
            "loaded"
        );
        // An engine tool is judged by its own section: context tools are the
        // context's roles'.
        assert_eq!(
            deployment(&skill("customer", "get_instructions", "Read the rules.")),
            "loaded"
        );
        // A role the context does not serve.
        let said = deployment(&skill("auditor", "", "Read."));
        assert!(said.contains("auditor"), "{said}");
    }
}
