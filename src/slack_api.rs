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
use std::cell::Cell;
use std::collections::BTreeMap;

pub const SECRET_USER_TOKEN: &str = "slack_user_token";
pub const SECRET_DESKTOP_TOKEN: &str = "slack_desktop_token";
pub const SECRET_DESKTOP_ORG_TOKEN: &str = "slack_desktop_org_token";
pub const SECRET_REFRESH_TOKEN: &str = "slack_refresh_token";
pub const SECRET_COOKIE_D: &str = "slack_cookie_d";
pub const SECRET_APP_TOKEN: &str = "slack_app_token";
pub const SECRET_OAUTH_CLIENT_SECRET: &str = "slack_oauth_client_secret";

const DEFAULT_API_BASE: &str = "https://slack.com/api";

thread_local! {
    /// When `true` (set only after `rtm.connect` verifies `slack_desktop_token` + `slack_cookie_d`),
    /// standard Web API calls route through the verified desktop `xoxc-` session first (bypassing
    /// 3rd-party OAuth Tier-1 throttling) with automatic transparent failover to OAuth `xoxp-`.
    static DESKTOP_API_PREFERRED: Cell<bool> = const { Cell::new(false) };
}

pub fn set_desktop_api_preferred(enabled: bool) {
    DESKTOP_API_PREFERRED.with(|flag| flag.set(enabled));
}

pub fn is_desktop_api_preferred() -> bool {
    DESKTOP_API_PREFERRED.with(|flag| flag.get())
}

fn uses_cookie_for_secret(secret_name: &str) -> bool {
    if !host::secret_is_set(SECRET_COOKIE_D) {
        return false;
    }
    if secret_name == SECRET_DESKTOP_TOKEN || secret_name == SECRET_DESKTOP_ORG_TOKEN {
        return true;
    }
    // Preserve legacy single-credential `xoxc-` mode (where `slack_user_token` itself holds `xoxc-`),
    // while keeping dual-credential OAuth (`slack_user_token` = `xoxp-`) completely cookie-free!
    secret_name == SECRET_USER_TOKEN && !host::secret_is_set(SECRET_DESKTOP_TOKEN)
}

fn should_prefer_desktop_for(secret_name: &str) -> bool {
    secret_name == SECRET_USER_TOKEN
        && is_desktop_api_preferred()
        && host::secret_is_set(SECRET_DESKTOP_TOKEN)
        && host::secret_is_set(SECRET_COOKIE_D)
}

/// Normalizes a Slack Enterprise Grid or custom workspace host (e.g.
/// `https://microsoft-ai.enterprise.slack.com/` → `microsoft-ai.enterprise.slack.com`).
pub fn normalize_workspace_host(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let host = trimmed
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if host.is_empty()
        || !host.contains('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
    {
        return None;
    }
    Some(host)
}

/// Normalizes a pasted Slack `d` session cookie (`xoxd-...`), stripping any
/// leading `d=` or quotes and percent-encoding raw `/`, `+`, `=` if unencoded.
pub fn normalize_cookie_d(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if let Some(rest) = s.strip_prefix("d=") {
        s = rest.trim().trim_matches('"').trim_matches('\'');
    }
    if let Some(semi) = s.find(';') {
        s = s[..semi].trim();
    }
    if s.contains('%') {
        s.to_owned()
    } else {
        s.replace('+', "%2B")
            .replace('/', "%2F")
            .replace('=', "%3D")
    }
}

fn api_base(workspace_host: Option<&str>, secret_name: &str) -> String {
    // Only browser/desktop `xoxc-` + `d` cookie auth needs the Enterprise Grid subdomain;
    // standard OAuth tokens (`xoxp-` / `xoxe.xoxp-` / `xoxb-`) always work on `https://slack.com/api`.
    if uses_cookie_for_secret(secret_name)
        && let Some(h) = workspace_host.and_then(normalize_workspace_host)
    {
        return format!("https://{h}/api");
    }
    DEFAULT_API_BASE.to_owned()
}

/// Parsed error returned by Slack Web API, preserving `Retry-After` seconds on HTTP 429.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlackApiError {
    RateLimited { retry_after_sec: u32 },
    Api(String),
    Transport(String),
}

impl SlackApiError {
    pub fn api_code(&self) -> Option<&str> {
        match self {
            Self::Api(raw) => raw.split([' ', '(']).next(),
            _ => None,
        }
    }

    pub fn is_auth_expired(&self) -> bool {
        matches!(
            self.api_code(),
            Some(
                "token_expired"
                    | "invalid_auth"
                    | "token_revoked"
                    | "account_inactive"
                    | "not_authed"
            )
        )
    }

    pub fn should_fallback_from_desktop(&self) -> bool {
        self.is_auth_expired()
            || matches!(
                self.api_code(),
                Some(
                    "not_allowed_token_type"
                        | "missing_scope"
                        | "enterprise_is_restricted"
                        | "team_is_restricted"
                )
            )
    }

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

fn build_headers(secret_name: &str, content_type: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![(
        "Authorization".into(),
        format!("Bearer {{{{secret:{secret_name}}}}}"),
    )];
    if uses_cookie_for_secret(secret_name) {
        headers.push((
            "Cookie".into(),
            format!("d={{{{secret:{SECRET_COOKIE_D}}}}}"),
        ));
        headers.push(("Origin".into(), "https://app.slack.com".into()));
    }
    if let Some(ct) = content_type {
        headers.push(("Content-Type".into(), ct.to_owned()));
    }
    headers
}

fn encode_form(params: &[(&str, &str)]) -> Vec<u8> {
    let mut out = String::new();
    for (idx, (k, v)) in params.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        out.push_str(&url_encode(k));
        out.push('=');
        out.push_str(&url_encode(v));
    }
    out.into_bytes()
}

fn post_form_with_secret_timeout(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
    timeout_ms: u32,
) -> Result<Value, SlackApiError> {
    let body = encode_form(params);
    execute_with_fallback(workspace_host, secret_name, |base| HttpRequest {
        method: "POST".into(),
        url: format!("{base}/{method}"),
        headers: build_headers(secret_name, Some("application/x-www-form-urlencoded")),
        body: Some(body.clone()),
        timeout_ms: Some(timeout_ms),
    })
}

fn post_form_with_secret(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
) -> Result<Value, SlackApiError> {
    post_form_with_secret_timeout(workspace_host, method, secret_name, params, 15_000)
}

fn post_form(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
) -> Result<Value, SlackApiError> {
    if should_prefer_desktop_for(secret_name) {
        match post_form_with_secret(workspace_host, method, SECRET_DESKTOP_TOKEN, params) {
            Ok(v) => return Ok(v),
            Err(err)
                if err.should_fallback_from_desktop() && host::secret_is_set(SECRET_USER_TOKEN) =>
            {
                if err.is_auth_expired() {
                    set_desktop_api_preferred(false);
                }
            }
            Err(err) => return Err(err),
        }
    }
    post_form_with_secret(workspace_host, method, secret_name, params)
}

fn post_json_with_secret(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    body: &Value,
) -> Result<Value, SlackApiError> {
    // Enterprise Grid xoxc- sessions are most compatible with form-encoded POSTs.
    if uses_cookie_for_secret(secret_name) {
        let mut owned: Vec<(String, String)> = Vec::new();
        if let Some(map) = body.as_object() {
            for (k, v) in map {
                let s = match v {
                    Value::String(st) => st.clone(),
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) => n.to_string(),
                    other => other.to_string(),
                };
                owned.push((k.clone(), s));
            }
        }
        let pairs: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        return post_form_with_secret(workspace_host, method, secret_name, &pairs);
    }
    let payload = serde_json::to_vec(body).map_err(|e| SlackApiError::Transport(e.to_string()))?;
    execute_with_fallback(workspace_host, secret_name, |base| HttpRequest {
        method: "POST".into(),
        url: format!("{base}/{method}"),
        headers: build_headers(secret_name, Some("application/json; charset=utf-8")),
        body: Some(payload.clone()),
        timeout_ms: Some(15_000),
    })
}

fn post_json(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    body: &Value,
) -> Result<Value, SlackApiError> {
    if should_prefer_desktop_for(secret_name) {
        match post_json_with_secret(workspace_host, method, SECRET_DESKTOP_TOKEN, body) {
            Ok(v) => return Ok(v),
            Err(err)
                if err.should_fallback_from_desktop() && host::secret_is_set(SECRET_USER_TOKEN) =>
            {
                if err.is_auth_expired() {
                    set_desktop_api_preferred(false);
                }
            }
            Err(err) => return Err(err),
        }
    }
    post_json_with_secret(workspace_host, method, secret_name, body)
}

fn get_query_with_secret_timeout(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
    timeout_ms: u32,
) -> Result<Value, SlackApiError> {
    let query = String::from_utf8(encode_form(params)).unwrap_or_default();
    execute_with_fallback(workspace_host, secret_name, |base| {
        let url = if query.is_empty() {
            format!("{base}/{method}")
        } else {
            format!("{base}/{method}?{query}")
        };
        HttpRequest {
            method: "GET".into(),
            url,
            headers: build_headers(secret_name, None),
            body: None,
            timeout_ms: Some(timeout_ms),
        }
    })
}

fn get_query_with_secret(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
) -> Result<Value, SlackApiError> {
    get_query_with_secret_timeout(workspace_host, method, secret_name, params, 15_000)
}

fn get_query_timeout(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
    timeout_ms: u32,
) -> Result<Value, SlackApiError> {
    if should_prefer_desktop_for(secret_name) {
        match get_query_with_secret_timeout(
            workspace_host,
            method,
            SECRET_DESKTOP_TOKEN,
            params,
            timeout_ms,
        ) {
            Ok(v) => return Ok(v),
            Err(err)
                if err.should_fallback_from_desktop() && host::secret_is_set(SECRET_USER_TOKEN) =>
            {
                if err.is_auth_expired() {
                    set_desktop_api_preferred(false);
                }
            }
            Err(err) => return Err(err),
        }
    }
    get_query_with_secret_timeout(workspace_host, method, secret_name, params, timeout_ms)
}

fn get_query(
    workspace_host: Option<&str>,
    method: &str,
    secret_name: &str,
    params: &[(&str, &str)],
) -> Result<Value, SlackApiError> {
    if should_prefer_desktop_for(secret_name) {
        match get_query_with_secret(workspace_host, method, SECRET_DESKTOP_TOKEN, params) {
            Ok(v) => return Ok(v),
            Err(err)
                if err.should_fallback_from_desktop() && host::secret_is_set(SECRET_USER_TOKEN) =>
            {
                if err.is_auth_expired() {
                    set_desktop_api_preferred(false);
                }
            }
            Err(err) => return Err(err),
        }
    }
    get_query_with_secret(workspace_host, method, secret_name, params)
}

fn execute_with_fallback(
    workspace_host: Option<&str>,
    secret_name: &str,
    build_req: impl Fn(&str) -> HttpRequest,
) -> Result<Value, SlackApiError> {
    let primary = api_base(workspace_host, secret_name);
    let req = build_req(&primary);
    match host::fetch(&req) {
        Ok(resp) => parse_slack_response(resp),
        Err(Error::Denied(_)) if primary != DEFAULT_API_BASE => {
            // Fall back to slack.com if the user hasn't approved `net:setting:workspaceHost` yet.
            let fallback_req = build_req(DEFAULT_API_BASE);
            let resp = host::fetch(&fallback_req)
                .map_err(|e| SlackApiError::Transport(format_error(&e)))?;
            parse_slack_response(resp)
        }
        Err(e) => Err(SlackApiError::Transport(format_error(&e))),
    }
}

