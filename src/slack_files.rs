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
    let name = v["name"].as_str().unwrap_or_default().to_owned();
    let title = v["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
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
        .map(|u| u.display_name.clone())
        .or_else(|| {
            v["username"]
                .as_str()
                .filter(|s| !s.is_empty())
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
    let is_starred = v["is_starred"].as_bool().unwrap_or(false);
    let read_time_min = if is_canvas {
        preview_text.as_deref().map(estimate_read_time_min)
    } else {
        None
    };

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
        last_viewed_at: None,
    })
}

pub fn estimate_read_time_min(text: &str) -> u32 {
    let words = text.split_whitespace().count();
    ((words as f64) / 200.0).ceil().clamp(1.0, 99.0) as u32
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
                ("a", false) => {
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
                ("a", true) => {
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
    let pos = lower.find(&needle)?;
    let after = tag_body[pos + needle.len()..].trim_start();
    if let Some(rest) = after.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(decode_html_entities(&rest[..end]))
    } else if let Some(rest) = after.strip_prefix('\'') {
        let end = rest.find('\'')?;
        Some(decode_html_entities(&rest[..end]))
    } else {
        let val: String = after
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '>')
            .collect();
        (!val.is_empty()).then(|| decode_html_entities(&val))
    }
}

fn decode_html_entities(s: &str) -> String {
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
}
