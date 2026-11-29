//! Skills, served to the roles they name (spec 016, ADR 027).
//!
//! A skill is served to a role when the role has a context view, the skill's
//! `donat-roles` admit it, and every tool the skill names is published to it.
//! It is served two ways: through the engine's `list_skills` and
//! `read_skill_file` tools, which every client has, and — to a 2026-07-28
//! client — through MCP's Skills extension (`skills/list`, `skills/get`, and
//! `resources/*` over `skill://` URIs). Both answer from what was read at
//! boot; nothing here runs a statement.

use donat_metadata::{Metadata, skills::KnowledgeSkill};
use serde_json::{Value as Json, json};

use super::tools::{annotations_json, tool_result};
use super::{ContextCatalog, RoleView};
use crate::mcp::{tool_arguments, tool_err};

pub(crate) use donat_metadata::skills::{LIST_SKILLS, READ_SKILL_FILE};

/// The longest URI a skill tool or method echoes back.
const MAX_URI_BYTES: usize = 512;
/// A page of `skills/list`, and of `resources/list`.
const SKILLS_PAGE: usize = 20;
const RESOURCES_PAGE: usize = 100;
/// How long a client may reuse a skill answer.
const TTL_MS: u64 = 300_000;

/// Whether `skill` is served to the role of `view`: its roles admit the role,
/// and every tool it names is one the role is published.
pub(super) fn serves(
    metadata: &Metadata,
    view: &RoleView,
    skill: &KnowledgeSkill,
    admits: impl Fn(&[String], &str) -> bool,
) -> bool {
    if !admits(&skill.roles, &view.role) {
        return false;
    }
    let published = |name: &str| match donat_metadata::skills::engine_tool_roles(metadata, name) {
        Some(roles) => admits(&roles, &view.role),
        None => view.tools.iter().any(|tool| tool == name),
    };
    let named = skill.tools.iter().cloned().chain(
        skill
            .files
            .iter()
            .filter(|file| file.rel.ends_with(".md"))
            .flat_map(|file| donat_metadata::skills::code_span_names(&file.text))
            .map(|(_, name)| name)
            .filter(|name| is_known(metadata, name)),
    );
    named.into_iter().all(|name| published(&name))
}

/// Whether `name` is a tool this deployment publishes or the engine owns.
fn is_known(metadata: &Metadata, name: &str) -> bool {
    let mcp = &metadata.mcp;
    donat_metadata::skills::engine_tool_roles(metadata, name).is_some()
        || mcp.tools.iter().any(|tool| tool.name == name)
        || mcp
            .table_tools
            .iter()
            .flat_map(|table_tool| &table_tool.operations)
            .any(|operation| operation.name == name)
}

/// The skills a role is served, in name order.
fn served<'a>(
    metadata: &'a Metadata,
    view: &'a RoleView,
) -> impl Iterator<Item = &'a KnowledgeSkill> {
    view.skills
        .iter()
        .filter_map(|index| metadata.knowledge.skills.get(*index))
}

/// The two tool definitions, for a role served at least one skill.
pub(crate) fn tool_defs() -> Vec<Json> {
    vec![
        json!({
            "name": LIST_SKILLS,
            "title": "List skills",
            "annotations": annotations_json("List skills"),
            "description": "Playbooks this deployment gives your role: how to do a piece of work with its tools, step by step. Call it when a task matches a skill's description, then read the skill's SKILL.md with read_skill_file and follow it.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": READ_SKILL_FILE,
            "title": "Read a skill file",
            "annotations": annotations_json("Read a skill file"),
            "description": "Read one file of a skill listed by list_skills, by its URI. A relative link in a skill resolves against the skill's directory: references/x.md in skill://sell-a-pet/SKILL.md is skill://sell-a-pet/references/x.md.",
            "inputSchema": {
                "type": "object",
                "properties": { "uri": { "type": "string", "maxLength": MAX_URI_BYTES, "description": "skill://<name>/<path>" } },
                "required": ["uri"],
                "additionalProperties": false
            }
        }),
    ]
}

/// Whether the role of `view` is served any skill: whether it is listed the
/// two tools at all.
pub(crate) fn serves_any(view: &RoleView) -> bool {
    !view.skills.is_empty()
}

