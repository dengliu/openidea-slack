//! Link unfurling, Slack `attachments[]` / `files[]` parsing, OpenGraph `<meta>`
//! extraction, and secure thumbnail fetching into `data:` URLs for sandboxed webviews.
use crate::model::LinkPreview;
use crate::slack_api::{
    SECRET_COOKIE_D, SECRET_USER_TOKEN, base64_standard_encode, sniff_image_mime,
};
use openidea_plugin::{HttpRequest, host};
use serde_json::Value;

const MAX_THUMB_BYTES: usize = 1_500_000;
const MAX_OG_HTML_BYTES: usize = 1_500_000;

/// Slack-owned and declared provider media hosts in `plugin.toml` that can be fetched
/// silently without triggering a `net:ask` dialog.
pub fn is_predeclared_preview_host(url: &str) -> bool {
    let Some(host) = url_host(url) else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    matches!(
        h.as_str(),
        "files.slack.com"
            | "slack-imgs.com"
            | "secure.gravatar.com"
            | "api.github.com"
            | "github.com"
            | "avatars.githubusercontent.com"
    ) || h.ends_with(".slack-edge.com")
        || h.ends_with(".slack-imgs.com")
}

/// Returns the lowercase hostname of an `https://` URL.
pub fn host_of(url: &str) -> Option<String> {
    url_host(url).map(|h| h.to_ascii_lowercase())
}

