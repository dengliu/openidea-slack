//! Persistent cache and in-memory state manager for the OpenIDEA Slack plugin.
//!
//! Because Wasm plugin instances are reclaimed when idle or after a trap,
//! durable preferences (pinned conversations, muted conversations, unsent drafts,
//! demo mode flag, DND flag, workspace info, cached conversations & messages)
//! are persisted in `host::storage` (well within the 64 MiB limit).
use crate::code_links::{extract_code_anchors, extract_diff_blocks};
use crate::model::{
    BadgeMode, Conversation, ConversationKey, ConversationKind, DraftEntry, Message, OAuthFlow,
    PluginSettings, Reaction, SidebarSnapshot, SyncMode, TabSnapshot, ThreadSummary, UserProfile,
    WorkspaceInfo,
};
use openidea_plugin::host;
use openidea_plugin::views::TabBadge;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const STORAGE_STATE_KEY: &str = "slack.state.v1";
const MAX_CACHED_MESSAGES_PER_KEY: usize = 120;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub workspace: Option<WorkspaceInfo>,
    #[serde(default)]
    pub preferred_workspace_host: Option<String>,
    pub demo_mode: bool,
    pub dnd_enabled: bool,
    pub pinned_keys: BTreeSet<String>,
    pub muted_keys: BTreeSet<String>,
    pub drafts: BTreeMap<String, DraftEntry>,
    pub users: BTreeMap<String, UserProfile>,
    pub conversations: BTreeMap<String, Conversation>,
    pub threads: BTreeMap<String, ThreadSummary>,
    /// Cached messages keyed by `ConversationKey::as_key_string()` (`ch:...`, `th:...`, `dm:...`).
    pub messages: BTreeMap<String, Vec<Message>>,
}

#[derive(Default)]
pub struct SlackState {
    pub persisted: PersistedState,
    pub settings: PluginSettings,
    pub sync_mode: SyncMode,
    pub open_tabs: BTreeSet<String>,
    pub visible_tabs: BTreeSet<String>,
    pub active_tab_key: Option<String>,
    pub last_error: Option<String>,
    pub rate_limited_hint: Option<String>,
    pub signing_in: bool,
    pub loaded: bool,
    pub next_demo_seq: u64,
}

