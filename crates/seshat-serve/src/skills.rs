//! The skills the chat offers and the Skills page (14.8c4b), and the connector catalogue (none in the desktop app:
//! connectors are MCP servers there).
//!
//! The shapes are the page's (`components/skills/skillsTypes.ts`). A *source* is a folder of skills (Claude Code's,
//! Codex's, a folder the person adds): it gives the agent only the skills the person reviewed and validated there
//! (`seshat_host::Skills::sources`), as the Go backend did.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_host::{CLAUDE_CODE, CODEX, SkillInfo, Skills};

use crate::app::{Shared, core_error, error};

/// The most entries a skill's tree lists.
const MAX_TREE: usize = 500;
/// The largest file of a skill the page reads as text.
const MAX_FILE: u64 = 1024 * 1024;
/// The largest file of a skill the page reads as bytes: a PDF or an Office document is far larger than a text file.
const MAX_RAW: u64 = 32 * 1024 * 1024;

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/skills", get(list_skills))
        .route("/skills/sources", get(get_sources).put(put_sources))
        .route("/skills/sources/scan", post(scan))
        .route("/skills/repos", get(list_repos).post(install_repo))
        .route("/skills/repos/{name}", axum::routing::delete(remove_repo))
        .route("/skills/repos/{name}/plan", get(repo_plan))
        .route("/skills/repos/{name}/environment", post(repo_environment))
        .route("/skills/{name}", put(toggle).delete(remove))
        .route("/skills/{name}/content", get(content))
        .route("/skills/{name}/tree", get(tree))
        .route("/skills/{name}/file", get(file))
        .route("/skills/{name}/raw", get(raw))
}