fn parse_slack_response(resp: openidea_plugin::HttpResponse) -> Result<Value, SlackApiError> {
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
        let detail = json["response_metadata"]["messages"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .or_else(|| json["detail"].as_str())
            .or_else(|| json["needed"].as_str());
        let formatted = match detail {
            Some(d) if !d.trim().is_empty() => format!("{err} ({})", d.trim()),
            _ => err.to_owned(),
        };
        return Err(SlackApiError::Api(formatted));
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

/// Calls `auth.test` to validate the token (OAuth or Enterprise Grid xoxc+d) and obtain workspace identity.
pub fn auth_test(workspace_host: Option<&str>) -> Result<WorkspaceInfo, SlackApiError> {
    let v = post_json(
        workspace_host,
        "auth.test",
        SECRET_USER_TOKEN,
        &serde_json::json!({}),
    )?;
    Ok(WorkspaceInfo {
        team_id: v["team_id"].as_str().unwrap_or_default().to_owned(),
        enterprise_id: v["enterprise_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        team_name: v["team"].as_str().unwrap_or("Slack").to_owned(),
        team_url: v["url"].as_str().unwrap_or("https://slack.com/").to_owned(),
        user_id: v["user_id"].as_str().unwrap_or_default().to_owned(),
        user_name: v["user"].as_str().unwrap_or("me").to_owned(),
    })
}

/// Lists workspace IDs (`T...`) accessible to an Enterprise Grid token via `auth.teams.list`.
pub fn list_accessible_teams(workspace_host: Option<&str>) -> Result<Vec<String>, SlackApiError> {
    let v = get_query(
        workspace_host,
        "auth.teams.list",
        SECRET_USER_TOKEN,
        &[("limit", "100")],
    )?;
    let teams = v["teams"].as_array().cloned().unwrap_or_default();
    let mut ids = Vec::new();
    for t in teams {
        if let Some(id) = t["id"].as_str()
            && id.starts_with('T')
            && !ids.iter().any(|existing| existing == id)
        {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

/// Lists the user's joined channels, 1:1 DMs, and group DMs with full Enterprise Grid support.
///
/// On Enterprise Grid org-wide tokens, `auth.test` may return an `E...` enterprise ID in `team_id`
/// (which Slack rejects with `team_access_not_granted` if passed as `team_id`), or require
/// enumerating accessible `T...` workspaces via `auth.teams.list` while DMs live at the org scope.
pub fn list_conversations(
    workspace_host: Option<&str>,
    team_id: Option<&str>,
    enterprise_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
) -> Result<(Vec<Conversation>, Vec<String>), SlackApiError> {
    let mut by_id: BTreeMap<String, Conversation> = BTreeMap::new();
    let mut last_err: Option<SlackApiError> = None;

    // Only real workspace IDs (`T...`) are valid `team_id` values; never pass `E...` org IDs.
    let mut team_ids: Vec<String> = Vec::new();
    let mut accessible_team_ids: Vec<String> = Vec::new();
    if let Some(tid) = team_id.filter(|t| t.starts_with('T')) {
        team_ids.push(tid.to_owned());
    }
    if (enterprise_id.is_some() || team_id.is_some_and(|t| t.starts_with('E')))
        && let Ok(discovered) = list_accessible_teams(workspace_host)
    {
        for id in discovered {
            if !team_ids.contains(&id) {
                team_ids.push(id);
            }
        }
    }

    // 1. Try `users.conversations` without `team_id` first (works on single-workspace AND many org tokens).
    if let Err(err) = collect_conversations(
        workspace_host,
        "users.conversations",
        "public_channel,private_channel,im,mpim",
        None,
        users,
        &mut by_id,
    ) {
        if matches!(err, SlackApiError::RateLimited { .. }) || err.is_auth_expired() {
            return Err(err);
        }
        last_err = Some(err);
    }

    // 2. For Enterprise Grid / multi-workspace tokens, also query each accessible `T...` workspace
    // (skipping individual restricted teams that return `team_access_not_granted`).
    for tid in &team_ids {
        match collect_conversations(
            workspace_host,
            "users.conversations",
            "public_channel,private_channel,im,mpim",
            Some(tid.as_str()),
            users,
            &mut by_id,
        ) {
            Ok(_) => {
                if !accessible_team_ids.contains(tid) {
                    accessible_team_ids.push(tid.clone());
                }
            }
            Err(err) => {
                if matches!(err, SlackApiError::RateLimited { .. }) || err.is_auth_expired() {
                    return Err(err);
                }
                if last_err.is_none() {
                    last_err = Some(err);
                }
            }
        }
    }

    // 3. If no DMs were returned yet on Enterprise Grid, fetch `im,mpim` at the org level (no `team_id`).
    if !by_id.values().any(|c| c.kind.is_dm())
        && let Err(err) = collect_conversations(
            workspace_host,
            "users.conversations",
            "im,mpim",
            None,
            users,
            &mut by_id,
        )
        && (matches!(err, SlackApiError::RateLimited { .. }) || err.is_auth_expired())
    {
        return Err(err);
    }

    // 4. Fallback to `conversations.list` if `users.conversations` yielded nothing.
    if by_id.is_empty() {
        let mut fallback_ok = match collect_conversations(
            workspace_host,
            "conversations.list",
            "public_channel,private_channel,im,mpim",
            None,
            users,
            &mut by_id,
        ) {
            Ok(_) => true,
            Err(err)
                if matches!(err, SlackApiError::RateLimited { .. }) || err.is_auth_expired() =>
            {
                return Err(err);
            }
            Err(err) => {
                last_err = Some(err);
                false
            }
        };
        for tid in &team_ids {
            match collect_conversations(
                workspace_host,
                "conversations.list",
                "public_channel,private_channel,im,mpim",
                Some(tid.as_str()),
                users,
                &mut by_id,
            ) {
                Ok(_) => fallback_ok = true,
                Err(err)
                    if matches!(err, SlackApiError::RateLimited { .. })
                        || err.is_auth_expired() =>
                {
                    return Err(err);
                }
                Err(err) => last_err = Some(err),
            }
        }
        if !fallback_ok
            && by_id.is_empty()
            && let Some(err) = last_err
        {
            return Err(err);
        }
    }

    // Prefer teams whose `users.conversations` succeeded over restricted teams.
    for tid in team_ids {
        if !accessible_team_ids.contains(&tid) {
            accessible_team_ids.push(tid);
        }
    }

    Ok((by_id.into_values().collect(), accessible_team_ids))
}

fn collect_conversations(
    workspace_host: Option<&str>,
    method: &str,
    types: &str,
    tid: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    by_id: &mut BTreeMap<String, Conversation>,
) -> Result<usize, SlackApiError> {
    let mut cursor = String::new();
    let mut added = 0usize;
    for _page in 0..3 {
        let mut params = vec![
            ("types", types),
            ("exclude_archived", "true"),
            ("limit", "200"),
        ];
        if let Some(t) = tid {
            params.push(("team_id", t));
        }
        if !cursor.is_empty() {
            params.push(("cursor", cursor.as_str()));
        }
        let v = get_query(workspace_host, method, SECRET_USER_TOKEN, &params)?;
        let parsed = parse_conversations(&v["channels"], users);
        for conv in parsed {
            if !by_id.contains_key(&conv.id) {
                added += 1;
            }
            by_id.insert(conv.id.clone(), conv);
        }
        cursor = v["response_metadata"]["next_cursor"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned();
        if cursor.is_empty() {
            break;
        }
    }
    Ok(added)
}

fn parse_conversations(arr: &Value, users: &BTreeMap<String, UserProfile>) -> Vec<Conversation> {
    let channels = arr.as_array().cloned().unwrap_or_default();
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
        let is_ext_shared = ch["is_ext_shared"].as_bool().unwrap_or(false)
            || ch["is_org_shared"].as_bool().unwrap_or(false)
                && ch["shared_team_ids"]
                    .as_array()
                    .is_some_and(|a| a.len() > 1);
        out.push(Conversation {
            id,
            kind,
            name,
            topic,
            purpose,
            peer_user_id,
            online,
            peer_dnd: false,
            peer_avatar_data_url: None,
            peer_status_emoji: None,
            peer_status_text: None,
            is_ext_shared,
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
    out
}

/// Fetches workspace users (`users.list`) for author display names & DM resolution.
pub fn list_users(
    workspace_host: Option<&str>,
) -> Result<BTreeMap<String, UserProfile>, SlackApiError> {
    let v = get_query(
        workspace_host,
        "users.list",
        SECRET_USER_TOKEN,
        &[("limit", "200")],
    )?;
    let members = v["members"].as_array().cloned().unwrap_or_default();
    let mut map = BTreeMap::new();
    for m in members {
        if let Some(profile) = parse_user_profile(&m) {
            map.insert(profile.id.clone(), profile);
        }
    }
    Ok(map)
}

/// Fetches a single user's profile (`users.info`) — used lazily on large Enterprise Grid orgs.
pub fn fetch_user_info(
    workspace_host: Option<&str>,
    user_id: &str,
) -> Result<UserProfile, SlackApiError> {
    let v = get_query(
        workspace_host,
        "users.info",
        SECRET_USER_TOKEN,
        &[("user", user_id)],
    )?;
    parse_user_profile(&v["user"]).ok_or_else(|| SlackApiError::Api("user_not_found".into()))
}

/// Lists member user IDs of a channel or group DM (`conversations.members`) for `@` mention autocomplete.
pub fn fetch_channel_members(
    workspace_host: Option<&str>,
    channel_id: &str,
    limit: u32,
) -> Result<Vec<String>, SlackApiError> {
    let limit_str = limit.clamp(1, 200).to_string();
    let v = get_query(
        workspace_host,
        "conversations.members",
        SECRET_USER_TOKEN,
        &[("channel", channel_id), ("limit", limit_str.as_str())],
    )?;
    Ok(v["members"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

fn parse_user_profile(m: &Value) -> Option<UserProfile> {
    let id = m["id"].as_str().filter(|s| !s.is_empty())?;
    let username = m["name"].as_str().unwrap_or(id).to_owned();
    let profile = &m["profile"];
    let display = profile["display_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| profile["real_name"].as_str().filter(|s| !s.is_empty()))
        .or_else(|| m["real_name"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or(&username)
        .to_owned();
    let avatar_url = profile["image_72"]
        .as_str()
        .or_else(|| profile["image_48"].as_str())
        .or_else(|| profile["image_32"].as_str())
        .or_else(|| profile["image_192"].as_str())
        .filter(|s| s.starts_with("https://"))
        .map(str::to_owned);
    let status_emoji = profile["status_emoji"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let status_text = profile["status_text"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let status_expiration = profile["status_expiration"].as_u64().filter(|&e| e > 0);
    Some(UserProfile {
        id: id.to_owned(),
        username,
        display_name: display,
        title: profile["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        online: m["presence"].as_str() == Some("active"),
        is_bot: m["is_bot"].as_bool().unwrap_or(false),
        avatar_url,
        status_emoji,
        status_text,
        status_expiration,
        dnd_snoozed: false,
        profile_enriched: true,
    })
}

/// Fetches a user's live presence (`users.getPresence` — covered by `users:read`).
pub fn fetch_user_presence(
    workspace_host: Option<&str>,
    user_id: &str,
) -> Result<bool, SlackApiError> {
    let v = get_query(
        workspace_host,
        "users.getPresence",
        SECRET_USER_TOKEN,
        &[("user", user_id)],
    )?;
    Ok(v["presence"].as_str() == Some("active") || v["online"].as_bool() == Some(true))
}

/// Attempts to fetch Slack's custom sidebar sections via `users.channelSections.list`.
/// Returns `Ok(None)` cleanly if the token's scopes do not permit this endpoint.
pub fn fetch_channel_sections(
    workspace_host: Option<&str>,
) -> Result<Option<crate::slack_sections::SyncedSectionConfig>, SlackApiError> {
    match post_form(
        workspace_host,
        "users.channelSections.list",
        SECRET_USER_TOKEN,
        &[],
    ) {
        Ok(v) => Ok(crate::slack_sections::parse_api_channel_sections(&v)),
        Err(SlackApiError::Api(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Downloads a Slack profile image via `host::fetch` (requiring optional `net:*.slack-edge.com`
/// or `net:secure.gravatar.com`) and returns a compact `data:image/...;base64,...` URI safe for
/// OpenIDEA's sandboxed webview CSP (`img-src openidea-plugin: data: blob:`).
pub fn fetch_avatar_data_url(url: &str) -> Result<String, SlackApiError> {
    if !url.starts_with("https://") {
        return Err(SlackApiError::Transport("unsupported avatar URL".into()));
    }
    let req = HttpRequest {
        method: "GET".into(),
        url: url.to_owned(),
        headers: vec![("Accept".into(), "image/*".into())],
        body: None,
        timeout_ms: Some(8_000),
    };
    let resp = host::fetch(&req).map_err(|e| SlackApiError::Transport(format_error(&e)))?;
    if resp.status >= 400 {
        return Err(SlackApiError::Transport(format!(
            "avatar HTTP {}",
            resp.status
        )));
    }
    if resp.body.is_empty() || resp.body.len() > 192 * 1024 {
        return Err(SlackApiError::Transport("avatar size out of bounds".into()));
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

pub(crate) fn sniff_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "image/png"
    }
}

pub(crate) fn base64_standard_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// One page of channel or DM history returned by `conversations.history`.
#[derive(Clone, Debug, Default)]
pub struct HistoryPage {
    pub messages: Vec<Message>,
    pub has_more: bool,
}

/// Fetches a page of messages from a channel or DM (`conversations.history`).
#[allow(clippy::too_many_arguments)]
pub fn fetch_history_page(
    workspace_host: Option<&str>,
    channel_id: &str,
    limit: u32,
    oldest: Option<&str>,
    latest: Option<&str>,
    inclusive: Option<bool>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<HistoryPage, SlackApiError> {
    let limit_str = limit.clamp(1, 200).to_string();
    let mut params = vec![("channel", channel_id), ("limit", limit_str.as_str())];
    if let Some(o) = oldest {
        params.push(("oldest", o));
    }
    if let Some(l) = latest {
        params.push(("latest", l));
    }
    if let Some(inc) = inclusive {
        params.push(("inclusive", if inc { "true" } else { "false" }));
    }
    let v = get_query(
        workspace_host,
        "conversations.history",
        SECRET_USER_TOKEN,
        &params,
    )?;
    let mut msgs = parse_messages(channel_id, &v["messages"], users, current_user_id, team_url);
    msgs.sort_by(|a, b| a.ts.cmp(&b.ts));
    let has_more = v["has_more"]
        .as_bool()
        .unwrap_or_else(|| msgs.len() as u32 >= limit.clamp(1, 200));
    Ok(HistoryPage {
        messages: msgs,
        has_more,
    })
}

/// Fetches recent messages of a channel or DM (`conversations.history`).
pub fn fetch_history(
    workspace_host: Option<&str>,
    channel_id: &str,
    limit: u32,
    oldest: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    Ok(fetch_history_page(
        workspace_host,
        channel_id,
        limit,
        oldest,
        None,
        None,
        users,
        current_user_id,
        team_url,
    )?
    .messages)
}

/// Fetches messages strictly older than `before_ts` (`conversations.history` with `latest` + `inclusive=false`).
#[allow(clippy::too_many_arguments)]
pub fn fetch_older_history(
    workspace_host: Option<&str>,
    channel_id: &str,
    before_ts: &str,
    limit: u32,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<HistoryPage, SlackApiError> {
    let mut page = fetch_history_page(
        workspace_host,
        channel_id,
        limit,
        None,
        Some(before_ts),
        Some(false),
        users,
        current_user_id,
        team_url,
    )?;
    page.messages.retain(|m| m.ts.as_str() < before_ts);
    Ok(page)
}

/// Fetches a small history window ending at and including `latest_ts` (`conversations.history`
/// with `latest` + `inclusive=true`) so jumping from an older thread back to its parent channel
/// can scroll straight to the thread root even if it fell outside the latest cached page.
#[allow(clippy::too_many_arguments)]
pub fn fetch_history_around_ts(
    workspace_host: Option<&str>,
    channel_id: &str,
    latest_ts: &str,
    limit: u32,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    Ok(fetch_history_page(
        workspace_host,
        channel_id,
        limit.clamp(1, 50),
        None,
        Some(latest_ts),
        Some(true),
        users,
        current_user_id,
        team_url,
    )?
    .messages)
}

/// Fetches a thread's parent message and replies (`conversations.replies`), optionally
/// returning only replies newer than `oldest` (`ts > oldest`) alongside the parent message.
#[allow(clippy::too_many_arguments)]
pub fn fetch_replies(
    workspace_host: Option<&str>,
    channel_id: &str,
    thread_ts: &str,
    limit: u32,
    oldest: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    let limit_str = limit.clamp(1, 200).to_string();
    let mut params = vec![
        ("channel", channel_id),
        ("ts", thread_ts),
        ("limit", limit_str.as_str()),
    ];
    if let Some(o) = oldest {
        params.push(("oldest", o));
    }
    let v = get_query(
        workspace_host,
        "conversations.replies",
        SECRET_USER_TOKEN,
        &params,
    )?;
    let mut msgs = parse_messages(channel_id, &v["messages"], users, current_user_id, team_url);
    msgs.sort_by(|a, b| a.ts.cmp(&b.ts));
    Ok(msgs)
}

/// Converts an already-hydrated client `LinkPreview` into a native Slack `chat.postMessage`
/// attachment object so Slack Desktop, Web, and Mobile render the exact same preview card
/// (including for private GitHub PRs and masked `<url|label>` hyperlinks that Slack's servers
/// do not unfurl on their own).
pub fn link_preview_to_slack_attachment(preview: &crate::model::LinkPreview) -> Option<Value> {
    if preview.auth_provider.is_some() || preview.needs_permission || preview.is_file {
        return None;
    }
    let title = preview
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let text = preview
        .text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if title.is_none() && text.is_none() {
        return None;
    }

    let mut obj = serde_json::Map::new();
    let fallback = match (title, preview.url.as_str()) {
        (Some(t), u) if !u.is_empty() => format!("{t} — {u}"),
        (Some(t), _) => t.to_owned(),
        (None, u) => u.to_owned(),
    };
    obj.insert("fallback".into(), Value::String(fallback));

    if let Some(color) = preview
        .color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        obj.insert("color".into(), Value::String(color.to_owned()));
    }
    if let Some(site) = preview
        .site_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        obj.insert("service_name".into(), Value::String(site.to_owned()));
    }
    if let Some(icon) = preview
        .service_icon_url
        .as_deref()
        .filter(|s| s.starts_with("https://"))
    {
        obj.insert("service_icon".into(), Value::String(icon.to_owned()));
    }
    let author_parts: Vec<&str> = [
        preview
            .site_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        preview
            .badge
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        preview
            .author_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !author_parts.is_empty() {
        obj.insert(
            "author_name".into(),
            Value::String(author_parts.join(" · ")),
        );
    }
    if let Some(t) = title {
        obj.insert("title".into(), Value::String(t.to_owned()));
    }
    if preview.url.starts_with("https://") || preview.url.starts_with("http://") {
        obj.insert("title_link".into(), Value::String(preview.url.clone()));
    }
    if let Some(body) = text {
        obj.insert("text".into(), Value::String(body.to_owned()));
        obj.insert("mrkdwn_in".into(), serde_json::json!(["text"]));
    }
    if let Some(thumb) = preview
        .thumb_url
        .as_deref()
        .filter(|s| s.starts_with("https://"))
    {
        obj.insert("thumb_url".into(), Value::String(thumb.to_owned()));
        if thumb.contains("avatars.githubusercontent.com") {
            obj.insert("author_icon".into(), Value::String(thumb.to_owned()));
        }
    }
    if let Some(img) = preview
        .image_url
        .as_deref()
        .filter(|s| s.starts_with("https://"))
    {
        obj.insert("image_url".into(), Value::String(img.to_owned()));
    }
    let mut footer_parts: Vec<String> = Vec::new();
    if let Some(f) = preview
        .footer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        footer_parts.push(f.to_owned());
    }
    for field in &preview.fields {
        let clean = field.trim();
        if !clean.is_empty() && !footer_parts.iter().any(|existing| existing == clean) {
            footer_parts.push(clean.to_owned());
        }
    }
    if !footer_parts.is_empty() {
        obj.insert("footer".into(), Value::String(footer_parts.join(" · ")));
    }
    Some(Value::Object(obj))
}

/// Posts a message to a channel, DM, or thread (`chat.postMessage`).
#[allow(clippy::too_many_arguments)]
pub fn post_message(
    workspace_host: Option<&str>,
    channel_id: &str,
    text: &str,
    thread_ts: Option<&str>,
    reply_broadcast: bool,
    unfurl_links: bool,
    slack_attachments: &[Value],
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Message, SlackApiError> {
    let mut body = serde_json::json!({
        "channel": channel_id,
        "text": text,
        "unfurl_links": unfurl_links,
        "unfurl_media": unfurl_links,
    });
    if !slack_attachments.is_empty() {
        body["attachments"] = Value::Array(slack_attachments.to_vec());
    }
    if let Some(ts) = thread_ts {
        body["thread_ts"] = Value::String(ts.to_owned());
        if reply_broadcast {
            body["reply_broadcast"] = Value::Bool(true);
        }
    }
    let v = post_json(workspace_host, "chat.postMessage", SECRET_USER_TOKEN, &body)?;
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
    let attachments = if unfurl_links {
        crate::link_preview::extract_urls(text)
            .into_iter()
            .filter_map(|u| crate::link_preview::synthesize_link_preview(&u))
            .take(3)
            .collect()
    } else {
        Vec::new()
    };
    Ok(Message {
        permalink: build_permalink(team_url, channel_id, &ts, thread_ts),
        ts,
        channel_id: channel_id.to_owned(),
        thread_ts: thread_ts.map(str::to_owned),
        user_id: current_user_id.to_owned(),
        author_name,
        code_anchors: extract_code_anchors(text),
        diff_blocks: extract_diff_blocks(text),
        attachments,
        text: text.to_owned(),
        reply_count: 0,
        latest_reply_ts: None,
        reply_users: Vec::new(),
        reactions: Vec::new(),
        mentions_me: false,
    })
}

/// Updates an existing Slack message's text (`chat.update`).
pub fn update_message(
    workspace_host: Option<&str>,
    channel_id: &str,
    ts: &str,
    text: &str,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Option<Message>, SlackApiError> {
    let body = serde_json::json!({
        "channel": channel_id,
        "ts": ts,
        "text": text,
    });
    let v = post_json(workspace_host, "chat.update", SECRET_USER_TOKEN, &body)?;
    if let Some(msg_val) = v.get("message")
        && msg_val.is_object()
    {
        return Ok(Some(parse_one_message(
            channel_id,
            msg_val,
            users,
            current_user_id,
            team_url,
        )));
    }
    Ok(None)
}

/// Permanently deletes an existing Slack message (`chat.delete`).
pub fn delete_message(
    workspace_host: Option<&str>,
    channel_id: &str,
    ts: &str,
) -> Result<(), SlackApiError> {
    let body = serde_json::json!({
        "channel": channel_id,
        "ts": ts,
    });
    let _ = post_json(workspace_host, "chat.delete", SECRET_USER_TOKEN, &body)?;
    Ok(())
}

/// Marks a channel/DM read cursor (`conversations.mark`).
pub fn mark_read(
    workspace_host: Option<&str>,
    channel_id: &str,
    ts: &str,
) -> Result<(), SlackApiError> {
    let _ = post_json(
        workspace_host,
        "conversations.mark",
        SECRET_USER_TOKEN,
        &serde_json::json!({ "channel": channel_id, "ts": ts }),
    )?;
    Ok(())
}

/// Adds or removes an emoji reaction (`reactions.add` / `reactions.remove`).
pub fn toggle_reaction(
    workspace_host: Option<&str>,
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
        workspace_host,
        method,
        SECRET_USER_TOKEN,
        &serde_json::json!({ "channel": channel_id, "timestamp": ts, "name": name }),
    )?;
    Ok(())
}

/// Fetches the full reaction list + reactor user IDs for a message (`reactions.get`), used to
/// backfill reactor names on hover for messages cached before reactor IDs were persisted.
pub fn get_message_reactions(
    workspace_host: Option<&str>,
    channel_id: &str,
    ts: &str,
    current_user_id: &str,
) -> Result<Vec<Reaction>, SlackApiError> {
    let v = get_query_timeout(
        workspace_host,
        "reactions.get",
        SECRET_USER_TOKEN,
        &[("channel", channel_id), ("timestamp", ts), ("full", "true")],
        5_000,
    )?;
    let arr = v["message"]["reactions"]
        .as_array()
        .or_else(|| v["reactions"].as_array())
        .cloned()
        .unwrap_or_default();
    Ok(parse_reactions_array(&arr, current_user_id))
}

fn parse_reactions_array(rs: &[Value], current_user_id: &str) -> Vec<Reaction> {
    rs.iter()
        .filter_map(|r| {
            let name = r["name"].as_str()?.to_owned();
            let count = r["count"].as_u64().unwrap_or(1) as u32;
            let mut users: Vec<String> = Vec::new();
            if let Some(us) = r["users"].as_array() {
                for u in us {
                    if let Some(uid) = u.as_str().map(str::trim).filter(|s| !s.is_empty())
                        && !users.iter().any(|existing| existing == uid)
                    {
                        users.push(uid.to_owned());
                    }
                }
            }
            let reacted_by_me =
                !current_user_id.is_empty() && users.iter().any(|u| u == current_user_id);
            Some(Reaction {
                name,
                count,
                reacted_by_me,
                users,
            })
        })
        .collect()
}

/// A single hit returned by `search.messages` with channel metadata and permalink-resolved `thread_ts`.
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub message: Message,
    pub channel_name: String,
    pub is_im: bool,
    pub is_mpim: bool,
    pub is_private: bool,
}

/// Searches Slack messages (`search.messages`) sorted newest-first (`sort=timestamp`, `sort_dir=desc`),
/// extracting `thread_ts` from either the JSON field or the Slack permalink query string.
/// On Enterprise Grid org-wide tokens, pass a workspace `team_id` (`T...`) to avoid `missing_argument`.
#[allow(clippy::too_many_arguments)]
pub fn search_messages_sorted(
    workspace_host: Option<&str>,
    query: &str,
    limit: u32,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<SearchHit>, SlackApiError> {
    let count = limit.clamp(1, 100).to_string();
    let mut params = vec![
        ("query", query),
        ("count", count.as_str()),
        ("sort", "timestamp"),
        ("sort_dir", "desc"),
    ];
    if let Some(tid) = team_id.filter(|t| t.starts_with('T')) {
        params.push(("team_id", tid));
    }
    // Keep search delta polls strictly bounded (< 5s OpenIDEA event handler timeout across 2 calls).
    let v = get_query_timeout(
        workspace_host,
        "search.messages",
        SECRET_USER_TOKEN,
        &params,
        2_000,
    )?;
    let matches = v["messages"]["matches"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(matches.len());
    for m in matches {
        let ch = &m["channel"];
        let ch_id = ch["id"].as_str().unwrap_or_default();
        if ch_id.is_empty() {
            continue;
        }
        let mut msg = parse_one_message(ch_id, &m, users, current_user_id, team_url);
        if let Some(p) = m["permalink"].as_str() {
            msg.permalink = Some(p.to_owned());
            if msg.thread_ts.is_none()
                && let Some(parsed) = crate::code_links::parse_permalink(p)
                && let Some(th) = parsed.thread_ts
                && th != msg.ts
            {
                msg.thread_ts = Some(th);
            }
        }
        // Preserve display author from `username` fallback when user isn't cached yet.
        if (msg.author_name == msg.user_id || msg.author_name == "unknown")
            && let Some(uname) = m["username"].as_str().filter(|s| !s.is_empty())
        {
            msg.author_name = uname.to_owned();
        }
        out.push(SearchHit {
            message: msg,
            channel_name: ch["name"].as_str().unwrap_or_default().to_owned(),
            is_im: ch["is_im"].as_bool().unwrap_or(false),
            is_mpim: ch["is_mpim"].as_bool().unwrap_or(false),
            is_private: ch["is_private"].as_bool().unwrap_or(false),
        });
    }
    Ok(out)
}

/// Searches Slack messages (`search.messages`, with automatic `assistant.search.context` fallback
/// for PKCE `v2_user` tokens bearing `search:read.public/private/im/mpim`).
#[allow(clippy::too_many_arguments)]
pub fn search_messages(
    workspace_host: Option<&str>,
    query: &str,
    limit: u32,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<Message>, SlackApiError> {
    match search_messages_sorted(
        workspace_host,
        query,
        limit,
        team_id,
        users,
        current_user_id,
        team_url,
    ) {
        Ok(hits) if !hits.is_empty() => Ok(hits.into_iter().map(|h| h.message).collect()),
        Ok(_) => {
            if let Ok(rt_hits) = assistant_search_messages(
                workspace_host,
                query,
                limit,
                "score",
                users,
                current_user_id,
                team_url,
            ) && !rt_hits.is_empty()
            {
                return Ok(rt_hits.into_iter().map(|h| h.message).collect());
            }
            Ok(Vec::new())
        }
        Err(err) => {
            if let Ok(rt_hits) = assistant_search_messages(
                workspace_host,
                query,
                limit,
                "score",
                users,
                current_user_id,
                team_url,
            ) {
                return Ok(rt_hits.into_iter().map(|h| h.message).collect());
            }
            Err(err)
        }
    }
}

/// Lists Slack Files & Canvases (`files.list`; use `types = "spaces"` for Canvases or `"all"` for all files).
pub fn list_files(
    workspace_host: Option<&str>,
    types: &str,
    count: u32,
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<crate::model::SlackFile>, SlackApiError> {
    let count_str = count.clamp(1, 100).to_string();
    let v = get_query(
        workspace_host,
        "files.list",
        SECRET_USER_TOKEN,
        &[("types", types), ("count", count_str.as_str())],
    )?;
    let files = v["files"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(files.len());
    for f in &files {
        if let Some(parsed) = crate::slack_files::parse_slack_file(f, users) {
            out.push(parsed);
        }
    }
    Ok(out)
}

/// Searches Slack Files & Canvases (`search.files`) sorted by relevance (`score`) or recency (`timestamp`).
pub fn search_files(
    workspace_host: Option<&str>,
    query: &str,
    count: u32,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<crate::model::SlackFile>, SlackApiError> {
    search_files_sorted(workspace_host, query, count, 1, "score", team_id, users)
        .map(|(files, _)| files)
}

pub fn search_files_sorted(
    workspace_host: Option<&str>,
    query: &str,
    count: u32,
    page: u32,
    sort: &str,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
) -> Result<(Vec<crate::model::SlackFile>, Option<u64>), SlackApiError> {
    let count_str = count.clamp(1, 100).to_string();
    let page_str = page.clamp(1, 100).to_string();
    let mut params = vec![
        ("query", query),
        ("count", count_str.as_str()),
        ("page", page_str.as_str()),
        ("sort", sort),
        ("sort_dir", "desc"),
    ];
    if let Some(tid) = team_id.filter(|t| t.starts_with('T')) {
        params.push(("team_id", tid));
    }
    let v = get_query_timeout(
        workspace_host,
        "search.files",
        SECRET_USER_TOKEN,
        &params,
        8_000,
    )?;
    let total = v["files"]["pagination"]["total_count"]
        .as_u64()
        .or_else(|| v["files"]["paging"]["total"].as_u64())
        .or_else(|| v["files"]["total"].as_u64());
    let matches = v["files"]["matches"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(matches.len());
    for f in &matches {
        if let Some(parsed) = crate::slack_files::parse_slack_file(f, users) {
            out.push(parsed);
        }
    }
    Ok((out, total))
}

fn desktop_search_secret() -> Option<&'static str> {
    if is_desktop_api_preferred() && host::secret_is_set(SECRET_DESKTOP_ORG_TOKEN) {
        Some(SECRET_DESKTOP_ORG_TOKEN)
    } else if is_desktop_api_preferred() && host::secret_is_set(SECRET_DESKTOP_TOKEN) {
        Some(SECRET_DESKTOP_TOKEN)
    } else if host::secret_is_set(SECRET_COOKIE_D) && !host::secret_is_set(SECRET_DESKTOP_TOKEN) {
        Some(SECRET_USER_TOKEN)
    } else {
        None
    }
}

/// Calls a Slack Desktop org-scoped search endpoint (`search.modules.*`, `search.autocomplete.files`),
/// preferring `SECRET_DESKTOP_ORG_TOKEN` (`E...` on Enterprise Grid, since `T...` workspace tokens
/// answer `team_is_restricted`) and failing over between org/team desktop secrets when appropriate.
fn post_desktop_search_form(
    workspace_host: Option<&str>,
    method: &str,
    params: &[(&str, &str)],
    timeout_ms: u32,
) -> Result<Value, SlackApiError> {
    let Some(primary_secret) = desktop_search_secret() else {
        return Err(SlackApiError::Api("not_allowed_token_type".into()));
    };
    match post_form_with_secret_timeout(workspace_host, method, primary_secret, params, timeout_ms)
    {
        Ok(v) => Ok(v),
        Err(err)
            if primary_secret == SECRET_DESKTOP_ORG_TOKEN
                && host::secret_is_set(SECRET_DESKTOP_TOKEN)
                && matches!(
                    err.api_code(),
                    Some(
                        "enterprise_is_restricted"
                            | "not_allowed_token_type"
                            | "invalid_auth"
                            | "token_expired"
                    )
                ) =>
        {
            post_form_with_secret_timeout(
                workspace_host,
                method,
                SECRET_DESKTOP_TOKEN,
                params,
                timeout_ms,
            )
        }
        Err(err) => Err(err),
    }
}

/// Default 7 file categories enabled in native Slack Desktop's All Files browser
/// (`Lists`, `Canvases and Documents`, `Spreadsheets`, `Presentations`, `PDFs`, `Surfaces`, `Skill Sets`).
pub const DEFAULT_DESKTOP_FILES_TYPES_QUERY: &str = "type:lists type:quip type:documents type:spreadsheets type:presentations type:pdfs type:surfaces type:folder_skill_set";

pub fn is_valid_iso_date(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[8..10].iter().all(|c| c.is_ascii_digit())
}

/// Builds a native Slack Desktop `search.modules.files` query string from structured filter state:
/// typed terms first, then `from:`, `in:`, `after:`, `before:`, `type:`, and `creator:` modifiers.
pub fn build_files_query<F>(
    params: &crate::protocol::FilesFilterParams,
    self_user_id: Option<&str>,
    resolve_dm_user: F,
) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut parts: Vec<String> = Vec::new();
    let typed = params.query.trim();
    if !typed.is_empty() {
        parts.push(typed.to_owned());
    }
    let is_created_by_you = params.scope == "createdByYou";
    if !is_created_by_you {
        for uid in &params.from_users {
            let clean = uid.trim().trim_matches(|c| matches!(c, '<' | '>' | '@'));
            if !clean.is_empty() {
                parts.push(format!("from:<@{clean}>"));
            }
        }
    }
    for target in &params.in_targets {
        let id = target.id.trim();
        if id.is_empty() {
            continue;
        }
        let kind = target.kind.as_str();
        if kind == "user" || id.starts_with('U') || id.starts_with('W') {
            parts.push(format!("in:<@{id}>"));
        } else if kind == "dm" || id.starts_with('D') {
            if let Some(peer) = resolve_dm_user(id).filter(|u| !u.is_empty()) {
                parts.push(format!("in:<@{peer}>"));
            } else {
                parts.push(format!("in:<#{id}>"));
            }
        } else if kind == "groupDm" || id.starts_with('G') {
            parts.push(format!("in:<#{id}>"));
        } else {
            let clean_name: String = target
                .name
                .trim()
                .trim_start_matches('#')
                .chars()
                .filter(|c| !matches!(c, '<' | '>' | '|'))
                .collect();
            if clean_name.is_empty() {
                parts.push(format!("in:<#{id}>"));
            } else {
                parts.push(format!("in:<#{id}|{clean_name}>"));
            }
        }
    }
    if let Some(after) = params.after_date.as_deref().map(str::trim)
        && is_valid_iso_date(after)
    {
        parts.push(format!("after:{after}"));
    }
    if let Some(before) = params.before_date.as_deref().map(str::trim)
        && is_valid_iso_date(before)
    {
        parts.push(format!("before:{before}"));
    }
    let mut seen_types = std::collections::BTreeSet::new();
    for raw_ty in &params.types {
        let ty = raw_ty.trim().to_ascii_lowercase();
        if !ty.is_empty()
            && ty.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && seen_types.insert(ty.clone())
        {
            parts.push(format!("type:{ty}"));
        }
    }
    if is_created_by_you
        && let Some(self_id) = self_user_id.map(str::trim).filter(|s| !s.is_empty())
    {
        parts.push(format!("creator:<@{self_id}>"));
    }
    parts.join(" ")
}

/// Calls Slack Desktop's first-party `search.modules.files` endpoint with full native Files
/// browser parameters (`sort`, `shared_with_you`, `search_only_my_channels`, and pagination).
pub fn search_modules_files_filtered(
    workspace_host: Option<&str>,
    query: &str,
    page: u32,
    count: u32,
    sort: &str,
    shared_with_you: bool,
    users: &BTreeMap<String, UserProfile>,
) -> Result<(Vec<crate::model::SlackFile>, Option<u64>, bool), SlackApiError> {
    if desktop_search_secret().is_none() {
        return Err(SlackApiError::Api("not_allowed_token_type".into()));
    }
    let count_clamped = count.clamp(1, 50);
    let page_clamped = page.clamp(1, 100);
    let count_str = count_clamped.to_string();
    let page_str = page_clamped.to_string();
    let eff_sort = match sort {
        "timestamp" | "score" | "last_engaged" => sort,
        _ => "last_engaged",
    };
    let mut params = vec![
        ("module", "files"),
        ("query", query),
        ("page", page_str.as_str()),
        ("count", count_str.as_str()),
        ("sort", eff_sort),
        ("search_context", "desktop_files_browser"),
        ("file_title_only", "false"),
        ("include_files_shares", "1"),
        ("search_exclude_bots", "false"),
        (
            "search_only_my_channels",
            if shared_with_you { "true" } else { "false" },
        ),
        ("shared_with_you", if shared_with_you { "1" } else { "0" }),
        ("highlight", "0"),
        ("extracts", "0"),
    ];
    // Native Slack omits `sort_dir` for `last_engaged` and sends `desc` for `timestamp`/`score`,
    // and passes `browse=standard` when `query` is empty (all types, no filters).
    if eff_sort != "last_engaged" {
        params.push(("sort_dir", "desc"));
    }
    if query.trim().is_empty() {
        params.push(("browse", "standard"));
    }
    let v = post_desktop_search_form(workspace_host, "search.modules.files", &params, 8_000)?;
    let total = v["pagination"]["total_count"]
        .as_u64()
        .or_else(|| v["paging"]["total"].as_u64())
        .or_else(|| v["total"].as_u64());
    let page_count = v["pagination"]["page_count"]
        .as_u64()
        .or_else(|| v["paging"]["pages"].as_u64());
    let items = v["items"]
        .as_array()
        .or_else(|| v["files"]["matches"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for item in &items {
        if let Some(parsed) = crate::slack_files::parse_slack_file(item, users) {
            out.push(parsed);
        }
    }
    let has_more = match page_count {
        Some(pc) => (page_clamped as u64) < pc && !out.is_empty(),
        None => out.len() >= count_clamped as usize,
    };
    Ok((out, total, has_more))
}

/// Calls Slack Desktop's first-party `search.modules.files` endpoint (captured directly from
/// Slack Desktop's Files rail & All Files / Canvases browser: `module=files`, `sort=last_engaged`
/// or `score`, `search_context=desktop_files_browser`). Canvases use `type:quip` in `query`.
pub fn search_modules_files(
    workspace_host: Option<&str>,
    query: &str,
    page: u32,
    count: u32,
    sort: &str,
    users: &BTreeMap<String, UserProfile>,
) -> Result<(Vec<crate::model::SlackFile>, Option<u64>), SlackApiError> {
    let (items, total, _) =
        search_modules_files_filtered(workspace_host, query, page, count, sort, false, users)?;
    Ok((items, total))
}

/// Returns `true` when Slack Desktop's `search.modules.files` `sort=last_engaged`
/// ("Recently viewed") browse path does not support the selected `type:` tokens
/// (matching native Slack Desktop: `snippets` without `quip`, or `skill`).
/// For these selections with an empty search query, Slack's `last_engaged` endpoint
/// ignores the `type:` filter and falls back to returning recently viewed Canvases,
/// so `sort=timestamp` (`sort_dir=desc`) must be used instead.
pub fn types_require_timestamp_sort(types: &[String]) -> bool {
    let mut has_snippets = false;
    let mut has_quip = false;
    let mut has_skill = false;
    for raw in types {
        match raw.trim().to_ascii_lowercase().as_str() {
            "snippets" => has_snippets = true,
            "quip" => has_quip = true,
            "skill" => has_skill = true,
            _ => {}
        }
    }
    has_skill || (has_snippets && !has_quip)
}

/// Queries workspace Files & Canvases using native Slack Desktop's structured filter state
/// (scope, multi-select types, sort order, From, In, Date bounds, and page).
#[allow(clippy::too_many_arguments)]
pub fn query_files_filtered<F>(
    workspace_host: Option<&str>,
    params: &crate::protocol::FilesFilterParams,
    self_user_id: Option<&str>,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
    resolve_dm_user: F,
) -> Result<(Vec<crate::model::SlackFile>, Option<u64>, bool), SlackApiError>
where
    F: Fn(&str) -> Option<String>,
{
    let page = params.page.max(1);
    let built_query = build_files_query(params, self_user_id, resolve_dm_user);
    let shared_with_you = params.scope == "sharedWithYou";
    let mut eff_sort = match params.sort.as_str() {
        "last_engaged" | "timestamp" | "score" => params.sort.as_str(),
        _ if !params.query.trim().is_empty() || shared_with_you => "score",
        _ if params.scope == "createdByYou" => "timestamp",
        _ => "last_engaged",
    };
    if eff_sort == "last_engaged"
        && params.query.trim().is_empty()
        && types_require_timestamp_sort(&params.types)
    {
        eff_sort = "timestamp";
    }

    let mut desktop_err: Option<SlackApiError> = None;
    if desktop_search_secret().is_some() {
        match search_modules_files_filtered(
            workspace_host,
            &built_query,
            page,
            50,
            eff_sort,
            shared_with_you,
            users,
        ) {
            Ok(res) => return Ok(res),
            Err(err) if err.should_fallback_from_desktop() => {
                desktop_err = Some(err);
            }
            Err(err) => return Err(err),
        }
    }

    // Standard Slack Web API `search.files` fallback (rewrites `creator:` -> `from:` and drops
    // Enterprise-only `type:surfaces` / `type:folder_skill_set` modifiers unsupported by `search.files`).
    let mut fallback_parts: Vec<String> = Vec::new();
    for tok in built_query.split_whitespace() {
        if tok == "type:surfaces" || tok == "type:folder_skill_set" {
            continue;
        }
        if let Some(uid) = tok.strip_prefix("creator:") {
            fallback_parts.push(format!("from:{uid}"));
        } else {
            fallback_parts.push(tok.to_owned());
        }
    }
    let oauth_query = if fallback_parts.is_empty() {
        "*".to_owned()
    } else {
        fallback_parts.join(" ")
    };
    let oauth_sort = if eff_sort == "score" {
        "score"
    } else {
        "timestamp"
    };
    match search_files_sorted(
        workspace_host,
        &oauth_query,
        50,
        page,
        oauth_sort,
        team_id,
        users,
    ) {
        Ok((items, total)) => {
            let has_more =
                items.len() >= 50 && total.is_none_or(|t| t > (page as u64).saturating_mul(50));
            Ok((items, total, has_more))
        }
        Err(err) => {
            if !params.query.trim().is_empty()
                && page == 1
                && let Ok(items) = assistant_search_files(workspace_host, &oauth_query, 20, users)
            {
                return Ok((items, None, false));
            }
            Err(desktop_err.unwrap_or(err))
        }
    }
}

/// Calls Slack Desktop's fast `search.autocomplete.files` endpoint (used by Slack Desktop's
/// typeahead dropdown when typing in the Files search box).
pub fn autocomplete_files(
    workspace_host: Option<&str>,
    query: &str,
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<crate::model::SlackFile>, SlackApiError> {
    if desktop_search_secret().is_none() {
        return Err(SlackApiError::Api("not_allowed_token_type".into()));
    }
    let v = post_desktop_search_form(
        workspace_host,
        "search.autocomplete.files",
        &[("query", query), ("include_shares", "true")],
        5_000,
    )?;
    let items = v["files"]
        .as_array()
        .or_else(|| v["items"].as_array())
        .or_else(|| v["results"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for item in &items {
        if let Some(parsed) = crate::slack_files::parse_slack_file(item, users) {
            out.push(parsed);
        }
    }
    Ok(out)
}

/// Calls Slack's official Real-Time Search API (`POST /api/assistant.search.context`) with
/// `content_types: ["files"]` (supported by PKCE `v2_user` tokens with `search:read.files`).
pub fn assistant_search_files(
    workspace_host: Option<&str>,
    query: &str,
    limit: u32,
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<crate::model::SlackFile>, SlackApiError> {
    let body = serde_json::json!({
        "query": query,
        "content_types": ["files"],
        "channel_types": ["public_channel", "private_channel", "mpim", "im"],
        "limit": limit.clamp(1, 20),
        "sort": "score",
        "sort_dir": "desc",
    });
    let payload = serde_json::to_vec(&body).map_err(|e| SlackApiError::Transport(e.to_string()))?;
    let v = execute_with_fallback(workspace_host, SECRET_USER_TOKEN, |base| HttpRequest {
        method: "POST".into(),
        url: format!("{base}/assistant.search.context"),
        headers: build_headers(SECRET_USER_TOKEN, Some("application/json; charset=utf-8")),
        body: Some(payload.clone()),
        timeout_ms: Some(8_000),
    })?;
    let files = v["results"]["files"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(files.len());
    for item in &files {
        let Some(id) = item["file_id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mime = item["file_type"].as_str().unwrap_or_default();
        let permalink = item["permalink"].as_str().unwrap_or_default();
        let is_canvas = mime.contains("slack-docs")
            || permalink.contains("/docs/")
            || permalink.contains("/canvas/");
        let synthetic = serde_json::json!({
            "id": id,
            "title": item["title"].as_str().unwrap_or(id),
            "name": item["title"].as_str().unwrap_or(id),
            "filetype": if is_canvas { "quip" } else { "" },
            "mimetype": mime,
            "mode": if is_canvas { "quip" } else { "hosted" },
            "user": item["author_user_id"].as_str().or_else(|| item["uploader_user_id"].as_str()).unwrap_or_default(),
            "username": item["author_name"].as_str().unwrap_or_default(),
            "created": item["date_created"].as_i64().unwrap_or(0),
            "updated": item["date_updated"].as_i64().unwrap_or(0),
            "permalink": permalink,
            "preview": item["content"].as_str().unwrap_or_default(),
        });
        if let Some(parsed) = crate::slack_files::parse_slack_file(&synthetic, users) {
            out.push(parsed);
        }
    }
    Ok(out)
}

/// Calls Slack's official Real-Time Search API (`POST /api/assistant.search.context`) with
/// `content_types: ["messages"]` (works with PKCE `v2_user` tokens bearing `search:read.public/private/im/mpim`).
#[allow(clippy::too_many_arguments)]
pub fn assistant_search_messages(
    workspace_host: Option<&str>,
    query: &str,
    limit: u32,
    sort: &str,
    users: &BTreeMap<String, UserProfile>,
    current_user_id: &str,
    team_url: &str,
) -> Result<Vec<SearchHit>, SlackApiError> {
    let body = serde_json::json!({
        "query": query,
        "content_types": ["messages"],
        "channel_types": ["public_channel", "private_channel", "mpim", "im"],
        "limit": limit.clamp(1, 20),
        "sort": sort,
        "sort_dir": "desc",
        "include_context_messages": false,
    });
    let payload = serde_json::to_vec(&body).map_err(|e| SlackApiError::Transport(e.to_string()))?;
    let v = execute_with_fallback(workspace_host, SECRET_USER_TOKEN, |base| HttpRequest {
        method: "POST".into(),
        url: format!("{base}/assistant.search.context"),
        headers: build_headers(SECRET_USER_TOKEN, Some("application/json; charset=utf-8")),
        body: Some(payload.clone()),
        timeout_ms: Some(6_000),
    })?;
    let msgs = v["results"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(msgs.len());
    for m in &msgs {
        let ch_id = m["channel_id"].as_str().unwrap_or_default();
        let ts = m["message_ts"].as_str().unwrap_or_default();
        if ch_id.is_empty() || ts.is_empty() {
            continue;
        }
        let text = m["content"]
            .as_str()
            .unwrap_or_default()
            .replace(['\u{e000}', '\u{e001}'], "");
        let synthetic = serde_json::json!({
            "ts": ts,
            "user": m["author_user_id"].as_str().unwrap_or_default(),
            "text": text,
        });
        let mut msg = parse_one_message(ch_id, &synthetic, users, current_user_id, team_url);
        if let Some(p) = m["permalink"].as_str().filter(|s| !s.is_empty()) {
            msg.permalink = Some(p.to_owned());
            if msg.thread_ts.is_none()
                && let Some(parsed) = crate::code_links::parse_permalink(p)
                && let Some(th) = parsed.thread_ts
                && th != msg.ts
            {
                msg.thread_ts = Some(th);
            }
        }
        if (msg.author_name == msg.user_id || msg.author_name == "unknown")
            && let Some(name) = m["author_name"].as_str().filter(|s| !s.is_empty())
        {
            msg.author_name = name.to_owned();
        }
        let ch_name = m["channel_name"].as_str().unwrap_or_default().to_owned();
        out.push(SearchHit {
            message: msg,
            channel_name: ch_name,
            is_im: ch_id.starts_with('D'),
            is_mpim: false,
            is_private: ch_id.starts_with('G'),
        });
    }
    Ok(out)
}

/// Workspace-wide Slack File & Canvas search matching native Slack Desktop across all auth tiers:
/// 1) Desktop `xoxc-`: `search.autocomplete.files` (instant title/Canvas prefix hits) +
///    `search.modules.files` (`module=files`, `sort=score`, `type:quip` for Canvases).
/// 2) Legacy OAuth (`search:read`): `search.files` (`type:quip` for Canvases + `team_id` on Enterprise Grid).
/// 3) PKCE OAuth (`search:read.files`): `assistant.search.context` (`content_types: ["files"]`).
pub fn search_files_workspace(
    workspace_host: Option<&str>,
    query: &str,
    filter: &str,
    team_id: Option<&str>,
    users: &BTreeMap<String, UserProfile>,
) -> Result<Vec<crate::model::SlackFile>, SlackApiError> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    fn push_unique(
        merged: &mut Vec<crate::model::SlackFile>,
        seen: &mut std::collections::BTreeSet<String>,
        items: Vec<crate::model::SlackFile>,
    ) {
        for f in items {
            if seen.insert(f.id.clone()) {
                merged.push(f);
            }
        }
    }

    let mut merged: Vec<crate::model::SlackFile> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut last_err: Option<SlackApiError> = None;

    let effective_query = if filter == "canvas" && !q.contains("type:") {
        format!("type:quip {q}")
    } else {
        q.to_owned()
    };

    // 1. Native Slack Desktop fast path (`search.autocomplete.files` + `search.modules.files`).
    if desktop_search_secret().is_some() {
        if let Ok(auto_hits) = autocomplete_files(workspace_host, q, users) {
            push_unique(&mut merged, &mut seen, auto_hits);
        }
        match search_modules_files(workspace_host, &effective_query, 1, 50, "score", users) {
            Ok((items, _)) => push_unique(&mut merged, &mut seen, items),
            Err(e) => last_err = Some(e),
        }
    }

    // 2. Standard Slack Web API `search.files` (Classic OAuth `search:read`, or fallback if desktop returned empty).
    if merged.is_empty() {
        match search_files_sorted(
            workspace_host,
            &effective_query,
            40,
            1,
            "score",
            team_id,
            users,
        ) {
            Ok((items, _)) => push_unique(&mut merged, &mut seen, items),
            Err(e) => last_err = Some(e),
        }
        // For "all" on OAuth, supplement with `type:quip <q>` if no Canvases surfaced yet.
        if (filter == "all" || filter.is_empty())
            && !q.contains("type:")
            && !merged.iter().any(|f| f.is_canvas)
            && let Ok((canvases, _)) = search_files_sorted(
                workspace_host,
                &format!("type:quip {q}"),
                20,
                1,
                "score",
                team_id,
                users,
            )
        {
            push_unique(&mut merged, &mut seen, canvases);
        }
    }

    // 3. Official Slack Real-Time Search API (`assistant.search.context`, PKCE `search:read.files`).
    if merged.is_empty()
        && let Ok(items) = assistant_search_files(workspace_host, &effective_query, 20, users)
    {
        push_unique(&mut merged, &mut seen, items);
    }

    if merged.is_empty()
        && let Some(err) = last_err
    {
        return Err(err);
    }

    // Apply client-side filter guard so "Files" excludes Canvases and "Canvases" includes only Canvases.
    if filter == "canvas" {
        merged.retain(|f| f.is_canvas || f.kind == crate::model::SlackFileKind::Canvas);
    } else if filter == "files" {
        merged.retain(|f| !f.is_canvas && f.kind != crate::model::SlackFileKind::Canvas);
    }

    Ok(merged)
}

/// Resolves a Slack channel's display name (`conversations.info`) for `#C...` Canvas mentions.
pub fn fetch_channel_name(
    workspace_host: Option<&str>,
    channel_id: &str,
) -> Result<String, SlackApiError> {
    let v = get_query(
        workspace_host,
        "conversations.info",
        SECRET_USER_TOKEN,
        &[("channel", channel_id)],
    )?;
    v["channel"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("channel_not_found".into()))
}

/// Fetches detailed metadata for a single Slack File or Canvas (`files.info`).
pub fn fetch_file_info(
    workspace_host: Option<&str>,
    file_id: &str,
    users: &BTreeMap<String, UserProfile>,
) -> Result<crate::model::SlackFile, SlackApiError> {
    let v = get_query(
        workspace_host,
        "files.info",
        SECRET_USER_TOKEN,
        &[("file", file_id)],
    )?;
    crate::slack_files::parse_slack_file(&v["file"], users)
        .ok_or_else(|| SlackApiError::Api("file_not_found".into()))
}

/// Detects Slack's unauthenticated HTML sign-in / redirect shell returned with HTTP `200 OK`
/// by `files.slack.com` when a request lacks valid file-read authorization (e.g. an OAuth token
/// without `files:read` or a rotated `d` session cookie).
fn looks_like_slack_login_html(url: &str, body: &[u8], mime: &str) -> bool {
    if !mime.starts_with("text/html") {
        return false;
    }
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    let last_seg = path.rsplit('/').next().unwrap_or("");
    // Non-HTML file extensions (`.png`, `.pdf`, `.jpg`, `.rs`, etc.) should never return `text/html`.
    if let Some((_, ext)) = last_seg.rsplit_once('.')
        && !ext.is_empty()
        && !matches!(ext, "html" | "htm" | "xhtml" | "canvas" | "quip")
    {
        return true;
    }
    let head = String::from_utf8_lossy(&body[..body.len().min(32 * 1024)]);
    let lower = head.to_ascii_lowercase();
    if lower.contains("quip-canvas")
        || lower.contains("id=\"temp:c:")
        || lower.contains("data-section-style")
        || lower.contains("<control ")
    {
        return false;
    }
    if lower.contains("id=\"signin_form\"")
        || lower.contains("action=\"/signin\"")
        || lower.contains("/sso/saml/start")
        || lower.contains("workspaces/signin")
        || lower.contains("<title>sign in to ")
        || lower.contains("slack_signin")
        || lower.contains("/ssb/redirect")
    {
        return true;
    }
    // If stripping `<head>` / `<script>` / `<style>` leaves an empty document, it is a redirect
    // shell rather than a Canvas or readable HTML document.
    crate::slack_files::sanitize_canvas_html(&head)
        .trim()
        .is_empty()
}

fn download_private_file_with_secret(
    url: &str,
    secret_name: &str,
) -> Result<(Vec<u8>, String), SlackApiError> {
    let mut headers = build_headers(secret_name, None);
    headers.push(("Cache-Control".into(), "no-cache".into()));
    let req = HttpRequest {
        method: "GET".into(),
        url: url.to_owned(),
        headers,
        body: None,
        timeout_ms: Some(25_000),
    };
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
    if resp.status == 401 || resp.status == 403 {
        return Err(SlackApiError::Api("token_expired".into()));
    }
    if resp.status >= 400 {
        return Err(SlackApiError::Transport(format!(
            "File download HTTP {}",
            resp.status
        )));
    }
    if resp.body.len() > 16 * 1024 * 1024 {
        return Err(SlackApiError::Transport(
            "File exceeds 16 MiB inline preview limit — open in Slack instead.".into(),
        ));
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
        .unwrap_or_default();
    if looks_like_slack_login_html(url, &resp.body, &mime) {
        return Err(SlackApiError::Api("token_expired".into()));
    }
    Ok((resp.body, mime))
}

/// Downloads a private Slack file or Canvas HTML document (`url_private_download` / `url_private`)
/// strictly from Slack-owned HTTPS hosts using verified Desktop `xoxc-` + `d` cookie when active
/// (matching `files.info` and bypassing missing OAuth `files:read` scopes), with automatic
/// transparent failover between Desktop session and Keychain OAuth token (max 4 MiB).
pub fn download_private_file(url: &str) -> Result<(Vec<u8>, String), SlackApiError> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(SlackApiError::Transport("unsupported file URL".into()));
    };
    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !(host == "files.slack.com" || host == "slack.com" || host.ends_with(".slack.com")) {
        return Err(SlackApiError::Transport(
            "refused non-Slack private file host".into(),
        ));
    }
    let has_desktop =
        host::secret_is_set(SECRET_DESKTOP_TOKEN) && host::secret_is_set(SECRET_COOKIE_D);
    if should_prefer_desktop_for(SECRET_USER_TOKEN) {
        match download_private_file_with_secret(url, SECRET_DESKTOP_TOKEN) {
            Ok(res) => return Ok(res),
            Err(err)
                if (err.is_auth_expired() || matches!(err, SlackApiError::Api(_)))
                    && host::secret_is_set(SECRET_USER_TOKEN) => {}
            Err(err) => return Err(err),
        }
    }
    match download_private_file_with_secret(url, SECRET_USER_TOKEN) {
        Ok(res) => Ok(res),
        Err(err)
            if has_desktop
                && !should_prefer_desktop_for(SECRET_USER_TOKEN)
                && (err.is_auth_expired() || matches!(err, SlackApiError::Api(_))) =>
        {
            download_private_file_with_secret(url, SECRET_DESKTOP_TOKEN).or(Err(err))
        }
        Err(err) => Err(err),
    }
}

/// Searches workspace people via Slack Desktop's `search.modules.people` (works on 100k+
/// Enterprise Grid orgs in a single call for `@` Canvas mention autocomplete).
pub fn search_modules_people(
    workspace_host: Option<&str>,
    query: &str,
    count: u32,
) -> Result<Vec<UserProfile>, SlackApiError> {
    if desktop_search_secret().is_none() {
        return Err(SlackApiError::Api("desktop_session_required".into()));
    }
    let count_str = count.clamp(1, 20).to_string();
    let v = post_desktop_search_form(
        workspace_host,
        "search.modules.people",
        &[
            ("module", "people"),
            ("query", query),
            ("count", count_str.as_str()),
            ("page", "1"),
        ],
        3_500,
    )?;
    let mut out = Vec::new();
    let clean = |s: &str| {
        crate::slack_files::decode_html_entities(s)
            .replace(['\u{e000}', '\u{e001}'], "")
            .trim()
            .to_owned()
    };
    if let Some(items) = v["items"].as_array() {
        for item in items {
            let Some(id) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let profile = &item["profile"];
            let username = item["username"]
                .as_str()
                .or_else(|| item["name"].as_str())
                .map(clean)
                .unwrap_or_else(|| id.to_owned());
            let display_name = profile["display_name_normalized"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| profile["display_name"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| {
                    profile["real_name_normalized"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| profile["real_name"].as_str().filter(|s| !s.is_empty()))
                .map(clean)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| username.clone());
            let title = profile["title"]
                .as_str()
                .map(clean)
                .filter(|s| !s.is_empty());
            let avatar_url = profile["image_72"]
                .as_str()
                .or_else(|| profile["image_48"].as_str())
                .or_else(|| profile["image_32"].as_str())
                .filter(|s| s.starts_with("https://"))
                .map(str::to_owned);
            let status_emoji = profile["status_emoji"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let status_text = profile["status_text"]
                .as_str()
                .map(clean)
                .filter(|s| !s.is_empty());
            out.push(UserProfile {
                id: id.to_owned(),
                username,
                display_name,
                title,
                avatar_url,
                online: false,
                dnd_snoozed: false,
                is_bot: false,
                status_emoji,
                status_text,
                status_expiration: None,
                profile_enriched: true,
            });
        }
    }
    Ok(out)
}

/// Searches workspace channels via Slack Desktop's `search.modules.channels` for `#` Canvas
/// mention autocomplete (includes public and accessible private channels).
pub fn search_modules_channels(
    workspace_host: Option<&str>,
    query: &str,
    count: u32,
) -> Result<Vec<crate::model::CanvasChannelOption>, SlackApiError> {
    if desktop_search_secret().is_none() {
        return Err(SlackApiError::Api("desktop_session_required".into()));
    }
    let count_str = count.clamp(1, 20).to_string();
    let v = post_desktop_search_form(
        workspace_host,
        "search.modules.channels",
        &[
            ("module", "channels"),
            ("query", query),
            ("count", count_str.as_str()),
            ("page", "1"),
        ],
        3_500,
    )?;
    let mut out = Vec::new();
    if let Some(items) = v["items"].as_array() {
        for item in items {
            let Some(id) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(raw_name) = item["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let name = raw_name
                .replace(['\u{e000}', '\u{e001}'], "")
                .trim_start_matches('#')
                .to_owned();
            let is_private = item["is_private"].as_bool().unwrap_or(false)
                || item["is_group"].as_bool().unwrap_or(false)
                || id.starts_with('G');
            out.push(crate::model::CanvasChannelOption {
                id: id.to_owned(),
                name,
                is_private,
            });
        }
    }
    Ok(out)
}

/// Lists workspace custom emojis (`emoji.list`), resolving `alias:...` references to HTTPS URLs.
pub fn list_custom_emojis(
    workspace_host: Option<&str>,
) -> Result<BTreeMap<String, String>, SlackApiError> {
    let v = get_query(workspace_host, "emoji.list", SECRET_USER_TOKEN, &[])?;
    let Some(obj) = v["emoji"].as_object() else {
        return Ok(BTreeMap::new());
    };
    let mut raw: BTreeMap<String, String> = BTreeMap::new();
    for (k, val) in obj {
        if let Some(s) = val.as_str() {
            raw.insert(k.to_ascii_lowercase(), s.to_owned());
        }
    }
    let mut resolved = BTreeMap::new();
    for (name, val) in &raw {
        let mut cur = val.as_str();
        for _ in 0..5 {
            if let Some(target) = cur.strip_prefix("alias:") {
                let target_lower = target.to_ascii_lowercase();
                if let Some(next) = raw.get(&target_lower) {
                    cur = next.as_str();
                    continue;
                }
            }
            break;
        }
        if cur.starts_with("https://") || cur.starts_with("alias:") {
            resolved.insert(name.clone(), cur.to_owned());
        }
    }
    Ok(resolved)
}

/// Fetches a Slack-hosted image asset (`files.slack.com` with Bearer auth, or public
/// `*.slack-edge.com` / `*.slack-imgs.com` without auth) and encodes it as a `data:` URL.
pub fn fetch_slack_asset_data_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let (bytes, resp_mime) =
        if host == "files.slack.com" || host == "slack.com" || host.ends_with(".slack.com") {
            download_private_file(url).ok()?
        } else if host == "slack-edge.com"
            || host.ends_with(".slack-edge.com")
            || host == "slack-imgs.com"
            || host.ends_with(".slack-imgs.com")
        {
            let req = HttpRequest {
                method: "GET".into(),
                url: url.to_owned(),
                headers: vec![("User-Agent".into(), "OpenIDEA-Slack/0.1".into())],
                body: None,
                timeout_ms: Some(10_000),
            };
            let resp = host::fetch(&req).ok()?;
            if resp.status >= 400 || resp.body.is_empty() || resp.body.len() > 2 * 1024 * 1024 {
                return None;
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
                .unwrap_or_default();
            (resp.body, mime)
        } else {
            return None;
        };

    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mime = if resp_mime.starts_with("image/") {
        resp_mime
    } else {
        sniff_image_mime(&bytes).to_owned()
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64_standard_encode(&bytes)
    ))
}

/// Fetches the authenticated user's starred/favorited File & Canvas IDs via Slack Desktop's
/// `files.favorites.list` (`type=all`) so OpenIDEA stays in sync with native Slack stars.
pub fn list_file_favorites(
    workspace_host: Option<&str>,
) -> Result<std::collections::BTreeSet<String>, SlackApiError> {
    if !should_prefer_desktop_for(SECRET_USER_TOKEN) {
        return Err(SlackApiError::Api("desktop_session_required".into()));
    }
    let v = post_form_with_secret_timeout(
        workspace_host,
        "files.favorites.list",
        SECRET_DESKTOP_TOKEN,
        &[("type", "all")],
        4_000,
    )?;
    let mut ids = std::collections::BTreeSet::new();
    if let Some(arr) = v["file_ids"].as_array() {
        for item in arr {
            if let Some(fid) = item.as_str().filter(|s| !s.is_empty()) {
                ids.insert(fid.to_owned());
            }
        }
    }
    Ok(ids)
}

/// Stars (`starred = true`) or unstars (`starred = false`) a Slack File or Canvas via native
/// Slack Desktop's `files.favorites.add` / `files.favorites.remove` (`file_id=F...`).
/// Keeps local starring working silently when no Desktop `xoxc-` session is active (since Slack
/// retired public OAuth file starring).
pub fn set_file_favorite(
    workspace_host: Option<&str>,
    file_id: &str,
    starred: bool,
) -> Result<(), SlackApiError> {
    if !should_prefer_desktop_for(SECRET_USER_TOKEN) {
        return Ok(());
    }
    let method = if starred {
        "files.favorites.add"
    } else {
        "files.favorites.remove"
    };
    let res = post_form_with_secret_timeout(
        workspace_host,
        method,
        SECRET_DESKTOP_TOKEN,
        &[("file_id", file_id)],
        5_000,
    );
    match res {
        Ok(_) => Ok(()),
        Err(ref err)
            if matches!(
                err.api_code(),
                Some(
                    "already_starred" | "not_starred" | "already_in_favorites" | "not_in_favorites"
                )
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

/// Registers this session as an active viewer of a Slack Canvas (`files.open`), subscribing
/// the RTM WebSocket gateway to live `document_update` push events for that Canvas.
pub fn open_canvas_viewer(
    workspace_host: Option<&str>,
    file_id: &str,
    last_updated_ms: i64,
) -> Result<(), SlackApiError> {
    let ts = last_updated_ms.to_string();
    let _ = post_form_with_secret_timeout(
        workspace_host,
        "files.open",
        if should_prefer_desktop_for(SECRET_USER_TOKEN) {
            SECRET_DESKTOP_TOKEN
        } else {
            SECRET_USER_TOKEN
        },
        &[
            ("file_id", file_id),
            ("supports_read_only_check", "true"),
            ("last_updated", ts.as_str()),
        ],
        3_000,
    )?;
    Ok(())
}

/// Unregisters this session as an active viewer of a Slack Canvas (`files.close`).
pub fn close_canvas_viewer(
    workspace_host: Option<&str>,
    file_id: &str,
) -> Result<(), SlackApiError> {
    let _ = post_form_with_secret_timeout(
        workspace_host,
        "files.close",
        if should_prefer_desktop_for(SECRET_USER_TOKEN) {
            SECRET_DESKTOP_TOKEN
        } else {
            SECRET_USER_TOKEN
        },
        &[("file_id", file_id)],
        3_000,
    )?;
    Ok(())
}

/// Creates a new standalone Slack Canvas (`canvases.create`) from Markdown and returns its canvas ID.
pub fn create_canvas(
    workspace_host: Option<&str>,
    title: &str,
    markdown: &str,
) -> Result<String, SlackApiError> {
    let body = serde_json::json!({
        "title": title,
        "document_content": {
            "type": "markdown",
            "markdown": markdown,
        }
    });
    let v = post_json(workspace_host, "canvases.create", SECRET_USER_TOKEN, &body)?;
    v["canvas_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("missing_canvas_id".into()))
}

/// Applies a single Slack `canvases.edit` change (`replace`, `insert_after`, `insert_before`,
/// `delete`, `insert_at_start`, `insert_at_end`, or `rename`).
pub fn edit_canvas_change(
    workspace_host: Option<&str>,
    canvas_id: &str,
    op: &crate::protocol::CanvasEditOperation,
) -> Result<(), SlackApiError> {
    let mut change = serde_json::Map::new();
    change.insert("operation".into(), Value::String(op.operation.clone()));
    if op.operation == "rename" {
        let title_md = op.markdown.as_deref().unwrap_or_default();
        change.insert(
            "title_content".into(),
            serde_json::json!({
                "type": "markdown",
                "markdown": title_md,
            }),
        );
    } else {
        if let Some(sid) = op
            .section_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            change.insert("section_id".into(), Value::String(sid.to_owned()));
        }
        if op.operation != "delete" {
            let md = op.markdown.as_deref().unwrap_or_default();
            change.insert(
                "document_content".into(),
                serde_json::json!({
                    "type": "markdown",
                    "markdown": md,
                }),
            );
        }
    }
    let body = serde_json::json!({
        "canvas_id": canvas_id,
        "changes": [Value::Object(change)],
    });
    // Slack's `canvases.edit` rejects Desktop `xoxc-` tokens (`not_allowed_token_type`).
    // When dual-credential OAuth `SECRET_USER_TOKEN` is present, call OAuth directly to avoid
    // a wasted Desktop round-trip.
    if host::secret_is_set(SECRET_USER_TOKEN) && host::secret_is_set(SECRET_DESKTOP_TOKEN) {
        let _ = post_json_with_secret(workspace_host, "canvases.edit", SECRET_USER_TOKEN, &body)?;
    } else {
        let _ = post_json(workspace_host, "canvases.edit", SECRET_USER_TOKEN, &body)?;
    }
    Ok(())
}

/// Replaces a Slack Canvas's document content with updated Markdown (`canvases.edit`).
pub fn edit_canvas(
    workspace_host: Option<&str>,
    canvas_id: &str,
    markdown: &str,
) -> Result<(), SlackApiError> {
    edit_canvas_change(
        workspace_host,
        canvas_id,
        &crate::protocol::CanvasEditOperation {
            operation: "replace".into(),
            section_id: None,
            markdown: Some(markdown.to_owned()),
        },
    )
}

/// Requests a dynamic Socket Mode `wss://` URL via `apps.connections.open` using `slack_app_token`.
pub fn open_socket_connection() -> Result<String, SlackApiError> {
    let v = post_json(
        None,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RtmConnectInfo {
    pub wss_url: String,
    pub self_user_id: Option<String>,
    pub team_id: Option<String>,
}

/// Opens a Slack Desktop RTM WebSocket ticket (`rtm.connect`) using an `xoxc-` session token
/// (`SECRET_DESKTOP_TOKEN` in dual-credential mode, or `SECRET_USER_TOKEN` in pure-`xoxc-` mode)
/// plus the `d` (`xoxd-`) cookie.
pub fn open_rtm_connection(
    workspace_host: Option<&str>,
    secret_name: &str,
) -> Result<RtmConnectInfo, SlackApiError> {
    let v = post_form_with_secret_timeout(
        workspace_host,
        "rtm.connect",
        secret_name,
        &[("batch_presence_aware", "1"), ("presence_sub", "true")],
        2_500,
    )?;
    let wss_url = v["url"]
        .as_str()
        .filter(|u| u.starts_with("wss://"))
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("missing_wss_url".into()))?;
    Ok(RtmConnectInfo {
        wss_url,
        self_user_id: v["self"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        team_id: v["team"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientCountEntry {
    pub id: String,
    pub last_read: Option<String>,
    pub latest: Option<String>,
    pub has_unreads: bool,
    pub mention_count: u32,
    pub dm_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientCounts {
    pub channels: Vec<ClientCountEntry>,
    pub threads_has_unreads: bool,
    pub threads_mention_count: u32,
}

/// Fetches bulk unread & mention counts across every channel, group DM, and 1:1 DM in 1 call
/// (`client.counts`, available on `xoxc-` + `d` cookie desktop sessions).
pub fn fetch_client_counts(
    workspace_host: Option<&str>,
    secret_name: &str,
) -> Result<ClientCounts, SlackApiError> {
    let v = post_form_with_secret_timeout(
        workspace_host,
        "client.counts",
        secret_name,
        &[
            ("thread_counts_by_channel", "true"),
            ("org_wide_aware", "true"),
            ("include_file_channels", "true"),
        ],
        3_000,
    )?;
    let mut out = ClientCounts {
        channels: Vec::new(),
        threads_has_unreads: v["threads"]["has_unreads"].as_bool().unwrap_or(false),
        threads_mention_count: v["threads"]["mention_count"].as_u64().unwrap_or(0) as u32,
    };
    for bucket in ["channels", "mpims", "ims"] {
        if let Some(arr) = v[bucket].as_array() {
            for item in arr {
                let Some(id) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                out.channels.push(ClientCountEntry {
                    id: id.to_owned(),
                    last_read: item["last_read"]
                        .as_str()
                        .filter(|s| !s.is_empty() && *s != "0000000000.000000")
                        .map(str::to_owned),
                    latest: item["latest"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    has_unreads: item["has_unreads"].as_bool().unwrap_or(false),
                    mention_count: item["mention_count"].as_u64().unwrap_or(0) as u32,
                    dm_count: item["dm_count"].as_u64().unwrap_or(0) as u32,
                });
            }
        }
    }
    Ok(out)
}

/// Result of an OAuth v2 / PKCE code or refresh-token exchange.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthTokenResult {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
}

/// Exchanges a PKCE (`S256`) OAuth v2 user authorization code via `oauth.v2.user.access`
/// (public client — no `client_secret` required).
pub fn exchange_oauth_pkce_code(
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<OAuthTokenResult, SlackApiError> {
    let body = encode_form(&[
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("code_verifier", code_verifier),
    ]);
    let req = HttpRequest {
        method: "POST".into(),
        url: format!("{DEFAULT_API_BASE}/oauth.v2.user.access"),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(body),
        timeout_ms: Some(15_000),
    };
    let resp = host::fetch(&req).map_err(|e| SlackApiError::Transport(format_error(&e)))?;
    parse_oauth_token_response(resp)
}

/// Exchanges a classic OAuth v2 authorization code for a user/bot access token (`oauth.v2.access`).
pub fn exchange_oauth_code(
    client_id: &str,
    code: &str,
    redirect_uri: &str,
) -> Result<OAuthTokenResult, SlackApiError> {
    let body = format!(
        "client_id={}&client_secret={{{{secret:{SECRET_OAUTH_CLIENT_SECRET}}}}}&code={}&redirect_uri={}",
        url_encode(client_id),
        url_encode(code),
        url_encode(redirect_uri),
    );
    let req = HttpRequest {
        method: "POST".into(),
        url: format!("{DEFAULT_API_BASE}/oauth.v2.access"),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(body.into_bytes()),
        timeout_ms: Some(15_000),
    };
    let resp = host::fetch(&req).map_err(|e| SlackApiError::Transport(format_error(&e)))?;
    parse_oauth_token_response(resp)
}

/// Refreshes a rotating Slack OAuth user access token using `{{secret:slack_refresh_token}}`
/// (expanded on egress by the OpenIDEA host without exposing the refresh token to plugin memory).
pub fn refresh_oauth_token(
    client_id: &str,
    flow: crate::model::OAuthFlow,
) -> Result<OAuthTokenResult, SlackApiError> {
    let (method, body) = match flow {
        crate::model::OAuthFlow::Pkce => (
            "oauth.v2.user.access",
            format!(
                "grant_type=refresh_token&client_id={}&refresh_token={{{{secret:{SECRET_REFRESH_TOKEN}}}}}",
                url_encode(client_id),
            ),
        ),
        crate::model::OAuthFlow::Classic => {
            let mut b = format!(
                "grant_type=refresh_token&client_id={}&refresh_token={{{{secret:{SECRET_REFRESH_TOKEN}}}}}",
                url_encode(client_id),
            );
            if host::secret_is_set(SECRET_OAUTH_CLIENT_SECRET) {
                b.push_str(&format!(
                    "&client_secret={{{{secret:{SECRET_OAUTH_CLIENT_SECRET}}}}}"
                ));
            }
            ("oauth.v2.access", b)
        }
    };
    let req = HttpRequest {
        method: "POST".into(),
        url: format!("{DEFAULT_API_BASE}/{method}"),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(body.into_bytes()),
        timeout_ms: Some(15_000),
    };
    let resp = host::fetch(&req).map_err(|e| SlackApiError::Transport(format_error(&e)))?;
    parse_oauth_token_response(resp)
}

/// Parses either RFC 6749 OAuth token JSON (`{"access_token": ...}`) or Slack's wrapped
/// `{"ok": true, "authed_user": {"access_token": ...}}` format.
fn parse_oauth_token_response(
    resp: openidea_plugin::HttpResponse,
) -> Result<OAuthTokenResult, SlackApiError> {
    if resp.status >= 400 {
        if let Ok(json) = serde_json::from_slice::<Value>(&resp.body)
            && let Some(err) = json["error"].as_str()
        {
            let desc = json["error_description"].as_str().unwrap_or(err);
            return Err(SlackApiError::Api(desc.to_owned()));
        }
        return Err(SlackApiError::Transport(format!("HTTP {}", resp.status)));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| SlackApiError::Transport(format!("Invalid OAuth JSON: {e}")))?;
    if json.get("ok").and_then(Value::as_bool) == Some(false) {
        let err = json["error"].as_str().unwrap_or("oauth_exchange_failed");
        return Err(SlackApiError::Api(err.to_owned()));
    }
    if let Some(err) = json.get("error").and_then(Value::as_str) {
        let desc = json["error_description"].as_str().unwrap_or(err);
        return Err(SlackApiError::Api(desc.to_owned()));
    }
    let access_token = json["authed_user"]["access_token"]
        .as_str()
        .or_else(|| json["access_token"].as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| SlackApiError::Api("missing_access_token".into()))?;
    let refresh_token = json["authed_user"]["refresh_token"]
        .as_str()
        .or_else(|| json["refresh_token"].as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let expires_in = json["authed_user"]["expires_in"]
        .as_u64()
        .or_else(|| json["expires_in"].as_u64());
    Ok(OAuthTokenResult {
        access_token,
        refresh_token,
        expires_in,
    })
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
    let reply_users = m["reply_users"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|u| u.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let reactions = m["reactions"]
        .as_array()
        .map(|rs| parse_reactions_array(rs, current_user_id))
        .unwrap_or_default();
    let mentions_me = (!current_user_id.is_empty()
        && text.contains(&format!("<@{current_user_id}>")))
        || text.contains("<!here>")
        || text.contains("<!channel>");
    let permalink = build_permalink(team_url, channel_id, &ts, thread_ts.as_deref());
    let code_anchors = extract_code_anchors(&text);
    let diff_blocks = extract_diff_blocks(&text);
    let mut attachments = crate::link_preview::parse_slack_attachments(m);
    if attachments.is_empty() {
        for url in crate::link_preview::extract_urls(&text).into_iter().take(5) {
            if let Some(synth) = crate::link_preview::synthesize_link_preview(&url) {
                attachments.push(synth);
            }
        }
    }
    Message {
        ts,
        channel_id: channel_id.to_owned(),
        thread_ts,
        user_id,
        author_name,
        text,
        reply_count,
        latest_reply_ts,
        reply_users,
        reactions,
        mentions_me,
        code_anchors,
        diff_blocks,
        attachments,
        permalink,
    }
}
