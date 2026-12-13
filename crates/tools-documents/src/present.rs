//! `present_artifact`: shows a file the agent made (an image, a video, a PDF, a workbook, a web page...) or a YouTube video to
//! the person, in the conversation. The tool checks the file and answers with what the interface needs to show it; the
//! interface (Studio's artifact panel and the `/sessions/{id}/artifact` route of the host) does the showing.
//!
//! Go reference: `internal/tools/multimedia/present.go` and `present_youtube.go`.

// `YouTube` is a name, not code: the docs of this module (and of its arguments, which the model reads) name it plainly.
#![allow(clippy::doc_markdown)]

use std::path::Path;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::paths::{blocking, resolve};

/// The largest file the tool presents.
const MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Arguments of `present_artifact`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresentArtifactArgs {
    /// The finished file, in the working directory.
    pub path: Option<String>,
    /// A YouTube link to show instead of a file.
    pub url: Option<String>,
    /// A short title.
    pub title: Option<String>,
    /// One sentence on what it is.
    pub summary: Option<String>,
    /// image, audio, video, pdf, docx, xlsx, pptx, html, markdown or other; taken from the extension if left out.
    pub kind: Option<String>,
}

/// Shows a finished file, or a YouTube video, to the person.
#[derive(Clone, Copy, Debug, Default)]
pub struct PresentArtifact;

impl TypedTool for PresentArtifact {
    type Args = PresentArtifactArgs;

    fn name(&self) -> &'static str {
        "present_artifact"
    }

    fn description(&self) -> &'static str {
        "Show a file you made to the person, in the conversation: a report or study (Markdown, Word, PDF), a spreadsheet, a \
         presentation, an image, audio, video, a web page. Call it once, when the file is finished, with its path: for the \
         deliverable the person asked for, not for notes or drafts. They open it there with one click, so do not explain \
         how. For a YouTube video, pass its link as `url`."
    }

    fn read_only(&self) -> bool {
        // It changes nothing: it only tells the interface to show a file that is already there.
        true
    }

    async fn run(&self, args: PresentArtifactArgs, ctx: &ToolContext) -> ToolOutput {
        let root = ctx.working_dir.clone();
        blocking(move || present(&root, &args)).await
    }
}

fn present(root: &Path, args: &PresentArtifactArgs) -> ToolOutput {
    let given = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    if let Some(link) = given(&args.url) {
        let Some(id) = youtube_id(&link) else {
            return ToolOutput::error(format!("`{link}` is not a YouTube video link"));
        };
        let mut result = json!({
            "kind": "youtube",
            "video_id": id,
            "url": format!("https://www.youtube.com/watch?v={id}"),
            "title": given(&args.title).unwrap_or_else(|| "YouTube video".to_owned()),
        });
        add_summary(&mut result, given(&args.summary));
        return ToolOutput::text(result.to_string());
    }
    let Some(path) = given(&args.path) else {
        return ToolOutput::error("give the `path` of a file, or the `url` of a YouTube video");
    };
    let target = match resolve(root, &path) {
        Ok(target) => target,
        Err(message) => return ToolOutput::error(message),
    };
    let shown = target.shown();
    let metadata = match std::fs::metadata(&target.path) {
        Ok(metadata) => metadata,
        Err(error) => return ToolOutput::error(format!("`{shown}` cannot be presented: {error}")),
    };
    if !metadata.is_file() {
        return ToolOutput::error(format!("`{shown}` is not a file"));
    }
    if metadata.len() == 0 {
        return ToolOutput::error(format!("`{shown}` is empty"));
    }
    if metadata.len() > MAX_BYTES {
        return ToolOutput::error(format!(
            "`{shown}` is {} MB, over the {} MB limit",
            metadata.len() >> 20,
            MAX_BYTES >> 20
        ));
    }
    let extension = target
        .path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let kind = given(&args.kind)
        .map(|kind| kind.to_ascii_lowercase())
        .filter(|kind| KINDS.contains(&kind.as_str()))
        .unwrap_or_else(|| kind_of(&extension).to_owned());
    let title = given(&args.title).unwrap_or_else(|| {
        target
            .path
            .file_name()
            .map_or_else(|| shown.clone(), |name| name.to_string_lossy().into_owned())
    });
    let mut result = json!({
        "path": shown,
        "title": title,
        "kind": kind,
        "mime_type": mime_of(&extension),
        "size": metadata.len(),
    });
    add_summary(&mut result, given(&args.summary));
    ToolOutput::text(result.to_string())
}

fn add_summary(result: &mut Value, summary: Option<String>) {
    if let (Some(summary), Some(object)) = (summary, result.as_object_mut()) {
        object.insert("summary".to_owned(), Value::String(summary));
    }
}

/// The kinds the interface knows how to show.
const KINDS: &[&str] = &[
    "image", "audio", "video", "pdf", "docx", "xlsx", "pptx", "html", "markdown", "other",
];

/// The kind of file an extension stands for.
fn kind_of(extension: &str) -> &'static str {
    match extension {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => "image",
        "mp3" | "wav" | "ogg" | "m4a" | "flac" | "aac" | "opus" => "audio",
        "mp4" | "webm" | "mov" | "mkv" | "m4v" => "video",
        "pdf" => "pdf",
        "docx" => "docx",
        "xlsx" => "xlsx",
        "pptx" => "pptx",
        "html" | "htm" => "html",
        "md" | "markdown" => "markdown",
        _ => "other",
    }
}

