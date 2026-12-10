//! Slack Web API + OAuth v2 + Socket Mode client running over OpenIDEA's
//! capability-gated `host::fetch`.
//!
//! Secrets are NEVER read into plugin memory: requests use `{{secret:slack_user_token}}`
//! and `{{secret:slack_app_token}}` headers, which OpenIDEA's host expands from
//! the desktop keychain on egress.
use crate::code_links::{build_permalink, extract_code_anchors, extract_diff_blocks};
use crate::model::{Conversation, ConversationKind, Message, Reaction, UserProfile, WorkspaceInfo};
use openidea_plugin::{Error, HttpRequest, host};
use serde_json::Value;
use std::collections::BTreeMap;

pub const SECRET_USER_TOKEN: &str = "slack_user_token";
pub const SECRET_APP_TOKEN: &str = "slack_app_token";
pub const SECRET_OAUTH_CLIENT_SECRET: &str = "slack_oauth_client_secret";

const API_BASE: &str = "https://slack.com/api";

/// Parsed error returned by Slack Web API, preserving `Retry-After` seconds on HTTP 429.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlackApiError {
    RateLimited { retry_after_sec: u32 },
    Api(String),
    Transport(String),
}

impl SlackApiError {
    pub fn message(&self) -> String {
        match self {
            Self::RateLimited { retry_after_sec } => {
                format!("Slack rate limit hit; backing off for {retry_after_sec}s")
            }
            Self::Api(code) => format!("Slack API error: {code}"),
            Self::Transport(msg) => msg.clone(),
        }
    }
}

fn auth_header(secret_name: &str) -> (String, String) {
    (
        "Authorization".into(),
        format!("Bearer {{{{secret:{secret_name}}}}}"),
    )
}

fn post_json(method: &str, secret_name: &str, body: &Value) -> Result<Value, SlackApiError> {
    let payload = serde_json::to_vec(body).map_err(|e| SlackApiError::Transport(e.to_string()))?;
    let req = HttpRequest {
        method: "POST".into(),
        url: format!("{API_BASE}/{method}"),
        headers: vec![
            auth_header(secret_name),
            (
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            ),
        ],
        body: Some(payload),
        timeout_ms: Some(15_000),
    };
    execute_slack_request(req)
}

fn get_query(
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
) -> Result<Value, SlackApiError> {
    let mut url = format!("{API_BASE}/{method}");
    if !params.is_empty() {
        url.push('?');
        for (idx, (k, v)) in params.iter().enumerate() {
            if idx > 0 {
                url.push('&');
            }
            url.push_str(&url_encode(k));
            url.push('=');
            url.push_str(&url_encode(v));
        }
    }
    let req = HttpRequest {
        method: "GET".into(),
        url,
        headers: vec![auth_header(secret_name)],
        body: None,
        timeout_ms: Some(15_000),
    };
    execute_slack_request(req)
}

fn execute_slack_request(req: HttpRequest) -> Result<Value, SlackApiError> {
    let resp = host::fetch(&req).map_err(|e| SlackApiError::Transport(format_error(&e)))?;
    if resp.status == 429 {
        let retry = resp
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse::<u32>().ok())
            .unwrap_or(15)
            .clamp(1, 300);
        return Err(SlackApiError::RateLimited {
            retry_after_sec: retry,
        });
    }
    if resp.status >= 400 {
        return Err(SlackApiError::Transport(format!("HTTP {}", resp.status)));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| SlackApiError::Transport(format!("Invalid Slack JSON: {e}")))?;
    if json.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = json
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown_error");
        return Err(SlackApiError::Api(err.to_owned()));
    }
    Ok(json)
}