/// The skills the host found, in both spellings the pages read (the composer takes `Name`, the skills page `name`).
async fn list_skills(State(app): State<Shared>) -> Response {
    match app.host.skills().list() {
        Ok((found, problems)) => {
            let skills: Vec<Value> = found
                .iter()
                .map(|skill| {
                    json!({
                        "Name": skill.name, "DisplayName": skill.name, "Description": skill.description,
                        "Source": skill.source, "UserInvocable": true, "IsHidden": false,
                        "name": skill.name, "display_name": skill.name, "description": skill.description,
                        "source": skill.source, "collection": skill.source, "is_hidden": false, "user_invocable": true,
                        "enabled": skill.enabled,
                    })
                })
                .collect();
            // A `SKILL.md` that could not be read is left out: the page says which, and why, rather than nothing.
            let problems: Vec<Value> = problems
                .iter()
                .map(|problem| json!({"path": problem.path.display().to_string(), "message": problem.message}))
                .collect();
            Json(json!({"count": skills.len(), "skills": skills, "problems": problems})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// The skill named `name`, or the response saying there is none.
fn found(app: &Shared, name: &str) -> Result<SkillInfo, Response> {
    let (all, _problems) = app.host.skills().list().map_err(|failure| core_error(&failure))?;
    all.into_iter()
        .find(|skill| skill.name == name)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, format!("there is no skill `{name}`")))
}

/// A skill's folder: the one holding its `SKILL.md`.
fn folder_of(skill: &SkillInfo) -> PathBuf {
    skill.file.parent().map(FsPath::to_path_buf).unwrap_or_default()
}

#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}

async fn toggle(State(app): State<Shared>, Path(name): Path<String>, Json(body): Json<Toggle>) -> Response {
    if let Err(response) = found(&app, &name) {
        return response;
    }
    match app.host.skills().set_enabled(&name, body.enabled) {
        Ok(()) => Json(json!({"name": name, "enabled": body.enabled})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn remove(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    match app.host.skills().delete(&name) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no skill `{name}`")),
        Err(failure) => core_error(&failure),
    }
}

// ---- skill repositories (14.10d2) ----

/// The repositories installed and the ones the app offers.
async fn list_repos(State(app): State<Shared>) -> Response {
    let repos = app.host.skill_repos();
    Json(json!({"installed": repos.installed(), "catalog": repos.catalog()})).into_response()
}

#[derive(Deserialize)]
struct InstallBody {
    #[serde(default)]
    url: String,
}

/// Starts downloading a repository: the answer is the task that follows it.
async fn install_repo(State(app): State<Shared>, Json(body): Json<InstallBody>) -> Response {
    if body.url.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "`url` is required");
    }
    match app.host.skill_repos().install(&body.url) {
        Ok((name, task)) => (StatusCode::ACCEPTED, Json(json!({"name": name, "task": task}))).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// What the skills of a downloaded repository need, and whether they wait for the person to agree (14.10d3).
async fn repo_plan(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    match app.host.skill_repos().plan(&name).await {
        Ok((count, plan, waits)) => Json(json!({
            "name": name,
            "skill_count": count,
            "plan": plan,
            "needs_environment": waits,
        }))
        .into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// Starts making the environment the person agreed to: the answer is the task that follows it.
async fn repo_environment(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    match app.host.skill_repos().prepare_environment(&name) {
        Ok(task) => (StatusCode::ACCEPTED, Json(json!({"name": name, "task": task}))).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn remove_repo(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    match app.host.skill_repos().remove(&name) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no repository `{name}`")),
        Err(failure) => core_error(&failure),
    }
}

async fn content(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    let skill = match found(&app, &name) {
        Ok(skill) => skill,
        Err(response) => return response,
    };
    match std::fs::read_to_string(&skill.file) {
        Ok(text) => Json(json!({"content": text})).into_response(),
        Err(problem) => error(
            StatusCode::NOT_FOUND,
            format!("the skill's file could not be read: {problem}"),
        ),
    }
}

/// The files and folders under `dir`, folders first, each level by name; at most [`MAX_TREE`] entries in all.
fn tree_of(root: &FsPath, dir: &FsPath, left: &mut usize) -> Vec<Value> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(bool, String, PathBuf)> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            // A link could lead out of the skill: not listed.
            (!kind.is_symlink()).then(|| {
                (
                    !kind.is_dir(),
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
        })
        .collect();
    entries.sort();
    let mut nodes = Vec::new();
    for (is_file, name, path) in entries {
        if *left == 0 {
            break;
        }
        *left -= 1;
        let relative = path
            .strip_prefix(root)
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let mut node = json!({"name": name, "path": relative, "is_dir": !is_file});
        if !is_file {
            node["children"] = Value::Array(tree_of(root, &path, left));
        }
        nodes.push(node);
    }
    nodes
}

async fn tree(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    let skill = match found(&app, &name) {
        Ok(skill) => skill,
        Err(response) => return response,
    };
    let root = folder_of(&skill);
    let mut left = MAX_TREE;
    Json(json!({"tree": tree_of(&root, &root, &mut left)})).into_response()
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

/// The file of a skill at a path inside its folder; nothing outside it is answered.
fn inside(app: &Shared, name: &str, path: &str) -> Result<PathBuf, Response> {
    let skill = found(app, name)?;
    let root = folder_of(&skill);
    let (Ok(root), Ok(target)) = (
        std::fs::canonicalize(&root),
        std::fs::canonicalize(root.join(path.trim_start_matches(['/', '\\']))),
    ) else {
        return Err(error(
            StatusCode::NOT_FOUND,
            format!("there is no `{path}` in the skill"),
        ));
    };
    if !target.starts_with(&root) || !target.is_file() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "the file is not inside the skill's folder",
        ));
    }
    Ok(target)
}

/// A text file of a skill, by its path inside the skill's folder; nothing outside it is read.
async fn file(State(app): State<Shared>, Path(name): Path<String>, Query(query): Query<FileQuery>) -> Response {
    let target = match inside(&app, &name, &query.path) {
        Ok(target) => target,
        Err(response) => return response,
    };
    if std::fs::metadata(&target).is_ok_and(|meta| meta.len() > MAX_FILE) {
        return error(StatusCode::BAD_REQUEST, "the file is larger than 1 MiB");
    }
    match std::fs::read(&target).map(String::from_utf8) {
        Ok(Ok(text)) => Json(json!({"content": text})).into_response(),
        Ok(Err(_)) => error(StatusCode::BAD_REQUEST, "the file is not text"),
        Err(problem) => error(StatusCode::NOT_FOUND, format!("the file could not be read: {problem}")),
    }
}

/// The bytes of a file of a skill, whatever it holds: a PDF or an Office document is drawn by the browser's viewers,
/// which a text answer cannot feed. The kind of file is told by the extension, as the chat's own file routes do.
async fn raw(State(app): State<Shared>, Path(name): Path<String>, Query(query): Query<FileQuery>) -> Response {
    let target = match inside(&app, &name, &query.path) {
        Ok(target) => target,
        Err(response) => return response,
    };
    if std::fs::metadata(&target).is_ok_and(|meta| meta.len() > MAX_RAW) {
        return error(StatusCode::BAD_REQUEST, "the file is larger than 32 MiB");
    }
    match std::fs::read(&target) {
        Ok(bytes) => ([("content-type", crate::files::content_type(&query.path))], bytes).into_response(),
        Err(problem) => error(StatusCode::NOT_FOUND, format!("the file could not be read: {problem}")),
    }
}

// --- sources ------------------------------------------------------------------------------------------------------

/// The sources as the page reads them: the tools and the folders added, what each holds and how much of it is used.
fn sources_json(app: &Shared) -> Result<Value, Response> {
    let skills = app.host.skills();
    let sources = skills.sources().map_err(|failure| core_error(&failure))?;
    let used = |key: &str| sources.selection.get(key).map_or(0, Vec::len);
    let tools: Vec<Value> = [(CLAUDE_CODE, "Claude Code"), (CODEX, "Codex")]
        .iter()
        .map(|(id, label)| {
            let folder = skills.tool_folder(id).unwrap_or_default();
            let detected = folder.is_dir();
            let count = if detected { Skills::found_in(&folder).len() } else { 0 };
            json!({
                "id": id, "label": label, "path": folder.display().to_string(),
                "detected": detected, "skill_count": count, "selected": used(id),
            })
        })
        .collect();
    let mut folders: Vec<&PathBuf> = sources.folders.iter().collect();
    folders.sort();
    let folders: Vec<Value> = folders
        .into_iter()
        .map(|folder| {
            let exists = folder.is_dir();
            let key = folder.display().to_string();
            json!({
                "path": key, "exists": exists,
                "skill_count": if exists { Skills::found_in(folder).len() } else { 0 },
                "selected": used(&folder.display().to_string()),
            })
        })
        .collect();
    Ok(json!({"tools": tools, "folders": folders}))
}

async fn get_sources(State(app): State<Shared>) -> Response {
    match sources_json(&app) {
        Ok(sources) => Json(sources).into_response(),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
struct Choice {
    /// The folders added, when given (they replace the ones kept).
    #[serde(default)]
    folders: Option<Vec<String>>,
    /// By source, the skills validated: merged source by source; a source with none gives nothing.
    #[serde(default)]
    selection: Option<BTreeMap<String, Vec<String>>>,
}

async fn put_sources(State(app): State<Shared>, Json(choice): Json<Choice>) -> Response {
    let skills = app.host.skills();
    let mut sources = match skills.sources() {
        Ok(sources) => sources,
        Err(failure) => return core_error(&failure),
    };
    if let Some(folders) = choice.folders {
        sources.folders = folders
            .iter()
            .map(|folder| folder.trim())
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    for (source, names) in choice.selection.unwrap_or_default() {
        sources.selection.insert(source, names);
    }
    if let Err(failure) = skills.set_sources(&sources) {
        return core_error(&failure);
    }
    get_sources(State(app)).await
}

#[derive(Deserialize)]
struct Scan {
    source: String,
}

/// The skills of one source, checked as validated before, or for a first look all but the flagged ones.
async fn scan(State(app): State<Shared>, Json(body): Json<Scan>) -> Response {
    match app.host.skills().scan(&body.source) {
        Ok(found) => {
            let skills: Vec<Value> = found
                .iter()
                .map(|skill| {
                    let mut entry = json!({
                        "name": skill.name, "title": skill.title, "description": skill.description,
                        "selected": skill.selected,
                    });
                    if let Some(flag) = skill.flag {
                        entry["flag"] = json!(flag);
                    }
                    entry
                })
                .collect();
            Json(json!({"source": body.source, "skills": skills})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}
