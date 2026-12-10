//! Code-centric helpers:
//! - Parsing Slack permalinks (`https://<team>.slack.com/archives/<CH>/p<TS>[?thread_ts=...]`)
//! - Extracting clickable file/line anchors from stack traces and path references
//! - Extracting unified `diff` fenced blocks for OpenIDEA's native Diff Viewer
//! - Building structured prompts for "Investigate in Agent" (`agents.start-task`).
use crate::model::{CodeAnchor, DiffBlock, Message};

/// Parsed Slack permalink target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermalinkTarget {
    pub channel_id: String,
    pub message_ts: String,
    pub thread_ts: Option<String>,
}

/// Parses a Slack message or thread permalink URL into `(channel_id, message_ts, thread_ts)`.
///
/// Examples:
/// - `https://acme.slack.com/archives/C01234567/p1700000000000100`
/// - `https://acme.slack.com/archives/C01234567/p1700000000000200?thread_ts=1700000000.000100&cid=C01234567`
pub fn parse_permalink(url: &str) -> Option<PermalinkTarget> {
    let trimmed = url.trim().trim_matches(|c| c == '<' || c == '>');
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let (host_and_path, query) = match without_scheme.split_once('?') {
        Some((hp, q)) => (hp, Some(q)),
        None => (without_scheme, None),
    };
    let (host, path) = host_and_path.split_once('/')?;
    if !host.ends_with(".slack.com") && host != "slack.com" && host != "app.slack.com" {
        return None;
    }
    let rest = path.strip_prefix("archives/")?;
    let (channel_id, p_ts) = rest.split_once('/')?;
    let p_ts = p_ts.split('/').next().unwrap_or(p_ts);
    if channel_id.is_empty() || !p_ts.starts_with('p') {
        return None;
    }
    let digits = &p_ts[1..];
    if digits.len() < 7 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let split_at = digits.len() - 6;
    let message_ts = format!("{}.{}", &digits[..split_at], &digits[split_at..]);

    let thread_ts = query.and_then(|q| {
        q.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            if k == "thread_ts" && !v.is_empty() {
                Some(v.to_owned())
            } else {
                None
            }
        })
    });

    Some(PermalinkTarget {
        channel_id: channel_id.to_owned(),
        message_ts,
        thread_ts,
    })
}

/// Builds a canonical Slack web permalink for a message (or thread reply).
pub fn build_permalink(
    team_url: &str,
    channel_id: &str,
    ts: &str,
    thread_ts: Option<&str>,
) -> Option<String> {
    let base = team_url.trim_end_matches('/');
    if base.is_empty() || channel_id.is_empty() || ts.is_empty() {
        return None;
    }
    let digits: String = ts.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 7 {
        return None;
    }
    let mut url = format!("{base}/archives/{channel_id}/p{digits}");
    if let Some(root) = thread_ts
        && root != ts
    {
        url.push_str(&format!("?thread_ts={root}&cid={channel_id}"));
    }
    Some(url)
}

/// Extracts clickable file:line anchors from message text, supporting:
/// - `path/to/file.rs:42` and `path/to/file.ts:42:10`
/// - Python tracebacks: `File "src/app.py", line 88`
/// - Java / Kotlin stack traces: `at com.acme.OrderService.pay(OrderService.java:142)`
pub fn extract_code_anchors(text: &str) -> Vec<CodeAnchor> {
    let mut anchors = Vec::new();
    let mut seen = std::collections::BTreeSet::new();

    for line in text.lines() {
        // 1. Python traceback: File "path/file.py", line 88
        if let Some(pos) = line.find("File \"") {
            let rest = &line[pos + 6..];
            if let Some((path, after_path)) = rest.split_once("\", line ") {
                let digits: String = after_path
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(line_no) = digits.parse::<u32>()
                    && line_no > 0
                    && is_plausible_code_path(path)
                {
                    push_anchor(&mut anchors, &mut seen, path.to_owned(), line_no, None);
                }
            }
        }

        // 2. Java/Kotlin stack trace: (OrderService.java:142)
        if let Some(open) = line.find('(')
            && let Some(close_rel) = line[open + 1..].find(')')
        {
            let inside = &line[open + 1..open + 1 + close_rel];
            if let Some((file, line_str)) = inside.rsplit_once(':')
                && let Ok(line_no) = line_str.parse::<u32>()
                && line_no > 0
                && is_plausible_code_path(file)
            {
                push_anchor(&mut anchors, &mut seen, file.to_owned(), line_no, None);
            }
        }

        // 3. Generic whitespace/punctuation delimited `path/to/file.ext:line[:col]`.
        for raw_token in line.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'
                )
        }) {
            let token = raw_token.trim_matches(|c: char| matches!(c, ':' | '.' | '!'));
            if token.is_empty() || token.starts_with("http://") || token.starts_with("https://") {
                continue;
            }
            if let Some((path, line_no, col)) = parse_path_line_col(token) {
                push_anchor(&mut anchors, &mut seen, path, line_no, col);
            }
        }
    }

    anchors
}