/// Extracts Slack's native unfurled link `attachments` (including legacy fields AND modern
/// Block Kit `attachments[].blocks[]` / `app_unfurl_url` app unfurls) and image `files`.
pub fn parse_slack_attachments(m: &Value) -> Vec<LinkPreview> {
    let mut out = Vec::new();

    if let Some(atts) = m["attachments"].as_array() {
        for att in atts {
            let url = att["title_link"]
                .as_str()
                .or_else(|| att["app_unfurl_url"].as_str())
                .or_else(|| att["from_url"].as_str())
                .or_else(|| att["original_url"].as_str())
                .or_else(|| att["author_link"].as_str())
                .unwrap_or_default()
                .trim();
            let mut title = clean_opt(att["title"].as_str());
            let mut text = clean_opt(att["text"].as_str())
                .or_else(|| clean_opt(att["pretext"].as_str()))
                .or_else(|| clean_opt(att["fallback"].as_str()));
            let mut thumb_url = https_opt(att["thumb_url"].as_str());
            let mut image_url = https_opt(att["image_url"].as_str());
            let service_icon_url = https_opt(att["service_icon"].as_str())
                .or_else(|| https_opt(att["footer_icon"].as_str()))
                .or_else(|| https_opt(att["author_icon"].as_str()));
            let mut footer = clean_opt(att["footer"].as_str()).map(|f| strip_slack_links(&f));
            let mut fields = Vec::new();

            if let Some(att_fields) = att["fields"].as_array() {
                for f in att_fields.iter().take(4) {
                    let ft = clean_opt(f["title"].as_str()).unwrap_or_default();
                    let fv = clean_opt(f["value"].as_str())
                        .map(|v| strip_slack_links(&v))
                        .unwrap_or_default();
                    if !ft.is_empty() && !fv.is_empty() {
                        fields.push(format!("{ft}: {fv}"));
                    } else if !fv.is_empty() {
                        fields.push(fv);
                    }
                }
            }

            // Extract modern Block Kit app unfurls (`attachments[].blocks[]`: GitHub, Datadog, Jira, Linear).
            if let Some(blocks) = att["blocks"].as_array() {
                let mut body_parts = Vec::new();
                for block in blocks {
                    match block["type"].as_str().unwrap_or("") {
                        "header" => {
                            if title.is_none() {
                                title = clean_opt(block["text"]["text"].as_str())
                                    .map(|s| strip_slack_links(&s));
                            }
                        }
                        "section" => {
                            if let Some(st) = clean_opt(block["text"]["text"].as_str()) {
                                let clean = strip_slack_links(&st);
                                if title.is_none() {
                                    if let Some((first, rest)) = clean.split_once('\n') {
                                        title = Some(first.trim().trim_matches('*').to_owned());
                                        if !rest.trim().is_empty() {
                                            body_parts.push(rest.trim().to_owned());
                                        }
                                    } else {
                                        body_parts.push(clean);
                                    }
                                } else {
                                    body_parts.push(clean);
                                }
                            }
                            if let Some(sec_fields) = block["fields"].as_array() {
                                for sf in sec_fields.iter().take(4) {
                                    if let Some(sft) = clean_opt(sf["text"].as_str()) {
                                        let single = strip_slack_links(&sft)
                                            .replace('\n', " ")
                                            .replace('*', "");
                                        if !single.is_empty() && fields.len() < 4 {
                                            fields.push(single);
                                        }
                                    }
                                }
                            }
                            if thumb_url.is_none()
                                && block["accessory"]["type"].as_str() == Some("image")
                            {
                                thumb_url = https_opt(block["accessory"]["image_url"].as_str());
                            }
                        }
                        "image" => {
                            if image_url.is_none() {
                                image_url = https_opt(block["image_url"].as_str());
                            }
                            if title.is_none() {
                                title = clean_opt(block["title"]["text"].as_str());
                            }
                        }
                        "context" => {
                            if footer.is_none()
                                && let Some(els) = block["elements"].as_array()
                            {
                                let ctx_text: Vec<String> = els
                                    .iter()
                                    .filter_map(|e| {
                                        clean_opt(e["text"].as_str()).map(|s| strip_slack_links(&s))
                                    })
                                    .collect();
                                if !ctx_text.is_empty() {
                                    footer = Some(ctx_text.join(" · "));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if !body_parts.is_empty() {
                    let joined = body_parts.join("\n");
                    if text.is_none() || text.as_deref() == att["fallback"].as_str() {
                        text = Some(joined);
                    }
                }
            }

            if url.is_empty()
                && title.is_none()
                && text.is_none()
                && thumb_url.is_none()
                && image_url.is_none()
            {
                continue;
            }
            let site_name = clean_opt(att["service_name"].as_str()).or_else(|| {
                att["is_app_unfurl"]
                    .as_bool()
                    .filter(|&b| b)
                    .and_then(|_| url_host(url).map(str::to_owned))
            });
            let mut author_name = clean_opt(att["author_name"].as_str());
            let mut badge: Option<String> = None;
            if let Some(ref site) = site_name
                && let Some(ref auth) = author_name
            {
                let prefix = format!("{site} · ");
                if let Some(rest) = auth.strip_prefix(&prefix) {
                    author_name = (!rest.is_empty()).then(|| rest.to_owned());
                }
            }
            if let Some(ref auth) = author_name {
                for status in ["Open", "Merged", "Closed", "Draft"] {
                    let prefix = format!("{status} · ");
                    if let Some(rest) = auth.strip_prefix(&prefix) {
                        badge = Some(status.to_owned());
                        author_name = (!rest.is_empty()).then(|| rest.to_owned());
                        break;
                    } else if auth == status {
                        badge = Some(status.to_owned());
                        author_name = None;
                        break;
                    }
                }
            }
            let is_msg_unfurl = att["is_msg_unfurl"].as_bool().unwrap_or(false)
                || att["is_share"].as_bool().unwrap_or(false)
                || crate::code_links::parse_permalink(url).is_some();
            let parsed_quote = is_msg_unfurl
                .then(|| crate::code_links::parse_permalink(url))
                .flatten();
            let quote_channel_id = clean_opt(att["channel_id"].as_str())
                .or_else(|| parsed_quote.as_ref().map(|p| p.channel_id.clone()));
            let quote_message_ts = clean_opt(att["ts"].as_str())
                .or_else(|| parsed_quote.as_ref().map(|p| p.message_ts.clone()));
            let quote_thread_ts = clean_opt(att["thread_ts"].as_str())
                .or_else(|| parsed_quote.as_ref().and_then(|p| p.thread_ts.clone()));
            let quote_channel_name = clean_opt(att["channel_name"].as_str()).map(|n| {
                if n.starts_with('#') || n.starts_with('@') {
                    n
                } else {
                    format!("#{n}")
                }
            });
            let quote_user_id = clean_opt(att["author_id"].as_str());
            let is_slack_quote = is_msg_unfurl
                && (author_name.is_some()
                    || quote_channel_id.is_some()
                    || quote_message_ts.is_some())
                && !title
                    .as_deref()
                    .is_some_and(|t| t.starts_with("Sign in to "));
            if is_slack_quote
                && title.is_none()
                && let Some(ref ch_name) = quote_channel_name
            {
                let is_th = quote_thread_ts.is_some()
                    || footer
                        .as_deref()
                        .is_some_and(|f| f.to_ascii_lowercase().contains("thread"));
                title = Some(if is_th {
                    format!("Thread in {ch_name}")
                } else {
                    format!("Posted in {ch_name}")
                });
            }
            out.push(LinkPreview {
                url: url.to_owned(),
                title,
                text,
                site_name,
                author_name,
                badge,
                fields,
                color: normalize_color(att["color"].as_str()),
                footer,
                service_icon_url,
                service_icon_data_url: None,
                thumb_url,
                thumb_data_url: None,
                image_url,
                image_data_url: None,
                is_file: false,
                file_id: None,
                canvas_preview_markdown: None,
                is_slack_quote,
                quote_channel_id,
                quote_channel_name,
                quote_message_ts,
                quote_thread_ts,
                quote_user_id,
                quote_reply_count: None,
                needs_permission: false,
                auth_provider: None,
                auth_prompt: None,
            });
        }
    }

    if let Some(files) = m["files"].as_array() {
        for f in files {
            let file_id = f["id"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let mime = f["mimetype"].as_str().unwrap_or_default();
            let filetype = f["filetype"].as_str().unwrap_or_default();
            let mode = f["mode"].as_str().unwrap_or_default();
            let kind = crate::slack_files::classify_file_kind(filetype, mime, mode);
            let is_canvas = kind == crate::model::SlackFileKind::Canvas;
            let image_url = https_opt(f["thumb_480"].as_str())
                .or_else(|| https_opt(f["thumb_360"].as_str()))
                .or_else(|| https_opt(f["thumb_720"].as_str()))
                .or_else(|| {
                    if mime.starts_with("image/") {
                        https_opt(f["url_private"].as_str())
                    } else {
                        None
                    }
                });
            let url = f["permalink"]
                .as_str()
                .or_else(|| f["url_private"].as_str())
                .or(image_url.as_deref())
                .unwrap_or_default()
                .to_owned();
            if url.is_empty() && file_id.is_none() && image_url.is_none() {
                continue;
            }
            let title = clean_opt(f["title"].as_str())
                .or_else(|| clean_opt(f["name"].as_str()))
                .or_else(|| is_canvas.then(|| "Slack Canvas".to_owned()));
            let pretty = clean_opt(f["pretty_type"].as_str()).or_else(|| {
                Some(match kind {
                    crate::model::SlackFileKind::Canvas => "Canvas".into(),
                    crate::model::SlackFileKind::Pdf => "PDF".into(),
                    crate::model::SlackFileKind::Image => "Image".into(),
                    crate::model::SlackFileKind::Code => "Code".into(),
                    crate::model::SlackFileKind::Document => "Document".into(),
                    crate::model::SlackFileKind::Other => "File".into(),
                })
            });
            let mut fields = Vec::new();
            if let Some(sz) = f["size"].as_u64().filter(|&n| n > 0) {
                fields.push(format_byte_size(sz));
            }
            let badge = if is_canvas {
                Some("Canvas".into())
            } else if kind == crate::model::SlackFileKind::Pdf {
                Some("PDF".into())
            } else {
                None
            };
            let color = if is_canvas {
                Some("#1d9bd1".into())
            } else if kind == crate::model::SlackFileKind::Pdf {
                Some("#e01e5a".into())
            } else {
                None
            };
            out.push(LinkPreview {
                url,
                title,
                text: clean_opt(f["preview_plain_text"].as_str())
                    .or_else(|| clean_opt(f["preview"].as_str()))
                    .map(|s| s.chars().take(180).collect()),
                site_name: pretty,
                author_name: None,
                badge,
                fields: if is_canvas { Vec::new() } else { fields },
                color,
                footer: None,
                service_icon_url: None,
                service_icon_data_url: None,
                thumb_url: None,
                thumb_data_url: None,
                image_url,
                image_data_url: None,
                is_file: true,
                file_id: file_id.map(str::to_owned),
                ..LinkPreview::default()
            });
        }
    }

    deduplicate_canvas_attachments(&mut out);
    out
}

/// Returns `true` when `title` is empty, generic (`"Slack Canvas"`, `"Canvas"`, `"Untitled"`),
/// or a raw Slack file ID (`F0...`) that should be replaced by a real Canvas title when known.
pub fn is_generic_canvas_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty()
        || t.eq_ignore_ascii_case("slack canvas")
        || t.eq_ignore_ascii_case("canvas")
        || t.eq_ignore_ascii_case("untitled")
        || t.eq_ignore_ascii_case("untitled canvas")
        || crate::slack_files::is_slack_file_id(t)
}

/// Identifies the Slack Canvas file ID (`F...`) for an attachment representing a Canvas
/// (either via explicit `file_id` + Canvas badge/site, or via a `/docs/` / `/canvas/` URL unfurl).
pub fn canvas_file_id_of(att: &LinkPreview) -> Option<String> {
    let is_canvas_url = att.url.contains("/docs/") || att.url.contains("/canvas/");
    let is_canvas_badge =
        att.badge.as_deref() == Some("Canvas") || att.site_name.as_deref() == Some("Canvas");
    if let Some(fid) = att.file_id.as_deref().filter(|s| !s.is_empty())
        && (is_canvas_badge || is_canvas_url)
    {
        return Some(fid.to_owned());
    }
    if is_canvas_url {
        return crate::slack_files::parse_slack_file_url(&att.url);
    }
    None
}

/// Collapses duplicate URL unfurls and `files[]` entries for the same Slack Canvas into ONE
/// clean native-Slack Canvas preview card, preserving the best non-generic title and rich excerpt.
pub fn deduplicate_canvas_attachments(atts: &mut Vec<LinkPreview>) {
    let mut merged: Vec<LinkPreview> = Vec::with_capacity(atts.len());
    let mut canvas_slot: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for mut att in atts.drain(..) {
        if let Some(fid) = canvas_file_id_of(&att) {
            att.is_file = true;
            att.file_id = Some(fid.clone());
            att.badge = Some("Canvas".into());
            att.site_name = Some("Canvas".into());
            att.color = Some("#1d9bd1".into());
            att.fields.clear();
            att.footer = None;
            if let (Some(t), Some(body)) = (att.title.as_deref(), att.text.as_deref())
                && t.trim().eq_ignore_ascii_case(body.trim())
            {
                att.text = None;
            }
            if let Some(&slot) = canvas_slot.get(&fid) {
                let existing = &mut merged[slot];
                let existing_generic = existing
                    .title
                    .as_deref()
                    .is_none_or(is_generic_canvas_title);
                let incoming_good = att
                    .title
                    .as_deref()
                    .is_some_and(|t| !is_generic_canvas_title(t));
                if existing_generic && incoming_good {
                    existing.title = att.title;
                }
                if existing.url.is_empty() && !att.url.is_empty() {
                    existing.url = att.url;
                }
                if existing.canvas_preview_markdown.is_none()
                    && att.canvas_preview_markdown.is_some()
                {
                    existing.canvas_preview_markdown = att.canvas_preview_markdown;
                }
                if existing.text.is_none() && att.text.is_some() {
                    existing.text = att.text;
                }
                if existing.image_url.is_none() && att.image_url.is_some() {
                    existing.image_url = att.image_url;
                }
                if existing.image_data_url.is_none() && att.image_data_url.is_some() {
                    existing.image_data_url = att.image_data_url;
                }
                if let (Some(t), Some(body)) = (existing.title.as_deref(), existing.text.as_deref())
                    && t.trim().eq_ignore_ascii_case(body.trim())
                {
                    existing.text = None;
                }
            } else {
                canvas_slot.insert(fid, merged.len());
                merged.push(att);
            }
        } else {
            merged.push(att);
        }
    }
    *atts = merged;
}

/// Builds a concise, formatted Markdown preview excerpt for a Canvas chat card, stripping a
/// redundant leading `# <title>` heading so the title isn't repeated right beneath the card header.
pub fn build_canvas_chat_excerpt(markdown: &str, title: Option<&str>) -> Option<String> {
    let norm = |s: &str| {
        s.trim()
            .trim_start_matches('#')
            .trim()
            .trim_matches('*')
            .to_ascii_lowercase()
    };
    let title_norm = title.map(norm).unwrap_or_default();
    let mut lines: Vec<&str> = Vec::new();
    let mut skipped_title = false;
    let mut chars_acc = 0usize;
    const MAX_PREVIEW_CHARS: usize = 1200;
    const MAX_PREVIEW_LINES: usize = 24;

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if lines.is_empty() && trimmed.is_empty() {
            continue;
        }
        if !skipped_title && lines.is_empty() && trimmed.starts_with('#') {
            let heading_norm = norm(trimmed);
            if !title_norm.is_empty() && heading_norm == title_norm {
                skipped_title = true;
                continue;
            }
        }
        if lines.len() >= MAX_PREVIEW_LINES {
            break;
        }
        if chars_acc + trimmed.len() > MAX_PREVIEW_CHARS && !lines.is_empty() {
            break;
        }
        chars_acc += trimmed.len() + 1;
        lines.push(raw_line);
    }

    let joined = lines.join("\n").trim().to_owned();
    (!joined.is_empty()).then_some(joined)
}

fn format_byte_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    } else {
        format!("{bytes} B")
    }
}

/// Converts Slack `<https://...|label>` tokens inside attachment footers/blocks into readable labels.
fn strip_slack_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find("<http") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('>') {
            let inner = &after[..close];
            if let Some((_, label)) = inner.split_once('|') {
                out.push_str(label);
            } else {
                out.push_str(inner);
            }
            rest = &after[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Extracts unique `https://` URLs (and `http://` links for GitHub/Datadog upgraded to `https://`)
/// from Slack `mrkdwn` (`<https://...|label>`), Markdown (`[label](https://...)`), or bare URLs.
/// Decodes Slack's HTML-escaped `&amp;` back to `&`.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 7 < bytes.len() {
        let scheme_len = if i + 8 < bytes.len() && &bytes[i..i + 8] == b"https://" {
            Some(8)
        } else if &bytes[i..i + 7] == b"http://" {
            Some(7)
        } else {
            None
        };
        if let Some(slen) = scheme_len {
            let start = i;
            let mut end = i + slen;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace()
                    || matches!(b, b'<' | b'>' | b'|' | b'"' | b'\'' | b'`' | b')' | b']')
                {
                    break;
                }
                end += 1;
            }
            let mut raw = text[start..end]
                .trim_end_matches(['.', ',', ';', ':', '!', '?'])
                .replace("&amp;", "&");
            if slen == 7 {
                // Upgrade `http://` to `https://` for known HTTPS-only providers (TipTap/Slack autolink).
                if crate::provider_auth::parse_github_url(&raw).is_some()
                    || crate::provider_auth::parse_datadog_url(&raw).is_some()
                {
                    raw = format!("https://{}", &raw[7..]);
                } else {
                    i = end;
                    continue;
                }
            }
            if raw.len() > 10 && !urls.iter().any(|u| u == &raw) {
                urls.push(raw);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    urls
}

/// Synthesizes immediate rich previews (including thumbnail URLs) for well-known developer &
/// media links (GitHub repos/PRs/issues, YouTube videos, direct image URLs) even before
/// Slack's asynchronous server-side unfurl finishes.
pub fn synthesize_link_preview(url: &str) -> Option<LinkPreview> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return None;
    }

    // 1. Direct image URL
    let path_no_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let lower_path = path_no_query.to_ascii_lowercase();
    if [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|ext| lower_path.ends_with(ext))
    {
        let file_name = path_no_query
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Some(LinkPreview {
            url: trimmed.to_owned(),
            title: file_name,
            site_name: url_host(trimmed).map(str::to_owned),
            image_url: Some(trimmed.to_owned()),
            ..LinkPreview::default()
        });
    }

    // 2. YouTube (`youtube.com/watch?v=<id>`, `youtu.be/<id>`, `youtube.com/shorts/<id>`)
    if let Some(video_id) = extract_youtube_id(trimmed) {
        return Some(LinkPreview {
            url: trimmed.to_owned(),
            title: Some(format!("YouTube Video ({video_id})")),
            site_name: Some("YouTube".into()),
            color: Some("#ff0000".into()),
            thumb_url: Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")),
            ..LinkPreview::default()
        });
    }

    None
}

/// Enriches a link preview by fetching YouTube oEmbed or OpenGraph `<meta property="og:...">`
/// tags from the URL when its host is granted, falling back cleanly to synthesized metadata.
/// Returns `(Option<LinkPreview>, host_allowed)` so the caller can remember approved/denied hosts.
pub fn fetch_link_preview_metadata(url: &str) -> (Option<LinkPreview>, Option<bool>) {
    // Slack message/thread archive permalinks require authenticated Slack Web API resolution —
    // never scrape their public SSO sign-in HTML page ("Sign in to ... | Slack").
    if crate::code_links::parse_permalink(url).is_some() {
        return (None, None);
    }
    let mut preview = synthesize_link_preview(url);

    // Fast path for YouTube video links: lightweight ~400-byte oEmbed JSON instead of 1.2 MiB HTML.
    if extract_youtube_id(url).is_some() {
        let oembed_url = format!(
            "https://www.youtube.com/oembed?url={}&format=json",
            crate::slack_api::url_encode(url)
        );
        if let Ok(resp) = host::fetch(&HttpRequest {
            method: "GET".into(),
            url: oembed_url,
            headers: vec![("Accept".into(), "application/json".into())],
            body: None,
            timeout_ms: Some(5_000),
        }) && resp.status < 400
            && let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
        {
            let mut base = preview.unwrap_or_else(|| LinkPreview {
                url: url.to_owned(),
                site_name: Some("YouTube".into()),
                color: Some("#ff0000".into()),
                ..LinkPreview::default()
            });
            if let Some(t) = clean_opt(v["title"].as_str()) {
                base.title = Some(t);
            }
            if let Some(a) = clean_opt(v["author_name"].as_str()) {
                base.author_name = Some(a);
            }
            if let Some(th) = https_opt(v["thumbnail_url"].as_str()) {
                base.thumb_url = Some(th);
            }
            return (Some(base), Some(true));
        }
    }

    // Best-effort OpenGraph HTML fetch (succeeds for granted hosts or via `net:ask` when user-invoked).
    match host::fetch(&HttpRequest {
        method: "GET".into(),
        url: url.to_owned(),
        headers: vec![
            ("Accept".into(), "text/html,application/xhtml+xml".into()),
            (
                "User-Agent".into(),
                "Mozilla/5.0 (compatible; OpenIDEASlack/0.1)".into(),
            ),
        ],
        body: None,
        timeout_ms: Some(6_000),
    }) {
        Ok(resp) if resp.status < 400 && !resp.body.is_empty() => {
            let slice = &resp.body[..resp.body.len().min(MAX_OG_HTML_BYTES)];
            let html = String::from_utf8_lossy(slice);
            if let Some(og) = parse_opengraph_html(url, &html) {
                preview = Some(match preview {
                    Some(mut base) => {
                        if og.title.is_some() {
                            base.title = og.title;
                        }
                        if og.text.is_some() {
                            base.text = og.text;
                        }
                        if og.site_name.is_some() {
                            base.site_name = og.site_name;
                        }
                        if og.image_url.is_some() {
                            base.image_url = og.image_url;
                        }
                        base
                    }
                    None => og,
                });
            }
            (preview, Some(true))
        }
        Err(openidea_plugin::Error::Denied(_)) => (preview, Some(false)),
        _ => (preview, None),
    }
}

/// Parses OpenGraph (`og:title`, `og:description`, `og:image`, `og:site_name`) and `<title>`
/// from an HTML head snippet without external dependencies.
pub fn parse_opengraph_html(url: &str, html: &str) -> Option<LinkPreview> {
    let mut title = None;
    let mut description = None;
    let mut image = None;
    let mut site_name = None;

    let lower = html.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<meta") {
        let start = cursor + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag = &html[start..start + end_rel + 1];
        let key = extract_html_attr(tag, "property")
            .or_else(|| extract_html_attr(tag, "name"))
            .map(|s| s.to_ascii_lowercase());
        if let Some(k) = key
            && let Some(val) = extract_html_attr(tag, "content")
                .map(|s| decode_basic_entities(s.trim()))
                .filter(|s| !s.is_empty())
        {
            match k.as_str() {
                "og:title" | "twitter:title" if title.is_none() => title = Some(val),
                "og:description" | "twitter:description" | "description"
                    if description.is_none() =>
                {
                    description = Some(val);
                }
                "og:image" | "twitter:image" if image.is_none() => {
                    if let Some(resolved) = resolve_https_image(url, &val) {
                        image = Some(resolved);
                    }
                }
                "og:site_name" if site_name.is_none() => site_name = Some(val),
                _ => {}
            }
        }
        cursor = start + end_rel + 1;
    }

    if title.is_none()
        && let Some(t_start) = lower.find("<title")
        && let Some(gt) = lower[t_start..].find('>')
        && let Some(t_end) = lower[t_start + gt + 1..].find("</title>")
    {
        let raw_title = html[t_start + gt + 1..t_start + gt + 1 + t_end].trim();
        if !raw_title.is_empty() {
            title = Some(decode_basic_entities(raw_title));
        }
    }

    if title.is_none() && description.is_none() && image.is_none() {
        return None;
    }

    Some(LinkPreview {
        url: url.to_owned(),
        title,
        text: description,
        site_name: site_name.or_else(|| url_host(url).map(str::to_owned)),
        image_url: image,
        ..LinkPreview::default()
    })
}

/// Downloads a link preview thumbnail / icon as a `data:image/...;base64,...` URI.
/// Attaches Slack auth headers ONLY for Slack-owned private file hosts (`files.slack.com` / `*.slack.com`).
pub fn fetch_thumbnail_data_url(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("unsupported thumbnail URL".into());
    }
    let mut headers = vec![("Accept".into(), "image/*".into())];
    if is_slack_private_media_host(url) && host::secret_is_set(SECRET_USER_TOKEN) {
        headers.push((
            "Authorization".into(),
            format!("Bearer {{{{secret:{SECRET_USER_TOKEN}}}}}"),
        ));
        if host::secret_is_set(SECRET_COOKIE_D) {
            headers.push((
                "Cookie".into(),
                format!("d={{{{secret:{SECRET_COOKIE_D}}}}}"),
            ));
        }
    }
    let resp = host::fetch(&HttpRequest {
        method: "GET".into(),
        url: url.to_owned(),
        headers,
        body: None,
        timeout_ms: Some(8_000),
    })
    .map_err(|e| format!("{e:?}"))?;

    if resp.status >= 400 {
        return Err(format!("thumbnail HTTP {}", resp.status));
    }
    if resp.body.is_empty() || resp.body.len() > MAX_THUMB_BYTES {
        return Err("thumbnail size out of bounds".into());
    }
    let mime = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|m| m.starts_with("image/"))
        .unwrap_or_else(|| sniff_image_mime(&resp.body).to_owned());
    Ok(format!(
        "data:{mime};base64,{}",
        base64_standard_encode(&resp.body)
    ))
}

