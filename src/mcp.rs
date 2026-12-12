//! Scoped MCP tools contributed by `dengliu.slack` (`contributes.mcpTools`):
//! - `slack_list_conversations` (read-only)
//! - `slack_read_messages` (read-only; supports channelId, threadTs, or Slack permalink)
//! - `slack_search_messages` (read-only)
//! - `slack_draft_reply` (creates/updates an unsent local draft in the tab for human review — NEVER auto-sends!)
//! - `slack_open_conversation` (opens/focuses a Channel, Thread, or DM editor tab)
use crate::SlackPlugin;
use crate::code_links::parse_permalink;
use crate::model::{ConversationKey, ConversationKind, DraftEntry};
use openidea_plugin::{Error, Invocation};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListConversationsArgs {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    unread_only: bool,
    #[serde(default)]
    query: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadMessagesArgs {
    #[serde(default)]
    channel_id: Option<String>,
    #[serde(default)]
    thread_ts: Option<String>,
    #[serde(default)]
    permalink: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchMessagesArgs {
    query: String,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftReplyArgs {
    channel_id: String,
    #[serde(default)]
    thread_ts: Option<String>,
    text: String,
    #[serde(default = "default_true")]
    open_tab: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenConversationArgs {
    #[serde(default)]
    channel_id: Option<String>,
    #[serde(default)]
    thread_ts: Option<String>,
    #[serde(default)]
    permalink: Option<String>,
    #[serde(default)]
    split: bool,
    #[serde(default = "default_true")]
    focus: bool,
}

fn default_true() -> bool {
    true
}

pub fn dispatch(
    plugin: &mut SlackPlugin,
    tool: &str,
    arguments: &str,
    ctx: &Invocation,
) -> Result<String, Error> {
    plugin.state.ensure_loaded();
    match tool {
        "slack_list_conversations" => list_conversations(plugin, arguments),
        "slack_read_messages" => read_messages(plugin, arguments),
        "slack_search_messages" => search_messages(plugin, arguments),
        "slack_draft_reply" => draft_reply(plugin, arguments, ctx),
        "slack_open_conversation" => open_conversation(plugin, arguments, ctx),
        other => Err(Error::NotFound(format!("unknown Slack MCP tool {other:?}"))),
    }
}

fn list_conversations(plugin: &SlackPlugin, arguments: &str) -> Result<String, Error> {
    let args: ListConversationsArgs = if arguments.trim().is_empty() {
        ListConversationsArgs {
            kind: None,
            unread_only: false,
            query: None,
        }
    } else {
        serde_json::from_str(arguments)
            .map_err(|e| Error::Invalid(format!("invalid arguments: {e}")))?
    };
    let snap = plugin.state.sidebar_snapshot();
    let kind_filter = args.kind.as_deref().unwrap_or("all");
    let query = args.query.as_deref().unwrap_or("").to_ascii_lowercase();

    let match_q = |s: &str| query.is_empty() || s.to_ascii_lowercase().contains(&query);

    let channels: Vec<_> = if kind_filter == "all" || kind_filter == "channel" {
        snap.channels
            .into_iter()
            .filter(|c| {
                (!args.unread_only || c.unread_count > 0 || c.mention_count > 0) && match_q(&c.name)
            })
            .collect()
    } else {
        Vec::new()
    };
    let threads: Vec<_> = if kind_filter == "all" || kind_filter == "thread" {
        snap.threads
            .into_iter()
            .filter(|t| {
                (!args.unread_only || t.unread_count > 0 || t.mention_count > 0)
                    && (match_q(&t.channel_name) || match_q(&t.root_preview))
            })
            .collect()
    } else {
        Vec::new()
    };
    let dms: Vec<_> = if kind_filter == "all" || kind_filter == "dm" {
        snap.dms
            .into_iter()
            .filter(|c| {
                (!args.unread_only || c.unread_count > 0 || c.mention_count > 0) && match_q(&c.name)
            })
            .collect()
    } else {
        Vec::new()
    };

    serde_json::to_string_pretty(&serde_json::json!({
        "authenticated": snap.authenticated,
        "demoMode": snap.demo_mode,
        "syncMode": snap.sync_mode,
        "totalMentions": snap.total_mentions,
        "totalUnread": snap.total_unread,
        "channels": channels,
        "threads": threads,
        "dms": dms,
    }))
    .map_err(|e| Error::Failed(e.to_string()))
}

fn resolve_target(
    plugin: &SlackPlugin,
    channel_id: Option<&str>,
    thread_ts: Option<&str>,
    permalink: Option<&str>,
) -> Result<ConversationKey, Error> {
    if let Some(link) = permalink
        && !link.trim().is_empty()
    {
        let parsed = parse_permalink(link)
            .ok_or_else(|| Error::Invalid("invalid Slack permalink URL".into()))?;
        if let Some(th) = parsed.thread_ts {
            return Ok(ConversationKey::thread(parsed.channel_id, th));
        }
        return Ok(key_for_channel(plugin, &parsed.channel_id, None));
    }
    let ch = channel_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Invalid("provide either `channelId` or `permalink`".into()))?;
    Ok(key_for_channel(
        plugin,
        ch,
        thread_ts.map(str::trim).filter(|s| !s.is_empty()),
    ))
}

fn key_for_channel(
    plugin: &SlackPlugin,
    channel_id: &str,
    thread_ts: Option<&str>,
) -> ConversationKey {
    if let Some(ts) = thread_ts {
        return ConversationKey::thread(channel_id, ts);
    }
    if let Some(conv) = plugin.state.persisted.conversations.get(channel_id) {
        return conv.key();
    }
    if channel_id.starts_with('D') {
        ConversationKey::dm(channel_id, false)
    } else {
        ConversationKey::channel(channel_id, channel_id.starts_with('G'))
    }
}

fn read_messages(plugin: &mut SlackPlugin, arguments: &str) -> Result<String, Error> {
    let args: ReadMessagesArgs = serde_json::from_str(arguments)
        .map_err(|e| Error::Invalid(format!("invalid arguments: {e}")))?;
    let key = resolve_target(
        plugin,
        args.channel_id.as_deref(),
        args.thread_ts.as_deref(),
        args.permalink.as_deref(),
    )?;
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    if !plugin.state.persisted.demo_mode && plugin.state.is_authenticated() {
        let _ = plugin.sync_conversation(&key, limit);
    }
    let key_str = key.as_key_string();
    let msgs = plugin.state.tab_snapshot(&key).messages;
    let start = msgs.len().saturating_sub(limit as usize);
    serde_json::to_string_pretty(&serde_json::json!({
        "tabKey": key_str,
        "kind": key.kind,
        "channelId": key.channel_id,
        "threadTs": key.thread_ts,
        "messages": &msgs[start..],
    }))
    .map_err(|e| Error::Failed(e.to_string()))
}

fn search_messages(plugin: &SlackPlugin, arguments: &str) -> Result<String, Error> {
    let args: SearchMessagesArgs = serde_json::from_str(arguments)
        .map_err(|e| Error::Invalid(format!("invalid arguments: {e}")))?;
    let q = args.query.trim();
    if q.is_empty() {
        return Err(Error::Invalid("query must not be empty".into()));
    }
    let limit = args.limit.unwrap_or(25).clamp(1, 100);
    let mut hits = plugin.search_cached_messages(q, limit as usize);
    if !plugin.state.persisted.demo_mode && plugin.state.is_authenticated() {
        let current_uid = plugin
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.as_str())
            .unwrap_or("");
        let team_url = plugin
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.as_str())
            .unwrap_or("");
        let team_id = plugin
            .state
            .persisted
            .search_team_id
            .as_deref()
            .filter(|t| t.starts_with('T'))
            .or_else(|| {
                plugin
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.team_id.as_str())
                    .filter(|t| t.starts_with('T'))
            });
        if let Ok(remote) = crate::slack_api::search_messages(
            plugin.workspace_host(),
            q,
            limit,
            team_id,
            &plugin.state.persisted.users,
            current_uid,
            team_url,
        ) {
            for m in remote {
                if !hits
                    .iter()
                    .any(|h| h.channel_id == m.channel_id && h.ts == m.ts)
                {
                    hits.push(m);
                }
            }
            hits.truncate(limit as usize);
        }
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "query": q,
        "count": hits.len(),
        "messages": hits,
    }))
    .map_err(|e| Error::Failed(e.to_string()))
}