fn push_anchor(
    out: &mut Vec<CodeAnchor>,
    seen: &mut std::collections::BTreeSet<(String, u32, Option<u32>)>,
    path: String,
    line: u32,
    column: Option<u32>,
) {
    if out.len() >= 12 {
        return;
    }
    let key = (path.clone(), line, column);
    if !seen.insert(key) {
        return;
    }
    let label = match column {
        Some(c) => format!("{path}:{line}:{c}"),
        None => format!("{path}:{line}"),
    };
    out.push(CodeAnchor {
        label,
        path,
        line,
        column,
    });
}

fn parse_path_line_col(token: &str) -> Option<(String, u32, Option<u32>)> {
    let parts: Vec<&str> = token.rsplitn(3, ':').collect();
    match parts.as_slice() {
        [col_s, line_s, path]
            if !path.is_empty()
                && col_s.bytes().all(|b| b.is_ascii_digit())
                && line_s.bytes().all(|b| b.is_ascii_digit())
                && !col_s.is_empty()
                && !line_s.is_empty() =>
        {
            let line = line_s.parse::<u32>().ok()?;
            let col = col_s.parse::<u32>().ok()?;
            if line > 0 && is_plausible_code_path(path) {
                return Some(((*path).to_owned(), line, Some(col)));
            }
        }
        [line_s, path]
            if !path.is_empty()
                && line_s.bytes().all(|b| b.is_ascii_digit())
                && !line_s.is_empty() =>
        {
            let line = line_s.parse::<u32>().ok()?;
            if line > 0 && is_plausible_code_path(path) {
                return Some(((*path).to_owned(), line, None));
            }
        }
        [last, middle, first] if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) => {
            let combined = format!("{first}:{middle}");
            let line = last.parse::<u32>().ok()?;
            if line > 0 && is_plausible_code_path(&combined) {
                return Some((combined, line, None));
            }
        }
        _ => {}
    }
    None
}

fn is_plausible_code_path(path: &str) -> bool {
    if path.len() < 3 || path.len() > 240 || path.contains("://") || path.starts_with("http") {
        return false;
    }
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((_, ext)) = file.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "java"
            | "kt"
            | "kts"
            | "go"
            | "py"
            | "rb"
            | "php"
            | "cs"
            | "cpp"
            | "cc"
            | "c"
            | "h"
            | "hpp"
            | "swift"
            | "scala"
            | "sql"
            | "yaml"
            | "yml"
            | "toml"
            | "json"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "sh"
            | "md"
            | "mdx"
            | "proto"
            | "tf"
            | "gradle"
            | "wit"
    )
}

/// Extracts unified diff blocks fenced with ` ```diff ... ``` ` into before/after
/// texts suitable for `host::open_diff`.
pub fn extract_diff_blocks(text: &str) -> Vec<DiffBlock> {
    let mut blocks = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == "```diff" || trimmed == "```patch" {
            let mut body = Vec::new();
            for next in lines.by_ref() {
                if next.trim().starts_with("```") {
                    break;
                }
                body.push(next);
            }
            if let Some(block) = parse_unified_diff(&body) {
                blocks.push(block);
            }
        }
    }
    blocks
}

