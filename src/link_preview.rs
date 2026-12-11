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

/// Hosts pre-declared in `plugin.toml` that can be fetched silently without triggering a `net:ask` dialog.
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
            | "microsoft.ai"
            | "github.com"
            | "opengraph.githubassets.com"
            | "avatars.githubusercontent.com"
            | "github.githubassets.com"
            | "www.youtube.com"
            | "youtube.com"
            | "youtu.be"
            | "i.ytimg.com"
            | "yt3.googleusercontent.com"
    ) || h.ends_with(".slack-edge.com")
        || h.ends_with(".slack-imgs.com")
        || h.ends_with(".microsoft.ai")
        || h.ends_with(".microsoft.com")
}

/// Returns the lowercase hostname of an `https://` URL.
pub fn host_of(url: &str) -> Option<String> {
    url_host(url).map(|h| h.to_ascii_lowercase())
}

/// Extracts Slack's native unfurled link `attachments` and image `files` from a message payload.
pub fn parse_slack_attachments(m: &Value) -> Vec<LinkPreview> {
    let mut out = Vec::new();

    if let Some(atts) = m["attachments"].as_array() {
        for att in atts {
            let url = att["title_link"]
                .as_str()
                .or_else(|| att["from_url"].as_str())
                .or_else(|| att["original_url"].as_str())
                .or_else(|| att["author_link"].as_str())
                .unwrap_or_default()
                .trim();
            let title = clean_opt(att["title"].as_str());
            let text = clean_opt(att["text"].as_str())
                .or_else(|| clean_opt(att["pretext"].as_str()))
                .or_else(|| clean_opt(att["fallback"].as_str()));
            let thumb_url = https_opt(att["thumb_url"].as_str());
            let image_url = https_opt(att["image_url"].as_str());
            let service_icon_url = https_opt(att["service_icon"].as_str())
                .or_else(|| https_opt(att["footer_icon"].as_str()))
                .or_else(|| https_opt(att["author_icon"].as_str()));

            if url.is_empty() && title.is_none() && thumb_url.is_none() && image_url.is_none() {
                continue;
            }
            out.push(LinkPreview {
                url: url.to_owned(),
                title,
                text,
                site_name: clean_opt(att["service_name"].as_str()),
                author_name: clean_opt(att["author_name"].as_str()),
                color: normalize_color(att["color"].as_str()),
                footer: clean_opt(att["footer"].as_str()),
                service_icon_url,
                service_icon_data_url: None,
                thumb_url,
                thumb_data_url: None,
                image_url,
                image_data_url: None,
                is_file: false,
            });
        }
    }

    if let Some(files) = m["files"].as_array() {
        for f in files {
            let mime = f["mimetype"].as_str().unwrap_or_default();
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
            let Some(img) = image_url else {
                continue;
            };
            let url = f["permalink"]
                .as_str()
                .or_else(|| f["url_private"].as_str())
                .unwrap_or(&img)
                .to_owned();
            out.push(LinkPreview {
                url,
                title: clean_opt(f["title"].as_str()).or_else(|| clean_opt(f["name"].as_str())),
                text: None,
                site_name: clean_opt(f["pretty_type"].as_str()),
                author_name: None,
                color: None,
                footer: None,
                service_icon_url: None,
                service_icon_data_url: None,
                thumb_url: None,
                thumb_data_url: None,
                image_url: Some(img),
                image_data_url: None,
                is_file: true,
            });
        }
    }

    out
}

/// Extracts unique `https://` URLs from Slack `mrkdwn` (`<https://...|label>`),
/// Markdown (`[label](https://...)`), or bare URLs in message text.
/// Decodes Slack's HTML-escaped `&amp;` back to `&`.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 8 < bytes.len() {
        if &bytes[i..i + 8] == b"https://" {
            let start = i;
            let mut end = i + 8;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace()
                    || matches!(b, b'<' | b'>' | b'|' | b'"' | b'\'' | b'`' | b')' | b']')
                {
                    break;
                }
                end += 1;
            }
            let raw = text[start..end]
                .trim_end_matches(['.', ',', ';', ':', '!', '?'])
                .replace("&amp;", "&");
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

    // 3. GitHub repository / PR / Issue (`github.com/<owner>/<repo>[/pull/<n>|/issues/<n>]`)
    if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        let segs: Vec<&str> = rest
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if segs.len() >= 2 {
            let owner = segs[0];
            let repo = segs[1];
            let (title, og_path) = if segs.len() >= 4 && segs[2] == "pull" {
                (
                    format!("{owner}/{repo} · Pull Request #{}", segs[3]),
                    format!("{owner}/{repo}/pull/{}", segs[3]),
                )
            } else if segs.len() >= 4 && segs[2] == "issues" {
                (
                    format!("{owner}/{repo} · Issue #{}", segs[3]),
                    format!("{owner}/{repo}/issues/{}", segs[3]),
                )
            } else {
                (format!("{owner}/{repo}"), format!("{owner}/{repo}"))
            };
            return Some(LinkPreview {
                url: trimmed.to_owned(),
                title: Some(title),
                site_name: Some("GitHub".into()),
                color: Some("#24292f".into()),
                footer: Some(format!("{owner}/{repo}")),
                image_url: Some(format!("https://opengraph.githubassets.com/1/{og_path}")),
                ..LinkPreview::default()
            });
        }
    }

    None
}

/// Enriches a link preview by fetching YouTube oEmbed or OpenGraph `<meta property="og:...">`
/// tags from the URL when its host is granted, falling back cleanly to synthesized metadata.
/// Returns `(Option<LinkPreview>, host_allowed)` so the caller can remember approved/denied hosts.
pub fn fetch_link_preview_metadata(url: &str) -> (Option<LinkPreview>, Option<bool>) {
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

fn extract_youtube_id(url: &str) -> Option<String> {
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
        .map(str::to_owned)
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
    fn synthesizes_github_and_youtube_thumbnails() {
        let gh = synthesize_link_preview("https://github.com/l0ng-ai/openidea/pull/9450").unwrap();
        assert_eq!(gh.site_name.as_deref(), Some("GitHub"));
        assert_eq!(
            gh.image_url.as_deref(),
            Some("https://opengraph.githubassets.com/1/l0ng-ai/openidea/pull/9450")
        );

        let yt = synthesize_link_preview("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(yt.site_name.as_deref(), Some("YouTube"));
        assert_eq!(
            yt.thumb_url.as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
        );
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