fn format_error(err: &Error) -> String {
    match err {
        Error::Denied(cap) => format!("Missing capability: {cap}"),
        Error::Invalid(m) | Error::NotFound(m) | Error::Failed(m) => m.clone(),
        Error::Cancelled => "Request cancelled".into(),
        Error::Stale => "Stale state".into(),
    }
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Calls `auth.test` to validate the user token and obtain workspace/user identity.
pub fn auth_test() -> Result<WorkspaceInfo, SlackApiError> {
    let v = post_json("auth.test", SECRET_USER_TOKEN, &serde_json::json!({}))?;
    Ok(WorkspaceInfo {
        team_id: v["team_id"].as_str().unwrap_or_default().to_owned(),
        team_name: v["team"].as_str().unwrap_or("Slack").to_owned(),
        team_url: v["url"].as_str().unwrap_or("https://slack.com/").to_owned(),
        user_id: v["user_id"].as_str().unwrap_or_default().to_owned(),
        user_name: v["user"].as_str().unwrap_or("me").to_owned(),
    })
}

/// Lists public/private channels, 1:1 DMs, and group DMs (`conversations.list`).
pub fn list_conversations(
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<Conversation>, SlackApiError> {
    let v = get_query(
        "conversations.list",
        SECRET_USER_TOKEN,
        &[
            ("types", "public_channel,private_channel,im,mpim"),
            ("exclude_archived", "true"),
            ("limit", "200"),
        ],
    )?;
    let channels = v["channels"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(channels.len());
    for ch in channels {
        let id = match ch["id"].as_str() {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => continue,
        };
        let is_im = ch["is_im"].as_bool().unwrap_or(false);
        let is_mpim = ch["is_mpim"].as_bool().unwrap_or(false);
        let is_private = ch["is_private"].as_bool().unwrap_or(false);
        let kind = if is_im {
            ConversationKind::Dm
        } else if is_mpim {
            ConversationKind::GroupDm
        } else if is_private {
            ConversationKind::PrivateChannel
        } else {
            ConversationKind::Channel
        };
        let peer_user_id = ch["user"].as_str().map(str::to_owned);
        let (name, online) = if kind == ConversationKind::Dm {
            if let Some(uid) = &peer_user_id
                && let Some(u) = users.get(uid)
            {
                (format!("@{}", u.display_name), u.online)
            } else {
                (
                    peer_user_id
                        .as_deref()
                        .map(|u| format!("@{u}"))
                        .unwrap_or_else(|| id.clone()),
                    false,
                )
            }
        } else {
            let raw = ch["name"].as_str().unwrap_or(&id);
            let label = if kind == ConversationKind::GroupDm {
                raw.trim_start_matches("mpdm-").replace("--", ", ")
            } else {
                format!("#{raw}")
            };
            (label, false)
        };
        let topic = ch["topic"]["value"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let purpose = ch["purpose"]["value"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let unread_count = ch["unread_count_display"]
            .as_u64()
            .or_else(|| ch["unread_count"].as_u64())
            .unwrap_or(0) as u32;
        let last_read_ts = ch["last_read"].as_str().map(str::to_owned);
        let member_count = ch["num_members"].as_u64().map(|n| n as u32);
        out.push(Conversation {
            id,
            kind,
            name,
            topic,
            purpose,
            peer_user_id,
            online,
            unread_count,
            mention_count: 0,
            last_read_ts,
            latest_ts: ch["latest"]["ts"].as_str().map(str::to_owned),
            latest_preview: ch["latest"]["text"].as_str().map(str::to_owned),
            is_repo_channel: false,
            is_pinned: false,
            is_muted: false,
            member_count,
        });
    }
    Ok(out)
}

/// Fetches workspace users (`users.list`) for author display names & DM resolution.
pub fn list_users() -> Result<BTreeMap<String, UserProfile>, SlackApiError> {
    let v = get_query("users.list", SECRET_USER_TOKEN, &[("limit", "200")])?;
    let members = v["members"].as_array().cloned().unwrap_or_default();
    let mut map = BTreeMap::new();
    for m in members {
        let Some(id) = m["id"].as_str() else { continue };
        let username = m["name"].as_str().unwrap_or(id).to_owned();
        let display = m["profile"]["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| m["profile"]["real_name"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| m["real_name"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(&username)
            .to_owned();
        map.insert(
            id.to_owned(),
            UserProfile {
                id: id.to_owned(),
                username,
                display_name: display,
                title: m["profile"]["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                online: m["presence"].as_str() == Some("active"),
                is_bot: m["is_bot"].as_bool().unwrap_or(false),
            },
        );
    }
    Ok(map)
}

/// Fetches recent messages of a channel or DM (`conversations.history`).
pub fn fetch_history(
    channel_id: &str,
    limit: u32,
    oldest: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    let limit_str = limit.clamp(1, 200).to_string();
    let mut params = vec![("channel", channel_id), ("limit", limit_str.as_str())];
    if let Some(o) = oldest {
        params.push(("oldest", o));
    }
    let v = get_query("conversations.history", SECRET_USER_TOKEN, &params)?;
    let mut msgs = parse_messages(channel_id, &v["messages"], users, current_user_id, team_url);
    msgs.sort_by(|a, b| a.ts.cmp(&b.ts));
    Ok(msgs)
}

/// Fetches a thread's parent message and replies (`conversations.replies`).
pub fn fetch_replies(
    channel_id: &str,
    thread_ts: &str,
    limit: u32,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    let limit_str = limit.clamp(1, 200).to_string();
    let v = get_query(
        "conversations.replies",
        SECRET_USER_TOKEN,
        &[
            ("channel", channel_id),
            ("ts", thread_ts),
            ("limit", limit_str.as_str()),
        ],
    )?;
    let mut msgs = parse_messages(channel_id, &v["messages"], users, current_user_id, team_url);
    msgs.sort_by(|a, b| a.ts.cmp(&b.ts));
    Ok(msgs)
}

/// Posts a message to a channel, DM, or thread (`chat.postMessage`).
pub fn post_message(
    channel_id: &str,
    text: &str,
    thread_ts: Option<&str>,
    reply_broadcast: bool,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Message, SlackApiError> {
    let mut body = serde_json::json!({
        "channel": channel_id,
        "text": text,
    });
    if let Some(ts) = thread_ts {
        body["thread_ts"] = Value::String(ts.to_owned());
        if reply_broadcast {
            body["reply_broadcast"] = Value::Bool(true);
        }
    }
    let v = post_json("chat.postMessage", SECRET_USER_TOKEN, &body)?;
    if let Some(msg_val) = v.get("message")
        && msg_val.is_object()
    {
        return Ok(parse_one_message(
            channel_id,
            msg_val,
            users,
            current_user_id,
            team_url,
        ));
    }
    let ts = v["ts"].as_str().unwrap_or("0.000000").to_owned();
    let author_name = users
        .get(current_user_id)
        .map(|u| u.display_name.clone())
        .unwrap_or_else(|| "You".into());
    Ok(Message {
        permalink: build_permalink(team_url, channel_id, &ts, thread_ts),
        ts,
        channel_id: channel_id.to_owned(),
        thread_ts: thread_ts.map(str::to_owned),
        user_id: current_user_id.to_owned(),
        author_name,
        code_anchors: extract_code_anchors(text),
        diff_blocks: extract_diff_blocks(text),
        text: text.to_owned(),
        reply_count: 0,
        latest_reply_ts: None,
        reactions: Vec::new(),
        mentions_me: false,
    })
}

/// Marks a channel/DM read cursor (`conversations.mark`).
pub fn mark_read(channel_id: &str, ts: &str) -> Result<(), SlackApiError> {
    let _ = post_json(
        "conversations.mark",
        SECRET_USER_TOKEN,
        &serde_json::json!({ "channel": channel_id, "ts": ts }),
    )?;
    Ok(())
}

/// Adds or removes an emoji reaction (`reactions.add` / `reactions.remove`).
pub fn toggle_reaction(
    channel_id: &str,
    ts: &str,
    name: &str,
    add: bool,
) -> Result<(), SlackApiError> {
    let method = if add {
        "reactions.add"
    } else {
        "reactions.remove"
    };
    let _ = post_json(
        method,
        SECRET_USER_TOKEN,
        &serde_json::json!({ "channel": channel_id, "timestamp": ts, "name": name }),
    )?;
    Ok(())
}

/// Searches Slack messages (`search.messages`).
pub fn search_messages(
    query: &str,
    limit: u32,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    let count = limit.clamp(1, 100).to_string();
    let v = get_query(
        "search.messages",
        SECRET_USER_TOKEN,
        &[("query", query), ("count", count.as_str())],
    )?;
    let matches = v["messages"]["matches"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(matches.len());
    for m in matches {
        let ch_id = m["channel"]["id"].as_str().unwrap_or_default();
        let mut msg = parse_one_message(ch_id, &m, users, current_user_id, team_url);
        if let Some(p) = m["permalink"].as_str() {
            msg.permalink = Some(p.to_owned());
        }
        out.push(msg);
    }
    Ok(out)
}

/// Requests a dynamic Socket Mode `wss://` URL via `apps.connections.open` using `slack_app_token`.
pub fn open_socket_connection() -> Result<String, SlackApiError> {
    let v = post_json(
        "apps.connections.open",
        SECRET_APP_TOKEN,
        &serde_json::json!({}),
    )?;
    v["url"]
        .as_str()
        .filter(|u| u.starts_with("wss://"))
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("missing_wss_url".into()))
}

/// Exchanges an OAuth v2 authorization code for a user/bot access token (`oauth.v2.access`).
pub fn exchange_oauth_code(
    client_id: &str,
    code: &str,
    redirect_uri: &str,
) -> Result<String, SlackApiError> {
    let body = format!(
        "client_id={}&client_secret={{{{secret:{SECRET_OAUTH_CLIENT_SECRET}}}}}&code={}&redirect_uri={}",
        url_encode(client_id),
        url_encode(code),
        url_encode(redirect_uri),
    );
    let req = HttpRequest {
        method: "POST".into(),
        url: format!("{API_BASE}/oauth.v2.access"),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(body.into_bytes()),
        timeout_ms: Some(15_000),
    };
    let v = execute_slack_request(req)?;
    v["authed_user"]["access_token"]
        .as_str()
        .or_else(|| v["access_token"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("missing_access_token".into()))
}

pub fn parse_messages(
    channel_id: &str,
    arr: &Value,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Vec<Message> {
    arr.as_array()
        .map(|items| {
            items
                .iter()
                .map(|m| parse_one_message(channel_id, m, users, current_user_id, team_url))
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_one_message(
    channel_id: &str,
    m: &Value,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Message {
    let ts = m["ts"].as_str().unwrap_or_default().to_owned();
    let thread_ts = m["thread_ts"].as_str().map(str::to_owned);
    let user_id = m["user"]
        .as_str()
        .or_else(|| m["bot_id"].as_str())
        .unwrap_or("unknown")
        .to_owned();
    let author_name = users
        .get(&user_id)
        .map(|u| u.display_name.clone())
        .or_else(|| m["username"].as_str().map(str::to_owned))
        .unwrap_or_else(|| user_id.clone());
    let text = m["text"].as_str().unwrap_or_default().to_owned();
    let reply_count = m["reply_count"].as_u64().unwrap_or(0) as u32;
    let latest_reply_ts = m["latest_reply"].as_str().map(str::to_owned);
    let reactions = m["reactions"]
        .as_array()
        .map(|rs| {
            rs.iter()
                .filter_map(|r| {
                    let name = r["name"].as_str()?.to_owned();
                    let count = r["count"].as_u64().unwrap_or(1) as u32;
                    let reacted_by_me = r["users"]
                        .as_array()
                        .is_some_and(|us| us.iter().any(|u| u.as_str() == Some(current_user_id)));
                    Some(Reaction {
                        name,
                        count,
                        reacted_by_me,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mentions_me = (!current_user_id.is_empty()
        && text.contains(&format!("<@{current_user_id}>")))
        || text.contains("<!here>")
        || text.contains("<!channel>");
    let permalink = build_permalink(team_url, channel_id, &ts, thread_ts.as_deref());
    let code_anchors = extract_code_anchors(&text);
    let diff_blocks = extract_diff_blocks(&text);
    Message {
        ts,
        channel_id: channel_id.to_owned(),
        thread_ts,
        user_id,
        author_name,
        text,
        reply_count,
        latest_reply_ts,
        reactions,
        mentions_me,
        code_anchors,
        diff_blocks,
        permalink,
    }
}