fn parse_unified_diff(lines: &[&str]) -> Option<DiffBlock> {
    let mut file_name: Option<String> = None;
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut has_change = false;

    for &line in lines {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let cleaned = rest.trim().trim_start_matches("b/");
            if cleaned != "/dev/null" && !cleaned.is_empty() {
                file_name = Some(cleaned.to_owned());
            }
            continue;
        }
        if line.starts_with("--- ")
            || line.starts_with("diff --git")
            || line.starts_with("index ")
            || line.starts_with("@@")
        {
            continue;
        }
        if let Some(removed) = line.strip_prefix('-') {
            left.push(removed);
            has_change = true;
        } else if let Some(added) = line.strip_prefix('+') {
            right.push(added);
            has_change = true;
        } else if let Some(ctx) = line.strip_prefix(' ') {
            left.push(ctx);
            right.push(ctx);
        } else {
            left.push(line);
            right.push(line);
        }
    }

    if !has_change {
        return None;
    }
    let title = match &file_name {
        Some(f) => format!("Slack Diff: {f}"),
        None => "Slack Proposed Diff".to_owned(),
    };
    Some(DiffBlock {
        title,
        file_name,
        left: left.join("\n"),
        right: right.join("\n"),
    })
}

/// Composes a focused, structured prompt for `host::start_agent_task` from a Slack
/// conversation or thread so the user can review and submit it in OpenIDEA's Agents window.
pub fn build_agent_investigation_prompt(
    channel_name: &str,
    thread_ts: Option<&str>,
    messages: &[Message],
) -> String {
    let mut out = String::new();
    match thread_ts {
        Some(ts) => out.push_str(&format!(
            "Investigate this Slack thread from {channel_name} (thread {ts}) and propose a fix or root-cause analysis.\n\n"
        )),
        None => out.push_str(&format!(
            "Investigate this Slack discussion from {channel_name} and propose next steps.\n\n"
        )),
    }

    let mut unique_anchors = Vec::new();
    for msg in messages {
        for anchor in &msg.code_anchors {
            if !unique_anchors.contains(&anchor.label) {
                unique_anchors.push(anchor.label.clone());
            }
        }
    }
    if !unique_anchors.is_empty() {
        out.push_str("Referenced code locations:\n");
        for a in unique_anchors.iter().take(12) {
            out.push_str(&format!("- `{a}`\n"));
        }
        out.push('\n');
    }

    out.push_str("Slack transcript:\n");
    let start = messages.len().saturating_sub(25);
    for msg in &messages[start..] {
        let body = msg.text.trim();
        if body.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "- **{}** ({}): {}\n",
            msg.author_name, msg.ts, body
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_channel_and_thread_permalinks() {
        let p1 =
            parse_permalink("https://acme.slack.com/archives/C01234567/p1700000000000100").unwrap();
        assert_eq!(p1.channel_id, "C01234567");
        assert_eq!(p1.message_ts, "1700000000.000100");
        assert_eq!(p1.thread_ts, None);

        let p2 = parse_permalink(
            "<https://acme.slack.com/archives/C01234567/p1700000000000200?thread_ts=1700000000.000100&cid=C01234567>",
        )
        .unwrap();
        assert_eq!(p2.channel_id, "C01234567");
        assert_eq!(p2.message_ts, "1700000000.000200");
        assert_eq!(p2.thread_ts.as_deref(), Some("1700000000.000100"));

        assert!(parse_permalink("https://example.com/archives/C1/p1700000000000100").is_none());
        assert!(parse_permalink("not a url").is_none());
    }

    #[test]
    fn extracts_code_anchors_from_multi_language_stack_traces() {
        let text = concat!(
            "Hit a panic at `src/orders/checkout.rs:91:14`.\n",
            "Java side: at com.acme.OrderService.pay(OrderService.java:142)\n",
            "Python worker: File \"workers/billing.py\", line 88, in charge\n",
            "Ignore URL https://slack.com/foo.rs:12\n",
        );
        let anchors = extract_code_anchors(text);
        let labels: Vec<&str> = anchors.iter().map(|a| a.label.as_str()).collect();
        assert!(
            labels.contains(&"src/orders/checkout.rs:91:14"),
            "{labels:?}"
        );
        assert!(labels.contains(&"OrderService.java:142"), "{labels:?}");
        assert!(labels.contains(&"workers/billing.py:88"), "{labels:?}");
        assert!(!labels.iter().any(|l| l.contains("https://")), "{labels:?}");
    }

    #[test]
    fn extracts_unified_diff_blocks_into_before_and_after() {
        let msg = "Try this patch:\n```diff\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn pay(x: i32) -> i32 {\n-    x / 0\n+    x.max(1)\n }\n```\n";
        let diffs = extract_diff_blocks(msg);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].file_name.as_deref(), Some("src/lib.rs"));
        assert!(diffs[0].left.contains("x / 0"));
        assert!(diffs[0].right.contains("x.max(1)"));
    }
}