/// Answer `list_skills` or `read_skill_file`, when `name` is one of them.
pub(crate) fn call(
    metadata: &Metadata,
    catalog: &ContextCatalog,
    role: &str,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if name != LIST_SKILLS && name != READ_SKILL_FILE {
        return None;
    }
    let Some(view) = catalog.view(role).filter(|view| serves_any(view)) else {
        return Some(tool_err("tool is not available for this role", None));
    };
    let allowed: &[&str] = if name == LIST_SKILLS { &[] } else { &["uri"] };
    let args = match tool_arguments(params, allowed) {
        Ok(args) => args,
        Err(message) => return Some(tool_err(message, None)),
    };
    Some(if name == LIST_SKILLS {
        tool_result(list_result(metadata, view))
    } else {
        let Some(uri) = args.get("uri").and_then(Json::as_str) else {
            return Some(tool_err("missing required argument 'uri'", None));
        };
        match read_result(metadata, view, uri) {
            Some(result) => tool_result(result),
            None => tool_err(format!("no skill file is served at `{}`", echo(uri)), None),
        }
    })
}

/// What `list_skills` answers a role.
pub(super) fn list_result(metadata: &Metadata, view: &RoleView) -> Json {
    let skills: Vec<Json> = served(metadata, view)
        .map(|skill| {
            json!({
                "uri": skill.uri(),
                "name": skill.name,
                "description": skill.description,
                "files": skill.files.len(),
                "bytes": skill.bytes(),
            })
        })
        .collect();
    json!({ "skills": skills })
}

/// The skill and file `uri` names, when it is served to the role.
fn resolve<'a>(
    metadata: &'a Metadata,
    view: &'a RoleView,
    uri: &str,
) -> Option<(&'a KnowledgeSkill, &'a donat_metadata::skills::SkillFile)> {
    let rest = uri.strip_prefix("skill://")?;
    let (name, rel) = rest.split_once('/')?;
    let skill = served(metadata, view).find(|skill| skill.name == name)?;
    let file = skill.file(rel)?;
    Some((skill, file))
}

/// What `read_skill_file` answers for `uri`, when it is served.
fn read_result(metadata: &Metadata, view: &RoleView, uri: &str) -> Option<Json> {
    let (skill, file) = resolve(metadata, view, uri)?;
    let mut result = json!({
        "uri": uri,
        "mimeType": file.mime,
        "size": file.size,
        "digest": file.digest,
        "text": &*file.text,
    });
    if file.rel == donat_metadata::skills::SKILL_FILE {
        result["files"] = Json::Array(
            skill
                .files
                .iter()
                .map(|f| json!({ "uri": format!("skill://{}/{}", skill.name, f.rel), "size": f.size }))
                .collect(),
        );
    }
    Some(result)
}

// ------------------------------------------------- the Skills extension

/// A skill's entry, as `skills/list` and `skills/get` give it.
fn entry(skill: &KnowledgeSkill) -> Json {
    json!({
        "uri": skill.uri(),
        "frontmatter": skill.frontmatter,
        "resources": skill
            .files
            .iter()
            .map(|file| json!({ "uri": format!("skill://{}/{}", skill.name, file.rel), "digest": file.digest, "size": file.size }))
            .collect::<Vec<_>>(),
    })
}

/// A JSON-RPC refusal, as the extension's methods answer one.
pub(crate) struct Refused(pub(crate) String);

fn cursor_arg(params: &Json) -> Result<Option<&str>, Refused> {
    match params.get("cursor") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(cursor)) if cursor.len() <= MAX_URI_BYTES => Ok(Some(cursor)),
        Some(Json::String(_)) => Err(Refused(format!(
            "'cursor' must be at most {MAX_URI_BYTES} characters"
        ))),
        Some(_) => Err(Refused("'cursor' must be a string".to_string())),
    }
}

/// A page of `items` after `cursor` (the key of the last one a previous page
/// returned), with the key of its own last one when more follow.
fn page<'a, T>(
    items: &'a [T],
    key: impl Fn(&T) -> String,
    cursor: Option<&str>,
    size: usize,
) -> Result<(&'a [T], Option<String>), Refused> {
    let start = match cursor {
        None => 0,
        Some(cursor) => {
            let Some(at) = items.iter().position(|item| key(item) == cursor) else {
                return Err(Refused("invalid cursor".to_string()));
            };
            at + 1
        }
    };
    let end = (start + size).min(items.len());
    let next = (end < items.len()).then(|| key(&items[end - 1]));
    Ok((&items[start..end], next))
}