fn draft_reply(
    plugin: &mut SlackPlugin,
    arguments: &str,
    ctx: &Invocation,
) -> Result<String, Error> {
    let args: DraftReplyArgs = serde_json::from_str(arguments)
        .map_err(|e| Error::Invalid(format!("invalid arguments: {e}")))?;
    if args.text.trim().is_empty() {
        return Err(Error::Invalid("draft `text` must not be empty".into()));
    }
    let key = key_for_channel(plugin, args.channel_id.trim(), args.thread_ts.as_deref());
    let key_str = key.as_key_string();
    plugin.state.persisted.drafts.insert(
        key_str.clone(),
        DraftEntry {
            text: args.text,
            from_agent: true,
            reply_broadcast: false,
        },
    );
    plugin.state.save();

    if args.open_tab {
        let _ = plugin.open_conversation_tab(&key, true, false, ctx);
    } else {
        plugin.push_tab_snapshot(&key);
    }

    serde_json::to_string_pretty(&serde_json::json!({
        "drafted": true,
        "sent": false,
        "tabKey": key_str,
        "note": "Populated local composer draft for human review; no message was sent to Slack."
    }))
    .map_err(|e| Error::Failed(e.to_string()))
}

fn open_conversation(
    plugin: &mut SlackPlugin,
    arguments: &str,
    ctx: &Invocation,
) -> Result<String, Error> {
    let args: OpenConversationArgs = serde_json::from_str(arguments)
        .map_err(|e| Error::Invalid(format!("invalid arguments: {e}")))?;
    let key = resolve_target(
        plugin,
        args.channel_id.as_deref(),
        args.thread_ts.as_deref(),
        args.permalink.as_deref(),
    )?;
    plugin.open_conversation_tab(&key, args.focus, args.split, ctx)?;
    let kind_label = match key.kind {
        ConversationKind::Thread => "thread",
        ConversationKind::Dm | ConversationKind::GroupDm => "dm",
        ConversationKind::Channel | ConversationKind::PrivateChannel => "channel",
    };
    serde_json::to_string_pretty(&serde_json::json!({
        "opened": true,
        "tabKey": key.as_key_string(),
        "kind": kind_label,
    }))
    .map_err(|e| Error::Failed(e.to_string()))
}