impl SlackState {
    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.reload_settings();
        if let Ok(Some(raw)) = host::storage::get(STORAGE_STATE_KEY)
            && let Ok(parsed) = serde_json::from_str::<PersistedState>(&raw)
        {
            self.persisted = parsed;
        }
        if self.persisted.demo_mode {
            self.sync_mode = SyncMode::Demo;
        } else if host::secret_is_set(crate::slack_api::SECRET_USER_TOKEN) {
            self.sync_mode = SyncMode::Polling;
        }
        self.apply_repo_channel_flags();
    }

    pub fn save(&self) {
        if let Ok(raw) = serde_json::to_string(&self.persisted) {
            let _ = host::storage::set(STORAGE_STATE_KEY, &raw);
        }
    }

    pub fn reload_settings(&mut self) {
        let mut s = PluginSettings::default();
        if let Some(raw) = host::setting("workspaceHost")
            && let Ok(text) = serde_json::from_str::<String>(&raw)
        {
            s.workspace_host =
                crate::slack_api::normalize_workspace_host(&text).unwrap_or_default();
        }
        if let Some(raw) = host::setting("repoChannels")
            && let Ok(text) = serde_json::from_str::<String>(&raw)
        {
            s.repo_channels = text
                .split(',')
                .map(|c| c.trim().trim_start_matches('#').to_ascii_lowercase())
                .filter(|c| !c.is_empty())
                .collect();
        }
        if let Some(raw) = host::setting("activePollIntervalSec")
            && let Ok(v) = serde_json::from_str::<u32>(&raw)
        {
            s.active_poll_interval_sec = v.clamp(3, 120);
        }
        if let Some(raw) = host::setting("backgroundPollIntervalSec")
            && let Ok(v) = serde_json::from_str::<u32>(&raw)
        {
            s.background_poll_interval_sec = v.clamp(15, 300);
        }
        if let Some(raw) = host::setting("enableSocketMode")
            && let Ok(v) = serde_json::from_str::<bool>(&raw)
        {
            s.enable_socket_mode = v;
        }
        if let Some(raw) = host::setting("badgeMode") {
            s.badge_mode = BadgeMode::from_setting(&raw);
        }
        if let Some(raw) = host::setting("redactSecretsOnShare")
            && let Ok(v) = serde_json::from_str::<bool>(&raw)
        {
            s.redact_secrets_on_share = v;
        }
        if let Some(raw) = host::setting("agentProvider")
            && let Ok(v) = serde_json::from_str::<String>(&raw)
            && !v.trim().is_empty()
        {
            s.agent_provider = v;
        }
        if let Some(raw) = host::setting("oauthClientId")
            && let Ok(v) = serde_json::from_str::<String>(&raw)
        {
            s.oauth_client_id = v.trim().to_owned();
        }
        if let Some(raw) = host::setting("oauthFlow") {
            s.oauth_flow = OAuthFlow::from_setting(&raw);
        }
        if let Some(raw) = host::setting("oauthLoopbackPort")
            && let Ok(v) = serde_json::from_str::<u32>(&raw)
        {
            s.oauth_loopback_port = if v == 0 || (1024..=65535).contains(&v) {
                v as u16
            } else {
                3118
            };
        }
        if let Some(raw) = host::setting("oauthRedirectProxyUrl")
            && let Ok(v) = serde_json::from_str::<String>(&raw)
        {
            s.oauth_redirect_proxy_url = v.trim().to_owned();
        }
        self.settings = s;
        self.apply_repo_channel_flags();
    }

    pub fn apply_repo_channel_flags(&mut self) {
        let pinned_keys = &self.persisted.pinned_keys;
        let muted_keys = &self.persisted.muted_keys;
        for conv in self.persisted.conversations.values_mut() {
            let key = conv.key().as_key_string();
            conv.is_pinned = pinned_keys.contains(&key);
            conv.is_muted = muted_keys.contains(&key);
            let bare = conv.name.trim_start_matches('#').to_ascii_lowercase();
            let id_lower = conv.id.to_ascii_lowercase();
            conv.is_repo_channel = self
                .settings
                .repo_channels
                .iter()
                .any(|r| *r == bare || *r == id_lower);
        }
        for th in self.persisted.threads.values_mut() {
            let key = th.key().as_key_string();
            th.is_pinned = pinned_keys.contains(&key);
            th.is_muted = muted_keys.contains(&key);
        }
    }

    pub fn is_authenticated(&self) -> bool {
        self.persisted.demo_mode || host::secret_is_set(crate::slack_api::SECRET_USER_TOKEN)
    }

    pub fn upsert_conversations(&mut self, incoming: Vec<Conversation>) {
        for mut conv in incoming {
            let key = conv.key().as_key_string();
            conv.is_pinned = self.persisted.pinned_keys.contains(&key);
            conv.is_muted = self.persisted.muted_keys.contains(&key);
            if let Some(existing) = self.persisted.conversations.get(&conv.id) {
                if conv.mention_count == 0 {
                    conv.mention_count = existing.mention_count;
                }
                if conv.latest_ts.is_none() {
                    conv.latest_ts = existing.latest_ts.clone();
                }
                if conv.latest_preview.is_none() {
                    conv.latest_preview = existing.latest_preview.clone();
                }
            }
            self.persisted.conversations.insert(conv.id.clone(), conv);
        }
        self.apply_repo_channel_flags();
    }

    pub fn merge_messages(&mut self, key: &ConversationKey, incoming: Vec<Message>) -> bool {
        let key_str = key.as_key_string();
        let list = self.persisted.messages.entry(key_str.clone()).or_default();
        let mut changed = false;
        for msg in incoming {
            if let Some(slot) = list.iter_mut().find(|m| m.ts == msg.ts) {
                if *slot != msg {
                    *slot = msg;
                    changed = true;
                }
            } else {
                list.push(msg);
                changed = true;
            }
        }
        if changed {
            list.sort_by(|a, b| a.ts.cmp(&b.ts));
            if list.len() > MAX_CACHED_MESSAGES_PER_KEY {
                let drop_count = list.len() - MAX_CACHED_MESSAGES_PER_KEY;
                list.drain(0..drop_count);
            }
        }

        // Discover active threads from channel history automatically so the sidebar Threads section stays populated.
        if !matches!(key.kind, ConversationKind::Thread) {
            let channel_name = self
                .persisted
                .conversations
                .get(&key.channel_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("#{}", key.channel_id));
            let discovered: Vec<ThreadSummary> = self
                .persisted
                .messages
                .get(&key_str)
                .into_iter()
                .flatten()
                .filter(|m| m.reply_count > 0)
                .map(|m| {
                    let th_key = ConversationKey::thread(&key.channel_id, &m.ts).as_key_string();
                    let existing = self.persisted.threads.get(&th_key);
                    ThreadSummary {
                        channel_id: key.channel_id.clone(),
                        channel_name: channel_name.clone(),
                        thread_ts: m.ts.clone(),
                        root_author: m.author_name.clone(),
                        root_preview: first_line(&m.text, 96),
                        reply_count: m.reply_count,
                        latest_reply_ts: m.latest_reply_ts.clone().unwrap_or_else(|| m.ts.clone()),
                        unread_count: existing.map(|t| t.unread_count).unwrap_or(0),
                        mention_count: existing.map(|t| t.mention_count).unwrap_or(0),
                        is_pinned: self.persisted.pinned_keys.contains(&th_key),
                        is_muted: self.persisted.muted_keys.contains(&th_key),
                    }
                })
                .collect();
            for th in discovered {
                let th_key = th.key().as_key_string();
                self.persisted.threads.insert(th_key, th);
            }
            if let Some(latest) = self
                .persisted
                .messages
                .get(&key_str)
                .and_then(|v| v.last())
                .cloned()
                && let Some(conv) = self.persisted.conversations.get_mut(&key.channel_id)
            {
                conv.latest_ts = Some(latest.ts.clone());
                conv.latest_preview = Some(first_line(&latest.text, 96));
            }
        } else if let Some(thread_ts) = &key.thread_ts
            && let Some(msgs) = self.persisted.messages.get(&key_str)
            && let Some(root) = msgs.first()
        {
            let channel_name = self
                .persisted
                .conversations
                .get(&key.channel_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("#{}", key.channel_id));
            let reply_count = msgs.len().saturating_sub(1) as u32;
            let latest_reply_ts = msgs
                .last()
                .map(|m| m.ts.clone())
                .unwrap_or_else(|| thread_ts.clone());
            let entry = self
                .persisted
                .threads
                .entry(key_str.clone())
                .or_insert_with(|| ThreadSummary {
                    channel_id: key.channel_id.clone(),
                    channel_name: channel_name.clone(),
                    thread_ts: thread_ts.clone(),
                    root_author: root.author_name.clone(),
                    root_preview: first_line(&root.text, 96),
                    reply_count,
                    latest_reply_ts: latest_reply_ts.clone(),
                    unread_count: 0,
                    mention_count: 0,
                    is_pinned: self.persisted.pinned_keys.contains(&key_str),
                    is_muted: self.persisted.muted_keys.contains(&key_str),
                });
            entry.reply_count = entry.reply_count.max(reply_count);
            entry.latest_reply_ts = latest_reply_ts;
        }
        changed
    }

    /// Marks a channel, thread, or DM read locally (clearing unread & mention counts).
    pub fn mark_key_read(&mut self, key: &ConversationKey) -> Option<String> {
        let key_str = key.as_key_string();
        if matches!(key.kind, ConversationKind::Thread) {
            if let Some(th) = self.persisted.threads.get_mut(&key_str) {
                th.unread_count = 0;
                th.mention_count = 0;
            }
            return None;
        }
        let latest = self
            .persisted
            .messages
            .get(&key_str)
            .and_then(|v| v.last().map(|m| m.ts.clone()))
            .or_else(|| {
                self.persisted
                    .conversations
                    .get(&key.channel_id)
                    .and_then(|c| c.latest_ts.clone())
            });
        if let Some(conv) = self.persisted.conversations.get_mut(&key.channel_id) {
            conv.unread_count = 0;
            conv.mention_count = 0;
            if let Some(ts) = &latest {
                conv.last_read_ts = Some(ts.clone());
            }
        }
        latest
    }

    pub fn mark_all_read(&mut self) {
        for conv in self.persisted.conversations.values_mut() {
            conv.unread_count = 0;
            conv.mention_count = 0;
        }
        for th in self.persisted.threads.values_mut() {
            th.unread_count = 0;
            th.mention_count = 0;
        }
    }

    /// Records an incoming message (e.g. from Socket Mode or polling) and updates unread/mention counters
    /// when the tab is not currently visible. Returns the updated tab badge for that key.
    pub fn record_incoming_message(&mut self, key: &ConversationKey, msg: Message) -> TabBadge {
        let key_str = key.as_key_string();
        let is_self = self
            .persisted
            .workspace
            .as_ref()
            .is_some_and(|w| !w.user_id.is_empty() && w.user_id == msg.user_id);
        let is_visible = self.visible_tabs.contains(&key_str);
        let is_mention = msg.mentions_me || key.kind.is_dm();
        let ts = msg.ts.clone();
        let preview = first_line(&msg.text, 96);

        self.merge_messages(key, vec![msg]);

        if !is_self && !is_visible {
            if matches!(key.kind, ConversationKind::Thread) {
                if let Some(th) = self.persisted.threads.get_mut(&key_str) {
                    th.unread_count = th.unread_count.saturating_add(1);
                    if is_mention {
                        th.mention_count = th.mention_count.saturating_add(1);
                    }
                    th.latest_reply_ts = ts;
                }
            } else if let Some(conv) = self.persisted.conversations.get_mut(&key.channel_id) {
                conv.unread_count = conv.unread_count.saturating_add(1);
                if is_mention {
                    conv.mention_count = conv.mention_count.saturating_add(1);
                }
                conv.latest_ts = Some(ts);
                conv.latest_preview = Some(preview);
            }
        }
        self.tab_badge_for(&key_str)
    }

    pub fn tab_badge_for(&self, key_str: &str) -> TabBadge {
        if self.persisted.dnd_enabled || self.settings.badge_mode == BadgeMode::None {
            return TabBadge::None;
        }
        if self.persisted.muted_keys.contains(key_str) {
            return TabBadge::None;
        }
        let (unread, mentions) = self.counts_for(key_str);
        if mentions > 0 {
            TabBadge::Accent
        } else if unread > 0 && self.settings.badge_mode == BadgeMode::All {
            TabBadge::Neutral
        } else if unread > 0 && key_str.starts_with("dm:") {
            TabBadge::Accent
        } else if unread > 0 {
            TabBadge::Neutral
        } else {
            TabBadge::None
        }
    }

    pub fn tab_badge_tooltip(&self, key_str: &str) -> Option<String> {
        let (unread, mentions) = self.counts_for(key_str);
        if mentions > 0 {
            Some(if mentions == 1 {
                "1 mention".into()
            } else {
                format!("{mentions} mentions")
            })
        } else if unread > 0 {
            Some(if unread == 1 {
                "1 unread message".into()
            } else {
                format!("{unread} unread messages")
            })
        } else {
            None
        }
    }

    fn counts_for(&self, key_str: &str) -> (u32, u32) {
        if let Some(th) = self.persisted.threads.get(key_str) {
            return (th.unread_count, th.mention_count);
        }
        if let Some(parsed) = ConversationKey::parse(key_str)
            && let Some(conv) = self.persisted.conversations.get(&parsed.channel_id)
        {
            return (conv.unread_count, conv.mention_count);
        }
        (0, 0)
    }

    pub fn totals(&self) -> (u32, u32) {
        let mut mentions = 0u32;
        let mut unread = 0u32;
        for conv in self.persisted.conversations.values() {
            if conv.is_muted {
                continue;
            }
            unread = unread.saturating_add(conv.unread_count);
            mentions = mentions.saturating_add(conv.mention_count);
            if conv.kind.is_dm() && conv.mention_count == 0 && conv.unread_count > 0 {
                mentions = mentions.saturating_add(conv.unread_count);
            }
        }
        for th in self.persisted.threads.values() {
            if th.is_muted {
                continue;
            }
            unread = unread.saturating_add(th.unread_count);
            mentions = mentions.saturating_add(th.mention_count);
        }
        (mentions, unread)
    }

    pub fn sidebar_badge(&self) -> Option<String> {
        if self.persisted.dnd_enabled || self.settings.badge_mode == BadgeMode::None {
            return None;
        }
        let (mentions, unread) = self.totals();
        let count = match self.settings.badge_mode {
            BadgeMode::Mentions => mentions,
            BadgeMode::All => unread.max(mentions),
            BadgeMode::None => 0,
        };
        if count == 0 {
            None
        } else if count > 99 {
            Some("99+".into())
        } else {
            Some(count.to_string())
        }
    }

    pub fn sidebar_snapshot(&self) -> SidebarSnapshot {
        let mut channels: Vec<Conversation> = self
            .persisted
            .conversations
            .values()
            .filter(|c| {
                matches!(
                    c.kind,
                    ConversationKind::Channel | ConversationKind::PrivateChannel
                )
            })
            .cloned()
            .collect();
        channels.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| b.is_repo_channel.cmp(&a.is_repo_channel))
                .then_with(|| b.mention_count.cmp(&a.mention_count))
                .then_with(|| b.unread_count.cmp(&a.unread_count))
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut dms: Vec<Conversation> = self
            .persisted
            .conversations
            .values()
            .filter(|c| c.kind.is_dm())
            .cloned()
            .collect();
        dms.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| b.unread_count.cmp(&a.unread_count))
                .then_with(|| b.online.cmp(&a.online))
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut threads: Vec<ThreadSummary> = self.persisted.threads.values().cloned().collect();
        threads.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| b.mention_count.cmp(&a.mention_count))
                .then_with(|| b.unread_count.cmp(&a.unread_count))
                .then_with(|| b.latest_reply_ts.cmp(&a.latest_reply_ts))
        });

        let (total_mentions, total_unread) = self.totals();
        let workspace_host = if !self.settings.workspace_host.is_empty() {
            self.settings.workspace_host.clone()
        } else {
            self.persisted
                .preferred_workspace_host
                .clone()
                .unwrap_or_default()
        };
        SidebarSnapshot {
            authenticated: self.is_authenticated(),
            demo_mode: self.persisted.demo_mode,
            signing_in: self.signing_in,
            workspace_host,
            oauth_ready: !self.settings.oauth_client_id.is_empty(),
            has_app_token: host::secret_is_set(crate::slack_api::SECRET_APP_TOKEN),
            sync_mode: self.sync_mode,
            dnd_enabled: self.persisted.dnd_enabled,
            rate_limited_until_hint: self.rate_limited_hint.clone(),
            last_error: self.last_error.clone(),
            workspace: self.persisted.workspace.clone(),
            total_mentions,
            total_unread,
            active_tab_key: self.active_tab_key.clone(),
            open_tab_keys: self.open_tabs.iter().cloned().collect(),
            channels,
            threads,
            dms,
        }
    }

    pub fn tab_snapshot(&self, key: &ConversationKey) -> TabSnapshot {
        let key_str = key.as_key_string();
        let conv = self.persisted.conversations.get(&key.channel_id);
        let thread = self.persisted.threads.get(&key_str);

        let channel_name = conv
            .map(|c| c.tab_title())
            .or_else(|| thread.map(|t| t.channel_name.clone()))
            .unwrap_or_else(|| format!("#{}", key.channel_id));

        let (title, subtitle, online) = match key.kind {
            ConversationKind::Thread => {
                let t = thread
                    .map(ThreadSummary::tab_title)
                    .unwrap_or_else(|| format!("{channel_name}: Thread"));
                let sub = thread.map(|th| format!("{} replies in {channel_name}", th.reply_count));
                (t, sub, None)
            }
            ConversationKind::Dm | ConversationKind::GroupDm => {
                let t = conv
                    .map(Conversation::tab_title)
                    .unwrap_or_else(|| format!("@{}", key.channel_id));
                let sub = conv.and_then(|c| {
                    c.peer_user_id
                        .as_ref()
                        .and_then(|uid| self.persisted.users.get(uid))
                        .and_then(|u| u.title.clone())
                });
                (t, sub, conv.map(|c| c.online))
            }
            ConversationKind::Channel | ConversationKind::PrivateChannel => {
                let t = conv
                    .map(Conversation::tab_title)
                    .unwrap_or_else(|| channel_name.clone());
                let sub = conv.and_then(|c| c.topic.clone().or_else(|| c.purpose.clone()));
                (t, sub, None)
            }
        };

        let users = self
            .persisted
            .users
            .iter()
            .map(|(id, u)| (id.clone(), u.display_name.clone()))
            .collect();

        TabSnapshot {
            tab_key: key_str.clone(),
            tab_id: key.tab_id().to_owned(),
            kind: key.kind,
            channel_id: key.channel_id.clone(),
            channel_name,
            thread_ts: key.thread_ts.clone(),
            title,
            subtitle,
            online,
            is_pinned: self.persisted.pinned_keys.contains(&key_str),
            is_muted: self.persisted.muted_keys.contains(&key_str),
            demo_mode: self.persisted.demo_mode,
            sync_mode: self.sync_mode,
            dnd_enabled: self.persisted.dnd_enabled,
            current_user_id: self
                .persisted
                .workspace
                .as_ref()
                .map(|w| w.user_id.clone())
                .unwrap_or_default(),
            workspace_url: self
                .persisted
                .workspace
                .as_ref()
                .map(|w| w.team_url.clone()),
            messages: self
                .persisted
                .messages
                .get(&key_str)
                .cloned()
                .unwrap_or_default(),
            draft: self
                .persisted
                .drafts
                .get(&key_str)
                .cloned()
                .unwrap_or_default(),
            users,
            last_error: self.last_error.clone(),
        }
    }

    /// Seeds a realistic code-centric demo workspace so users can explore the
    /// Agents-style sidebar and Channel/Thread/DM editor tabs immediately.
    pub fn load_demo_workspace(&mut self) {
        self.persisted.demo_mode = true;
        self.sync_mode = SyncMode::Demo;
        self.last_error = None;
        self.persisted.workspace = Some(WorkspaceInfo {
            team_id: "T0DEMO".into(),
            enterprise_id: None,
            team_name: "Acme Engineering (Demo)".into(),
            team_url: "https://acme-eng.slack.com".into(),
            user_id: "U_ME".into(),
            user_name: "you".into(),
        });

        let users = [
            UserProfile {
                id: "U_ME".into(),
                username: "you".into(),
                display_name: "You".into(),
                title: Some("Staff Engineer".into()),
                online: true,
                is_bot: false,
            },
            UserProfile {
                id: "U_ALEX".into(),
                username: "alex".into(),
                display_name: "Alex Rivera".into(),
                title: Some("Backend Lead".into()),
                online: true,
                is_bot: false,
            },
            UserProfile {
                id: "U_MAYA".into(),
                username: "maya".into(),
                display_name: "Maya Chen".into(),
                title: Some("SRE On-Call".into()),
                online: true,
                is_bot: false,
            },
            UserProfile {
                id: "U_SAM".into(),
                username: "sam".into(),
                display_name: "Sam Patel".into(),
                title: Some("Payments Engineer".into()),
                online: false,
                is_bot: false,
            },
        ];
        self.persisted.users.clear();
        for u in users {
            self.persisted.users.insert(u.id.clone(), u);
        }

        let make_msg = |ch: &str,
                        ts: &str,
                        th: Option<&str>,
                        uid: &str,
                        author: &str,
                        text: &str,
                        replies: u32,
                        mention: bool| {
            Message {
                ts: ts.into(),
                channel_id: ch.into(),
                thread_ts: th.map(str::to_owned),
                user_id: uid.into(),
                author_name: author.into(),
                code_anchors: extract_code_anchors(text),
                diff_blocks: extract_diff_blocks(text),
                text: text.into(),
                reply_count: replies,
                latest_reply_ts: if replies > 0 {
                    Some("1765392420.000300".into())
                } else {
                    None
                },
                reactions: if replies > 0 {
                    vec![Reaction {
                        name: "eyes".into(),
                        count: 2,
                        reacted_by_me: false,
                    }]
                } else {
                    Vec::new()
                },
                mentions_me: mention,
                permalink: Some(format!(
                    "https://acme-eng.slack.com/archives/{ch}/p{}",
                    ts.replace('.', "")
                )),
            }
        };

        self.persisted.conversations.clear();
        self.persisted.threads.clear();
        self.persisted.messages.clear();

        let conversations = vec![
            Conversation {
                id: "C_ALERTS".into(),
                kind: ConversationKind::Channel,
                name: "#backend-alerts".into(),
                topic: Some("Production errors, deploys & checkout SLOs".into()),
                purpose: None,
                peer_user_id: None,
                online: false,
                unread_count: 2,
                mention_count: 1,
                last_read_ts: Some("1765392000.000100".into()),
                latest_ts: Some("1765392300.000200".into()),
                latest_preview: Some("NullPointerException in OrderService.java:142".into()),
                is_repo_channel: true,
                is_pinned: true,
                is_muted: false,
                member_count: Some(24),
            },
            Conversation {
                id: "C_REVIEWS".into(),
                kind: ConversationKind::Channel,
                name: "#pr-reviews".into(),
                topic: Some("Fast code reviews for core services".into()),
                purpose: None,
                peer_user_id: None,
                online: false,
                unread_count: 1,
                mention_count: 0,
                last_read_ts: None,
                latest_ts: Some("1765391800.000100".into()),
                latest_preview: Some("Can someone sanity-check src/retry.rs:58?".into()),
                is_repo_channel: true,
                is_pinned: false,
                is_muted: false,
                member_count: Some(18),
            },
            Conversation {
                id: "D_ALEX".into(),
                kind: ConversationKind::Dm,
                name: "@Alex Rivera".into(),
                topic: None,
                purpose: None,
                peer_user_id: Some("U_ALEX".into()),
                online: true,
                unread_count: 1,
                mention_count: 1,
                last_read_ts: None,
                latest_ts: Some("1765392500.000100".into()),
                latest_preview: Some("Are you free to pair on the retry backoff PR?".into()),
                is_repo_channel: false,
                is_pinned: true,
                is_muted: false,
                member_count: Some(2),
            },
            Conversation {
                id: "D_SAM".into(),
                kind: ConversationKind::Dm,
                name: "@Sam Patel".into(),
                topic: None,
                purpose: None,
                peer_user_id: Some("U_SAM".into()),
                online: false,
                unread_count: 0,
                mention_count: 0,
                last_read_ts: Some("1765391000.000100".into()),
                latest_ts: Some("1765391000.000100".into()),
                latest_preview: Some("Shipped the idempotency migration cleanly!".into()),
                is_repo_channel: false,
                is_pinned: false,
                is_muted: false,
                member_count: Some(2),
            },
        ];

        self.persisted.pinned_keys.insert("ch:C_ALERTS".into());
        self.persisted.pinned_keys.insert("dm:D_ALEX".into());

        for c in conversations {
            self.persisted.conversations.insert(c.id.clone(), c);
        }

        let alerts_key = ConversationKey::channel("C_ALERTS", false);
        self.merge_messages(
            &alerts_key,
            vec![
                make_msg(
                    "C_ALERTS",
                    "1765392100.000100",
                    None,
                    "U_MAYA",
                    "Maya Chen",
                    "<@U_ME> Seeing a spike in checkout 500s right after deploy `8f3c21a`:\n`at com.acme.OrderService.pay(OrderService.java:142)`",
                    2,
                    true,
                ),
                make_msg(
                    "C_ALERTS",
                    "1765392300.000200",
                    None,
                    "U_ALEX",
                    "Alex Rivera",
                    "Reproduced locally — proposed guard:\n```diff\n--- a/OrderService.java\n+++ b/OrderService.java\n@@ -140,3 +140,4 @@\n     public Receipt pay(Order order) {\n-        return gateway.charge(order.coupon().code());\n+        String code = order.coupon() != null ? order.coupon().code() : \"\";\n+        return gateway.charge(code);\n     }\n```",
                    0,
                    false,
                ),
            ],
        );

        let thread_key = ConversationKey::thread("C_ALERTS", "1765392100.000100");
        self.merge_messages(
            &thread_key,
            vec![
                make_msg(
                    "C_ALERTS",
                    "1765392100.000100",
                    Some("1765392100.000100"),
                    "U_MAYA",
                    "Maya Chen",
                    "<@U_ME> Seeing a spike in checkout 500s right after deploy `8f3c21a`:\n`at com.acme.OrderService.pay(OrderService.java:142)`",
                    2,
                    true,
                ),
                make_msg(
                    "C_ALERTS",
                    "1765392240.000200",
                    Some("1765392100.000100"),
                    "U_ALEX",
                    "Alex Rivera",
                    "Looks like guest checkout orders have `coupon == null` when promo flag is disabled in `src/checkout/config.ts:34`.",
                    0,
                    false,
                ),
                make_msg(
                    "C_ALERTS",
                    "1765392420.000300",
                    Some("1765392100.000100"),
                    "U_MAYA",
                    "Maya Chen",
                    "<@U_ME> Can you confirm if we should guard in `OrderService.java:142` or roll back?",
                    0,
                    true,
                ),
            ],
        );
        if let Some(th) = self.persisted.threads.get_mut(&thread_key.as_key_string()) {
            th.unread_count = 1;
            th.mention_count = 1;
        }

        let reviews_key = ConversationKey::channel("C_REVIEWS", false);
        self.merge_messages(
            &reviews_key,
            vec![make_msg(
                "C_REVIEWS",
                "1765391800.000100",
                None,
                "U_SAM",
                "Sam Patel",
                "Can someone sanity-check jitter bounds in `src/retry.rs:58` before we merge?",
                0,
                false,
            )],
        );

        let dm_alex = ConversationKey::dm("D_ALEX", false);
        self.merge_messages(
            &dm_alex,
            vec![make_msg(
                "D_ALEX",
                "1765392500.000100",
                None,
                "U_ALEX",
                "Alex Rivera",
                "Hey! Are you free to pair on the retry backoff PR? Left a note on `src/retry.rs:58`.",
                0,
                true,
            )],
        );

        let dm_sam = ConversationKey::dm("D_SAM", false);
        self.merge_messages(
            &dm_sam,
            vec![make_msg(
                "D_SAM",
                "1765391000.000100",
                None,
                "U_SAM",
                "Sam Patel",
                "Shipped the idempotency migration cleanly!",
                0,
                false,
            )],
        );

        self.save();
    }
}

pub fn first_line(text: &str, max_chars: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= max_chars {
        line.to_owned()
    } else {
        let mut s: String = line.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}
