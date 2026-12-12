//! Slack Canvas & File utilities:
//! - Classifies Slack files (`Canvas`, `Pdf`, `Image`, `Code`, `Document`, `Other`)
//! - Extracts Slack File / Canvas IDs (`F...`) from `/docs/`, `/canvas/`, and `/files/` URLs
//! - Converts Slack Canvas HTML (`url_private_download`) into clean, XSS-safe Markdown
//!   so Canvases render through `<SlackMarkdown />`, build a heading outline minimap,
//!   estimate reading time, and support inline Markdown editing via `canvases.edit`.
use crate::model::{SlackFile, SlackFileKind, UserProfile};
use serde_json::Value;
use std::collections::BTreeMap;

/// Extracts a Slack File or Canvas ID (`F[A-Z0-9]{6,}`) from a Slack URL such as:
/// - `https://microsoft-ai.enterprise.slack.com/docs/E06.../F08ABC123`
/// - `https://acme.slack.com/canvas/F08ABC123`
/// - `https://acme.slack.com/files/U123/F08ABC123/report.pdf`
/// - `https://files.slack.com/files-pri/T123-F08ABC123/canvas`
pub fn parse_slack_file_url(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim().trim_matches(|c| matches!(c, '<' | '>'));
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let (host, path_and_query) = rest.split_once('/')?;
    let host_lower = host.to_ascii_lowercase();
    if !(host_lower == "slack.com"
        || host_lower.ends_with(".slack.com")
        || host_lower == "files.slack.com")
    {
        return None;
    }
    let path = path_and_query.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return None;
    }
    match segs[0] {
        "docs" => segs
            .iter()
            .skip(1)
            .find(|s| is_slack_file_id(s))
            .map(|s| (*s).to_owned()),
        "canvas" => segs
            .get(1)
            .filter(|s| is_slack_file_id(s))
            .map(|s| (*s).to_owned()),
        "files" => segs
            .iter()
            .skip(1)
            .find(|s| is_slack_file_id(s))
            .map(|s| (*s).to_owned()),
        "files-pri" | "files-tmb" => {
            let pair = segs.get(1)?;
            pair.split('-')
                .find(|part| is_slack_file_id(part))
                .map(str::to_owned)
        }
        _ => None,
    }
}