/// The media type of an extension.
fn mime_of(extension: &str) -> &'static str {
    match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "opus" => "audio/opus",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "html" | "htm" => "text/html",
        "md" | "markdown" => "text/markdown",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The id of the video a YouTube link points to (the watch, short, embed, shorts and live forms), or `None` for any other
/// address: only a YouTube link is ever handed to the interface to embed.
fn youtube_id(link: &str) -> Option<String> {
    let rest = link
        .trim()
        .strip_prefix("https://")
        .or_else(|| link.trim().strip_prefix("http://"))?;
    let rest = rest.split('#').next()?;
    let (before_query, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = before_query.split_once('/').unwrap_or((before_query, ""));
    // A host with a user name (`youtube.com@evil.example`) or a port is not accepted as YouTube's.
    if host.contains('@') {
        return None;
    }
    let host = host.split(':').next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let id = match host {
        "youtu.be" => path.trim_matches('/').to_owned(),
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => {
            if path.trim_end_matches('/') == "watch" {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("v="))
                    .unwrap_or("")
                    .to_owned()
            } else {
                ["embed/", "shorts/", "live/", "v/"]
                    .iter()
                    .find_map(|prefix| path.strip_prefix(prefix))
                    .map(|rest| rest.trim_matches('/').to_owned())
                    .unwrap_or_default()
            }
        }
        _ => return None,
    };
    (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(id)
}

/// Used by the tests: the presented payload as an object.
#[cfg(test)]
fn object(output: &ToolOutput) -> serde_json::Map<String, Value> {
    serde_json::from_str(&output.text_content()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::{PresentArtifactArgs, object, present, youtube_id};

    fn args(path: Option<&str>, url: Option<&str>) -> PresentArtifactArgs {
        PresentArtifactArgs {
            path: path.map(str::to_owned),
            url: url.map(str::to_owned),
            title: None,
            summary: None,
            kind: None,
        }
    }

    #[test]
    fn youtube_links_are_told_from_others() {
        let id = Some("dQw4w9WgXcQ".to_owned());
        assert_eq!(youtube_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=3"), id);
        assert_eq!(youtube_id("https://youtu.be/dQw4w9WgXcQ?si=x"), id);
        assert_eq!(youtube_id("https://youtube.com/shorts/dQw4w9WgXcQ"), id);
        assert_eq!(youtube_id("http://m.youtube.com/embed/dQw4w9WgXcQ/"), id);
        assert_eq!(youtube_id("https://youtube.com@evil.example/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(youtube_id("https://evil.example/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(youtube_id("https://www.youtube.com/watch?v=short"), None);
        assert_eq!(youtube_id("ftp://youtu.be/dQw4w9WgXcQ"), None);
    }

    #[test]
    fn a_file_is_presented_with_its_kind_and_size() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("out")).unwrap();
        std::fs::write(dir.path().join("out/study.xlsx"), b"PK-not-really").unwrap();
        std::fs::write(dir.path().join("empty.png"), b"").unwrap();
        let shown = present(dir.path(), &args(Some("out/study.xlsx"), None));
        assert!(!shown.is_error, "{}", shown.text_content());
        let payload = object(&shown);
        assert_eq!(payload["path"], "out/study.xlsx");
        assert_eq!(payload["kind"], "xlsx");
        assert_eq!(payload["title"], "study.xlsx");
        assert_eq!(payload["size"], 13);
        assert!(payload["mime_type"].as_str().unwrap().contains("spreadsheetml"));
        let mut asked = args(Some("out/study.xlsx"), None);
        asked.kind = Some("other".into());
        asked.title = Some("The study".into());
        asked.summary = Some("A workbook.".into());
        let payload = object(&present(dir.path(), &asked));
        assert_eq!(
            (payload["kind"].as_str(), payload["title"].as_str()),
            (Some("other"), Some("The study"))
        );
        assert_eq!(payload["summary"], "A workbook.");
        // A kind the page does not know is replaced by the one the extension gives.
        asked.kind = Some("spaceship".into());
        assert_eq!(object(&present(dir.path(), &asked))["kind"], "xlsx");
        assert!(
            present(dir.path(), &args(Some("empty.png"), None))
                .text_content()
                .contains("is empty")
        );
        assert!(
            present(dir.path(), &args(Some("out"), None))
                .text_content()
                .contains("is not a file")
        );
        assert!(present(dir.path(), &args(Some("nothing.pdf"), None)).is_error);
        assert!(present(dir.path(), &args(Some("../outside.pdf"), None)).is_error);
        assert!(present(dir.path(), &args(None, None)).is_error);
    }

    #[test]
    fn a_video_link_is_presented_by_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let shown = present(dir.path(), &args(None, Some("https://youtu.be/dQw4w9WgXcQ")));
        let payload = object(&shown);
        assert_eq!(payload["kind"], "youtube");
        assert_eq!(payload["video_id"], "dQw4w9WgXcQ");
        assert!(present(dir.path(), &args(None, Some("https://example.com/video"))).is_error);
    }
}