fn is_slack_private_media_host(url: &str) -> bool {
    matches!(url_host(url), Some(h) if h == "files.slack.com" || h.ends_with(".slack.com"))
}

fn url_host(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

fn resolve_https_image(page_url: &str, raw: &str) -> Option<String> {
    let val = raw.trim();
    if val.starts_with("https://") {
        return Some(val.to_owned());
    }
    if val.starts_with("//") {
        return Some(format!("https:{val}"));
    }
    if val.starts_with('/')
        && let Some(host) = url_host(page_url)
    {
        return Some(format!("https://{host}{val}"));
    }
    None
}

pub(crate) fn extract_youtube_id(url: &str) -> Option<String> {
    let host = url_host(url)?.to_ascii_lowercase();
    if host == "youtu.be" {
        let rest = url.split("youtu.be/").nth(1)?;
        let id = rest.split(['?', '#', '&', '/']).next()?;
        return is_valid_yt_id(id).then(|| id.to_owned());
    }
    if host == "youtube.com" || host.ends_with(".youtube.com") {
        if let Some(idx) = url.find("v=") {
            let id = url[idx + 2..].split(['&', '#', '/']).next()?;
            return is_valid_yt_id(id).then(|| id.to_owned());
        }
        if let Some(rest) = url.split("/shorts/").nth(1) {
            let id = rest.split(['?', '#', '&', '/']).next()?;
            return is_valid_yt_id(id).then(|| id.to_owned());
        }
    }
    None
}

fn is_valid_yt_id(s: &str) -> bool {
    (8..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn extract_html_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{name}=");
    let mut offset = 0usize;
    while let Some(pos) = lower[offset..].find(&needle) {
        let abs = offset + pos;
        if abs > 0 && !tag.as_bytes()[abs - 1].is_ascii_whitespace() {
            offset = abs + needle.len();
            continue;
        }
        let val_start = abs + needle.len();
        let rest = &tag[val_start..];
        let first = rest.as_bytes().first().copied()?;
        if first == b'"' || first == b'\'' {
            let quote = first as char;
            let after = &rest[1..];
            let end = after.find(quote)?;
            return Some(after[..end].to_owned());
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '>')
            .unwrap_or(rest.len());
        return Some(rest[..end].to_owned());
    }
    None
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn clean_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(decode_basic_entities)
}

fn https_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| v.starts_with("https://"))
        .map(str::to_owned)
}