fn cached(mut result: Json, scope: &str) -> Json {
    result["ttlMs"] = json!(TTL_MS);
    result["cacheScope"] = json!(scope);
    result
}

/// `skills/list`.
pub(crate) fn skills_list(
    metadata: &Metadata,
    view: Option<&RoleView>,
    params: &Json,
) -> Result<Json, Refused> {
    let cursor = cursor_arg(params)?;
    let skills: Vec<&KnowledgeSkill> = view
        .map(|view| served(metadata, view).collect())
        .unwrap_or_default();
    let (items, next) = page(&skills, |skill| skill.name.clone(), cursor, SKILLS_PAGE)?;
    let mut result =
        json!({ "skills": items.iter().map(|skill| entry(skill)).collect::<Vec<_>>() });
    if let Some(next) = next {
        result["nextCursor"] = json!(next);
    }
    Ok(cached(result, "private"))
}

/// `skills/get`.
pub(crate) fn skills_get(
    metadata: &Metadata,
    view: Option<&RoleView>,
    params: &Json,
) -> Result<Json, Refused> {
    let Some(uri) = params.get("uri").and_then(Json::as_str) else {
        return Err(Refused("missing required parameter 'uri'".to_string()));
    };
    let found = view.and_then(|view| {
        let (skill, file) = resolve(metadata, view, uri)?;
        (file.rel == donat_metadata::skills::SKILL_FILE).then_some(skill)
    });
    match found {
        Some(skill) => Ok(cached(json!({ "skill": entry(skill) }), "private")),
        None => Err(Refused(not_served("No skill is served at", uri))),
    }
}

/// `resources/list`: every file of every skill the role is served.
pub(crate) fn resources_list(
    metadata: &Metadata,
    view: Option<&RoleView>,
    params: &Json,
) -> Result<Json, Refused> {
    let cursor = cursor_arg(params)?;
    let mut resources: Vec<Json> = Vec::new();
    if let Some(view) = view {
        for skill in served(metadata, view) {
            for file in &skill.files {
                let uri = format!("skill://{}/{}", skill.name, file.rel);
                let mut resource = json!({ "uri": uri, "name": file.rel, "mimeType": file.mime, "size": file.size });
                if file.rel == donat_metadata::skills::SKILL_FILE {
                    resource["name"] = json!(skill.name);
                    resource["description"] = json!(skill.description);
                }
                resources.push(resource);
            }
        }
    }
    resources.sort_by(|a, b| a["uri"].as_str().cmp(&b["uri"].as_str()));
    let (items, next) = page(
        &resources,
        |resource| resource["uri"].as_str().unwrap_or_default().to_string(),
        cursor,
        RESOURCES_PAGE,
    )?;
    let mut result = json!({ "resources": items });
    if let Some(next) = next {
        result["nextCursor"] = json!(next);
    }
    Ok(cached(result, "private"))
}

/// `resources/templates/list`: the engine has none.
pub(crate) fn resource_templates_list() -> Json {
    cached(json!({ "resourceTemplates": [] }), "public")
}

/// `resources/read`.
pub(crate) fn resources_read(
    metadata: &Metadata,
    view: Option<&RoleView>,
    params: &Json,
) -> Result<Json, Refused> {
    let Some(uri) = params.get("uri").and_then(Json::as_str) else {
        return Err(Refused("missing required parameter 'uri'".to_string()));
    };
    let Some((_, file)) = view.and_then(|view| resolve(metadata, view, uri)) else {
        return Err(Refused(not_served("No skill file is served at", uri)));
    };
    Ok(cached(
        json!({ "contents": [{ "uri": uri, "mimeType": file.mime, "text": &*file.text }] }),
        "private",
    ))
}

/// The one refusal for a URI that names nothing served and one that names
/// what the caller may not read: the URI is echoed only when it is short,
/// visible ASCII.
fn not_served(prefix: &str, uri: &str) -> String {
    if uri.len() <= MAX_URI_BYTES && uri.bytes().all(|b| b.is_ascii_graphic()) {
        format!("{prefix} {uri}")
    } else {
        format!("{prefix} that URI")
    }
}

fn echo(uri: &str) -> String {
    if uri.len() <= MAX_URI_BYTES && uri.bytes().all(|b| b.is_ascii_graphic()) {
        uri.to_string()
    } else {
        "that URI".to_string()
    }
}
