//! A prompt's ACP content (text, inline images, file links) and how a
//! prompt is shown back in the conversation.

use super::*;

/// A file's name (the last path component).
/// A prompt's ACP content: its text, then each attached file: an image inline (Claude
/// sees it), anything else as a link Claude can read.
pub(super) fn prompt_content(text: &str, files: &[String]) -> Vec<Value> {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(json!({"type": "text", "text": text}));
    }
    content.extend(files.iter().map(|f| {
        inline_image(f).unwrap_or_else(
            || json!({"type": "resource_link", "uri": file_uri(f), "name": file_name(f)}),
        )
    }));
    content
}

/// Largest image sent inline: the API takes up to 5 MB of base64.
pub(super) const MAX_INLINE_IMAGE: u64 = 3_750_000;

/// An image file as an ACP `image` block, if it is one Claude reads and small enough.
pub(super) fn inline_image(path: &str) -> Option<Value> {
    use base64::Engine;
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    if std::fs::metadata(path).ok()?.len() > MAX_INLINE_IMAGE {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(path).ok()?);
    Some(json!({"type": "image", "data": data, "mimeType": mime, "uri": file_uri(path)}))
}

/// How the transcript shows a prompt: its text, then an `@name` per file.
pub(super) fn shown_prompt(text: &str, files: &[String]) -> String {
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    with_mentions(text.to_string(), &names)
}

/// [`shown_prompt`] rebuilt from sent ACP content (a host log's replay).
pub(super) fn shown_content(content: &Value) -> String {
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let text: Vec<&str> = blocks
        .iter()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect();
    let names: Vec<String> = blocks
        .iter()
        .filter_map(|c| match c["type"].as_str() {
            Some("resource_link") => c["name"].as_str().map(str::to_string),
            Some("image") => c["uri"]
                .as_str()
                .map(|u| percent_decode(u.rsplit('/').next().unwrap_or(u))),
            _ => None,
        })
        .collect();
    with_mentions(text.join("\n"), &names)
}

pub(super) fn with_mentions(text: String, names: &[String]) -> String {
    let mentions: Vec<String> = names.iter().map(|n| format!("@{n}")).collect();
    match (text.is_empty(), mentions.is_empty()) {
        (_, true) => text,
        (true, false) => mentions.join(" "),
        (false, false) => format!("{text}\n\n{}", mentions.join(" ")),
    }
}

/// Undo [`file_uri`]'s `%XX` escapes.
pub(super) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (
            b[i],
            b.get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()),
        ) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// `file://` URI of an absolute path, percent-encoding all but unreserved
/// characters and `/`.
pub(super) fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `_meta` for `session/new` and `session/load`: with `setup` the owner's
/// Claude Code settings, CLAUDE.md, skills and plugins load; without, none do.
pub(super) fn session_options_meta(setup: bool) -> Value {
    let sources = if setup {
        json!(["user", "project", "local"])
    } else {
        json!([])
    };
    json!({"claudeCode": {"options": {"settingSources": sources}}})
}