fn normalize_color(s: Option<&str>) -> Option<String> {
    let raw = s?.trim().trim_start_matches('#');
    if (raw.len() == 6 || raw.len() == 3) && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{raw}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_urls_from_slack_markdown_and_bare_text() {
        let text = "Check <https://github.com/l0ng-ai/openidea/pull/9450|PR #9450> and [video](https://www.youtube.com/watch?v=dQw4w9WgXcQ&amp;list=PL123) plus https://example.com/page.";
        assert_eq!(
            extract_urls(text),
            vec![
                "https://github.com/l0ng-ai/openidea/pull/9450",
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123",
                "https://example.com/page",
            ]
        );
    }

    #[test]
    fn synthesizes_youtube_and_direct_image_thumbnails() {
        let yt = synthesize_link_preview("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(yt.site_name.as_deref(), Some("YouTube"));
        assert_eq!(
            yt.thumb_url.as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );

        let img = synthesize_link_preview("https://example.com/chart.png?v=1").unwrap();
        assert_eq!(img.title.as_deref(), Some("chart.png"));
        assert_eq!(
            img.image_url.as_deref(),
            Some("https://example.com/chart.png?v=1")
        );

        // Private GitHub URLs are NOT synthesized with generic Octocat opengraph images.
        assert!(
            synthesize_link_preview("https://github.com/infinity-microsoft/mango/pull/57331")
                .is_none()
        );
    }

    #[test]
    fn parses_block_kit_app_unfurls_and_fields() {
        let msg = serde_json::json!({
            "attachments": [{
                "is_app_unfurl": true,
                "app_unfurl_url": "https://msi.datadoghq.com/monitors/29684901",
                "color": "a30200",
                "footer": "<https://github.com/infinity-microsoft/yolo|infinity-microsoft/yolo>",
                "blocks": [
                    {"type": "header", "text": {"type": "plain_text", "text": "Triggered: Log ingestion surge"}},
                    {"type": "section", "text": {"type": "mrkdwn", "text": "Error rate exceeded 5x baseline"}, "fields": [{"type": "mrkdwn", "text": "*Env:* prod"}]},
                    {"type": "image", "image_url": "https://files.slack.com/files-tmb/T1-F2/graph.png"},
                    {"type": "context", "elements": [{"type": "mrkdwn", "text": "Datadog Monitor #29684901"}]}
                ]
            }]
        });
        let parsed = parse_slack_attachments(&msg);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].url, "https://msi.datadoghq.com/monitors/29684901");
        assert_eq!(
            parsed[0].title.as_deref(),
            Some("Triggered: Log ingestion surge")
        );
        assert_eq!(
            parsed[0].text.as_deref(),
            Some("Error rate exceeded 5x baseline")
        );
        assert_eq!(parsed[0].fields, vec!["Env: prod"]);
        assert_eq!(
            parsed[0].image_url.as_deref(),
            Some("https://files.slack.com/files-tmb/T1-F2/graph.png")
        );
        assert_eq!(parsed[0].footer.as_deref(), Some("infinity-microsoft/yolo"));
    }

    #[test]
    fn parses_opengraph_meta_tags_and_slack_attachments() {
        let html = r#"<html><head>
            <meta property="og:title" content="OpenIDEA &amp; Slack"/>
            <meta property="og:description" content="Rich IDE chat tabs"/>
            <meta property="og:image" content="https://opengraph.githubassets.com/1/dengliu/openidea-slack"/>
            <meta property="og:site_name" content="GitHub"/>
        </head></html>"#;
        let og = parse_opengraph_html("https://github.com/dengliu/openidea-slack", html).unwrap();
        assert_eq!(og.title.as_deref(), Some("OpenIDEA & Slack"));
        assert_eq!(og.text.as_deref(), Some("Rich IDE chat tabs"));
        assert_eq!(
            og.image_url.as_deref(),
            Some("https://opengraph.githubassets.com/1/dengliu/openidea-slack")
        );

        let slack_msg = serde_json::json!({
            "attachments": [{
                "service_name": "GitHub",
                "title": "PR #9450",
                "title_link": "https://github.com/l0ng-ai/openidea/pull/9450",
                "text": "Adds keyed webTabs",
                "color": "24292f",
                "thumb_url": "https://slack-imgs.com/?url=https%3A%2F%2Fexample.com%2Fthumb.png"
            }]
        });
        let parsed = parse_slack_attachments(&slack_msg);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].color.as_deref(), Some("#24292f"));
        assert_eq!(
            parsed[0].thumb_url.as_deref(),
            Some("https://slack-imgs.com/?url=https%3A%2F%2Fexample.com%2Fthumb.png")
        );
    }
}