pub fn is_slack_file_id(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 7
        && bytes.len() <= 20
        && bytes[0] == b'F'
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub fn classify_file_kind(filetype: &str, mimetype: &str, mode: &str) -> SlackFileKind {
    let ft = filetype.to_ascii_lowercase();
    let mt = mimetype.to_ascii_lowercase();
    let md = mode.to_ascii_lowercase();
    if ft == "quip"
        || ft == "canvas"
        || ft == "space"
        || mt == "application/vnd.slack-docs"
        || md == "quip"
        || md == "canvas"
    {
        return SlackFileKind::Canvas;
    }
    if ft == "pdf" || mt == "application/pdf" {
        return SlackFileKind::Pdf;
    }
    if mt.starts_with("image/")
        || matches!(
            ft.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "heic"
        )
    {
        return SlackFileKind::Image;
    }
    if matches!(
        ft.as_str(),
        "rust"
            | "rs"
            | "python"
            | "py"
            | "javascript"
            | "js"
            | "typescript"
            | "ts"
            | "tsx"
            | "jsx"
            | "java"
            | "kotlin"
            | "go"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "ruby"
            | "rb"
            | "php"
            | "swift"
            | "shell"
            | "sh"
            | "bash"
            | "zsh"
            | "sql"
            | "yaml"
            | "yml"
            | "toml"
            | "json"
            | "xml"
            | "html"
            | "css"
            | "diff"
            | "patch"
            | "dockerfile"
            | "hcl"
            | "protobuf"
            | "log"
            | "csv"
            | "tsv"
    ) || md == "snippet"
    {
        return SlackFileKind::Code;
    }
    if matches!(
        ft.as_str(),
        "markdown"
            | "md"
            | "text"
            | "txt"
            | "post"
            | "doc"
            | "docx"
            | "rtf"
            | "gdoc"
            | "xlsx"
            | "xls"
            | "pptx"
    ) || mt.starts_with("text/")
    {
        return SlackFileKind::Document;
    }
    SlackFileKind::Other
}

pub fn is_text_like_file(file: &SlackFile) -> bool {
    matches!(file.kind, SlackFileKind::Code)
        || matches!(
            file.filetype.to_ascii_lowercase().as_str(),
            "markdown" | "md" | "text" | "txt" | "post" | "csv" | "tsv" | "log"
        )
        || file.mimetype.to_ascii_lowercase().starts_with("text/")
        || file.mimetype.eq_ignore_ascii_case("application/json")
}

/// Parses a Slack API `file` object (from `files.list`, `files.info`, `search.files`, or `msg.files[]`).
pub fn parse_slack_file(v: &Value, users: &BTreeMap<String, UserProfile>) -> Option<SlackFile> {
    let id = v["id"].as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let filetype = v["filetype"].as_str().unwrap_or_default().to_owned();
    let mimetype = v["mimetype"].as_str().unwrap_or_default().to_owned();
    let mode = v["mode"].as_str().unwrap_or_default();
    let kind = classify_file_kind(&filetype, &mimetype, mode);
    let is_canvas = kind == SlackFileKind::Canvas;
    let name = decode_html_entities(v["name"].as_str().unwrap_or_default())
        .replace(['\u{e000}', '\u{e001}'], "");
    let title = v["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| decode_html_entities(s).replace(['\u{e000}', '\u{e001}'], ""))
        .or_else(|| (!name.is_empty()).then(|| name.clone()))
        .unwrap_or_else(|| {
            if is_canvas {
                format!("Untitled Canvas ({id})")
            } else {
                format!("File {id}")
            }
        });
    let pretty_type = v["pretty_type"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| match kind {
            SlackFileKind::Canvas => "Canvas".into(),
            SlackFileKind::Pdf => "PDF".into(),
            SlackFileKind::Image => "Image".into(),
            SlackFileKind::Code => {
                if !filetype.is_empty() {
                    filetype.to_uppercase()
                } else {
                    "Code".into()
                }
            }
            SlackFileKind::Document => "Document".into(),
            SlackFileKind::Other => "File".into(),
        });
    let user_id = v["user"].as_str().unwrap_or_default().to_owned();
    let author_name = users
        .get(&user_id)
        .map(|u| u.display_name.as_str())
        .filter(|s| !s.is_empty() && *s != user_id)
        .map(str::to_owned)
        .or_else(|| {
            [
                v["user_profile"]["display_name"].as_str(),
                v["user_profile"]["real_name"].as_str(),
                v["username"].as_str(),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty() && *s != user_id)
            .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            if user_id.is_empty() {
                "Workspace".into()
            } else {
                user_id.clone()
            }
        });
    let created = v["created"]
        .as_i64()
        .or_else(|| v["timestamp"].as_i64())
        .unwrap_or(0);
    let updated = v["updated"]
        .as_i64()
        .or_else(|| v["date_last_edited"].as_i64())
        .unwrap_or(created);
    let size = v["size"].as_u64().unwrap_or(0);
    let url_private = v["url_private"]
        .as_str()
        .filter(|s| s.starts_with("https://"))
        .map(str::to_owned);
    let url_private_download = v["url_private_download"]
        .as_str()
        .filter(|s| s.starts_with("https://"))
        .map(str::to_owned)
        .or_else(|| url_private.clone());
    let permalink = v["permalink"]
        .as_str()
        .filter(|s| s.starts_with("https://"))
        .map(str::to_owned);
    let preview_text = v["preview"]
        .as_str()
        .or_else(|| v["preview_plain_text"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(600).collect::<String>());
    let mut channels = Vec::new();
    for key in ["channels", "groups", "ims"] {
        if let Some(arr) = v[key].as_array() {
            for item in arr {
                if let Some(cid) = item.as_str()
                    && !cid.is_empty()
                    && !channels.iter().any(|c| c == cid)
                {
                    channels.push(cid.to_owned());
                }
            }
        }
    }
    for share_bucket in ["public", "private"] {
        if let Some(obj) = v["shares"][share_bucket].as_object() {
            for cid in obj.keys() {
                if !cid.is_empty() && !channels.iter().any(|c| c == cid) {
                    channels.push(cid.clone());
                }
            }
        }
    }
    let is_starred = v["is_starred"].as_bool().unwrap_or(false);
    let read_time_min = if is_canvas {
        v["canvas_readtime"]
            .as_f64()
            .filter(|&m| m > 0.0)
            .map(|m| m.ceil().clamp(1.0, 99.0) as u32)
            .or_else(|| preview_text.as_deref().map(estimate_read_time_min))
    } else {
        None
    };
    let last_viewed_at = v["last_read"].as_i64().filter(|&ts| ts > 0);
    let editable = v["editable"].as_bool();
    let non_owner_editable = v["non_owner_editable"].as_bool();
    let access = v["access"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let org_access = v["org_or_workspace_access"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut editors: Vec<String> = v["editors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_owned)
        .collect();
    if let Some(creator) = v["canvas_creator_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !editors.iter().any(|u| u == creator)
    {
        editors.push(creator.to_owned());
    }
    let header_image_url = [
        v["headers"]["header_image"].as_str(),
        v["headers"]["image_url"].as_str(),
        v["cover_image"].as_str(),
        if is_canvas {
            v["thumb_1024"]
                .as_str()
                .or_else(|| v["thumb_960"].as_str())
                .or_else(|| v["thumb_800"].as_str())
        } else {
            None
        },
    ]
    .into_iter()
    .flatten()
    .find(|s| s.starts_with("https://"))
    .map(str::to_owned);

    Some(SlackFile {
        id: id.to_owned(),
        title,
        name,
        kind,
        filetype,
        pretty_type,
        mimetype,
        size,
        user_id,
        author_name,
        created,
        updated,
        url_private,
        url_private_download,
        permalink,
        preview_text,
        channels,
        is_starred,
        is_canvas,
        read_time_min,
        last_viewed_at,
        header_image_url,
        editable,
        non_owner_editable,
        access,
        org_access,
        editors,
    })
}

pub fn estimate_read_time_min(text: &str) -> u32 {
    let words = text.split_whitespace().count();
    ((words as f64) / 200.0).ceil().clamp(1.0, 99.0) as u32
}

/// Strips `<head>`, `<style>`, `<script>`, `<iframe>`, `<noscript>`, and comments from
/// Slack Canvas HTML while preserving full semantic structure (`<table>`, checklists,
/// headings, links, `<control>`, `<img>`, etc.) for safe allowlisted React DOM rendering.
pub fn sanitize_canvas_html(html: &str) -> String {
    let trimmed = html.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut i = 0usize;
    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    let mut skip_tag: Option<String> = None;
    let mut skip_depth = 0usize;

    while i < len {
        if bytes[i] == b'<' {
            if trimmed[i..].starts_with("<!--") {
                if let Some(end) = trimmed[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            let Some(rel_end) = find_tag_end(&trimmed[i + 1..]) else {
                break;
            };
            let full_tag = &trimmed[i..i + 1 + rel_end + 1];
            let raw_tag = trimmed[i + 1..i + 1 + rel_end].trim();
            i += rel_end + 2;

            if raw_tag.is_empty() || raw_tag.starts_with('!') || raw_tag.starts_with('?') {
                continue;
            }
            let is_closing = raw_tag.starts_with('/');
            let is_self_closing = raw_tag.ends_with('/');
            let body = raw_tag.trim_start_matches('/').trim_end_matches('/').trim();
            let tag_name = body
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if let Some(ref skipping) = skip_tag {
                if tag_name == *skipping {
                    if !is_closing && !is_self_closing {
                        skip_depth += 1;
                    } else if is_closing {
                        skip_depth = skip_depth.saturating_sub(1);
                        if skip_depth == 0 {
                            skip_tag = None;
                        }
                    }
                }
                continue;
            }

            if matches!(
                tag_name.as_str(),
                "head" | "style" | "script" | "iframe" | "noscript" | "title" | "meta" | "link"
            ) {
                if !is_closing && !is_self_closing && !matches!(tag_name.as_str(), "meta" | "link")
                {
                    skip_tag = Some(tag_name);
                    skip_depth = 1;
                }
                continue;
            }
            if matches!(tag_name.as_str(), "html" | "body") {
                continue;
            }
            out.push_str(full_tag);
        } else {
            let next_tag = trimmed[i..].find('<').map(|o| i + o).unwrap_or(len);
            if skip_tag.is_none() {
                out.push_str(&trimmed[i..next_tag]);
            }
            i = next_tag;
        }
    }
    out.trim().to_owned()
}

/// Finds the closing `>` of an HTML tag while respecting single- and double-quoted attributes.
fn find_tag_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    for (idx, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

/// Extracts distinct Slack file/canvas IDs (`F[A-Z0-9]{8,12}` containing at least 2 digits)
/// referenced inside a Slack Canvas HTML body (via URLs, attributes, or bare IDs).
pub fn extract_canvas_file_ids(html: &str, self_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b'F' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) && i + 9 <= len {
            let mut j = i + 1;
            let mut digits = 0usize;
            while j < len && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit()) {
                if bytes[j].is_ascii_digit() {
                    digits += 1;
                }
                j += 1;
            }
            let tok_len = j - i;
            let right_boundary = j == len || !bytes[j].is_ascii_alphanumeric();
            if right_boundary && (9..=13).contains(&tok_len) && digits >= 2 {
                let candidate = &html[i..j];
                if candidate != self_id && !out.iter().any(|existing| existing == candidate) {
                    out.push(candidate.to_owned());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Extracts distinct trusted Slack HTTPS image URLs from `<img src="...">` tags in Canvas HTML.
pub fn extract_canvas_image_urls(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let bytes = html.as_bytes();
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'<' {
            let Some(rel_end) = find_tag_end(&html[i + 1..]) else {
                break;
            };
            let raw_tag = html[i + 1..i + 1 + rel_end].trim();
            i += rel_end + 2;
            let body = raw_tag.trim_end_matches('/').trim();
            let tag_name = body
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if tag_name == "img"
                && let Some(src) = extract_html_attr(body, "src")
                && src.starts_with("https://")
                && !src.contains("production-standard-emoji-assets")
                && !out.iter().any(|u| u == &src)
            {
                out.push(src);
            }
        } else {
            i = html[i..].find('<').map(|o| i + o).unwrap_or(len);
        }
    }
    out
}

/// Extracts distinct Slack channel IDs (`#C[A-Z0-9]{8,12}` or `/archives/C...`) referenced in Canvas HTML.
pub fn extract_canvas_channel_ids(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        let start = if bytes[i] == b'#' && i + 10 <= len && matches!(bytes[i + 1], b'C' | b'G') {
            Some(i + 1)
        } else if bytes[i..].starts_with(b"/archives/")
            && i + 19 <= len
            && matches!(bytes[i + 10], b'C' | b'G')
        {
            Some(i + 10)
        } else {
            None
        };
        if let Some(s) = start {
            let mut j = s + 1;
            let mut digits = 0usize;
            while j < len && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit()) {
                if bytes[j].is_ascii_digit() {
                    digits += 1;
                }
                j += 1;
            }
            let tok_len = j - s;
            let right_boundary = j == len || !bytes[j].is_ascii_alphanumeric();
            if right_boundary && (9..=13).contains(&tok_len) && digits >= 2 {
                let cid = &html[s..j];
                if !out.iter().any(|existing| existing == cid) {
                    out.push(cid.to_owned());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Extracts distinct Slack user IDs (`@U[A-Z0-9]{8,12}`, `<@U...`, or `/team/U...`) referenced in Canvas HTML.
pub fn extract_canvas_user_ids(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        let preceded_by_marker = (bytes[i] == b'@' && i + 10 <= len && bytes[i + 1] == b'U')
            || (bytes[i..].starts_with(b"/team/U") && i + 15 <= len);
        if preceded_by_marker {
            let start = if bytes[i] == b'@' { i + 1 } else { i + 6 };
            let mut j = start + 1;
            let mut digits = 0usize;
            while j < len && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit()) {
                if bytes[j].is_ascii_digit() {
                    digits += 1;
                }
                j += 1;
            }
            let tok_len = j - start;
            let right_boundary = j == len || !bytes[j].is_ascii_alphanumeric();
            if right_boundary && (9..=13).contains(&tok_len) && digits >= 2 {
                let uid = &html[start..j];
                if !out.iter().any(|existing| existing == uid) {
                    out.push(uid.to_owned());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Resolves standard Slack `:shortcode:` tokens (and common workspace tool icons) to Unicode
/// emojis for plain-text surfaces like OpenIDEA's native editor tab strip and tooltips.
pub fn resolve_slack_emoji_unicode(raw_name: &str) -> Option<&'static str> {
    let name = raw_name
        .trim()
        .trim_matches(':')
        .split("::")
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let emoji = match name.as_str() {
        // Common reactions & faces
        "+1" | "thumbsup" => "👍",
        "-1" | "thumbsdown" => "👎",
        "eyes" => "👀",
        "white_check_mark" => "✅",
        "heavy_check_mark" => "✔️",
        "ballot_box_with_check" => "☑️",
        "x" => "❌",
        "tada" | "party_popper" => "🎉",
        "rocket" => "🚀",
        "fire" => "🔥",
        "heart" => "❤️",
        "orange_heart" => "🧡",
        "blue_heart" => "💙",
        "green_heart" => "💚",
        "purple_heart" => "💜",
        "pray" | "folded_hands" => "🙏",
        "raised_hands" => "🙌",
        "100" => "💯",
        "thinking_face" => "🤔",
        "joy" => "😂",
        "rofl" => "🤣",
        "sparkles" => "✨",
        "clap" => "👏",
        "wave" => "👋",
        "smile" => "😄",
        "grinning" => "😀",
        "slightly_smiling_face" => "🙂",
        "wink" => "😉",
        "blush" => "😊",
        "sunglasses" => "😎",
        "star_struck" => "🤩",
        "partying_face" => "🥳",
        "mind_blown" | "exploding_head" => "🤯",
        "saluting_face" => "🫡",
        "robot_face" | "robot" | "copilot" => "🤖",
        "brain" => "🧠",
        "handshake" => "🤝",
        "muscle" => "💪",
        "ok_hand" => "👌",
        "point_right" => "👉",
        "busts_in_silhouette" => "👥",
        "bust_in_silhouette" => "👤",
        // Work, dev, docs & status
        "computer" | "laptop" => "💻",
        "desktop_computer" => "🖥️",
        "keyboard" => "⌨️",
        "wrench" => "🔧",
        "hammer" => "🔨",
        "hammer_and_wrench" => "🛠️",
        "gear" => "⚙️",
        "bug" => "🐛",
        "mag" => "🔍",
        "bulb" => "💡",
        "memo" | "pencil" => "📝",
        "pencil2" => "✏️",
        "books" => "📚",
        "book" | "open_book" => "📖",
        "notebook" => "📓",
        "bookmark" => "🔖",
        "pushpin" => "📌",
        "round_pushpin" => "📍",
        "paperclip" => "📎",
        "link" => "🔗",
        "page_facing_up" => "📄",
        "clipboard" => "📋",
        "file_folder" => "📁",
        "open_file_folder" => "📂",
        "chart_with_upwards_trend" => "📈",
        "chart_with_downwards_trend" => "📉",
        "bar_chart" => "📊",
        "package" => "📦",
        "ship" => "🚢",
        "lock" => "🔒",
        "unlock" => "🔓",
        "key" => "🔑",
        "shield" => "🛡️",
        "trophy" => "🏆",
        "dart" | "direct_hit" => "🎯",
        "calendar" | "date" | "in_a_meeting" => "📅",
        "spiral_calendar_pad" => "🗓️",
        "speech_balloon" => "💬",
        "thought_balloon" => "💭",
        "thread" | "spool_of_thread" => "🧵",
        "megaphone" | "mega" => "📣",
        "loudspeaker" => "📢",
        "bell" => "🔔",
        "alarm_clock" => "⏰",
        "stopwatch" => "⏱️",
        "hourglass" => "⌛",
        "hourglass_flowing_sand" => "⏳",
        "warning" => "⚠️",
        "rotating_light" => "🚨",
        "construction" => "🚧",
        "no_entry" | "busy" => "⛔",
        "no_entry_sign" => "🚫",
        "zap" => "⚡",
        "star" => "⭐",
        "star2" | "glowing_star" => "🌟",
        "large_green_circle" | "green_circle" => "🟢",
        "large_yellow_circle" | "yellow_circle" => "🟡",
        "red_circle" => "🔴",
        "large_blue_circle" | "blue_circle" => "🔵",
        "purple_circle" => "🟣",
        "orange_circle" => "🟠",
        "globe_with_meridians" => "🌐",
        "earth_americas" => "🌎",
        "world_map" => "🗺️",
        "compass" => "🧭",
        "checkered_flag" => "🏁",
        "triangular_flag_on_post" => "🚩",
        "information_source" => "ℹ️",
        "question" => "❓",
        "exclamation" => "❗",
        "envelope" | "email" | "e_mail" => "✉️",
        "inbox_tray" => "📥",
        "outbox_tray" => "📤",
        "gem" => "💎",
        "crown" => "👑",
        "gift" => "🎁",
        "jigsaw" => "🧩",
        "art" => "🎨",
        "microscope" => "🔬",
        "telescope" => "🔭",
        "test_tube" => "🧪",
        "satellite" => "📡",
        "toolbox" => "🧰",
        // Nature, food & travel
        "candy" => "🍬",
        "herb" => "🌿",
        "seedling" => "🌱",
        "leaves" => "🍃",
        "four_leaf_clover" => "🍀",
        "coffee" => "☕",
        "tea" => "🍵",
        "pizza" => "🍕",
        "cake" => "🍰",
        "birthday" => "🎂",
        "house" => "🏠",
        "house_with_garden" | "wfh" => "🏡",
        "office" => "🏢",
        "palm_tree" | "ooo" | "pto" => "🌴",
        "airplane" => "✈️",
        "sunny" => "☀️",
        "rainbow" => "🌈",
        "ocean" => "🌊",
        "mountain" => "⛰️",
        "headphones" | "focus" => "🎧",
        "zzz" => "💤",
        _ => return None,
    };
    Some(emoji)
}

/// Formats a Slack file/canvas/channel title for OpenIDEA's native plain-text tab strip:
/// decodes HTML entities (`&amp;` -> `&`), converts standard Slack `:shortcode:` tokens
/// to exact matching Unicode emojis, and cleanly omits custom workspace PNG emoji
/// `:shortcodes:` that plain-text tabs cannot render (avoiding mismatched placeholder icons).
pub fn format_tab_title(raw: &str) -> String {
    let decoded = decode_html_entities(raw);
    let mut out = String::with_capacity(decoded.len());
    let bytes = decoded.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b':' {
            let mut j = i + 1;
            while j < len
                && (bytes[j].is_ascii_lowercase()
                    || bytes[j].is_ascii_digit()
                    || matches!(bytes[j], b'_' | b'-' | b'+'))
            {
                j += 1;
            }
            // Handle optional Slack skin-tone modifier (`:thumbsup::skin-tone-3:`)
            if j + 1 < len && bytes[j] == b':' && bytes[j..].starts_with(b"::skin-tone-") {
                let mut k = j + "::skin-tone-".len();
                while k < len && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k < len && bytes[k] == b':' {
                    if let Some(emoji) = resolve_slack_emoji_unicode(&decoded[i + 1..j]) {
                        out.push_str(emoji);
                    }
                    i = k + 1;
                    continue;
                }
            }
            if j > i + 1 && j - (i + 1) <= 48 && j < len && bytes[j] == b':' {
                let tok = &decoded[i + 1..j];
                // Only treat tokens containing at least one letter (and bounded cleanly) as Slack emoji shortcodes.
                let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                let right_ok = j + 1 == len || !bytes[j + 1].is_ascii_alphanumeric();
                if left_ok && right_ok && tok.chars().any(|c| c.is_ascii_alphabetic()) {
                    if let Some(emoji) = resolve_slack_emoji_unicode(tok) {
                        out.push_str(emoji);
                    }
                    // Custom workspace PNG emoji shortcodes (e.g. `:slack:`, `:linear:`, `:claude:`, `:mai:`)
                    // are omitted in plain-text tabs rather than showing mismatched emojis or raw `:code:`.
                    i = j + 1;
                    continue;
                }
            }
        }
        let ch = decoded[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    let normalized = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        decoded.trim().to_owned()
    } else {
        normalized
    }
}

/// Extracts distinct Slack user IDs from `<@U...>` / `<@W...>` mention tokens
/// (including optional `<@U...|label>` forms) in channel topics, purposes, or messages.
pub fn extract_slack_mention_user_ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i + 3 < len {
        if bytes[i] == b'<' && bytes[i + 1] == b'@' && matches!(bytes[i + 2], b'U' | b'W') {
            let start = i + 2;
            let mut j = start + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let id_len = j - start;
            if (2..=24).contains(&id_len) && j < len && matches!(bytes[j], b'>' | b'|') {
                // If followed by `|label`, verify a closing `>` exists on the same token.
                let mut end = j;
                if bytes[j] == b'|' {
                    while end < len && bytes[end] != b'>' && bytes[end] != b'\n' {
                        end += 1;
                    }
                }
                if end < len && bytes[end] == b'>' {
                    let uid = &text[start..j];
                    if !out.iter().any(|u| u == uid) {
                        out.push(uid.to_owned());
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Extracts distinct `:shortcode:` emoji names present in a title, message, or Canvas body.
pub fn extract_custom_emoji_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b':' {
            let mut j = i + 1;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-' | b'+'))
            {
                j += 1;
            }
            if j > i + 1 && j - (i + 1) <= 48 && j < len && bytes[j] == b':' {
                let name = text[i + 1..j].to_ascii_lowercase();
                // Ignore common URL schemes / time tokens like `12:30`
                if name.chars().any(|c| c.is_ascii_alphabetic()) && !out.iter().any(|e| e == &name)
                {
                    out.push(name);
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Converts Slack Canvas semantic HTML (`url_private_download` body) into clean,
/// readable Markdown compatible with `<SlackMarkdown />` and `canvases.edit`.
pub fn canvas_html_to_markdown(html: &str) -> String {
    let trimmed = html.trim();
    if !trimmed.contains('<') {
        return trimmed.to_owned();
    }

    let mut out = String::with_capacity(trimmed.len());
    let mut i = 0usize;
    let bytes = trimmed.as_bytes();
    let len = bytes.len();

    let mut skip_depth = 0usize;
    let mut in_pre = false;
    let mut in_code = false;
    let mut list_stack: Vec<(bool, usize)> = Vec::new(); // (ordered, counter)
    let mut link_stack: Vec<Option<String>> = Vec::new();
    let mut in_table_row = false;
    let mut table_row_idx = 0usize;
    let mut table_cols = 0usize;

    let ensure_blank_line = |buf: &mut String| {
        let end = buf.trim_end_matches([' ', '\t']);
        let trim_len = end.len();
        buf.truncate(trim_len);
        if buf.is_empty() {
            return;
        }
        if !buf.ends_with("\n\n") {
            if buf.ends_with('\n') {
                buf.push('\n');
            } else {
                buf.push_str("\n\n");
            }
        }
    };

    while i < len {
        if bytes[i] == b'<' {
            // Skip HTML comments
            if trimmed[i..].starts_with("<!--") {
                if let Some(end) = trimmed[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            let Some(rel_end) = trimmed[i + 1..].find('>') else {
                break;
            };
            let raw_tag = trimmed[i + 1..i + 1 + rel_end].trim();
            i += rel_end + 2;

            if raw_tag.is_empty() || raw_tag.starts_with('!') || raw_tag.starts_with('?') {
                continue;
            }
            let is_closing = raw_tag.starts_with('/');
            let is_self_closing = raw_tag.ends_with('/');
            let body = raw_tag.trim_start_matches('/').trim_end_matches('/').trim();
            let tag_name = body
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if matches!(
                tag_name.as_str(),
                "head" | "style" | "script" | "title" | "svg"
            ) {
                if !is_closing && !is_self_closing {
                    skip_depth += 1;
                } else if is_closing {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                continue;
            }
            if skip_depth > 0 {
                continue;
            }

            match (tag_name.as_str(), is_closing) {
                ("h1", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("# ");
                }
                ("h2", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("## ");
                }
                ("h3", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("### ");
                }
                ("h4" | "h5" | "h6", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("#### ");
                }
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => {
                    ensure_blank_line(&mut out);
                }
                ("p", false) => {
                    if list_stack.is_empty() && !in_table_row {
                        ensure_blank_line(&mut out);
                    }
                }
                ("p", true) => {
                    if list_stack.is_empty() && !in_table_row {
                        ensure_blank_line(&mut out);
                    }
                }
                ("br", false) => {
                    out.push('\n');
                }
                ("hr", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("---\n\n");
                }
                ("blockquote", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("> ");
                }
                ("blockquote", true) => {
                    ensure_blank_line(&mut out);
                }
                ("pre", false) => {
                    ensure_blank_line(&mut out);
                    out.push_str("```\n");
                    in_pre = true;
                }
                ("pre", true) => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str("```\n\n");
                    in_pre = false;
                }
                ("code", false) => {
                    if !in_pre {
                        out.push('`');
                        in_code = true;
                    }
                }
                ("code", true) => {
                    if !in_pre && in_code {
                        out.push('`');
                        in_code = false;
                    }
                }
                ("strong" | "b", false) => {
                    if !in_pre && !in_code {
                        out.push_str("**");
                    }
                }
                ("strong" | "b", true) => {
                    if !in_pre && !in_code {
                        out.push_str("**");
                    }
                }
                ("em" | "i", false) => {
                    if !in_pre && !in_code {
                        out.push('_');
                    }
                }
                ("em" | "i", true) => {
                    if !in_pre && !in_code {
                        out.push('_');
                    }
                }
                ("del" | "s" | "strike", false) => {
                    if !in_pre && !in_code {
                        out.push_str("~~");
                    }
                }
                ("del" | "s" | "strike", true) => {
                    if !in_pre && !in_code {
                        out.push_str("~~");
                    }
                }
                ("ul", false) => {
                    if list_stack.is_empty() {
                        ensure_blank_line(&mut out);
                    }
                    list_stack.push((false, 0));
                }
                ("ol", false) => {
                    if list_stack.is_empty() {
                        ensure_blank_line(&mut out);
                    }
                    list_stack.push((true, 0));
                }
                ("ul" | "ol", true) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        ensure_blank_line(&mut out);
                    }
                }
                ("li", false) => {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    let indent = "  ".repeat(list_stack.len().saturating_sub(1));
                    out.push_str(&indent);
                    let checked_attr = extract_html_attr(body, "data-checked")
                        .or_else(|| extract_html_attr(body, "class"));
                    if let Some((ordered, count)) = list_stack.last_mut() {
                        if *ordered {
                            *count += 1;
                            out.push_str(&format!("{count}. "));
                        } else if checked_attr
                            .as_deref()
                            .is_some_and(|v| v == "true" || v.contains("checked"))
                        {
                            out.push_str("- [x] ");
                        } else if checked_attr
                            .as_deref()
                            .is_some_and(|v| v == "false" || v.contains("unchecked"))
                        {
                            out.push_str("- [ ] ");
                        } else {
                            out.push_str("- ");
                        }
                    } else {
                        out.push_str("- ");
                    }
                }
                ("li", true) => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                ("input", false) => {
                    let typ = extract_html_attr(body, "type").unwrap_or_default();
                    if typ.eq_ignore_ascii_case("checkbox") {
                        let checked = body.to_ascii_lowercase().contains("checked");
                        if out.ends_with("- ") {
                            out.truncate(out.len() - 2);
                            out.push_str(if checked { "- [x] " } else { "- [ ] " });
                        } else {
                            out.push_str(if checked { "[x] " } else { "[ ] " });
                        }
                    }
                }
                ("a" | "lnk", false) => {
                    let href = extract_html_attr(body, "href");
                    if href
                        .as_deref()
                        .is_some_and(|h| h.starts_with("http://") || h.starts_with("https://"))
                    {
                        out.push('[');
                        link_stack.push(href);
                    } else {
                        link_stack.push(None);
                    }
                }
                ("a" | "lnk", true) => {
                    if let Some(Some(href)) = link_stack.pop() {
                        out.push_str(&format!("]({href})"));
                    }
                }
                ("table", false) => {
                    ensure_blank_line(&mut out);
                    table_row_idx = 0;
                    table_cols = 0;
                }
                ("table", true) => {
                    ensure_blank_line(&mut out);
                    in_table_row = false;
                }
                ("tr", false) => {
                    in_table_row = true;
                    table_cols = 0;
                    out.push('|');
                }
                ("tr", true) => {
                    out.push('\n');
                    if table_row_idx == 0 && table_cols > 0 {
                        out.push('|');
                        for _ in 0..table_cols {
                            out.push_str(" --- |");
                        }
                        out.push('\n');
                    }
                    table_row_idx += 1;
                    in_table_row = false;
                }
                ("th" | "td", false) => {
                    table_cols += 1;
                    out.push(' ');
                }
                ("th" | "td", true) => {
                    out.push_str(" |");
                }
                _ => {}
            }
        } else {
            let next_tag = trimmed[i..].find('<').map(|o| i + o).unwrap_or(len);
            if skip_depth == 0 {
                let decoded = decode_html_entities(&trimmed[i..next_tag]);
                if in_pre {
                    out.push_str(&decoded);
                } else {
                    let mut prev_ws = out.ends_with([' ', '\n', '\t']);
                    for ch in decoded.chars() {
                        if ch.is_whitespace() {
                            if !prev_ws && !out.is_empty() {
                                out.push(' ');
                                prev_ws = true;
                            }
                        } else {
                            out.push(ch);
                            prev_ws = false;
                        }
                    }
                }
            }
            i = next_tag;
        }
    }

    // Collapse excessive blank lines cleanly.
    let mut cleaned = String::with_capacity(out.len());
    let mut blank_run = 0usize;
    for line in out.lines() {
        let t = line.trim_end();
        if t.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !cleaned.is_empty() {
                cleaned.push('\n');
            }
        } else {
            blank_run = 0;
            cleaned.push_str(t);
            cleaned.push('\n');
        }
    }
    cleaned.trim().to_owned()
}

fn extract_html_attr(tag_body: &str, attr_name: &str) -> Option<String> {
    let lower = tag_body.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find(&needle) {
        let pos = search_from + rel;
        let left_ok = pos == 0
            || lower.as_bytes()[pos - 1].is_ascii_whitespace()
            || lower.as_bytes()[pos - 1] == b'/';
        if left_ok {
            let after = tag_body[pos + needle.len()..].trim_start();
            if let Some(rest) = after.strip_prefix('"') {
                let end = rest.find('"')?;
                return Some(decode_html_entities(&rest[..end]));
            } else if let Some(rest) = after.strip_prefix('\'') {
                let end = rest.find('\'')?;
                return Some(decode_html_entities(&rest[..end]));
            } else {
                let val: String = after
                    .chars()
                    .take_while(|c| !c.is_whitespace() && *c != '>')
                    .collect();
                return (!val.is_empty()).then(|| decode_html_entities(&val));
            }
        }
        search_from = pos + needle.len();
    }
    None
}

pub fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&rsquo;", "’")
        .replace("&lsquo;", "‘")
        .replace("&rdquo;", "”")
        .replace("&ldquo;", "“")
}

/// Builds a safe, portable download filename for saving a Slack file (PDF, PNG, image, code,
/// document, or Markdown export of a Canvas) into `~/Downloads`.
pub fn sanitize_download_filename(
    name: &str,
    title: &str,
    filetype: &str,
    mimetype: &str,
    is_canvas: bool,
) -> String {
    let raw = if !name.trim().is_empty() && !is_slack_file_id(name.trim()) {
        name.trim()
    } else if !title.trim().is_empty() {
        title.trim()
    } else if is_canvas {
        "slack-canvas"
    } else {
        "slack-file"
    };
    let mut cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while cleaned.starts_with('.') {
        cleaned.remove(0);
    }
    let cleaned = cleaned.trim().to_owned();
    let mut stem = if cleaned.is_empty() {
        if is_canvas {
            "slack-canvas".to_owned()
        } else {
            "slack-file".to_owned()
        }
    } else {
        cleaned
    };

    let inferred_ext = if is_canvas {
        Some("md")
    } else {
        let ft = filetype.trim().to_ascii_lowercase();
        let mt = mimetype.trim().to_ascii_lowercase();
        match ft.as_str() {
            "pdf" => Some("pdf"),
            "png" => Some("png"),
            "jpg" | "jpeg" => Some("jpg"),
            "gif" => Some("gif"),
            "webp" => Some("webp"),
            "svg" => Some("svg"),
            "mp4" => Some("mp4"),
            "mov" => Some("mov"),
            "mp3" => Some("mp3"),
            "wav" => Some("wav"),
            "csv" => Some("csv"),
            "json" => Some("json"),
            "zip" => Some("zip"),
            "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "yaml" | "yml"
            | "toml" | "py" | "rs" | "ts" | "tsx" | "js" | "go" | "java" | "sql" | "sh" | "log" => {
                None
            }
            _ => match mt.as_str() {
                "application/pdf" => Some("pdf"),
                "image/png" => Some("png"),
                "image/jpeg" => Some("jpg"),
                "image/gif" => Some("gif"),
                "image/webp" => Some("webp"),
                "image/svg+xml" => Some("svg"),
                _ => None,
            },
        }
    };

    // Cap overly long titles before appending extension.
    if stem.chars().count() > 150 {
        stem = stem
            .chars()
            .take(150)
            .collect::<String>()
            .trim_end()
            .to_owned();
    }

    if let Some(ext) = inferred_ext {
        let suffix = format!(".{ext}");
        let has_matching = stem.to_ascii_lowercase().ends_with(&suffix);
        let has_any_ext = !is_canvas
            && stem.rsplit_once('.').is_some_and(|(base, tail)| {
                !base.is_empty()
                    && !tail.is_empty()
                    && tail.len() <= 6
                    && tail.chars().all(|c| c.is_ascii_alphanumeric())
            });
        if is_canvas {
            if let Some(stripped) = stem.strip_suffix(".canvas") {
                stem = stripped.to_owned();
            }
            if !stem.to_ascii_lowercase().ends_with(".md") {
                stem.push_str(".md");
            }
        } else if !has_matching && !has_any_ext {
            stem.push_str(&suffix);
        }
    }
    stem
}

/// Splits a download filename into `(stem, ext_with_dot)` for collision suffixes (`deck (1).pdf`).
pub fn split_filename_for_suffix(filename: &str) -> (&str, &str) {
    if let Some(dot) = filename.rfind('.')
        && dot > 0
        && filename.len() - dot <= 8
    {
        return (&filename[..dot], &filename[dot..]);
    }
    (filename, "")
}

/// Decodes a standard base64 string (or `data:...;base64,...` URL) back into raw bytes.
pub fn base64_standard_decode(input: &str) -> Option<Vec<u8>> {
    let raw = input
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(input);
    let mut out = Vec::with_capacity((raw.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in raw.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slack_canvas_and_file_urls() {
        assert_eq!(
            parse_slack_file_url(
                "https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F08ABC12345"
            ),
            Some("F08ABC12345".into())
        );
        assert_eq!(
            parse_slack_file_url("https://acme.slack.com/canvas/F09XYZ98765?foo=bar"),
            Some("F09XYZ98765".into())
        );
        assert_eq!(
            parse_slack_file_url("https://acme.slack.com/files/U12345/F07REPORT99/report.pdf"),
            Some("F07REPORT99".into())
        );
        assert_eq!(
            parse_slack_file_url("https://files.slack.com/files-pri/T01ABC-F08CANVAS1/canvas"),
            Some("F08CANVAS1".into())
        );
        assert_eq!(
            parse_slack_file_url("https://github.com/org/repo/pull/123"),
            None
        );
    }

    #[test]
    fn converts_slack_canvas_html_to_clean_markdown() {
        let html = r#"<!DOCTYPE html><html><head><title>RFC</title><style>body{color:red}</style></head><body>
            <h1>[RFC] Tachyon new mai-dev branch</h1>
            <h2>Context</h2>
            <p>In current world, a <strong>Tachyon</strong> change reaches an MAI run:</p>
            <ol>
                <li>PR to <code>main</code>.</li>
                <li>Mirror pipeline in <a href="https://github.com/org/mango">Mango</a>.</li>
            </ol>
            <ul>
                <li><input type="checkbox" checked /> Branch model agreed</li>
                <li><input type="checkbox" /> Enable CI gate</li>
            </ul>
            <table><tr><th>Stage</th><th>SLA</th></tr><tr><td>mai-dev</td><td>1-2h</td></tr></table>
        </body></html>"#;

        let md = canvas_html_to_markdown(html);
        assert!(md.contains("# [RFC] Tachyon new mai-dev branch"), "{md}");
        assert!(md.contains("## Context"), "{md}");
        assert!(md.contains("**Tachyon**"), "{md}");
        assert!(md.contains("1. PR to `main`."), "{md}");
        assert!(md.contains("[Mango](https://github.com/org/mango)"), "{md}");
        assert!(md.contains("- [x] Branch model agreed"), "{md}");
        assert!(md.contains("- [ ] Enable CI gate"), "{md}");
        assert!(md.contains("| Stage | SLA |"), "{md}");
        assert!(
            !md.contains("color:red"),
            "style blocks must be stripped: {md}"
        );
    }

    #[test]
    fn sanitizes_canvas_html_and_extracts_linked_files_images_and_emojis() {
        let html = r#"<!DOCTYPE html><html><head><style>.x{color:red}</style><script>alert(1)</script></head><body>
            <h1>:mai: MAI Onboarding guide</h1>
            <p>Welcome :candy:!</p>
            <img src="https://files.slack.com/files-pri/T1-FIMG/banner.png" alt="banner" />
            <table><tr><td><h2>New Hire Onboarding Checklist</h2></td><td>
                <a data-href="ignored" href="https://microsoft-ai.enterprise.slack.com/docs/T1/F09DZULDCDV">F09DZULDCDV</a>
                <p>See F09E6TJ0ZGD and :herb:</p>
            </td></tr></table>
        </body></html>"#;

        let clean = sanitize_canvas_html(html);
        assert!(!clean.contains("alert(1)"));
        assert!(!clean.contains("color:red"));
        assert!(clean.contains("<table>"));
        assert!(clean.contains("F09DZULDCDV"));

        let ids = extract_canvas_file_ids(&clean, "F_SELF_0001");
        assert_eq!(ids, vec!["F09DZULDCDV", "F09E6TJ0ZGD"]);

        let imgs = extract_canvas_image_urls(&clean);
        assert_eq!(
            imgs,
            vec!["https://files.slack.com/files-pri/T1-FIMG/banner.png"]
        );

        let emojis = extract_custom_emoji_names(&clean);
        assert_eq!(emojis, vec!["mai", "candy", "herb"]);
    }

    #[test]
    fn formats_tab_titles_with_unicode_emojis_and_decoded_entities() {
        assert_eq!(
            format_tab_title(":slack: Slack, :linear: Linear &amp; :claude: Claude Support Hub"),
            "Slack, Linear & Claude Support Hub"
        );
        assert_eq!(
            format_tab_title(":mai: MAI Onboarding guide"),
            "MAI Onboarding guide"
        );
        assert_eq!(
            format_tab_title(":robot_face: Bot &lt;v2&gt; :rocket:"),
            "🤖 Bot <v2> 🚀"
        );
    }

    #[test]
    fn sanitizes_download_filenames_and_decodes_base64_roundtrip() {
        assert_eq!(
            sanitize_download_filename("deck.pdf", "Deck", "pdf", "application/pdf", false),
            "deck.pdf"
        );
        assert_eq!(
            sanitize_download_filename("../evil/report", "Report", "png", "image/png", false),
            "_evil_report.png"
        );
        assert_eq!(
            sanitize_download_filename(
                "spec.canvas",
                "Spec: Q4/Q1",
                "quip",
                "application/vnd.slack-docs",
                true,
            ),
            "spec.md"
        );
        assert_eq!(
            split_filename_for_suffix("kubecon.pdf"),
            ("kubecon", ".pdf")
        );

        let sample = b"%PDF-1.7\n\x00\xffhello";
        let b64 = format!(
            "data:application/pdf;base64,{}",
            crate::slack_api::base64_standard_encode(sample)
        );
        assert_eq!(base64_standard_decode(&b64).as_deref(), Some(&sample[..]));
    }

    #[test]
    fn extracts_canvas_user_ids_from_mentions() {
        // Include multi-byte UTF-8 chars (em-dash, smart quotes, emoji, CJK) to prevent char-boundary panics.
        let html = "<p>Guide — “Support” 🚀 中文 Owner: @U09E199MT9R @U0B5Z9KFHR6 and <a href=\"/team/U01234567AB\">Alex</a></p>";
        assert_eq!(
            extract_canvas_user_ids(html),
            vec!["U09E199MT9R", "U0B5Z9KFHR6", "U01234567AB"]
        );
        assert_eq!(
            extract_canvas_channel_ids("<p>See #C0AA0FZNQ4X — and /archives/C07H0H1RD5F</p>"),
            vec!["C0AA0FZNQ4X", "C07H0H1RD5F"]
        );
        assert_eq!(
            extract_canvas_file_ids("Docs — “linked” 🚀 F09DZULDCDV", "F0000000001"),
            vec!["F09DZULDCDV"]
        );
        assert_eq!(
            extract_custom_emoji_names("Hub — “emoji” 🚀 :slack: :linear:"),
            vec!["slack", "linear"]
        );
        assert_eq!(
            format_tab_title(":slack: Support — “Hub” 🚀 &amp; :robot_face:"),
            "Support — “Hub” 🚀 & 🤖"
        );
    }

    #[test]
    fn respects_view_only_canvas_permissions() {
        let users = BTreeMap::new();
        let ro = parse_slack_file(
            &serde_json::json!({
                "id": "F_RO",
                "title": "Support Hub",
                "filetype": "quip",
                "mimetype": "application/vnd.slack-docs",
                "user": "U_OTHER",
                "editable": false,
                "access": "read",
                "non_owner_editable": false,
                "org_or_workspace_access": "read"
            }),
            &users,
        )
        .unwrap();
        assert!(!ro.can_edit_by("U_ME"));

        let owner = parse_slack_file(
            &serde_json::json!({
                "id": "F_OWN",
                "title": "My RFC",
                "filetype": "quip",
                "mimetype": "application/vnd.slack-docs",
                "user": "U_ME",
                "editable": true
            }),
            &users,
        )
        .unwrap();
        assert!(owner.can_edit_by("U_ME"));
        assert!(!owner.can_edit_by("U_GUEST"));

        let shared_write = parse_slack_file(
            &serde_json::json!({
                "id": "F_WR",
                "title": "Shared Doc",
                "filetype": "quip",
                "mimetype": "application/vnd.slack-docs",
                "user": "U_OTHER",
                "editable": true,
                "access": "write"
            }),
            &users,
        )
        .unwrap();
        assert!(shared_write.can_edit_by("U_ME"));
    }
}
