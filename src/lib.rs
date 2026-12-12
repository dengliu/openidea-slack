//! OpenIDEA Slack plugin (`dengliu.slack`):
//! Agents-inspired right-hand sidebar managing channels, active threads and 1:1/group DMs,
//! with each conversation opening as a keyed, splittable editor tab (`[[contributes.webTabs]]`, API 1.23).
pub mod code_links;
pub mod datadog_chart;
pub mod desktop_cookies;
pub mod desktop_session;
pub mod link_preview;
pub mod mcp;
pub mod model;
pub mod pkce;
pub mod protocol;
pub mod provider_auth;
pub mod rate_limit;
pub mod redaction;
pub mod slack_api;
pub mod slack_files;
pub mod slack_sections;
pub mod state;

use crate::code_links::{extract_code_anchors, extract_diff_blocks};
use crate::model::{
    ConversationKey, ConversationKind, DraftEntry, LinkPreview, Message, OAuthFlow,
    ProviderAuthState, SlackFile, SlackFileKind, SyncMode,
};
use crate::pkce::PkceChallenge;
use crate::protocol::{
    FileTabCommand, FileTabOutbound, SidebarCommand, SidebarOutbound, TabCommand, TabOutbound,
};
use crate::provider_auth::{
    DevicePollOutcome, PendingGitHubAuth, ProviderFetchResult, SECRET_DATADOG_API_KEY,
    SECRET_DATADOG_APP_KEY, SECRET_DATADOG_OAUTH_TOKEN, SECRET_DATADOG_REFRESH_TOKEN,
    SECRET_GITHUB_TOKEN,
};
use crate::redaction::scan_and_redact;
use crate::slack_api::{
    SECRET_APP_TOKEN, SECRET_COOKIE_D, SECRET_DESKTOP_ORG_TOKEN, SECRET_DESKTOP_TOKEN,
    SECRET_REFRESH_TOKEN, SECRET_USER_TOKEN, SlackApiError,
};
use crate::state::{CachedFileContent, SlackState};
use openidea_plugin::host::{WebSocket, WebSocketRequest};
use openidea_plugin::search::{SearchItem, SearchPage, SearchProvider, SearchTarget};
use openidea_plugin::views::{TabPlacement, View, ViewEvent, Viewport, Views, WebTab, WebTabPatch};
use openidea_plugin::{
    ContentDiff, Context, Error, Event, EventKind, Invocation, McpProvider, NotificationAction,
    NotificationLevel, PickItem, Plugin, StatusItem, StatusMenuEntry, host, register_plugin,
};
use serde_json::Value;

const SIDEBAR_VIEW_ID: &str = "slack";
const FILE_TAB_ID: &str = "file";
const STATUS_ITEM_ID: &str = "slack-status";
const TIMER_ACTIVE_POLL: &str = "slack-poll-active";
const TIMER_SEARCH_POLL: &str = "slack-poll-search";
const TIMER_BG_POLL: &str = "slack-poll-bg";
const TIMER_ENRICH_DRAIN: &str = "slack-enrich-drain";
const TIMER_UNFURL_REFRESH: &str = "slack-unfurl-refresh";
const TIMER_GITHUB_DEVICE_POLL: &str = "slack-github-device-poll";
const TIMER_SOCKET_RECONNECT: &str = "slack-socket-reconnect";
const TIMER_RTM_PING: &str = "slack-rtm-ping";
const TIMER_RTM_RECONCILE: &str = "slack-rtm-reconcile";
const TIMER_CANVAS_LIVE_SYNC: &str = "slack-canvas-live-sync";
const TIMER_CANVAS_POLL: &str = "slack-canvas-poll";
const TIMER_FAVORITES_SYNC: &str = "slack-favorites-sync";
const CANVAS_LIVE_POLL_INTERVAL_MS: u32 = 4_000;
const RTM_PING_INTERVAL_MS: u32 = 30_000;
const RTM_RECONCILE_DELAY_MS: u32 = 250;
/// Max enrichment HTTP calls executed synchronously inside a single conversation sync turn.
const INLINE_ENRICH_HTTP_BUDGET: usize = 6;
/// Max enrichment HTTP calls drained per deferred `slack-enrich-drain` micro-batch timer tick.
const DRAIN_BATCH_HTTP_BUDGET: usize = 4;
/// Minimum valid OpenIDEA `events.schedule` delay (250ms).
const ENRICH_DRAIN_INTERVAL_MS: u32 = 250;

/// Summary returned by a micro-batch enrichment drain pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnrichDrainReport {
    pub http_calls: usize,
    pub resolved: usize,
    pub negative_cached: usize,
    pub remaining_queued: usize,
}

/// Summary returned by a single Tier-2 `search.messages` delta poll cycle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPollReport {
    pub http_calls: usize,
    pub channels_batched: usize,
    pub new_messages: usize,
    pub new_mentions_or_dms: usize,
    pub updated_keys: Vec<String>,
}

/// Formats `(now_sec - days_ago * 86400)` as UTC `YYYY-MM-DD` for Slack `search.messages` `after:` filters.
pub fn utc_date_days_ago(now_sec: i64, days_ago: i64) -> String {
    let days = (now_sec.saturating_sub(days_ago.saturating_mul(86_400))).div_euclid(86_400);
    // Howard Hinnant civil-from-days algorithm (UTC, zero external deps).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Builds a valid native Slack `search.messages` query for direct mentions or DMs
/// (never using unsupported `OR` boolean syntax).
pub fn build_inbox_search_query(current_user_id: &str, after_date: &str, dm_mode: bool) -> String {
    let uid = current_user_id.trim();
    if dm_mode || uid.is_empty() {
        format!("is:dm after:{after_date}")
    } else {
        format!("<@{uid}> after:{after_date}")
    }
}

/// Builds a valid native Slack `search.messages` query covering all recent workspace messages
/// across every joined channel, private channel, DM, and thread in 1 Tier-2 call.
pub fn build_workspace_recent_search_query(after_date: &str) -> String {
    format!("after:{after_date}")
}

/// Batches up to `max_channels` open/pinned channel names into a single Tier-2 `search.messages`
/// query (`in:#chan1 OR in:#chan2 ...`), deduplicated and stripped of leading `#`.
pub fn build_batched_channel_search_query(
    channel_names: &[String],
    max_channels: usize,
) -> Option<String> {
    if max_channels == 0 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for raw in channel_names {
        let name = raw.trim().trim_start_matches('#');
        if name.is_empty()
            || name.contains(char::is_whitespace)
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            continue;
        }
        let token = format!("in:#{name}");
        if !parts.iter().any(|p| p == &token) {
            parts.push(token);
            if parts.len() >= max_channels {
                break;
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" OR "))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SocketTransport {
    SocketMode,
    DesktopRtm,
}

#[derive(Default)]
pub struct SlackPlugin {
    pub state: SlackState,
    socket: Option<WebSocket>,
    socket_transport: Option<SocketTransport>,
}

impl SlackPlugin {
    /// Opens or focuses a Channel, Thread, or DM as a keyed editor tab (`views.open-web-tab`, API 1.23).
    pub fn open_conversation_tab(
        &mut self,
        key: &ConversationKey,
        focus: bool,
        split: bool,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        let placement = if split {
            TabPlacement::SplitRight
        } else {
            TabPlacement::Active
        };
        self.open_conversation_tab_with_placement(key, focus, placement, ctx)
    }

    pub fn open_conversation_tab_with_placement(
        &mut self,
        key: &ConversationKey,
        focus: bool,
        placement: TabPlacement,
        _ctx: &Invocation,
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        self.state.ensure_media_caches_loaded();
        let key_str = key.as_key_string();
        let has_cache = self
            .state
            .persisted
            .messages
            .get(&key_str)
            .is_some_and(|m| !m.is_empty());

        let snap = self.state.tab_snapshot(key);
        let tab_title = slack_files::format_tab_title(&snap.title);
        let mut tab = WebTab::new(key.tab_id(), &key_str, &tab_title);
        tab.params = Some(
            serde_json::json!({
                "tabKey": key_str,
                "kind": key.kind,
                "channelId": key.channel_id,
                "threadTs": key.thread_ts,
            })
            .to_string(),
        );
        tab.badge = Some(self.state.tab_badge_for(&key_str));
        tab.badge_tooltip = self.state.tab_badge_tooltip(&key_str);
        tab.focus = focus;
        tab.placement = placement;

        host::open_web_tab(&tab)?;
        self.state.open_tabs.insert(key_str.clone());
        if matches!(key.kind, ConversationKind::Thread) {
            self.state.promote_thread(&key_str, Self::now_epoch_sec());
        }
        if focus {
            self.state.active_tab_key = Some(key_str.clone());
            self.state.visible_tabs.insert(key_str.clone());
            self.mark_conversation_read(key);
        }

        // Cache-first: render locally persisted messages immediately so switching/reopening
        // tabs never stalls on "Loading conversation…".
        if has_cache {
            self.push_tab_snapshot(key);
        }

        // Then fetch either initial history (first open) or only the incremental `oldest` delta
        // since the last cached message (if not already synced in the last 10 seconds).
        if !self.state.persisted.demo_mode && self.state.is_authenticated() {
            let now = Self::now_epoch_sec();
            let last_sync = self
                .state
                .last_conversation_sync_sec
                .get(&key_str)
                .copied()
                .unwrap_or(0);
            if !has_cache {
                let _ = self.sync_conversation_mode(key, 50, false);
                self.push_tab_snapshot(key);
            } else if now.saturating_sub(last_sync) >= 10
                && let Ok(true) = self.sync_conversation_mode(key, 50, true)
            {
                self.push_tab_snapshot(key);
            }
        } else if !has_cache {
            self.push_tab_snapshot(key);
        }

        self.push_sidebar_snapshot();
        self.refresh_chrome();
        self.schedule_polls();
        Ok(())
    }

    /// Jumps from a Thread tab back to its parent Channel/DM tab on the immediate left
    /// (opening/splitting left if closed or relocating via `TabPlacement::SplitLeft` when enabled),
    /// ensuring the thread root message `message_ts` is cached (fetching a history window around
    /// `message_ts` if it scrolled out of the latest cached page) and scrolling/highlighting it.
    pub fn open_parent_channel_at_message(
        &mut self,
        channel_id: &str,
        message_ts: Option<&str>,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        let parent_key = self
            .state
            .persisted
            .conversations
            .get(channel_id)
            .map(crate::model::Conversation::key)
            .unwrap_or_else(|| {
                if channel_id.starts_with('D') {
                    ConversationKey::dm(channel_id, false)
                } else {
                    ConversationKey::channel(channel_id, channel_id.starts_with('G'))
                }
            });
        let parent_key_str = parent_key.as_key_string();
        let already_visible = self.state.visible_tabs.contains(&parent_key_str);

        if let Some(ts) = message_ts.filter(|s| !s.trim().is_empty()) {
            let mut has_target = self
                .state
                .persisted
                .messages
                .get(&parent_key_str)
                .is_some_and(|list| list.iter().any(|m| m.ts == ts));

            // If we already cached the thread root inside `th:{channel_id}:{ts}`, seed it first.
            if !has_target {
                let th_key_str = ConversationKey::thread(channel_id, ts).as_key_string();
                if let Some(root_msg) = self
                    .state
                    .persisted
                    .messages
                    .get(&th_key_str)
                    .and_then(|list| list.iter().find(|m| m.ts == ts))
                    .cloned()
                {
                    self.state
                        .merge_messages_preserving_ts(&parent_key, vec![root_msg], Some(ts));
                    has_target = true;
                }
            }

            // If still missing (or we want surrounding channel context for an older thread),
            // fetch a small history window ending at `ts` (`inclusive=true`).
            if !has_target && !self.state.persisted.demo_mode && self.state.is_authenticated() {
                let effective_host = self.workspace_host().map(str::to_owned);
                let current_user = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.user_id.clone())
                    .unwrap_or_default();
                let team_url = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.team_url.clone())
                    .unwrap_or_else(|| "https://slack.com".into());
                if let Ok(mut window_msgs) = slack_api::fetch_history_around_ts(
                    effective_host.as_deref(),
                    channel_id,
                    ts,
                    20,
                    &self.state.persisted.users,
                    &current_user,
                    &team_url,
                ) {
                    let mut uids = Vec::new();
                    for msg in &mut window_msgs {
                        if let Some(u) = self.state.persisted.users.get(&msg.user_id) {
                            msg.author_name = u.display_name.clone();
                            uids.push(u.id.clone());
                        }
                    }
                    self.hydrate_avatars(&uids, 8);
                    let emoji_names = self.state.collect_emoji_names_for_messages(&window_msgs);
                    self.hydrate_custom_emojis(emoji_names, 12);
                    if self
                        .state
                        .merge_messages_preserving_ts(&parent_key, window_msgs, Some(ts))
                    {
                        self.state.save();
                    }
                }
            }

            self.state
                .pending_scroll_ts
                .insert(parent_key_str.clone(), ts.to_owned());
        }

        #[cfg(feature = "openidea-split-left")]
        let placement = TabPlacement::SplitLeft;
        #[cfg(not(feature = "openidea-split-left"))]
        let placement = TabPlacement::Active;

        self.open_conversation_tab_with_placement(&parent_key, true, placement, ctx)?;

        // Also send an explicit ScrollToMessage command so an already-mounted channel tab
        // scrolls & flashes immediately even when `TabCommand::Ready` does not re-fire.
        if let Some(ts) = message_ts.filter(|s| !s.trim().is_empty()) {
            if let Ok(json) =
                serde_json::to_string(&TabOutbound::ScrollToMessage { ts: ts.to_owned() })
            {
                let _ = host::post_tab_message(parent_key.tab_id(), &parent_key_str, &json);
            }
            if already_visible {
                self.state.pending_scroll_ts.remove(&parent_key_str);
            }
        }
        Ok(())
    }

    pub fn push_sidebar_snapshot(&self) {
        let out = SidebarOutbound::State {
            snapshot: Box::new(self.state.sidebar_snapshot()),
        };
        if let Ok(json) = serde_json::to_string(&out) {
            let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
        }
    }

    pub fn push_tab_snapshot(&self, key: &ConversationKey) {
        let out = TabOutbound::State {
            snapshot: Box::new(self.state.tab_snapshot(key)),
        };
        if let Ok(json) = serde_json::to_string(&out) {
            let _ = host::post_tab_message(key.tab_id(), &key.as_key_string(), &json);
        }
    }

    pub fn refresh_chrome(&self) {
        let badge = self.state.sidebar_badge();
        let _ = host::set_view_badge(SIDEBAR_VIEW_ID, badge.as_deref());

        let (mentions, unread) = self.state.totals();
        let text = if self.state.auth_expired {
            "Slack (Expired)".to_owned()
        } else if self.state.persisted.dnd_enabled {
            "Slack (DND)".to_owned()
        } else if !self.state.is_authenticated() {
            "Slack".to_owned()
        } else if mentions > 0 {
            format!("Slack ({mentions})")
        } else if unread > 0 {
            format!("Slack · {unread}")
        } else {
            "Slack".to_owned()
        };
        let sync_label = if self.state.auth_expired {
            "Session Expired"
        } else {
            match self.state.sync_mode {
                SyncMode::DesktopRtm => "Live Push (Slack Desktop)",
                SyncMode::SocketMode => "Realtime Socket Mode",
                SyncMode::Polling => "Adaptive Polling",
                SyncMode::Demo => "Demo Workspace",
                SyncMode::Disconnected => "Not connected",
            }
        };
        let status = StatusItem {
            text,
            tooltip: Some(format!("Slack — {sync_label}")),
            command: Some("open-sidebar".into()),
        };
        let reauth_cmd = if !self.state.settings.oauth_client_id.is_empty()
            && !Self::is_legacy_cookie_only_mode()
        {
            "sign-in-oauth"
        } else {
            "sign-in-session"
        };
        let mut menu = vec![StatusMenuEntry::Header(format!("Slack ({sync_label})"))];
        if self.state.auth_expired {
            menu.push(StatusMenuEntry::action("Re-sign In to Slack…", reauth_cmd));
            menu.push(StatusMenuEntry::Separator);
        }
        menu.extend([
            StatusMenuEntry::action("Open Slack Sidebar", "open-sidebar"),
            StatusMenuEntry::action("Quick Switch Channel / Thread / DM…", "open-conversation"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action(
                if self.state.persisted.dnd_enabled {
                    "Resume Notifications (Exit Focus Mode)"
                } else {
                    "Enable Focus Mode (Mute Badges)"
                },
                "toggle-dnd",
            ),
            StatusMenuEntry::action("Sync Now", "sync-now"),
            StatusMenuEntry::action("Mark All Read", "mark-all-read"),
            StatusMenuEntry::Separator,
            StatusMenuEntry::action("Sign Out of Slack", "sign-out"),
        ]);
        if host::set_status_item_menu(STATUS_ITEM_ID, &status, &menu).is_err() {
            host::set_status_item(STATUS_ITEM_ID, &status);
        }
    }

    fn update_open_tab_badge(&self, key: &ConversationKey) {
        let key_str = key.as_key_string();
        if !self.state.open_tabs.contains(&key_str) {
            return;
        }
        let badge = self.state.tab_badge_for(&key_str);
        let tooltip = self.state.tab_badge_tooltip(&key_str).unwrap_or_default();
        let _ = host::update_web_tab(
            key.tab_id(),
            &key_str,
            &WebTabPatch {
                badge: Some(badge),
                badge_tooltip: Some(tooltip),
                ..WebTabPatch::default()
            },
        );
    }

    pub fn workspace_host(&self) -> Option<&str> {
        let host = self.state.settings.workspace_host.trim();
        if !host.is_empty() {
            return Some(host);
        }
        self.state
            .persisted
            .workspace
            .as_ref()
            .and_then(|w| w.team_url.strip_prefix("https://"))
            .and_then(|rest| rest.split('/').next())
            .filter(|h| !h.is_empty() && *h != "slack.com")
    }

    /// Returns the Enterprise Grid org host (`*.enterprise.slack.com`) when known, falling back
    /// to `workspace_host()`. Slack Desktop's org-level `search.modules.*` endpoints require the
    /// enterprise host + `E...` org token on Enterprise Grid (`team_is_restricted` on team hosts).
    pub fn enterprise_search_host(&self) -> Option<String> {
        if let Some(pref) = self
            .state
            .persisted
            .preferred_workspace_host
            .as_deref()
            .filter(|h| h.ends_with(".enterprise.slack.com"))
        {
            return Some(pref.to_owned());
        }
        self.workspace_host().map(str::to_owned)
    }

    /// Lazily ensures the Enterprise Grid `E...` org `xoxc-` token (`slack_desktop_org_token`)
    /// is populated from local Slack Desktop LevelDB once per session when Desktop API is active.
    fn ensure_desktop_org_token_probed(&mut self) {
        if self.state.desktop_org_token_checked
            || !slack_api::is_desktop_api_preferred()
            || !host::secret_is_set(SECRET_DESKTOP_TOKEN)
            || host::secret_is_set(SECRET_DESKTOP_ORG_TOKEN)
        {
            return;
        }
        self.state.desktop_org_token_checked = true;
        let _ = self.try_refresh_desktop_token_from_leveldb();
    }

    fn mark_conversation_read(&mut self, key: &ConversationKey) {
        let latest = self.state.mark_key_read(key);
        self.update_open_tab_badge(key);
        if !self.state.persisted.demo_mode
            && self.state.is_authenticated()
            && let Some(ts) = latest
            && let Err(err) = slack_api::mark_read(self.workspace_host(), &key.channel_id, &ts)
            && err.is_auth_expired()
            && self.try_refresh_slack_oauth()
        {
            let _ = slack_api::mark_read(self.workspace_host(), &key.channel_id, &ts);
        }
        self.state.save();
    }

    fn now_epoch_sec() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn record_slack_token_expiry(&mut self, expires_in: Option<u64>) {
        self.state.persisted.slack_token_expires_at = expires_in
            .filter(|&s| s > 0)
            .map(|s| Self::now_epoch_sec().saturating_add(s as i64));
    }

    /// Returns `true` only in legacy single-credential session mode (where `slack_user_token`
    /// itself holds an `xoxc-` token paired with `slack_cookie_d` and no separate `slack_desktop_token`).
    /// In dual-credential Instant Push mode (`slack_desktop_token` + `slack_cookie_d` alongside
    /// PKCE OAuth `slack_user_token`), this returns `false` so OAuth auto-refresh stays active.
    fn is_legacy_cookie_only_mode() -> bool {
        host::secret_is_set(SECRET_COOKIE_D) && !host::secret_is_set(SECRET_DESKTOP_TOKEN)
    }

    /// Attempts a silent OAuth refresh using `{{secret:slack_refresh_token}}` stored in OS Keychain.
    /// Keeps `slack_refresh_token` intact on failure so an older host without body-secret expansion
    /// never discards a still-valid refresh token before the user upgrades.
    pub fn try_refresh_slack_oauth(&mut self) -> bool {
        if self.state.persisted.demo_mode
            || Self::is_legacy_cookie_only_mode()
            || !host::secret_is_set(SECRET_REFRESH_TOKEN)
        {
            return false;
        }
        let client_id = self.state.settings.oauth_client_id.trim().to_owned();
        if client_id.is_empty() {
            return false;
        }
        let Ok(tok) = slack_api::refresh_oauth_token(&client_id, self.state.settings.oauth_flow)
        else {
            return false;
        };
        if host::secret_set(SECRET_USER_TOKEN, &tok.access_token).is_err() {
            return false;
        }
        if let Some(refresh) = &tok.refresh_token {
            let _ = host::secret_set(SECRET_REFRESH_TOKEN, refresh);
        }
        self.record_slack_token_expiry(tok.expires_in);
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.save();
        true
    }

    fn maybe_proactively_refresh_slack_oauth(&mut self) {
        if let Some(exp) = self.state.persisted.slack_token_expires_at
            && exp > 0
            && Self::now_epoch_sec().saturating_add(600) >= exp
        {
            let _ = self.try_refresh_slack_oauth();
        }
    }

    fn push_all_open_tab_snapshots(&self) {
        for raw in &self.state.open_tabs {
            if let Some(k) = ConversationKey::parse(raw) {
                self.push_tab_snapshot(&k);
            }
        }
    }

    pub fn sync_workspace(&mut self) -> Result<(), SlackApiError> {
        if self.state.persisted.demo_mode {
            return Ok(());
        }
        if !host::secret_is_set(SECRET_USER_TOKEN) {
            self.state.sync_mode = SyncMode::Disconnected;
            return Ok(());
        }
        self.maybe_proactively_refresh_slack_oauth();
        let task = host::begin_task("Syncing Slack…", false);
        task.report(10, Some(100), Some("Checking workspace session"));

        let configured_host = self.state.settings.workspace_host.trim().to_owned();
        let ws_host = (!configured_host.is_empty()).then_some(configured_host.as_str());
        let ws = match slack_api::auth_test(ws_host) {
            Ok(w) => w,
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::auth_test(ws_host)?
            }
            Err(err) => return Err(err),
        };
        let is_enterprise = ws.enterprise_id.is_some()
            || ws.team_id.starts_with('E')
            || host::secret_is_set(SECRET_COOKIE_D)
            || ws.team_url.contains(".enterprise.slack.com");
        let team_id = (!ws.team_id.is_empty()).then_some(ws.team_id.clone());
        let enterprise_id = ws.enterprise_id.clone();
        self.state.persisted.workspace = Some(ws);
        self.state.save();

        // On Enterprise Grid orgs with 100k+ members, skip `users.list` and lazily resolve DM peers/authors via `users.info`.
        let effective_host = self.workspace_host().map(str::to_owned);
        if !is_enterprise && let Ok(users) = slack_api::list_users(effective_host.as_deref()) {
            self.state.persisted.users = users;
        }
        task.report(35, Some(100), Some("Loading channels and direct messages"));
        let (mut convs, discovered_teams) = match slack_api::list_conversations(
            effective_host.as_deref(),
            team_id.as_deref(),
            enterprise_id.as_deref(),
            &self.state.persisted.users,
        ) {
            Ok(c) => c,
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::list_conversations(
                    effective_host.as_deref(),
                    team_id.as_deref(),
                    enterprise_id.as_deref(),
                    &self.state.persisted.users,
                )?
            }
            Err(err) => return Err(err),
        };
        if let Some(first_tid) = discovered_teams.into_iter().find(|t| t.starts_with('T')) {
            self.state.persisted.search_team_id = Some(first_tid);
        }
        // Lazily resolve DM peer profiles (`users.info`), presence (`users.getPresence`), and avatars.
        task.report(60, Some(100), Some("Resolving DM profiles & statuses"));
        let now_sec = Self::now_epoch_sec();
        let refresh_presence = now_sec.saturating_sub(self.state.last_presence_sync_sec) >= 300;
        let mut info_lookups = 0usize;
        let mut presence_lookups = 0usize;
        let mut dm_uids_to_hydrate: Vec<String> = Vec::new();
        for conv in &mut convs {
            if conv.kind == ConversationKind::Dm
                && let Some(uid) = conv.peer_user_id.as_deref()
            {
                let needs_info = self
                    .state
                    .persisted
                    .users
                    .get(uid)
                    .is_none_or(|u| !u.profile_enriched);
                if needs_info && info_lookups < 20 {
                    info_lookups += 1;
                    if let Ok(profile) = slack_api::fetch_user_info(effective_host.as_deref(), uid)
                    {
                        self.state
                            .persisted
                            .users
                            .insert(profile.id.clone(), profile);
                    }
                }
                if refresh_presence
                    && presence_lookups < 10
                    && let Ok(online) =
                        slack_api::fetch_user_presence(effective_host.as_deref(), uid)
                {
                    presence_lookups += 1;
                    if let Some(u) = self.state.persisted.users.get_mut(uid) {
                        u.online = online;
                    }
                }
                if let Some(u) = self.state.persisted.users.get(uid) {
                    conv.name = format!("@{}", u.display_name);
                    conv.online = u.online;
                    dm_uids_to_hydrate.push(uid.to_owned());
                }
            }
        }
        if refresh_presence {
            self.state.last_presence_sync_sec = now_sec;
        }
        task.report(80, Some(100), Some("Caching profile photos & sections"));
        self.hydrate_avatars(&dm_uids_to_hydrate, 24);
        self.state.upsert_conversations(convs);
        if self.state.persisted.sections.is_empty()
            || now_sec.saturating_sub(self.state.last_sections_sync_sec) >= 900
        {
            let _ = self.sync_slack_sections(false);
            self.state.last_sections_sync_sec = now_sec;
        }
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.rate_limited_hint = None;
        self.state.rate_limited_until_sec = 0;
        self.state.consecutive_rate_limits = 0;
        if self.socket.is_none() {
            self.state.sync_mode = SyncMode::Polling;
        }
        self.state.save_avatar_cache();
        self.state.save();
        task.report(100, Some(100), Some("Done"));
        Ok(())
    }

    /// Hydrates channel members via `conversations.members` + `users.info` + presence + avatars
    /// when the user invokes `@` mention autocomplete in a conversation tab.
    pub fn load_channel_mentions(&mut self, key: &ConversationKey) {
        if self.state.persisted.demo_mode || !host::secret_is_set(SECRET_USER_TOKEN) {
            return;
        }
        let effective_host = self.workspace_host().map(str::to_owned);
        let task = host::begin_task("Loading channel members…", false);
        let mut uids_to_hydrate: Vec<String> = Vec::new();

        // Ensure current user profile is populated so `(you)` shows real name & avatar.
        if let Some(my_uid) = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .filter(|id| !id.is_empty())
        {
            if self
                .state
                .persisted
                .users
                .get(&my_uid)
                .is_none_or(|u| !u.profile_enriched)
                && let Ok(mut profile) =
                    slack_api::fetch_user_info(effective_host.as_deref(), &my_uid)
            {
                profile.online = true;
                self.state
                    .persisted
                    .users
                    .insert(profile.id.clone(), profile);
            }
            uids_to_hydrate.push(my_uid);
        }

        if !self.state.channel_members.contains_key(&key.channel_id)
            && !matches!(key.kind, ConversationKind::Dm)
            && let Ok(members) =
                slack_api::fetch_channel_members(effective_host.as_deref(), &key.channel_id, 60)
        {
            let mut info_lookups = 0usize;
            let mut presence_lookups = 0usize;
            for uid in &members {
                let needs_info = self
                    .state
                    .persisted
                    .users
                    .get(uid)
                    .is_none_or(|u| !u.profile_enriched);
                if needs_info && info_lookups < 25 {
                    info_lookups += 1;
                    if let Ok(profile) = slack_api::fetch_user_info(effective_host.as_deref(), uid)
                    {
                        self.state
                            .persisted
                            .users
                            .insert(profile.id.clone(), profile);
                    }
                }
                if presence_lookups < 15
                    && let Ok(online) =
                        slack_api::fetch_user_presence(effective_host.as_deref(), uid)
                {
                    presence_lookups += 1;
                    if let Some(u) = self.state.persisted.users.get_mut(uid) {
                        u.online = online;
                    }
                }
                uids_to_hydrate.push(uid.clone());
            }
            self.state
                .channel_members
                .insert(key.channel_id.clone(), members);
        }

        task.report(80, Some(100), Some("Caching member avatars"));
        self.hydrate_avatars(&uids_to_hydrate, 20);
        self.state.save();
    }

    /// Lazily resolves `<@U...>` user IDs mentioned in a conversation's topic, purpose, or
    /// messages via `users.info` when absent from `self.state.persisted.users`.
    /// Returns `true` if any new user profile was added.
    fn hydrate_mentioned_users_in_texts<'a>(
        &mut self,
        texts: impl IntoIterator<Item = &'a str>,
        max_lookups: usize,
    ) -> bool {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return false;
        }
        let now_sec = Self::now_epoch_sec();
        let mut missing = Vec::new();
        for text in texts {
            for uid in slack_files::extract_slack_mention_user_ids(text) {
                let known = self
                    .state
                    .persisted
                    .users
                    .get(&uid)
                    .is_some_and(|u| !u.display_name.is_empty() && u.display_name != uid);
                if !known
                    && !self.state.is_negatively_cached_user(&uid, now_sec)
                    && !missing.iter().any(|m| m == &uid)
                {
                    missing.push(uid);
                }
            }
        }
        if missing.is_empty() {
            return false;
        }
        let effective_host = self.workspace_host().map(str::to_owned);
        let mut changed = false;
        for uid in missing.into_iter().take(max_lookups) {
            match slack_api::fetch_user_info(effective_host.as_deref(), &uid) {
                Ok(profile) => {
                    self.state
                        .persisted
                        .users
                        .insert(profile.id.clone(), profile);
                    changed = true;
                }
                Err(_) => {
                    self.state.failed_user_lookups.insert(uid, now_sec);
                }
            }
        }
        changed
    }

    /// Hydrates unknown `<@U...>` mentions and `:custom:` emojis in a channel's topic/purpose
    /// and cached messages. Returns `true` if any new users or emojis were hydrated.
    fn hydrate_conversation_topic_and_mentions(
        &mut self,
        channel_id: &str,
        messages: &[Message],
    ) -> bool {
        let topic = self
            .state
            .persisted
            .conversations
            .get(channel_id)
            .and_then(|c| c.topic.clone().or_else(|| c.purpose.clone()));

        let mut text_refs: Vec<&str> = Vec::new();
        if let Some(ref t) = topic {
            text_refs.push(t.as_str());
        }
        for m in messages.iter().rev().take(30) {
            text_refs.push(m.text.as_str());
        }
        let users_changed = self.hydrate_mentioned_users_in_texts(text_refs, 12);

        let mut emoji_names = self.state.collect_emoji_names_for_messages(messages);
        if let Some(ref t) = topic {
            for sc in slack_files::extract_custom_emoji_names(t) {
                if !emoji_names.iter().any(|e| e == &sc) {
                    emoji_names.push(sc);
                }
            }
        }
        let emojis_changed = self.hydrate_custom_emojis(emoji_names, 24);
        if users_changed {
            self.state.save();
        }
        users_changed || emojis_changed
    }

    /// Lazily resolves workspace custom emojis (`emoji.list` + downloading PNG/GIF/WebP icons as
    /// `data:image/...` URLs and caching them in `files_cache.json`, plus preserving `alias:` entries
    /// pointing to standard Slack emojis). Returns `true` if any new emoji was hydrated.
    pub fn hydrate_custom_emojis(
        &mut self,
        names: impl IntoIterator<Item = String>,
        max_downloads: usize,
    ) -> bool {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return false;
        }
        let now_sec = Self::now_epoch_sec();
        let mut missing = Vec::new();
        for raw in names {
            let name = SlackState::normalize_emoji_name(&raw);
            if !name.is_empty()
                && slack_files::resolve_slack_emoji_unicode(&name).is_none()
                && !self.state.custom_emoji_data_urls.contains_key(&name)
                && !self.state.is_negatively_cached_emoji(&name, now_sec)
                && !missing.iter().any(|m| m == &name)
            {
                missing.push(name);
            }
        }
        if missing.is_empty() {
            return false;
        }

        if !self.state.custom_emojis_fetched {
            self.state.custom_emojis_fetched = true;
            let ws_host = self.workspace_host().map(str::to_owned);
            if let Ok(map) = slack_api::list_custom_emojis(ws_host.as_deref()) {
                self.state.custom_emoji_urls = map;
            }
        }

        let mut downloaded = 0usize;
        let mut changed = false;
        for name in missing {
            let Some(target) = self.state.custom_emoji_urls.get(&name).cloned() else {
                self.state.failed_emoji_lookups.insert(name, now_sec);
                continue;
            };
            if target.starts_with("alias:") {
                self.state.custom_emoji_data_urls.insert(name, target);
                changed = true;
            } else if target.starts_with("https://") && downloaded < max_downloads {
                downloaded += 1;
                if let Some(data_url) = slack_api::fetch_slack_asset_data_url(&target) {
                    self.state.custom_emoji_data_urls.insert(name, data_url);
                    changed = true;
                } else {
                    self.state.failed_emoji_lookups.insert(name, now_sec);
                }
            }
        }
        if changed {
            self.state.save_emoji_cache();
        }
        changed
    }

    /// Downloads missing user profile images (`data:image/...;base64,...`) into the private
    /// plugin avatar cache (requires optional `net:*.slack-edge.com` / `net:secure.gravatar.com`).
    pub fn hydrate_avatars(&mut self, user_ids: &[String], max_fetches: usize) {
        self.state.ensure_avatar_cache_loaded();
        let mut fetched = 0usize;
        for uid in user_ids {
            if fetched >= max_fetches {
                break;
            }
            if self.state.avatar_cache.contains_key(uid) {
                continue;
            }
            let Some(url) = self
                .state
                .persisted
                .users
                .get(uid)
                .and_then(|u| u.avatar_url.clone())
            else {
                continue;
            };
            fetched += 1;
            if let Ok(data_url) = slack_api::fetch_avatar_data_url(&url) {
                self.state.insert_avatar_data_url(uid.clone(), data_url);
            }
        }
        self.state.save_avatar_cache();
    }

    /// Syncs Slack sidebar sections (order, custom sections like `MyChannels`, External connections,
    /// User Groups, collapsed state & muted channels) from Slack Web API or Slack Desktop IndexedDB.
    pub fn sync_slack_sections(&mut self, notify_user: bool) -> Result<usize, String> {
        if self.state.persisted.demo_mode {
            return Ok(self.state.persisted.sections.len());
        }
        let task = host::begin_task("Syncing Slack sidebar sections…", false);
        task.report(15, Some(100), Some("Checking Slack API sections"));

        // 1. Try Slack Web API (`users.channelSections.list`) first.
        let effective_host = self.workspace_host().map(str::to_owned);
        if let Ok(Some(api_cfg)) = slack_api::fetch_channel_sections(effective_host.as_deref()) {
            let count = api_cfg.sections.len();
            self.state.apply_synced_sections(api_cfg);
            self.state.save();
            if notify_user {
                host::notify(
                    NotificationLevel::Info,
                    "Slack Sections Synced",
                    &format!("Synced {count} sidebar sections from Slack API."),
                );
            }
            return Ok(count);
        }

        // 2. Fallback to Slack Desktop's local IndexedDB Redux cache (read-only `fs.read:`).
        task.report(50, Some(100), Some("Reading Slack Desktop section config"));
        match slack_sections::discover_slack_desktop_sections() {
            Ok(Some(desktop_cfg)) => {
                let count = desktop_cfg.sections.len();
                self.state.apply_synced_sections(desktop_cfg);
                self.state.save();
                if notify_user {
                    host::notify(
                        NotificationLevel::Info,
                        "Slack Sections Synced",
                        &format!("Synced {count} sidebar sections from Slack Desktop."),
                    );
                }
                Ok(count)
            }
            Ok(None) => {
                self.state.ensure_default_sections();
                if notify_user {
                    host::notify(
                        NotificationLevel::Info,
                        "Slack Sections",
                        "No Slack Desktop section cache found; using default sidebar sections.",
                    );
                }
                Ok(self.state.persisted.sections.len())
            }
            Err(err) => {
                self.state.ensure_default_sections();
                if notify_user {
                    host::notify(NotificationLevel::Warning, "Slack Section Sync", &err);
                }
                Err(err)
            }
        }
    }

    pub fn sync_conversation(
        &mut self,
        key: &ConversationKey,
        limit: u32,
    ) -> Result<bool, SlackApiError> {
        self.sync_conversation_mode(key, limit, false)
    }

    /// Syncs a conversation either incrementally (`oldest = latest_cached_ts`, fetching only
    /// newly arrived messages like native Slack Desktop) or as a full recent window (`oldest = None`,
    /// used on initial open, explicit Refresh, and delayed unfurl reconciliation).
    pub fn sync_conversation_mode(
        &mut self,
        key: &ConversationKey,
        limit: u32,
        incremental: bool,
    ) -> Result<bool, SlackApiError> {
        if self.state.persisted.demo_mode || !host::secret_is_set(SECRET_USER_TOKEN) {
            return Ok(false);
        }
        self.maybe_proactively_refresh_slack_oauth();
        let key_str = key.as_key_string();
        let oldest = if incremental {
            self.state.latest_cached_message_ts(key)
        } else {
            None
        };
        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_default();
        let team_url = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.clone())
            .unwrap_or_default();
        let effective_host = self.workspace_host().map(str::to_owned);

        let fetch_msgs =
            |users: &std::collections::BTreeMap<String, crate::model::UserProfile>| match (
                &key.kind,
                &key.thread_ts,
            ) {
                (ConversationKind::Thread, Some(ts)) => slack_api::fetch_replies(
                    effective_host.as_deref(),
                    &key.channel_id,
                    ts,
                    limit,
                    oldest.as_deref(),
                    users,
                    &current_uid,
                    &team_url,
                )
                .map(|messages| (messages, None)),
                _ => slack_api::fetch_history_page(
                    effective_host.as_deref(),
                    &key.channel_id,
                    limit,
                    oldest.as_deref(),
                    None,
                    None,
                    users,
                    &current_uid,
                    &team_url,
                )
                .map(|page| (page.messages, Some(page.has_more))),
            };
        let (mut msgs, page_has_more) = match fetch_msgs(&self.state.persisted.users) {
            Ok(m) => m,
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                fetch_msgs(&self.state.persisted.users)?
            }
            Err(err) => return Err(err),
        };
        if !incremental
            && let Some(has_more) = page_has_more
            && !self.state.history_has_more.contains_key(&key_str)
        {
            self.state
                .history_has_more
                .insert(key_str.clone(), has_more);
        }
        let now_sec = Self::now_epoch_sec();
        self.state
            .last_conversation_sync_sec
            .insert(key_str.clone(), now_sec);
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.rate_limited_hint = None;
        self.state.rate_limited_until_sec = 0;
        self.state.consecutive_rate_limits = 0;

        // Fast path for incremental delta checks: when no new messages arrived since `oldest`,
        // skip author/preview/thumbnail/disk work completely (zero loading spinner, zero I/O).
        if let Some(ref oldest_ts) = oldest {
            msgs.retain(|m| m.ts.as_str() > oldest_ts.as_str());
            if msgs.is_empty() {
                return Ok(false);
            }
        }

        // Phase 1 (fast critical path — 1 HTTP call total): apply already-cached author names,
        // harvest file links locally, merge messages, and push the tab snapshot IMMEDIATELY so
        // the user sees messages right away instead of waiting on a 50+ HTTP enrichment waterfall.
        for msg in &mut msgs {
            if let Some(u) = self.state.persisted.users.get(&msg.user_id) {
                msg.author_name = u.display_name.clone();
            }
        }
        self.harvest_files_from_messages(&msgs);
        let phase1_changed = self.state.merge_messages(key, msgs.clone());
        if self.state.open_tabs.contains(&key_str) {
            self.push_tab_snapshot(key);
        }

        // Phase 2 (strictly budgeted inline micro-batch + deferred `slack-enrich-drain` queue):
        // resolve pre-declared link previews (bounded), enqueue uncached users/avatars/emojis/thumbs,
        // and drain at most `INLINE_ENRICH_HTTP_BUDGET` (6) HTTP calls in this Wasm turn.
        let now_sec = Self::now_epoch_sec();
        if key.kind == ConversationKind::Dm
            && now_sec.saturating_sub(self.state.last_presence_sync_sec) >= 300
            && let Some(peer_uid) = self
                .state
                .persisted
                .conversations
                .get(&key.channel_id)
                .and_then(|c| c.peer_user_id.clone())
        {
            if let Ok(online) = slack_api::fetch_user_presence(effective_host.as_deref(), &peer_uid)
                && let Some(u) = self.state.persisted.users.get_mut(&peer_uid)
            {
                u.online = online;
            }
            self.state.last_presence_sync_sec = now_sec;
            self.state.enqueue_enrich(
                crate::state::EnrichItem::Avatar(peer_uid),
                &key_str,
                now_sec,
            );
        }
        self.enrich_history_link_previews(&mut msgs, 2);
        let preview_merged = self.state.merge_messages(key, msgs.clone());
        self.enqueue_conversation_enrichment(key, &msgs);
        let drain_report = self.drain_enrichment_batch(INLINE_ENRICH_HTTP_BUDGET);

        let changed = phase1_changed || preview_merged || drain_report.resolved > 0;
        if changed {
            self.state
                .record_conversation_activity(&key_str, Self::now_epoch_sec());
        }
        self.state
            .rate_limiter
            .record_success(crate::rate_limit::RateBucket::History);
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.rate_limited_hint = None;
        self.state.rate_limited_until_sec = 0;
        self.state.consecutive_rate_limits = 0;
        self.state.save();
        Ok(changed)
    }

    /// Loads one older page of channel/DM history strictly before `before_ts` (or before the
    /// oldest currently cached message) via `conversations.history?latest=<ts>&inclusive=false`.
    pub fn load_older_messages(
        &mut self,
        key: &ConversationKey,
        before_ts: Option<&str>,
        limit: u32,
    ) -> Result<bool, SlackApiError> {
        if self.state.persisted.demo_mode
            || matches!(key.kind, ConversationKind::Thread)
            || !host::secret_is_set(SECRET_USER_TOKEN)
        {
            return Ok(false);
        }
        self.maybe_proactively_refresh_slack_oauth();
        let key_str = key.as_key_string();
        let cursor_ts = before_ts
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.state.oldest_cached_message_ts(key));
        let Some(cursor_ts) = cursor_ts else {
            self.state.history_has_more.insert(key_str, false);
            return Ok(false);
        };

        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_default();
        let team_url = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.clone())
            .unwrap_or_default();
        let effective_host = self.workspace_host().map(str::to_owned);

        let fetch_page = |users: &std::collections::BTreeMap<String, crate::model::UserProfile>| {
            slack_api::fetch_older_history(
                effective_host.as_deref(),
                &key.channel_id,
                &cursor_ts,
                limit,
                users,
                &current_uid,
                &team_url,
            )
        };
        let mut page = match fetch_page(&self.state.persisted.users) {
            Ok(p) => p,
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                fetch_page(&self.state.persisted.users)?
            }
            Err(err) => return Err(err),
        };

        let prev_len = self
            .state
            .persisted
            .messages
            .get(&key_str)
            .map(Vec::len)
            .unwrap_or(0);

        if page.messages.is_empty() {
            self.state.history_has_more.insert(key_str, false);
            self.state.auth_expired = false;
            self.state.last_error = None;
            return Ok(false);
        }

        // Phase 1: merge older messages immediately with already-cached names & push snapshot.
        for msg in &mut page.messages {
            if let Some(u) = self.state.persisted.users.get(&msg.user_id) {
                msg.author_name = u.display_name.clone();
            }
        }
        self.harvest_files_from_messages(&page.messages);
        let merged = self.state.merge_messages(key, page.messages.clone());
        let new_len = self
            .state
            .persisted
            .messages
            .get(&key_str)
            .map(Vec::len)
            .unwrap_or(0);
        let added_any = new_len > prev_len;
        self.state
            .history_has_more
            .insert(key_str.clone(), page.has_more && added_any);
        if self.state.open_tabs.contains(&key_str) {
            self.push_tab_snapshot(key);
        }

        // Phase 2: bounded inline micro-batch + deferred queue for remaining authors/avatars/emojis/thumbs.
        self.enqueue_conversation_enrichment(key, &page.messages);
        let drain_report = self.drain_enrichment_batch(INLINE_ENRICH_HTTP_BUDGET);
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.rate_limited_hint = None;
        self.state.rate_limited_until_sec = 0;
        self.state.consecutive_rate_limits = 0;
        if merged || drain_report.resolved > 0 {
            self.state.save();
        }
        Ok(merged || drain_report.resolved > 0)
    }

    /// Enqueues all uncached authors, repliers, `<@U...>` topic/message mentions, avatars,
    /// custom emojis, and allowed attachment thumbnails for micro-batch enrichment.
    fn enqueue_conversation_enrichment(&mut self, key: &ConversationKey, msgs: &[Message]) {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        let key_str = key.as_key_string();
        let now_sec = Self::now_epoch_sec();

        // 1. Message authors & repliers (newest first so visible messages hydrate first).
        for msg in msgs.iter().rev() {
            if msg.user_id != "unknown" {
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::UserInfo(msg.user_id.clone()),
                    &key_str,
                    now_sec,
                );
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::Avatar(msg.user_id.clone()),
                    &key_str,
                    now_sec,
                );
            }
            for ruid in &msg.reply_users {
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::UserInfo(ruid.clone()),
                    &key_str,
                    now_sec,
                );
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::Avatar(ruid.clone()),
                    &key_str,
                    now_sec,
                );
            }
            for rx in &msg.reactions {
                for uid in rx.users.iter().take(12) {
                    self.state.enqueue_enrich(
                        crate::state::EnrichItem::UserInfo(uid.clone()),
                        &key_str,
                        now_sec,
                    );
                }
            }
        }

        // 2. `<@U...>` mentions in channel topic/purpose and recent messages.
        let topic = self
            .state
            .persisted
            .conversations
            .get(&key.channel_id)
            .and_then(|c| c.topic.clone().or_else(|| c.purpose.clone()));
        if let Some(ref t) = topic {
            for uid in slack_files::extract_slack_mention_user_ids(t) {
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::UserInfo(uid),
                    &key_str,
                    now_sec,
                );
            }
        }
        for msg in msgs.iter().rev().take(30) {
            for uid in slack_files::extract_slack_mention_user_ids(&msg.text) {
                self.state.enqueue_enrich(
                    crate::state::EnrichItem::UserInfo(uid),
                    &key_str,
                    now_sec,
                );
            }
        }

        // 3. Workspace custom emojis in messages, reactions, statuses, and topic.
        let mut emoji_names = self.state.collect_emoji_names_for_messages(msgs);
        if let Some(ref t) = topic {
            for sc in slack_files::extract_custom_emoji_names(t) {
                if !emoji_names.iter().any(|e| e == &sc) {
                    emoji_names.push(sc);
                }
            }
        }
        for name in emoji_names {
            self.state.enqueue_enrich(
                crate::state::EnrichItem::CustomEmoji(name),
                &key_str,
                now_sec,
            );
        }

        // 4. Inline chart blobs (0 HTTP) + uncached attachment thumbnails on pre-approved hosts.
        for msg in msgs.iter().rev() {
            for att in &msg.attachments {
                if let (Some(img_key), Some(img_data)) = (&att.image_url, &att.image_data_url)
                    && (img_key.starts_with("datadog-chart://") || img_key.starts_with("https://"))
                    && !self.state.thumb_cache.contains_key(img_key)
                {
                    self.state
                        .insert_thumb_data_url(img_key.clone(), img_data.clone());
                }
                for u in [&att.image_url, &att.thumb_url, &att.service_icon_url]
                    .into_iter()
                    .flatten()
                {
                    if u.starts_with("https://")
                        && !self.state.thumb_cache.contains_key(u)
                        && self.can_fetch_preview_host(u, false)
                    {
                        self.state.enqueue_enrich(
                            crate::state::EnrichItem::Thumb(u.clone()),
                            &key_str,
                            now_sec,
                        );
                    }
                }
            }
        }

        // 5. Rich Canvas body previews for Canvases shared in the newest 15 messages.
        self.enqueue_canvas_previews_for_messages(key, msgs);
    }

    fn enqueue_canvas_previews_for_messages(&mut self, key: &ConversationKey, msgs: &[Message]) {
        if self.state.persisted.demo_mode
            || !self.state.is_authenticated()
            || self.state.auth_expired
        {
            return;
        }
        self.state.ensure_file_cache_loaded();
        let key_str = key.as_key_string();
        let now_sec = Self::now_epoch_sec();
        for msg in msgs.iter().rev().take(15) {
            for att in &msg.attachments {
                if let Some(fid) = link_preview::canvas_file_id_of(att) {
                    self.state.enqueue_enrich(
                        crate::state::EnrichItem::CanvasPreview(fid),
                        &key_str,
                        now_sec,
                    );
                }
            }
        }
    }

    /// Drains up to `max_http_calls` queued enrichment items (users, avatars, custom emojis,
    /// thumbnails), pushes incremental updates to dirty open tabs, records 1-hour negative cache
    /// entries on misses/errors, and schedules `slack-enrich-drain` if more work remains.
    pub fn drain_enrichment_batch(&mut self, max_http_calls: usize) -> EnrichDrainReport {
        self.state.ensure_media_caches_loaded();
        if self.state.persisted.demo_mode
            || !self.state.is_authenticated()
            || self.state.auth_expired
        {
            self.state.enrich_queue.clear();
            self.state.enrich_queued.clear();
            host::cancel_schedule(TIMER_ENRICH_DRAIN);
            return EnrichDrainReport::default();
        }
        let effective_host = self.workspace_host().map(str::to_owned);
        let now_sec = Self::now_epoch_sec();
        let mut report = EnrichDrainReport::default();
        let mut users_updated = false;
        let mut avatars_updated = false;
        let mut emojis_updated = false;
        let mut thumbs_updated = false;
        let mut canvas_updated = false;

        while report.http_calls < max_http_calls {
            let Some(item) = self.state.enrich_queue.pop_front() else {
                break;
            };
            self.state.enrich_queued.remove(&item);

            match item {
                crate::state::EnrichItem::UserInfo(uid) => {
                    if self.state.is_negatively_cached_user(&uid, now_sec)
                        || self
                            .state
                            .persisted
                            .users
                            .get(&uid)
                            .is_some_and(|u| u.profile_enriched)
                    {
                        continue;
                    }
                    report.http_calls += 1;
                    match slack_api::fetch_user_info(effective_host.as_deref(), &uid) {
                        Ok(profile) => {
                            let display_name = profile.display_name.clone();
                            let has_avatar = profile.avatar_url.is_some();
                            self.state
                                .persisted
                                .users
                                .insert(profile.id.clone(), profile);
                            // Backfill display name on already-cached messages in dirty tabs.
                            for tab_key in &self.state.enrich_dirty_tabs {
                                if let Some(list) = self.state.persisted.messages.get_mut(tab_key) {
                                    for m in list.iter_mut() {
                                        if m.user_id == uid {
                                            m.author_name = display_name.clone();
                                        }
                                    }
                                }
                            }
                            // Backfill display name on already-cached Files & Canvases.
                            for f in self.state.persisted.files.values_mut() {
                                if f.user_id == uid {
                                    f.author_name = display_name.clone();
                                }
                            }
                            if has_avatar && !self.state.avatar_cache.contains_key(&uid) {
                                let dirty_sample = self
                                    .state
                                    .enrich_dirty_tabs
                                    .iter()
                                    .next()
                                    .cloned()
                                    .unwrap_or_default();
                                self.state.enqueue_enrich(
                                    crate::state::EnrichItem::Avatar(uid),
                                    &dirty_sample,
                                    now_sec,
                                );
                            }
                            users_updated = true;
                            report.resolved += 1;
                        }
                        Err(err) if err.is_auth_expired() => {
                            self.handle_api_error_for_bucket(
                                crate::rate_limit::RateBucket::Metadata,
                                err,
                            );
                            break;
                        }
                        Err(SlackApiError::RateLimited { retry_after_sec }) => {
                            self.handle_api_error_for_bucket(
                                crate::rate_limit::RateBucket::Metadata,
                                SlackApiError::RateLimited { retry_after_sec },
                            );
                            break;
                        }
                        Err(_) => {
                            self.state.failed_user_lookups.insert(uid, now_sec);
                            report.negative_cached += 1;
                        }
                    }
                }
                crate::state::EnrichItem::Avatar(uid) => {
                    if self.state.avatar_cache.contains_key(&uid) {
                        continue;
                    }
                    let Some(url) = self
                        .state
                        .persisted
                        .users
                        .get(&uid)
                        .and_then(|u| u.avatar_url.clone())
                    else {
                        continue;
                    };
                    if self.state.is_negatively_cached_thumb(&url, now_sec) {
                        continue;
                    }
                    report.http_calls += 1;
                    if let Ok(data_url) = slack_api::fetch_avatar_data_url(&url) {
                        self.state.insert_avatar_data_url(uid, data_url);
                        avatars_updated = true;
                        report.resolved += 1;
                    } else {
                        self.state.failed_thumb_lookups.insert(url, now_sec);
                        report.negative_cached += 1;
                    }
                }
                crate::state::EnrichItem::CustomEmoji(name) => {
                    let norm = SlackState::normalize_emoji_name(&name);
                    if norm.is_empty()
                        || slack_files::resolve_slack_emoji_unicode(&norm).is_some()
                        || self.state.custom_emoji_data_urls.contains_key(&norm)
                        || self.state.is_negatively_cached_emoji(&norm, now_sec)
                    {
                        continue;
                    }
                    if !self.state.custom_emojis_fetched {
                        self.state.custom_emojis_fetched = true;
                        report.http_calls += 1;
                        if let Ok(map) = slack_api::list_custom_emojis(effective_host.as_deref()) {
                            self.state.custom_emoji_urls = map;
                        }
                    }
                    let Some(target) = self.state.custom_emoji_urls.get(&norm).cloned() else {
                        self.state.failed_emoji_lookups.insert(norm, now_sec);
                        report.negative_cached += 1;
                        continue;
                    };
                    if target.starts_with("alias:") {
                        self.state.custom_emoji_data_urls.insert(norm, target);
                        emojis_updated = true;
                        report.resolved += 1;
                    } else if target.starts_with("https://") {
                        if report.http_calls >= max_http_calls {
                            // Re-queue at front so we never exceed `max_http_calls`.
                            let requeue = crate::state::EnrichItem::CustomEmoji(norm);
                            self.state.enrich_queued.insert(requeue.clone());
                            self.state.enrich_queue.push_front(requeue);
                            break;
                        }
                        report.http_calls += 1;
                        if let Some(data_url) = slack_api::fetch_slack_asset_data_url(&target) {
                            self.state.custom_emoji_data_urls.insert(norm, data_url);
                            emojis_updated = true;
                            report.resolved += 1;
                        } else {
                            self.state.failed_emoji_lookups.insert(norm, now_sec);
                            report.negative_cached += 1;
                        }
                    }
                }
                crate::state::EnrichItem::Thumb(url) => {
                    if self.state.thumb_cache.contains_key(&url)
                        || self.state.is_negatively_cached_thumb(&url, now_sec)
                        || !self.can_fetch_preview_host(&url, false)
                    {
                        continue;
                    }
                    report.http_calls += 1;
                    match link_preview::fetch_thumbnail_data_url(&url) {
                        Ok(data_url) => {
                            self.record_preview_host_outcome(&url, Some(true), false);
                            self.state.insert_thumb_data_url(url, data_url);
                            thumbs_updated = true;
                            report.resolved += 1;
                        }
                        Err(e) if e.contains("denied") => {
                            self.record_preview_host_outcome(&url, Some(false), false);
                            self.state.failed_thumb_lookups.insert(url, now_sec);
                            report.negative_cached += 1;
                        }
                        Err(_) => {
                            self.state.failed_thumb_lookups.insert(url, now_sec);
                            report.negative_cached += 1;
                        }
                    }
                }
                crate::state::EnrichItem::CanvasPreview(file_id) => {
                    self.state.ensure_file_cache_loaded();
                    if self.state.is_negatively_cached_canvas(&file_id, now_sec)
                        || self
                            .state
                            .file_contents
                            .get(&file_id)
                            .and_then(|c| c.content_markdown.as_deref())
                            .is_some_and(|md| !md.trim().is_empty())
                    {
                        continue;
                    }
                    report.http_calls += 1;
                    let mut download_url = self.state.persisted.files.get(&file_id).and_then(|f| {
                        f.url_private_download
                            .clone()
                            .or_else(|| f.url_private.clone())
                    });
                    if download_url.is_none()
                        && let Ok(fresh) = slack_api::fetch_file_info(
                            effective_host.as_deref(),
                            &file_id,
                            &self.state.persisted.users,
                        )
                    {
                        download_url = fresh
                            .url_private_download
                            .clone()
                            .or_else(|| fresh.url_private.clone());
                        self.state.upsert_files(vec![fresh]);
                        users_updated = true;
                    }
                    let Some(url) = download_url else {
                        self.state.failed_canvas_lookups.insert(file_id, now_sec);
                        report.negative_cached += 1;
                        continue;
                    };
                    match slack_api::download_private_file(&url) {
                        Ok((bytes, _)) => {
                            let raw = String::from_utf8_lossy(&bytes);
                            let clean_html = slack_files::sanitize_canvas_html(&raw);
                            let md = slack_files::canvas_html_to_markdown(&raw);
                            if !md.trim().is_empty() {
                                let mins = slack_files::estimate_read_time_min(&md);
                                if let Some(stored) = self.state.persisted.files.get_mut(&file_id) {
                                    stored.read_time_min = Some(mins);
                                }
                                let mut entry = self
                                    .state
                                    .file_contents
                                    .get(&file_id)
                                    .cloned()
                                    .unwrap_or_default();
                                entry.loaded = true;
                                entry.last_error = None;
                                if !clean_html.is_empty() {
                                    entry.content_html = Some(clean_html);
                                }
                                entry.content_markdown = Some(md);
                                self.state.file_contents.insert(file_id, entry);
                                canvas_updated = true;
                                report.resolved += 1;
                            } else {
                                self.state.failed_canvas_lookups.insert(file_id, now_sec);
                                report.negative_cached += 1;
                            }
                        }
                        Err(err) if err.is_auth_expired() => {
                            self.handle_api_error_for_bucket(
                                crate::rate_limit::RateBucket::Metadata,
                                err,
                            );
                            break;
                        }
                        Err(SlackApiError::RateLimited { retry_after_sec }) => {
                            self.handle_api_error_for_bucket(
                                crate::rate_limit::RateBucket::Metadata,
                                SlackApiError::RateLimited { retry_after_sec },
                            );
                            break;
                        }
                        Err(_) => {
                            self.state.failed_canvas_lookups.insert(file_id, now_sec);
                            report.negative_cached += 1;
                        }
                    }
                }
            }
        }

        if users_updated {
            self.state.save();
        }
        if canvas_updated {
            self.state.save_file_cache();
        }
        if avatars_updated {
            self.state.save_avatar_cache();
        }
        if emojis_updated {
            self.state.save_emoji_cache();
        }
        if thumbs_updated {
            self.state.save_thumb_cache();
        }

        if report.resolved > 0 {
            let dirty: Vec<String> = self.state.enrich_dirty_tabs.iter().cloned().collect();
            for key_str in &dirty {
                if self.state.open_tabs.contains(key_str)
                    && let Some(key) = ConversationKey::parse(key_str)
                {
                    self.push_tab_snapshot(&key);
                }
            }
            if users_updated || avatars_updated {
                self.push_sidebar_snapshot();
            }
        }

        report.remaining_queued = self.state.enrich_queue.len();
        if report.remaining_queued > 0 && !self.state.auth_expired {
            let _ = host::schedule(TIMER_ENRICH_DRAIN, ENRICH_DRAIN_INTERVAL_MS);
        } else {
            host::cancel_schedule(TIMER_ENRICH_DRAIN);
            self.state.enrich_dirty_tabs.clear();
        }
        report
    }

    fn can_fetch_preview_host(&self, url: &str, allow_prompt: bool) -> bool {
        let Some(host) = link_preview::host_of(url) else {
            return false;
        };
        if !allow_prompt && self.state.declined_preview_hosts.contains(&host) {
            return false;
        }
        allow_prompt
            || link_preview::is_predeclared_preview_host(url)
            || self.state.persisted.approved_preview_hosts.contains(&host)
    }

    fn record_preview_host_outcome(&mut self, url: &str, allowed: Option<bool>, from_prompt: bool) {
        let Some(host) = link_preview::host_of(url) else {
            return;
        };
        match allowed {
            Some(true) => {
                self.state.declined_preview_hosts.remove(&host);
                if !link_preview::is_predeclared_preview_host(url) {
                    self.state.persisted.approved_preview_hosts.insert(host);
                }
            }
            Some(false) if from_prompt && !link_preview::is_predeclared_preview_host(url) => {
                self.state.declined_preview_hosts.insert(host);
            }
            Some(false) | None => {}
        }
    }

    /// Silently enriches recent channel messages containing pre-declared or previously approved
    /// links (including masked `<url|label>` hyperlinks that Slack does not unfurl server-side).
    fn enrich_history_link_previews(&mut self, msgs: &mut [Message], max_enrichments: usize) {
        let mut enriched = 0usize;
        for msg in msgs.iter_mut().rev() {
            if enriched >= max_enrichments {
                break;
            }
            let needs_enrichment = msg.attachments.is_empty()
                || msg.attachments.iter().all(|a| {
                    crate::state::is_stale_provider_placeholder(a)
                        || a.auth_provider.is_some()
                        || (a.text.is_none()
                            && a.author_name.is_none()
                            && a.title
                                .as_deref()
                                .is_some_and(|t| t.starts_with("YouTube Video (")))
                });
            if !needs_enrichment {
                continue;
            }
            let urls = link_preview::extract_urls(&msg.text);
            let mut previews = Vec::new();
            for url in urls.into_iter().take(2) {
                if code_links::parse_permalink(&url).is_some() {
                    if let Some(p) = self.resolve_slack_permalink_preview(&url) {
                        self.state.cache_link_preview(p.clone());
                        previews.push(p);
                        enriched += 1;
                    }
                    if enriched >= max_enrichments {
                        break;
                    }
                    continue;
                }
                if provider_auth::parse_github_url(&url).is_some() {
                    enriched += 1;
                    if let ProviderFetchResult::Preview(p) =
                        self.fetch_provider_preview_for_url(&url)
                        && !p.needs_permission
                    {
                        if p.auth_provider.is_none() {
                            self.state.cache_link_preview((*p).clone());
                        }
                        previews.push(*p);
                    }
                    if enriched >= max_enrichments {
                        break;
                    }
                    continue;
                }
                if provider_auth::parse_datadog_url(&url).is_some() {
                    if let Some(did) = provider_auth::extract_dashboard_id_from_url(&url) {
                        self.state.remember_datadog_dashboard(&did);
                    }
                    // Reuse cached previews or emit 0ms inline Connect card in history sync;
                    // avoid running multi-call Datadog MCP chart fetches in background 5s history sync!
                    if let Some(cached) = self.state.find_cached_link_preview(&url) {
                        previews.push(cached);
                    } else if !provider_auth::has_datadog_credentials()
                        && let ProviderFetchResult::Preview(p) =
                            self.fetch_provider_preview_for_url(&url)
                        && !p.needs_permission
                    {
                        previews.push(*p);
                    }
                    continue;
                }
                if !self.can_fetch_preview_host(&url, false) {
                    continue;
                }
                enriched += 1;
                let (preview, allowed) = link_preview::fetch_link_preview_metadata(&url);
                self.record_preview_host_outcome(&url, allowed, false);
                if let Some(p) = preview {
                    previews.push(p);
                }
                if enriched >= max_enrichments {
                    break;
                }
            }
            if !previews.is_empty() {
                msg.attachments = previews;
            }
        }
    }

    /// Downloads missing link-preview thumbnails & icons into `plugin_dir/thumbs.json`
    /// so sandboxed webviews render rich link cards without violating CSP.
    pub fn hydrate_message_thumbnails(
        &mut self,
        msgs: &[Message],
        max_fetches: usize,
        allow_prompt: bool,
    ) {
        self.state.ensure_thumb_cache_loaded();
        let mut urls: Vec<String> = Vec::new();
        for msg in msgs.iter().rev() {
            for att in &msg.attachments {
                if let (Some(img_key), Some(img_data)) = (&att.image_url, &att.image_data_url)
                    && (img_key.starts_with("datadog-chart://") || img_key.starts_with("https://"))
                    && !self.state.thumb_cache.contains_key(img_key)
                {
                    self.state
                        .insert_thumb_data_url(img_key.clone(), img_data.clone());
                }
                for u in [&att.image_url, &att.thumb_url, &att.service_icon_url]
                    .into_iter()
                    .flatten()
                {
                    if u.starts_with("datadog-chart://") {
                        continue;
                    }
                    if !self.state.thumb_cache.contains_key(u)
                        && !urls.iter().any(|e| e == u)
                        && self.can_fetch_preview_host(u, allow_prompt)
                    {
                        urls.push(u.clone());
                    }
                }
            }
        }
        for url in urls.into_iter().take(max_fetches) {
            match link_preview::fetch_thumbnail_data_url(&url) {
                Ok(data_url) => {
                    self.record_preview_host_outcome(&url, Some(true), allow_prompt);
                    self.state.insert_thumb_data_url(url, data_url);
                }
                Err(err) if err.contains("Denied") => {
                    self.record_preview_host_outcome(&url, Some(false), allow_prompt);
                }
                Err(_) => {}
            }
        }
        self.state.save_thumb_cache();
    }

    /// Tier 1 adaptive polling scheduler (`events.schedule`):
    /// - Visible tabs poll at `active_poll_interval_sec` (default 60s, respecting Slack's 2025+ non-Marketplace 1 req/min cap)
    /// - Background/sidebar polls at `background_poll_interval_sec` (default 300s)
    /// - Pauses active polling automatically when Tier 2 Socket Mode is connected, session expired, or unauthenticated.
    pub fn schedule_polls(&self) {
        if self.state.persisted.demo_mode
            || !self.state.is_authenticated()
            || self.state.auth_expired
            || self.socket.is_some()
        {
            host::cancel_schedule(TIMER_ACTIVE_POLL);
            host::cancel_schedule(TIMER_SEARCH_POLL);
            host::cancel_schedule(TIMER_BG_POLL);
            if self.socket.is_some() && self.socket_transport == Some(SocketTransport::DesktopRtm) {
                let _ = host::schedule(TIMER_RTM_PING, RTM_PING_INTERVAL_MS);
            } else {
                host::cancel_schedule(TIMER_RTM_PING);
            }
            return;
        }
        host::cancel_schedule(TIMER_RTM_PING);
        let now = Self::now_epoch_sec();
        let history_cooldown_ms = self
            .state
            .rate_limiter
            .cooldown_sec(crate::rate_limit::RateBucket::History, now)
            * 1000;
        let search_cooldown_ms = self
            .state
            .rate_limiter
            .cooldown_sec(crate::rate_limit::RateBucket::Search, now)
            * 1000;
        let metadata_cooldown_ms = self
            .state
            .rate_limiter
            .cooldown_sec(crate::rate_limit::RateBucket::Metadata, now)
            * 1000;

        let eligible = self.state.eligible_poll_keys(now);
        if !eligible.is_empty() {
            let adaptive_ms = self.state.active_poll_interval_sec(now) * 1000;
            let _ = host::schedule(TIMER_ACTIVE_POLL, adaptive_ms.max(history_cooldown_ms));
        } else {
            host::cancel_schedule(TIMER_ACTIVE_POLL);
        }
        if !self.state.search_missing_scope && self.state.settings.search_poll_interval_sec > 0 {
            let search_ms = (self.state.settings.search_poll_interval_sec.clamp(5, 120) * 1000)
                .max(search_cooldown_ms);
            let _ = host::schedule(TIMER_SEARCH_POLL, search_ms);
        } else {
            host::cancel_schedule(TIMER_SEARCH_POLL);
        }
        let bg_ms = (self
            .state
            .settings
            .background_poll_interval_sec
            .clamp(15, 900)
            * 1000)
            .max(metadata_cooldown_ms);
        let _ = host::schedule(TIMER_BG_POLL, bg_ms);
    }

    fn notify_auth_expired(&self) {
        let cmd = if !self.state.settings.oauth_client_id.is_empty()
            && !Self::is_legacy_cookie_only_mode()
        {
            "sign-in-oauth"
        } else {
            "sign-in-session"
        };
        let _ = host::notify_with_actions(
            NotificationLevel::Warning,
            "Slack Session Expired",
            "Your Slack token expired. Sign in again to resume syncing.",
            &[NotificationAction {
                label: "Re-sign In".into(),
                command: cmd.into(),
                argument: None,
            }],
        );
    }

    fn handle_api_error(&mut self, err: SlackApiError) {
        self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::Metadata, err);
    }

    fn handle_api_error_for_bucket(
        &mut self,
        bucket: crate::rate_limit::RateBucket,
        err: SlackApiError,
    ) {
        match err {
            SlackApiError::RateLimited { retry_after_sec } => {
                let now = Self::now_epoch_sec();
                let backoff_sec =
                    self.state
                        .rate_limiter
                        .record_rate_limit(bucket, retry_after_sec, now);
                self.state.consecutive_rate_limits =
                    self.state.consecutive_rate_limits.saturating_add(1);
                self.state.rate_limited_until_sec = now.saturating_add(i64::from(backoff_sec));
                self.state.rate_limited_hint = Some(format!(
                    "Rate limited ({}: {backoff_sec}s backoff)",
                    bucket.label()
                ));
                self.state.last_error = Some(format!(
                    "Rate limited by Slack ({}) — retrying in {backoff_sec}s",
                    bucket.label()
                ));
                // Reschedule all timers using each bucket's OWN isolated cooldown so a 429 on
                // History never stalls Search, Write, or Metadata calls.
                self.schedule_polls();
            }
            other if other.is_auth_expired() => {
                let first = !self.state.auth_expired;
                self.state.auth_expired = true;
                self.state.last_error =
                    Some("Slack session expired — click Re-sign In to reconnect.".into());
                host::cancel_schedule(TIMER_ACTIVE_POLL);
                host::cancel_schedule(TIMER_SEARCH_POLL);
                host::cancel_schedule(TIMER_BG_POLL);
                host::cancel_schedule(TIMER_ENRICH_DRAIN);
                self.refresh_chrome();
                self.push_all_open_tab_snapshots();
                if first {
                    self.notify_auth_expired();
                }
            }
            other => {
                self.state.last_error = Some(other.message());
            }
        }
    }

    fn should_auto_connect_desktop_push(&self) -> bool {
        self.state.settings.enable_desktop_push
            && !self.state.persisted.demo_mode
            && self.state.is_authenticated()
            && !self.state.auth_expired
            && !self.state.desktop_push_manually_disconnected
            && self.state.desktop_push_paused_reason.is_none()
            && host::secret_is_set(SECRET_COOKIE_D)
            && host::secret_is_set(SECRET_DESKTOP_TOKEN)
    }

    fn should_auto_connect_socket(&self) -> bool {
        self.state.settings.enable_socket_mode
            && !self.state.persisted.demo_mode
            && self.state.is_authenticated()
            && !self.state.auth_expired
            && !self.state.socket_manually_disconnected
            && host::secret_is_set(SECRET_APP_TOKEN)
    }

    fn schedule_socket_reconnect(&mut self) {
        if !self.should_auto_connect_desktop_push() && !self.should_auto_connect_socket() {
            host::cancel_schedule(TIMER_SOCKET_RECONNECT);
            return;
        }
        let exp = self.state.socket_reconnect_attempts.min(4);
        let delay_ms = (3_000u32.saturating_mul(1u32 << exp)).min(60_000);
        self.state.socket_reconnect_attempts =
            self.state.socket_reconnect_attempts.saturating_add(1);
        let _ = host::schedule(TIMER_SOCKET_RECONNECT, delay_ms);
    }

    fn maybe_auto_connect_realtime(&mut self, preferred: Option<openidea_plugin::Project>) {
        if self.socket.is_some() {
            return;
        }
        if self.should_auto_connect_desktop_push() {
            if self
                .connect_desktop_push_with_project(preferred, false)
                .is_err()
            {
                self.schedule_socket_reconnect();
            }
            return;
        }
        self.maybe_auto_connect_socket_mode(preferred);
    }

    fn maybe_auto_connect_socket_mode(&mut self, preferred: Option<openidea_plugin::Project>) {
        if self.socket.is_some() || !self.should_auto_connect_socket() {
            return;
        }
        if self.connect_socket_mode_with_project(preferred).is_err() {
            self.schedule_socket_reconnect();
        }
    }

    fn effective_leveldb_roots(&self) -> Vec<String> {
        if let Some(custom) = &self.state.desktop_leveldb_roots_override {
            custom.clone()
        } else {
            desktop_session::SLACK_LEVELDB_ROOTS
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        }
    }

    /// Scans Slack Desktop's local Chromium LevelDB for an `xoxc-` token matching the active
    /// workspace and stores it in `slack_desktop_token` (Keychain, never logged).
    pub fn try_refresh_desktop_token_from_leveldb(&mut self) -> Result<bool, String> {
        let roots = self.effective_leveldb_roots();
        let refs: Vec<&str> = roots.iter().map(String::as_str).collect();
        self.try_refresh_desktop_token_from_roots(&refs)
    }

    pub fn try_refresh_desktop_token_from_roots(&mut self, roots: &[&str]) -> Result<bool, String> {
        let ws = self.state.persisted.workspace.as_ref();
        let team_id = ws.map(|w| w.team_id.as_str());
        let enterprise_id = ws.and_then(|w| w.enterprise_id.as_deref());
        let team_url = ws.map(|w| w.team_url.as_str());
        let search_tid = self.state.persisted.search_team_id.as_deref();
        match desktop_session::discover_slack_desktop_tokens_in(
            roots,
            team_id,
            search_tid,
            enterprise_id,
            team_url,
        ) {
            Ok((primary, org)) => {
                self.state.desktop_org_token_checked = true;
                if let Some(org_team) = org {
                    let _ = host::secret_set(SECRET_DESKTOP_ORG_TOKEN, &org_team.token);
                    if let Some(url) = org_team.url.as_deref()
                        && let Some(host) = slack_api::normalize_workspace_host(url)
                        && host.ends_with(".enterprise.slack.com")
                    {
                        self.state.persisted.preferred_workspace_host = Some(host);
                        self.state.save();
                    }
                }
                if let Some(found) = primary {
                    if host::secret_set(SECRET_DESKTOP_TOKEN, &found.token).is_ok() {
                        self.state.desktop_token_auto_detected = true;
                        // Remember preferred Enterprise/workspace host if not set yet.
                        if self.state.persisted.preferred_workspace_host.is_none()
                            && let Some(url) = found.url.as_deref()
                            && let Some(host) = slack_api::normalize_workspace_host(url)
                            && host != "slack.com"
                        {
                            self.state.persisted.preferred_workspace_host = Some(host);
                            self.state.save();
                        }
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                } else {
                    self.state.desktop_token_auto_detected = false;
                    Ok(false)
                }
            }
            Err(e) => Err(e),
        }
    }

    fn pause_desktop_push_on_rotation(&mut self, reason: impl Into<String>) {
        if let Some(ws) = self.socket.take() {
            let _ = ws.close();
        }
        self.socket_transport = None;
        slack_api::set_desktop_api_preferred(false);
        host::cancel_schedule(TIMER_RTM_PING);
        host::cancel_schedule(TIMER_RTM_RECONCILE);
        host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        self.state.socket_reconnect_attempts = 0;
        self.state.desktop_push_paused_reason = Some(reason.into());
        // Keep OAuth `xoxp-` 100% intact and fall back smoothly to adaptive polling — no red banner!
        self.state.sync_mode = if self.state.persisted.demo_mode {
            SyncMode::Demo
        } else if self.state.is_authenticated() {
            SyncMode::Polling
        } else {
            SyncMode::Disconnected
        };
        self.schedule_polls();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
    }

    /// Connects Slack Desktop Instant Push (`rtm.connect` + `wss-primary.slack.com` + `client.counts`
    /// + verified `xoxc-`-first Web API routing) layered cleanly on top of OAuth `xoxp-`.
    pub fn connect_desktop_push(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.state.desktop_push_manually_disconnected = false;
        self.state.desktop_push_paused_reason = None;
        host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        self.connect_desktop_push_with_project(ctx.project(), true)
    }

    fn effective_cookie_paths(&self) -> Vec<String> {
        if let Some(custom) = &self.state.desktop_cookie_paths_override {
            custom.clone()
        } else {
            desktop_cookies::SLACK_COOKIE_PATHS
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        }
    }

    /// True 1-click Slack Desktop Instant Push setup (zero Terminal, zero Python, zero clipboard):
    /// 1) Auto-reads `xoxc-` from local Slack Desktop LevelDB.
    /// 2) Reads & decrypts `xoxd-` from `Slack/Cookies` in pure Rust using macOS Keychain (`security`
    ///    prompt — the ONLY human step; choosing "Always Allow" once enables silent future rotation).
    /// 3) Stores both secrets in OpenIDEA Keychain and opens the RTM WebSocket immediately.
    pub fn auto_connect_desktop_push(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.state.ensure_loaded();
        // Use a 60s background task budget so the user has plenty of time to approve the native
        // macOS Keychain dialog without hitting OpenIDEA's 5s command timeout.
        let task = host::begin_task("Enabling Slack Instant Push", true);
        task.report(15, Some(100), Some("Reading Slack Desktop session token"));

        let leveldb_res = self.try_refresh_desktop_token_from_leveldb();
        if !host::secret_is_set(SECRET_DESKTOP_TOKEN) {
            if let Err(msg) = leveldb_res {
                let _ = host::open_permissions();
                return Err(Error::Denied(msg));
            }
            return Err(Error::NotFound(
                "Could not find a signed-in Slack Desktop session in Local Storage/leveldb. Make sure Slack Desktop is running and signed in."
                    .into(),
            ));
        }

        if task.is_cancelled() {
            return Ok(());
        }
        task.report(
            45,
            Some(100),
            Some("Unlocking Slack Desktop cookie via macOS Keychain"),
        );

        let cookie_paths = self.effective_cookie_paths();
        let path_refs: Vec<&str> = cookie_paths.iter().map(String::as_str).collect();
        let cookie_d = match desktop_cookies::discover_slack_desktop_cookie_d_in(&path_refs) {
            Ok(d) => d,
            Err(desktop_cookies::CookieDiscoveryError::PermissionDenied(msg)) => {
                let _ = host::open_permissions();
                return Err(Error::Denied(msg));
            }
            Err(err) => {
                return Err(Error::Failed(err.message().to_owned()));
            }
        };

        if task.is_cancelled() {
            return Ok(());
        }
        task.report(80, Some(100), Some("Connecting Slack Realtime WebSocket"));
        host::secret_set(SECRET_COOKIE_D, &cookie_d)?;
        self.connect_desktop_push(ctx)?;
        task.report(100, Some(100), Some("Live Push connected"));
        Ok(())
    }

    /// Configures Desktop Push from an explicit `d` cookie (`xoxd-...`) and optional manual `xoxc-`
    /// token (auto-discovering `xoxc-` from Slack Desktop LevelDB when omitted), then connects RTM.
    pub fn configure_and_connect_desktop_push(
        &mut self,
        cookie_d: Option<&str>,
        token_xoxc: Option<&str>,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        if let Some(raw_d) = cookie_d.map(str::trim).filter(|s| !s.is_empty()) {
            let norm = slack_api::normalize_cookie_d(raw_d);
            if !norm.starts_with("xoxd-") {
                return Err(Error::Invalid(
                    "Expected a Slack 'd' cookie starting with `xoxd-`.".into(),
                ));
            }
            host::secret_set(SECRET_COOKIE_D, &norm)?;
        }
        if let Some(raw_tok) = token_xoxc.map(str::trim).filter(|s| !s.is_empty()) {
            if !raw_tok.starts_with("xoxc-") {
                return Err(Error::Invalid(
                    "Expected a Slack Desktop token starting with `xoxc-`.".into(),
                ));
            }
            host::secret_set(SECRET_DESKTOP_TOKEN, raw_tok)?;
        } else if !host::secret_is_set(SECRET_DESKTOP_TOKEN) {
            let _ = self.try_refresh_desktop_token_from_leveldb();
        }
        self.connect_desktop_push(ctx)
    }

    /// Reads the `xoxd-...` cookie from clipboard (falling back to a native input dialog if
    /// `clipboard.read` is not granted), auto-discovers `xoxc-` from Slack Desktop LevelDB,
    /// and connects Instant Push in one click.
    pub fn connect_desktop_push_from_clipboard(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.state.ensure_loaded();
        let clip_text = host::read_clipboard().ok().and_then(|c| c.text);
        let raw_cookie = match clip_text
            .as_deref()
            .map(slack_api::normalize_cookie_d)
            .filter(|s| s.starts_with("xoxd-"))
        {
            Some(valid) => valid,
            None => {
                let Some(pasted) = host::input(
                    "Paste Slack Desktop 'd' cookie (xoxd-...) — run the Mac Sync Command first to copy it",
                    None,
                )?
                else {
                    return Ok(());
                };
                slack_api::normalize_cookie_d(&pasted)
            }
        };
        if !raw_cookie.starts_with("xoxd-") {
            return Err(Error::Invalid(
                "Clipboard did not contain a Slack `xoxd-...` cookie. Click 'Copy Mac Sync Command', run it in Terminal, then click 'Connect from Clipboard'.".into(),
            ));
        }
        // Always refresh `xoxc-` from LevelDB when connecting so we pick up the latest desktop session.
        let leveldb_res = self.try_refresh_desktop_token_from_leveldb();
        let mut manual_xoxc: Option<String> = None;
        if !host::secret_is_set(SECRET_DESKTOP_TOKEN) {
            if let Err(msg) = leveldb_res {
                let Some(pasted_tok) = host::input(&format!("{msg} Or paste xoxc- token:"), None)?
                else {
                    return Ok(());
                };
                manual_xoxc = Some(pasted_tok);
            } else {
                let Some(pasted_tok) = host::input(
                    "Slack Desktop xoxc- token not found automatically — paste xoxc- token:",
                    None,
                )?
                else {
                    return Ok(());
                };
                manual_xoxc = Some(pasted_tok);
            }
        }
        self.configure_and_connect_desktop_push(Some(&raw_cookie), manual_xoxc.as_deref(), ctx)
    }

    pub fn connect_desktop_push_with_project(
        &mut self,
        preferred: Option<openidea_plugin::Project>,
        interactive: bool,
    ) -> Result<(), Error> {
        let roots = self.effective_leveldb_roots();
        let refs: Vec<&str> = roots.iter().map(String::as_str).collect();
        self.connect_desktop_push_with_roots(preferred, interactive, &refs)
    }

    pub fn connect_desktop_push_with_roots(
        &mut self,
        preferred: Option<openidea_plugin::Project>,
        interactive: bool,
        leveldb_roots: &[&str],
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        if !host::secret_is_set(SECRET_COOKIE_D) {
            return Err(Error::Invalid(
                "Slack Desktop 'd' cookie (`xoxd-...`) is not configured yet.".into(),
            ));
        }

        // Resolve token secret (`slack_desktop_token` preferred; auto-discover from LevelDB if unset).
        let secret_name = if host::secret_is_set(SECRET_DESKTOP_TOKEN)
            || self
                .try_refresh_desktop_token_from_roots(leveldb_roots)
                .unwrap_or(false)
        {
            SECRET_DESKTOP_TOKEN
        } else if host::secret_is_set(SECRET_USER_TOKEN) {
            SECRET_USER_TOKEN
        } else {
            return Err(Error::Invalid(
                "Could not find a Slack Desktop `xoxc-` token. Ensure Slack Desktop is signed in or paste `xoxc-` manually."
                    .into(),
            ));
        };

        if self.socket.is_some() && self.socket_transport == Some(SocketTransport::DesktopRtm) {
            self.state.sync_mode = SyncMode::DesktopRtm;
            slack_api::set_desktop_api_preferred(secret_name == SECRET_DESKTOP_TOKEN);
            self.schedule_polls();
            self.push_sidebar_snapshot();
            self.refresh_chrome();
            return Ok(());
        }
        if let Some(old) = self.socket.take() {
            let _ = old.close();
            self.socket_transport = None;
        }

        let project = preferred
            .or_else(|| host::projects().ok().and_then(|mut ps| ps.drain(..).next()))
            .ok_or_else(|| {
                Error::Invalid("Open a project window before connecting Instant Push.".into())
            })?;

        let ws_host = self.workspace_host().map(str::to_owned);
        let rtm_info = match slack_api::open_rtm_connection(ws_host.as_deref(), secret_name) {
            Ok(info) => info,
            Err(ref err) if err.is_auth_expired() => {
                // Self-healing step 1: `xoxc-` frequently rotates independently of the `d` cookie.
                // Silently re-read the newest `xoxc-` from running Slack Desktop's LevelDB and retry once!
                let refreshed = self
                    .try_refresh_desktop_token_from_roots(leveldb_roots)
                    .unwrap_or(false);
                if refreshed {
                    match slack_api::open_rtm_connection(ws_host.as_deref(), SECRET_DESKTOP_TOKEN) {
                        Ok(info) => info,
                        Err(retry_err) if retry_err.is_auth_expired() => {
                            // Self-healing step 2: `d` cookie rotated too -> gracefully degrade to
                            // OAuth `xoxp-` polling without breaking chat or showing a red error wall!
                            self.pause_desktop_push_on_rotation(
                                "Slack Desktop session rotated — click Reconnect to resume <1s push",
                            );
                            if interactive {
                                return Err(Error::Failed(
                                    "Slack Desktop 'd' cookie has expired. Run the Mac Sync Command to refresh it — OAuth polling remains active."
                                        .into(),
                                ));
                            }
                            return Ok(());
                        }
                        Err(retry_err) => return Err(Error::Failed(retry_err.message())),
                    }
                } else {
                    self.pause_desktop_push_on_rotation(
                        "Slack Desktop session rotated — click Reconnect to resume <1s push",
                    );
                    if interactive {
                        return Err(Error::Failed(
                            "Slack Desktop session expired. Run the Mac Sync Command to refresh it — OAuth polling remains active."
                                .into(),
                        ));
                    }
                    return Ok(());
                }
            }
            Err(err) => return Err(Error::Failed(err.message())),
        };

        let _ = host::subscribe(EventKind::WebsocketReady);
        let ws = WebSocket::connect(
            &project,
            &WebSocketRequest {
                url: rtm_info.wss_url,
                headers: vec![
                    (
                        "Cookie".into(),
                        format!("d={{{{secret:{SECRET_COOKIE_D}}}}}"),
                    ),
                    ("Origin".into(), "https://app.slack.com".into()),
                ],
                subprotocol: String::new(),
            },
        )?;

        let using_desktop_secret = host::secret_is_set(SECRET_DESKTOP_TOKEN);
        self.socket = Some(ws);
        self.socket_transport = Some(SocketTransport::DesktopRtm);
        self.state.rtm_using_user_token = !using_desktop_secret;
        self.state.desktop_push_manually_disconnected = false;
        self.state.desktop_push_paused_reason = None;
        self.state.socket_reconnect_attempts = 0;
        host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        self.state.sync_mode = SyncMode::DesktopRtm;
        self.state.last_error = None;
        // Now that `xoxc-` + `d` is verified live, route Web API reads through it too (bypassing
        // 3rd-party OAuth Tier-1 rate limits) with automatic failover to `xoxp-`.
        slack_api::set_desktop_api_preferred(using_desktop_secret);

        // Defer 1-call `client.counts` reconciliation onto its own 250ms timer turn so `activate()`
        // and reconnect handlers never chain multiple network roundtrips inside OpenIDEA's 5s budget!
        let _ = host::schedule(TIMER_RTM_RECONCILE, RTM_RECONCILE_DELAY_MS);
        self.schedule_polls();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        Ok(())
    }

    pub fn disconnect_desktop_push(&mut self) {
        self.disconnect_desktop_push_inner(true);
    }

    fn disconnect_desktop_push_inner(&mut self, manual: bool) {
        if let Some(ws) = self.socket.take() {
            let _ = ws.close();
        }
        self.socket_transport = None;
        slack_api::set_desktop_api_preferred(false);
        host::cancel_schedule(TIMER_RTM_PING);
        host::cancel_schedule(TIMER_RTM_RECONCILE);
        if manual {
            self.state.desktop_push_manually_disconnected = true;
            self.state.socket_reconnect_attempts = 0;
            host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        }
        self.state.sync_mode = if self.state.persisted.demo_mode {
            SyncMode::Demo
        } else if self.state.is_authenticated() {
            SyncMode::Polling
        } else {
            SyncMode::Disconnected
        };
        self.schedule_polls();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        if !manual {
            self.schedule_socket_reconnect();
        }
    }

    /// Reconciles unread & mention badges across all channels and DMs in 1 `client.counts` call.
    pub fn reconcile_client_counts(&mut self) -> Result<usize, SlackApiError> {
        if !host::secret_is_set(SECRET_COOKIE_D) {
            return Ok(0);
        }
        let secret_name = if host::secret_is_set(SECRET_DESKTOP_TOKEN) {
            SECRET_DESKTOP_TOKEN
        } else {
            SECRET_USER_TOKEN
        };
        let ws_host = self.workspace_host().map(str::to_owned);
        let counts = slack_api::fetch_client_counts(ws_host.as_deref(), secret_name)?;
        let mut updated = 0usize;
        let mut touched_keys: Vec<ConversationKey> = Vec::new();
        for entry in counts.channels {
            if let Some(conv) = self.state.persisted.conversations.get_mut(&entry.id) {
                let mut changed = false;
                if let Some(lr) = entry.last_read
                    && conv.last_read_ts.as_deref() != Some(lr.as_str())
                {
                    conv.last_read_ts = Some(lr);
                    changed = true;
                }
                if let Some(lt) = entry.latest
                    && conv
                        .latest_ts
                        .as_deref()
                        .is_none_or(|cur| lt.as_str() > cur)
                {
                    conv.latest_ts = Some(lt);
                    changed = true;
                }
                let next_mentions = if !entry.has_unreads && entry.dm_count == 0 {
                    0
                } else {
                    entry.mention_count
                };
                let next_unread = if !entry.has_unreads && entry.dm_count == 0 && next_mentions == 0
                {
                    0
                } else if entry.dm_count > 0 {
                    entry.dm_count
                } else {
                    conv.unread_count.max(next_mentions).max(1)
                };
                if conv.unread_count != next_unread || conv.mention_count != next_mentions {
                    conv.unread_count = next_unread;
                    conv.mention_count = next_mentions;
                    changed = true;
                }
                if changed {
                    updated += 1;
                    touched_keys.push(conv.key());
                }
            }
        }
        for key in &touched_keys {
            self.update_open_tab_badge(key);
        }
        if updated > 0 {
            self.state.save();
            self.push_sidebar_snapshot();
            self.refresh_chrome();
        }
        Ok(updated)
    }

    fn connect_socket_mode_with_project(
        &mut self,
        preferred: Option<openidea_plugin::Project>,
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        if !host::secret_is_set(SECRET_APP_TOKEN) {
            return Err(Error::Invalid(
                "Configure `slack_app_token` (xapp-...) in Settings › Plugins › Slack first."
                    .into(),
            ));
        }
        if self.socket.is_some() && self.socket_transport == Some(SocketTransport::SocketMode) {
            self.state.sync_mode = SyncMode::SocketMode;
            self.schedule_polls();
            self.push_sidebar_snapshot();
            self.refresh_chrome();
            return Ok(());
        }
        if let Some(old) = self.socket.take() {
            let _ = old.close();
            self.socket_transport = None;
            slack_api::set_desktop_api_preferred(false);
        }
        let project = preferred
            .or_else(|| host::projects().ok().and_then(|mut ps| ps.drain(..).next()))
            .ok_or_else(|| {
                Error::Invalid("Open a project window before connecting Socket Mode.".into())
            })?;
        let wss_url =
            slack_api::open_socket_connection().map_err(|e| Error::Failed(e.message()))?;
        let _ = host::subscribe(EventKind::WebsocketReady);
        let ws = WebSocket::connect(
            &project,
            &WebSocketRequest {
                url: wss_url,
                headers: Vec::new(),
                subprotocol: String::new(),
            },
        )?;
        self.socket = Some(ws);
        self.socket_transport = Some(SocketTransport::SocketMode);
        self.state.socket_manually_disconnected = false;
        self.state.socket_reconnect_attempts = 0;
        host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        self.state.sync_mode = SyncMode::SocketMode;
        self.state.last_error = None;
        self.schedule_polls();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        Ok(())
    }

    /// Tier 2 Socket Mode (`apps.connections.open` + host-owned `WebSocket::connect`).
    pub fn connect_socket_mode(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.state.socket_manually_disconnected = false;
        host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        self.connect_socket_mode_with_project(ctx.project())
    }

    pub fn disconnect_socket_mode(&mut self) {
        self.disconnect_socket_mode_inner(true);
    }

    fn disconnect_socket_mode_inner(&mut self, manual: bool) {
        if let Some(ws) = self.socket.take() {
            let _ = ws.close();
        }
        self.socket_transport = None;
        slack_api::set_desktop_api_preferred(false);
        host::cancel_schedule(TIMER_RTM_PING);
        if manual {
            self.state.socket_manually_disconnected = true;
            self.state.socket_reconnect_attempts = 0;
            host::cancel_schedule(TIMER_SOCKET_RECONNECT);
        }
        self.state.sync_mode = if self.state.persisted.demo_mode {
            SyncMode::Demo
        } else if self.state.is_authenticated() {
            SyncMode::Polling
        } else {
            SyncMode::Disconnected
        };
        self.schedule_polls();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        if !manual {
            self.schedule_socket_reconnect();
        }
    }

    /// Drains ALL currently queued inbound Socket Mode envelopes OR Slack Desktop RTM frames
    /// until the host inbox is empty (re-arming `PluginEvent::WebsocketReady` wakeups), sending
    /// ACKs when applicable and routing live messages, reactions, presence, and read-cursor updates.
    pub fn drain_socket_events(&mut self) {
        let transport = self.socket_transport.unwrap_or(SocketTransport::SocketMode);
        let mut acks: Vec<String> = Vec::new();
        let mut envelopes: Vec<Value> = Vec::new();
        let mut closed = false;

        // Loop until `messages.len() < 32` or `closed` so OpenIDEA's `network_inbox` always
        // transitions `notified -> false` and re-arms future `websocket-ready` wakeups!
        for _ in 0..16 {
            let Some(ws) = self.socket.as_ref() else {
                return;
            };
            let Ok(batch) = ws.drain(32) else {
                break;
            };
            let batch_len = batch.messages.len();
            for frame in batch.messages {
                if let Ok(v) = serde_json::from_slice::<Value>(&frame) {
                    if let Some(env_id) = v["envelope_id"].as_str() {
                        acks.push(env_id.to_owned());
                    }
                    envelopes.push(v);
                }
            }
            if batch.closed {
                closed = true;
                break;
            }
            if batch_len < 32 {
                break;
            }
        }

        for env_id in acks {
            if let Some(ws) = self.socket.as_ref() {
                let ack = serde_json::json!({ "envelope_id": env_id }).to_string();
                let _ = ws.send(ack.as_bytes());
            }
        }
        let mut any_change = false;
        for env in envelopes {
            match transport {
                SocketTransport::SocketMode => {
                    if env["type"].as_str() == Some("disconnect") {
                        self.disconnect_socket_mode_inner(false);
                        return;
                    }
                    if env["type"].as_str() == Some("events_api") {
                        let ev = &env["payload"]["event"];
                        if self.apply_slack_event(ev) {
                            any_change = true;
                        }
                    }
                }
                SocketTransport::DesktopRtm => match env["type"].as_str().unwrap_or("") {
                    "hello" => {
                        self.state.socket_reconnect_attempts = 0;
                        self.state.desktop_push_paused_reason = None;
                        let _ = host::schedule(TIMER_RTM_PING, RTM_PING_INTERVAL_MS);
                    }
                    "pong" | "reconnect_url" => {}
                    "goodbye" => {
                        self.disconnect_desktop_push_inner(false);
                        return;
                    }
                    "channel_marked" | "group_marked" | "im_marked" | "mpim_marked" => {
                        if self.apply_rtm_channel_marked(&env) {
                            any_change = true;
                        }
                    }
                    "thread_marked" => {
                        if self.apply_rtm_thread_marked(&env) {
                            any_change = true;
                        }
                    }
                    "presence_change" => {
                        if self.apply_rtm_presence_change(&env) {
                            any_change = true;
                        }
                    }
                    "file_favorite_updated" => {
                        if let Some(fid) = env["file_id"]
                            .as_str()
                            .or_else(|| env["file"]["id"].as_str())
                            .filter(|s| !s.is_empty())
                            && let Some(fav) = env["is_favorite"]
                                .as_bool()
                                .or_else(|| env["is_starred"].as_bool())
                            && self.state.set_file_starred(fid, fav)
                        {
                            any_change = true;
                            self.push_file_tab_snapshot(fid);
                        }
                        let _ = host::schedule(TIMER_FAVORITES_SYNC, 250);
                    }
                    ev_type @ ("star_added" | "star_removed") => {
                        let added = ev_type == "star_added";
                        if env["item"]["type"].as_str() == Some("file")
                            && let Some(fid) = env["item"]["file"]["id"]
                                .as_str()
                                .or_else(|| env["item"]["file"].as_str())
                                .filter(|s| !s.is_empty())
                            && self.state.set_file_starred(fid, added)
                        {
                            any_change = true;
                            self.push_file_tab_snapshot(fid);
                        }
                        let _ = host::schedule(TIMER_FAVORITES_SYNC, 250);
                    }
                    "document_update"
                    | "file_change"
                    | "file_shared"
                    | "file_channel_canvas_reset"
                    | "channel_canvas_updated"
                    | "tabbed_canvas_updated" => {
                        if let Some(fid) = env["file_id"]
                            .as_str()
                            .or_else(|| env["file"]["id"].as_str())
                            .or_else(|| env["file"].as_str())
                            .or_else(|| env["files"][0]["id"].as_str())
                            .or_else(|| env["canvas_id"].as_str())
                            .filter(|s| !s.is_empty())
                            && self.state.open_file_tabs.contains(fid)
                        {
                            self.state.pending_canvas_sync_ids.insert(fid.to_owned());
                            let _ = host::schedule(TIMER_CANVAS_LIVE_SYNC, 600);
                        }
                    }
                    _ => {
                        if self.apply_slack_event(&env) {
                            any_change = true;
                        }
                    }
                },
            }
        }
        if closed {
            match transport {
                SocketTransport::DesktopRtm => self.disconnect_desktop_push_inner(false),
                SocketTransport::SocketMode => self.disconnect_socket_mode_inner(false),
            }
            return;
        }
        if any_change {
            self.state.save();
            self.push_sidebar_snapshot();
            self.refresh_chrome();
        }
    }

    fn apply_rtm_channel_marked(&mut self, ev: &Value) -> bool {
        let Some(channel_id) = ev["channel"].as_str().filter(|s| !s.is_empty()) else {
            return false;
        };
        let ts = ev["ts"].as_str().filter(|s| !s.is_empty());
        let unread_display = ev["unread_count_display"]
            .as_u64()
            .or_else(|| ev["unread_count"].as_u64())
            .unwrap_or(0) as u32;
        let mention_display = ev["mention_count_display"]
            .as_u64()
            .or_else(|| ev["mention_count"].as_u64())
            .unwrap_or(0) as u32;
        let Some(conv) = self.state.persisted.conversations.get_mut(channel_id) else {
            return false;
        };
        let mut changed = false;
        if let Some(t) = ts
            && conv.last_read_ts.as_deref() != Some(t)
        {
            conv.last_read_ts = Some(t.to_owned());
            changed = true;
        }
        if conv.unread_count != unread_display || conv.mention_count != mention_display {
            conv.unread_count = unread_display;
            conv.mention_count = mention_display;
            changed = true;
        }
        let key = conv.key();
        if changed {
            self.update_open_tab_badge(&key);
        }
        changed
    }

    fn apply_rtm_thread_marked(&mut self, ev: &Value) -> bool {
        let sub = &ev["subscription"];
        let Some(channel_id) = sub["channel"]
            .as_str()
            .or_else(|| ev["channel"].as_str())
            .filter(|s| !s.is_empty())
        else {
            return false;
        };
        let Some(thread_ts) = sub["thread_ts"]
            .as_str()
            .or_else(|| ev["thread_ts"].as_str())
            .filter(|s| !s.is_empty())
        else {
            return false;
        };
        let key = ConversationKey::thread(channel_id, thread_ts);
        let key_str = key.as_key_string();
        if let Some(th) = self.state.persisted.threads.get_mut(&key_str)
            && (th.unread_count > 0 || th.mention_count > 0)
        {
            th.unread_count = 0;
            th.mention_count = 0;
            self.update_open_tab_badge(&key);
            return true;
        }
        false
    }

    fn apply_rtm_presence_change(&mut self, ev: &Value) -> bool {
        let online = ev["presence"].as_str() == Some("active");
        let mut user_ids: Vec<String> = Vec::new();
        if let Some(uid) = ev["user"].as_str().filter(|s| !s.is_empty()) {
            user_ids.push(uid.to_owned());
        }
        if let Some(arr) = ev["users"].as_array() {
            for u in arr {
                if let Some(uid) = u.as_str().filter(|s| !s.is_empty()) {
                    user_ids.push(uid.to_owned());
                }
            }
        }
        let mut changed = false;
        for uid in &user_ids {
            if let Some(profile) = self.state.persisted.users.get_mut(uid)
                && profile.online != online
            {
                profile.online = online;
                changed = true;
            }
            for conv in self.state.persisted.conversations.values_mut() {
                if conv.kind == ConversationKind::Dm
                    && conv.peer_user_id.as_deref() == Some(uid.as_str())
                    && conv.online != online
                {
                    conv.online = online;
                    changed = true;
                }
            }
        }
        changed
    }

    fn resolve_reaction_users_for_message(&mut self, key: &ConversationKey, ts: &str, name: &str) {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        let key_str = key.as_key_string();
        let ws_host = self.workspace_host().map(str::to_owned);
        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_default();

        let needs_backfill = self
            .state
            .persisted
            .messages
            .get(&key_str)
            .and_then(|list| list.iter().find(|m| m.ts == ts))
            .and_then(|m| m.reactions.iter().find(|r| r.name == name))
            .is_some_and(|r| r.users.len() < (r.count as usize).min(12));

        let mut changed = false;
        if needs_backfill {
            let res = slack_api::get_message_reactions(
                ws_host.as_deref(),
                &key.channel_id,
                ts,
                &current_uid,
            );
            let res = match res {
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::get_message_reactions(
                        ws_host.as_deref(),
                        &key.channel_id,
                        ts,
                        &current_uid,
                    )
                }
                other => other,
            };
            if let Ok(fresh_reactions) = res
                && let Some(list) = self.state.persisted.messages.get_mut(&key_str)
                && let Some(msg) = list.iter_mut().find(|m| m.ts == ts)
                && !fresh_reactions.is_empty()
            {
                msg.reactions = fresh_reactions;
                changed = true;
            }
        }

        let missing_uids: Vec<String> = self
            .state
            .persisted
            .messages
            .get(&key_str)
            .and_then(|list| list.iter().find(|m| m.ts == ts))
            .and_then(|m| m.reactions.iter().find(|r| r.name == name))
            .map(|r| {
                r.users
                    .iter()
                    .filter(|uid| {
                        !uid.is_empty()
                            && **uid != current_uid
                            && self.state.persisted.users.get(*uid).is_none_or(|u| {
                                u.display_name.is_empty() || u.display_name == **uid
                            })
                    })
                    .take(12)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        for uid in missing_uids {
            if let Ok(profile) = slack_api::fetch_user_info(ws_host.as_deref(), &uid) {
                self.state.persisted.users.insert(uid, profile);
                changed = true;
            }
        }

        if changed {
            self.state.save();
            self.push_tab_snapshot(key);
        }
    }

    fn apply_slack_event(&mut self, ev: &Value) -> bool {
        let kind = ev["type"].as_str().unwrap_or("");
        match kind {
            "message" => {
                let subtype = ev["subtype"].as_str();
                if subtype == Some("message_deleted") {
                    if let (Some(channel_id), Some(deleted_ts)) = (
                        ev["channel"].as_str(),
                        ev["deleted_ts"]
                            .as_str()
                            .or_else(|| ev["previous_message"]["ts"].as_str()),
                    ) {
                        return self.remove_message_from_cache(channel_id, deleted_ts);
                    }
                    return false;
                }
                // Handle Slack's async link unfurl updates (`message_changed` carries new `attachments`).
                let (msg_val, is_update) = match subtype {
                    None | Some("thread_broadcast") => (ev, false),
                    Some("message_changed") if ev["message"].is_object() => (&ev["message"], true),
                    _ => return false,
                };
                let Some(channel_id) = ev["channel"].as_str() else {
                    return false;
                };
                let current_uid = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.user_id.clone())
                    .unwrap_or_default();
                let team_url = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.team_url.clone())
                    .unwrap_or_default();
                let msg = slack_api::parse_one_message(
                    channel_id,
                    msg_val,
                    &self.state.persisted.users,
                    &current_uid,
                    &team_url,
                );
                let key = if let Some(th) = &msg.thread_ts
                    && th != &msg.ts
                {
                    ConversationKey::thread(channel_id, th)
                } else if let Some(conv) = self.state.persisted.conversations.get(channel_id) {
                    conv.key()
                } else if channel_id.starts_with('D') {
                    ConversationKey::dm(channel_id, false)
                } else {
                    ConversationKey::channel(channel_id, channel_id.starts_with('G'))
                };
                // Never execute blocking HTTP calls inside `handle_events` (`WebSocketReady` has a
                // strict 5s host timeout): render the incoming message immediately (<5ms) and drain
                // any missing avatars, custom emojis, or thumbnails asynchronously via `TIMER_ENRICH_DRAIN`.
                let msg_for_enrich = msg.clone();
                if is_update {
                    self.state.merge_messages(&key, vec![msg]);
                } else {
                    self.state.record_incoming_message(&key, msg);
                }
                self.update_open_tab_badge(&key);
                if self.state.open_tabs.contains(&key.as_key_string()) {
                    self.push_tab_snapshot(&key);
                }
                self.enqueue_conversation_enrichment(&key, std::slice::from_ref(&msg_for_enrich));
                if !self.state.enrich_queue.is_empty() {
                    let _ = host::schedule(TIMER_ENRICH_DRAIN, ENRICH_DRAIN_INTERVAL_MS);
                }
                true
            }
            "reaction_added" | "reaction_removed" => {
                let add = kind == "reaction_added";
                let Some(name) = ev["reaction"].as_str() else {
                    return false;
                };
                let Some(channel_id) = ev["item"]["channel"].as_str() else {
                    return false;
                };
                let Some(ts) = ev["item"]["ts"].as_str() else {
                    return false;
                };
                let actor = ev["user"].as_str().unwrap_or("");
                let is_me = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .is_some_and(|w| w.user_id == actor);
                let mut touched_keys = Vec::new();
                for (k, list) in &mut self.state.persisted.messages {
                    for m in list.iter_mut() {
                        if m.channel_id == channel_id && m.ts == ts {
                            apply_reaction_locally(
                                m,
                                name,
                                add,
                                is_me,
                                (!actor.is_empty()).then_some(actor),
                            );
                            if let Some(parsed) = ConversationKey::parse(k) {
                                touched_keys.push(parsed);
                            }
                        }
                    }
                }
                for k in &touched_keys {
                    if self.state.open_tabs.contains(&k.as_key_string()) {
                        self.push_tab_snapshot(k);
                    }
                    if add {
                        self.state.enqueue_enrich(
                            crate::state::EnrichItem::CustomEmoji(name.to_owned()),
                            &k.as_key_string(),
                            Self::now_epoch_sec(),
                        );
                        if !actor.is_empty() && !is_me {
                            self.state.enqueue_enrich(
                                crate::state::EnrichItem::UserInfo(actor.to_owned()),
                                &k.as_key_string(),
                                Self::now_epoch_sec(),
                            );
                        }
                    }
                }
                if add && !self.state.enrich_queue.is_empty() {
                    let _ = host::schedule(TIMER_ENRICH_DRAIN, ENRICH_DRAIN_INTERVAL_MS);
                }
                !touched_keys.is_empty()
            }
            _ => false,
        }
    }

    /// Sends a message in a channel, thread, or DM (both live Slack and Demo mode).
    fn send_message(
        &mut self,
        key: &ConversationKey,
        text: &str,
        reply_broadcast: bool,
        unfurl_links: bool,
        dismissed_urls: &[String],
    ) -> Result<(), Error> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let key_str = key.as_key_string();
        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_else(|| "U_ME".into());
        let team_url = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.clone())
            .unwrap_or_default();
        let dismissed_norm: std::collections::BTreeSet<String> = dismissed_urls
            .iter()
            .map(|u| {
                u.trim()
                    .replace("&amp;", "&")
                    .trim_end_matches('/')
                    .to_owned()
            })
            .collect();
        let urls = link_preview::extract_urls(trimmed);
        let active_urls: Vec<String> = urls
            .iter()
            .filter(|u| {
                let norm = u
                    .trim()
                    .replace("&amp;", "&")
                    .trim_end_matches('/')
                    .to_owned();
                !dismissed_norm.contains(&norm)
            })
            .cloned()
            .collect();
        let effective_unfurl = unfurl_links && (urls.is_empty() || !active_urls.is_empty());

        let mut pre_enriched: Vec<crate::model::LinkPreview> = Vec::new();
        let mut outbound_slack_attachments: Vec<serde_json::Value> = Vec::new();
        let mut attached_bare_count = 0usize;
        let mut total_bare_count = 0usize;

        if effective_unfurl && !active_urls.is_empty() && !self.state.persisted.demo_mode {
            for url in active_urls.iter().take(5) {
                let is_masked = trimmed.contains(&format!("<{url}|"));
                if !is_masked {
                    total_bare_count += 1;
                }
                let preview = if let Some(cached) = self.state.find_cached_link_preview(url) {
                    Some(cached)
                } else {
                    match self.fetch_provider_preview_for_url(url) {
                        ProviderFetchResult::Preview(p) => {
                            if !p.needs_permission {
                                if p.auth_provider.is_none() {
                                    self.state.cache_link_preview((*p).clone());
                                }
                                Some(*p)
                            } else {
                                None
                            }
                        }
                        ProviderFetchResult::NotMatched => {
                            if self.can_fetch_preview_host(url, true) {
                                let (p, allowed) = link_preview::fetch_link_preview_metadata(url);
                                self.record_preview_host_outcome(url, allowed, true);
                                if let Some(ref pv) = p {
                                    self.state.cache_link_preview(pv.clone());
                                }
                                p
                            } else {
                                None
                            }
                        }
                    }
                };

                if let Some(p) = preview {
                    // Attach to `chat.postMessage` when native Slack won't unfurl it on its own:
                    // - Any masked hyperlink (`<url|label>`), which Slack never unfurls server-side
                    // - Any GitHub preview (private repos 404 on Slack's crawler, and OAuth `xoxp-`
                    //   `chat.postMessage` does not invoke the workspace GitHub App unfurler)
                    // Keep bare Datadog URLs using Slack's own Datadog App unfurl if installed.
                    let is_local_dd_chart = p
                        .image_url
                        .as_deref()
                        .is_some_and(|u| u.starts_with("datadog-chart://"));
                    let should_send_to_slack = is_masked
                        || (p.site_name.as_deref() == Some("GitHub") && !is_local_dd_chart);
                    if should_send_to_slack
                        && let Some(att_json) = slack_api::link_preview_to_slack_attachment(&p)
                    {
                        outbound_slack_attachments.push(att_json);
                        if !is_masked {
                            attached_bare_count += 1;
                        }
                    }
                    pre_enriched.push(p);
                }
            }
        }

        // If we attached cards for all bare URLs, disable server-side unfurl_links so Native Slack
        // doesn't duplicate the card; masked-only links are ignored by Slack's unfurler anyway.
        let post_unfurl_links = if total_bare_count > 0 && attached_bare_count == total_bare_count {
            false
        } else {
            effective_unfurl
        };

        let mut posted = if self.state.persisted.demo_mode {
            self.state.next_demo_seq += 1;
            let ts = format!("1765393{:03}.000100", self.state.next_demo_seq);
            let author_name = self
                .state
                .persisted
                .users
                .get(&current_uid)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| "You".into());
            let attachments = if effective_unfurl {
                active_urls
                    .iter()
                    .filter_map(|u| link_preview::synthesize_link_preview(u))
                    .take(5)
                    .collect()
            } else {
                Vec::new()
            };
            Message {
                ts: ts.clone(),
                channel_id: key.channel_id.clone(),
                thread_ts: key.thread_ts.clone(),
                user_id: current_uid,
                author_name,
                code_anchors: extract_code_anchors(trimmed),
                diff_blocks: extract_diff_blocks(trimmed),
                attachments,
                text: trimmed.to_owned(),
                reply_count: 0,
                latest_reply_ts: None,
                reply_users: Vec::new(),
                reactions: Vec::new(),
                mentions_me: false,
                permalink: Some(format!(
                    "https://acme-eng.slack.com/archives/{}/p{}",
                    key.channel_id,
                    ts.replace('.', "")
                )),
            }
        } else {
            self.maybe_proactively_refresh_slack_oauth();
            let ws_host = self.workspace_host().map(str::to_owned);
            let res = slack_api::post_message(
                ws_host.as_deref(),
                &key.channel_id,
                trimmed,
                key.thread_ts.as_deref(),
                reply_broadcast,
                post_unfurl_links,
                &outbound_slack_attachments,
                &self.state.persisted.users,
                &current_uid,
                &team_url,
            );
            let res = match res {
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::post_message(
                        ws_host.as_deref(),
                        &key.channel_id,
                        trimmed,
                        key.thread_ts.as_deref(),
                        reply_broadcast,
                        post_unfurl_links,
                        &outbound_slack_attachments,
                        &self.state.persisted.users,
                        &current_uid,
                        &team_url,
                    )
                }
                other => other,
            };
            res.map_err(|e| {
                let msg = if e.is_auth_expired() {
                    "Slack session expired — click Re-sign In to reconnect.".to_owned()
                } else {
                    e.message()
                };
                self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::Write, e);
                self.push_sidebar_snapshot();
                Error::Failed(msg)
            })?
        };
        self.state
            .rate_limiter
            .record_success(crate::rate_limit::RateBucket::Write);

        // If the user dismissed all link previews in the composer, suppress all attachments;
        // otherwise keep/enrich only the non-dismissed URLs (up to 5).
        if !effective_unfurl {
            posted.attachments.clear();
        } else if !active_urls.is_empty() && !self.state.persisted.demo_mode {
            if !pre_enriched.is_empty() {
                posted.attachments = pre_enriched;
            } else if !dismissed_norm.is_empty() {
                posted.attachments.retain(|att| {
                    let norm = att
                        .url
                        .trim()
                        .replace("&amp;", "&")
                        .trim_end_matches('/')
                        .to_owned();
                    !dismissed_norm.contains(&norm)
                });
            }
            self.hydrate_message_thumbnails(std::slice::from_ref(&posted), 8, true);
            // Slack's server unfurls arbitrary external URLs asynchronously (~1-3s after post);
            // schedule a quick follow-up sync to pull in Slack's full unfurled card & thumbnail.
            self.state.pending_unfurl_key = Some(key_str.clone());
            let _ = host::schedule(TIMER_UNFURL_REFRESH, 3_000);
        }

        self.state.merge_messages(key, vec![posted.clone()]);
        // Also mirror broadcast replies into the parent channel timeline.
        if reply_broadcast && matches!(key.kind, ConversationKind::Thread) {
            let parent_key = self
                .state
                .persisted
                .conversations
                .get(&key.channel_id)
                .map(crate::model::Conversation::key)
                .unwrap_or_else(|| ConversationKey::channel(&key.channel_id, false));
            self.state.merge_messages(&parent_key, vec![posted]);
            if self.state.open_tabs.contains(&parent_key.as_key_string()) {
                self.push_tab_snapshot(&parent_key);
            }
        }
        self.state.persisted.drafts.remove(&key_str);
        let now = Self::now_epoch_sec();
        self.state.record_conversation_activity(&key_str, now);
        if matches!(key.kind, ConversationKind::Thread) {
            self.state.promote_thread(&key_str, now);
        }
        self.state.save();
        self.schedule_polls();
        self.push_tab_snapshot(key);
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        Ok(())
    }

    fn edit_message(&mut self, key: &ConversationKey, ts: &str, text: &str) -> Result<(), Error> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(Error::Invalid("Message text cannot be empty.".into()));
        }
        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_else(|| "U_ME".into());
        let team_url = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.clone())
            .unwrap_or_default();

        let remote_msg = if !self.state.persisted.demo_mode && self.state.is_authenticated() {
            self.maybe_proactively_refresh_slack_oauth();
            let ws_host = self.workspace_host().map(str::to_owned);
            let res = slack_api::update_message(
                ws_host.as_deref(),
                &key.channel_id,
                ts,
                trimmed,
                &self.state.persisted.users,
                &current_uid,
                &team_url,
            );
            let res = match res {
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::update_message(
                        ws_host.as_deref(),
                        &key.channel_id,
                        ts,
                        trimmed,
                        &self.state.persisted.users,
                        &current_uid,
                        &team_url,
                    )
                }
                other => other,
            };
            res.map_err(|e| {
                let msg = if e.is_auth_expired() {
                    "Slack session expired — click Re-sign In to reconnect.".to_owned()
                } else {
                    e.message()
                };
                self.handle_api_error(e);
                self.push_sidebar_snapshot();
                Error::Failed(msg)
            })?
        } else {
            None
        };

        let mut updated_keys: Vec<ConversationKey> = Vec::new();
        for (tab_key, msgs) in &mut self.state.persisted.messages {
            if let Some(existing) = msgs
                .iter_mut()
                .find(|m| m.channel_id == key.channel_id && m.ts == ts)
            {
                if let Some(ref fresh) = remote_msg {
                    existing.text = fresh.text.clone();
                    existing.code_anchors = fresh.code_anchors.clone();
                    existing.diff_blocks = fresh.diff_blocks.clone();
                    if !fresh.attachments.is_empty() {
                        existing.attachments = fresh.attachments.clone();
                    }
                } else {
                    existing.text = trimmed.to_owned();
                    existing.code_anchors = extract_code_anchors(trimmed);
                    existing.diff_blocks = extract_diff_blocks(trimmed);
                }
                if let Some(parsed) = ConversationKey::parse(tab_key) {
                    updated_keys.push(parsed);
                }
            }
        }
        if let Some(th) = self
            .state
            .persisted
            .threads
            .get_mut(&format!("th:{}:{ts}", key.channel_id))
        {
            th.root_preview = trimmed.chars().take(120).collect();
        }
        self.state.save();
        for uk in &updated_keys {
            if self.state.open_tabs.contains(&uk.as_key_string()) {
                self.push_tab_snapshot(uk);
            }
        }
        self.push_tab_snapshot(key);
        self.push_sidebar_snapshot();
        Ok(())
    }

    fn delete_message(&mut self, key: &ConversationKey, ts: &str) -> Result<(), Error> {
        if !self.state.persisted.demo_mode && self.state.is_authenticated() {
            self.maybe_proactively_refresh_slack_oauth();
            let ws_host = self.workspace_host().map(str::to_owned);
            let res = slack_api::delete_message(ws_host.as_deref(), &key.channel_id, ts);
            let res = match res {
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::delete_message(ws_host.as_deref(), &key.channel_id, ts)
                }
                other => other,
            };
            res.map_err(|e| {
                let msg = if e.is_auth_expired() {
                    "Slack session expired — click Re-sign In to reconnect.".to_owned()
                } else {
                    e.message()
                };
                self.handle_api_error(e);
                self.push_sidebar_snapshot();
                Error::Failed(msg)
            })?;
        }
        self.remove_message_from_cache(&key.channel_id, ts);
        self.state.save();
        self.push_tab_snapshot(key);
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        Ok(())
    }

    fn remove_message_from_cache(&mut self, channel_id: &str, ts: &str) -> bool {
        let mut changed = false;
        let mut affected_tabs: Vec<ConversationKey> = Vec::new();
        for (tab_key, msgs) in &mut self.state.persisted.messages {
            let before = msgs.len();
            msgs.retain(|m| !(m.channel_id == channel_id && m.ts == ts));
            if msgs.len() != before {
                changed = true;
                if let Some(parsed) = ConversationKey::parse(tab_key) {
                    affected_tabs.push(parsed);
                }
            }
        }
        let th_key = format!("th:{channel_id}:{ts}");
        if self.state.persisted.threads.remove(&th_key).is_some() {
            changed = true;
        }
        if changed {
            for ak in affected_tabs {
                if self.state.open_tabs.contains(&ak.as_key_string()) {
                    self.push_tab_snapshot(&ak);
                }
            }
        }
        changed
    }

    /// "Share Selection to Slack" (`editor.context` menu + shortcut) with local secret scanning & redaction.
    fn share_selection(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.state.ensure_loaded();
        let editor = ctx
            .editor()
            .ok_or_else(|| Error::Invalid("Focus an editor with code to share.".into()))?;
        let doc = editor.document()?;
        let selections = editor.selections()?;
        let path = editor.path();
        let lang = editor.language();
        let rel_path = ctx
            .project()
            .and_then(|p| p.root().ok())
            .and_then(|root| {
                path.strip_prefix(&root)
                    .map(|r| r.trim_start_matches('/').to_owned())
            })
            .unwrap_or_else(|| path.clone());

        let (snippet, line_start, line_end) = extract_selection_text(&doc.text, &selections);
        if snippet.trim().is_empty() {
            return Err(Error::Invalid(
                "Select code or place the caret on a non-empty line to share.".into(),
            ));
        }

        let final_snippet = if self.state.settings.redact_secrets_on_share {
            let report = scan_and_redact(&snippet);
            if report.has_secrets() {
                let kinds: Vec<&str> = report.findings.iter().map(|f| f.kind).collect();
                let confirm_body = format!(
                    "Detected {} potential secret(s) in your selection ({}).\n\nClick OK to share with secrets redacted, or Cancel to abort.",
                    report.findings.len(),
                    kinds.join(", ")
                );
                if !host::confirm("Potential secrets detected", &confirm_body)? {
                    return Ok(());
                }
                report.redacted_text
            } else {
                snippet
            }
        } else {
            snippet
        };

        let target_key = self.pick_conversation_key("Share selection to Slack")?;
        let Some(key) = target_key else { return Ok(()) };

        let line_ref = if line_start == line_end {
            format!("{rel_path}:{line_start}")
        } else {
            format!("{rel_path}:{line_start}-{line_end}")
        };
        let formatted = format!("`{line_ref}`\n```{lang}\n{final_snippet}\n```");

        // Pre-fill draft & open the target tab so the user can add context and press Enter.
        let key_str = key.as_key_string();
        let existing = self
            .state
            .persisted
            .drafts
            .get(&key_str)
            .map(|d| d.text.clone())
            .unwrap_or_default();
        let combined = if existing.trim().is_empty() {
            formatted
        } else {
            format!("{existing}\n\n{formatted}")
        };
        self.state.persisted.drafts.insert(
            key_str,
            DraftEntry {
                text: combined,
                from_agent: false,
                reply_broadcast: false,
            },
        );
        self.state.save();
        self.open_conversation_tab(&key, true, false, ctx)?;
        Ok(())
    }

    fn attach_active_selection(&self, key: &ConversationKey, ctx: &Invocation) {
        let Some(editor) = ctx.editor() else {
            let _ = host::post_tab_message(
                key.tab_id(),
                &key.as_key_string(),
                &serde_json::to_string(&TabOutbound::Error {
                    message: "Focus a code editor to attach a @file:line reference.".into(),
                })
                .unwrap_or_default(),
            );
            return;
        };
        let path = editor.path();
        let rel_path = ctx
            .project()
            .and_then(|p| p.root().ok())
            .and_then(|root| {
                path.strip_prefix(&root)
                    .map(|r| r.trim_start_matches('/').to_owned())
            })
            .unwrap_or(path);
        let lang = editor.language();
        let snippet = match (editor.document(), editor.selections()) {
            (Ok(doc), Ok(sels)) => {
                let (body, start, end) = extract_selection_text(&doc.text, &sels);
                let safe = if self.state.settings.redact_secrets_on_share {
                    scan_and_redact(&body).redacted_text
                } else {
                    body
                };
                if safe.trim().is_empty() {
                    format!("`{rel_path}:{start}`")
                } else {
                    let loc = if start == end {
                        format!("{rel_path}:{start}")
                    } else {
                        format!("{rel_path}:{start}-{end}")
                    };
                    format!("`{loc}`\n```{lang}\n{safe}\n```")
                }
            }
            _ => format!("`{rel_path}`"),
        };
        if let Ok(json) = serde_json::to_string(&TabOutbound::SelectionAttached { snippet }) {
            let _ = host::post_tab_message(key.tab_id(), &key.as_key_string(), &json);
        }
    }

    fn pick_conversation_key(&self, title: &str) -> Result<Option<ConversationKey>, Error> {
        let snap = self.state.sidebar_snapshot();
        let mut items = Vec::new();
        for c in &snap.channels {
            items.push(PickItem {
                key: c.key().as_key_string(),
                label: c.tab_title(),
                description: c.topic.clone().or_else(|| Some("Channel".into())),
            });
        }
        for th in &snap.threads {
            items.push(PickItem {
                key: th.key().as_key_string(),
                label: th.tab_title(),
                description: Some(format!("Thread · {} replies", th.reply_count)),
            });
        }
        for dm in &snap.dms {
            items.push(PickItem {
                key: dm.key().as_key_string(),
                label: dm.tab_title(),
                description: Some(if dm.online {
                    "DM · Online".into()
                } else {
                    "DM".into()
                }),
            });
        }
        if items.is_empty() {
            host::notify(
                NotificationLevel::Info,
                "Slack",
                "No conversations loaded yet. Open the Slack sidebar to sign in or load the demo workspace.",
            );
            return Ok(None);
        }
        let chosen = host::pick(title, &items)?;
        Ok(chosen.and_then(|k| ConversationKey::parse(&k)))
    }

    /// Guided zero-admin sign-in for Enterprise Grid (`xoxc-` + `d` cookie) or OAuth tokens (`xoxp-` / `xoxb-`).
    fn sign_in_session(&mut self) -> Result<(), Error> {
        let Some(raw_token) = host::input(
            "Paste Slack token (xoxc-... from browser/desktop, or xoxp-/xoxb-)",
            None,
        )?
        else {
            return Ok(());
        };
        let token = raw_token.trim().trim_matches('"').trim_matches('\'');
        if token.is_empty()
            || !(token.starts_with("xoxc-")
                || token.starts_with("xoxp-")
                || token.starts_with("xoxb-")
                || token.starts_with("xoxe."))
        {
            return Err(Error::Invalid(
                "Expected a Slack token starting with xoxc-, xoxp-, xoxb-, or xoxe.".into(),
            ));
        }

        if token.starts_with("xoxc-") {
            let Some(raw_cookie) = host::input(
                "Paste Slack 'd' session cookie (xoxd-... from Application › Cookies)",
                None,
            )?
            else {
                return Ok(());
            };
            let normalized = slack_api::normalize_cookie_d(&raw_cookie);
            if !normalized.starts_with("xoxd-") {
                return Err(Error::Invalid(
                    "Expected Slack 'd' cookie starting with xoxd-.".into(),
                ));
            }
            host::secret_set(SECRET_COOKIE_D, &normalized)?;
        } else {
            let _ = host::secret_delete(SECRET_COOKIE_D);
        }

        host::secret_set(SECRET_USER_TOKEN, token)?;
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.persisted.slack_token_expires_at = None;
        self.state.persisted.demo_mode = false;
        self.state.persisted.conversations.clear();
        self.state.persisted.threads.clear();
        self.state.persisted.messages.clear();
        self.state.persisted.users.clear();

        match self.sync_workspace() {
            Ok(()) => {
                if let Some(ws) = &self.state.persisted.workspace {
                    host::notify(
                        NotificationLevel::Info,
                        "Slack Connected",
                        &format!("Signed in to {} as @{}.", ws.team_name, ws.user_name),
                    );
                }
            }
            Err(err) => {
                let msg = err.message();
                self.handle_api_error(err);
                self.push_sidebar_snapshot();
                return Err(Error::Failed(msg));
            }
        }
        self.state.socket_manually_disconnected = false;
        self.state.socket_reconnect_attempts = 0;
        self.push_all_open_tab_snapshots();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        self.maybe_auto_connect_realtime(None);
        self.schedule_polls();
        Ok(())
    }

    fn sign_out(&mut self) {
        self.disconnect_socket_mode();
        self.disconnect_desktop_push();
        let _ = host::secret_delete(SECRET_USER_TOKEN);
        let _ = host::secret_delete(SECRET_DESKTOP_TOKEN);
        let _ = host::secret_delete(SECRET_DESKTOP_ORG_TOKEN);
        let _ = host::secret_delete(SECRET_REFRESH_TOKEN);
        let _ = host::secret_delete(SECRET_COOKIE_D);
        slack_api::set_desktop_api_preferred(false);
        self.state.desktop_org_token_checked = false;
        self.state.desktop_push_paused_reason = None;
        self.state.desktop_push_manually_disconnected = false;
        self.state.auth_expired = false;
        self.state.persisted.slack_token_expires_at = None;
        self.state.persisted.demo_mode = false;
        self.state.persisted.workspace = None;
        self.state.persisted.conversations.clear();
        self.state.persisted.threads.clear();
        self.state.persisted.messages.clear();
        self.state.persisted.users.clear();
        self.state.persisted.sections.clear();
        self.state.persisted.sections_source = None;
        self.state.avatar_cache.clear();
        self.state.avatar_cache_dirty = true;
        self.state.save_avatar_cache();
        self.state.file_contents.clear();
        self.state.custom_emoji_urls.clear();
        self.state.custom_emoji_data_urls.clear();
        self.state.custom_emojis_fetched = false;
        self.state.history_has_more.clear();
        self.state.last_search_inbox_ts = None;
        self.state.persisted.search_team_id = None;
        self.state.last_search_channels_ts = None;
        self.state.search_seen_keys.clear();
        self.state.search_missing_scope = false;
        self.state.search_poll_tick = 0;
        self.state.rate_limiter.clear();
        self.state.last_activity_sec.clear();
        self.state.promoted_threads.clear();
        self.state.clear_enrichment_state();
        self.state.files_loaded_page = 0;
        self.state.files_has_more = false;
        self.state.files_exhausted = false;
        self.state.last_favorites_sync_sec = 0;
        self.state.visible_file_tabs.clear();
        self.state.subscribed_canvas_files.clear();
        self.state.pending_canvas_sync_ids.clear();
        host::cancel_schedule(TIMER_ENRICH_DRAIN);
        host::cancel_schedule(TIMER_CANVAS_LIVE_SYNC);
        host::cancel_schedule(TIMER_CANVAS_POLL);
        host::cancel_schedule(TIMER_FAVORITES_SYNC);
        self.state.save_emoji_cache();
        self.state.save_file_cache();
        self.state.sync_mode = SyncMode::Disconnected;
        self.state.last_error = None;
        self.state.save();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
    }

    fn sign_in_oauth(&mut self, workspace_override: Option<String>) -> Result<(), Error> {
        self.sign_in_oauth_with_pkce(workspace_override, PkceChallenge::generate())
    }

    pub fn sign_in_oauth_with_pkce(
        &mut self,
        workspace_override: Option<String>,
        pkce: PkceChallenge,
    ) -> Result<(), Error> {
        self.sign_in_oauth_with_extra_scopes(workspace_override, &[], pkce)
    }

    pub fn sign_in_oauth_with_extra_scopes(
        &mut self,
        workspace_override: Option<String>,
        extra_scopes: &[&str],
        pkce: PkceChallenge,
    ) -> Result<(), Error> {
        self.state.reload_settings();

        if let Some(raw_host) = workspace_override {
            let normalized = slack_api::normalize_workspace_host(&raw_host);
            self.state.persisted.preferred_workspace_host = normalized;
            self.state.save();
        }

        let client_id = if !self.state.settings.oauth_client_id.is_empty() {
            self.state.settings.oauth_client_id.clone()
        } else {
            let Some(entered) = host::input(
                "Enter your Slack OAuth Client ID (save permanently in Settings › Plugins › Slack)",
                None,
            )?
            else {
                return Ok(());
            };
            let trimmed = entered.trim().to_owned();
            if trimmed.is_empty() {
                let _ = host::open_settings(None);
                return Ok(());
            }
            trimmed
        };

        let port = if self.state.settings.oauth_redirect_proxy_url.is_empty() {
            self.state.settings.oauth_loopback_port
        } else {
            0
        };
        let loopback = host::begin_loopback_port("oauth/callback", port)?;
        let loopback_uri = loopback.redirect_uri();
        let redirect_uri = if self.state.settings.oauth_redirect_proxy_url.is_empty() {
            loopback_uri.clone()
        } else {
            self.state.settings.oauth_redirect_proxy_url.clone()
        };

        // Slack's OAuth authorization endpoint is always `https://slack.com/...` — Enterprise Grid
        // subdomains (`*.enterprise.slack.com/oauth/...`) render the generic web login page and
        // drop OAuth query parameters instead of redirecting back to `redirect_uri`.
        let flow = self.state.settings.oauth_flow;
        let auth_url = match flow {
            OAuthFlow::Pkce => {
                let mut scopes = String::from(
                    "channels:read channels:history groups:read groups:history im:read im:history mpim:read mpim:history chat:write reactions:read reactions:write search:read.public search:read.private search:read.im search:read.mpim search:read.files users:read emoji:read",
                );
                for extra in extra_scopes {
                    if !scopes.split_whitespace().any(|s| s == *extra) {
                        scopes.push(' ');
                        scopes.push_str(extra);
                    }
                }
                format!(
                    "https://slack.com/oauth/v2_user/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
                    slack_api::url_encode(&client_id),
                    slack_api::url_encode(&redirect_uri),
                    slack_api::url_encode(&scopes),
                    slack_api::url_encode(&pkce.state),
                    slack_api::url_encode(&pkce.challenge),
                )
            }
            OAuthFlow::Classic => {
                let mut scopes = String::from(
                    "channels:read,channels:history,groups:read,groups:history,im:read,im:history,mpim:read,mpim:history,chat:write,reactions:read,reactions:write,users:read,search:read,emoji:read",
                );
                for extra in extra_scopes {
                    if !scopes.split(',').any(|s| s == *extra) {
                        scopes.push(',');
                        scopes.push_str(extra);
                    }
                }
                format!(
                    "https://slack.com/oauth/v2/authorize?client_id={}&user_scope={}&redirect_uri={}&state={}",
                    slack_api::url_encode(&client_id),
                    slack_api::url_encode(&scopes),
                    slack_api::url_encode(&redirect_uri),
                    slack_api::url_encode(&pkce.state),
                )
            }
        };

        self.state.signing_in = true;
        self.state.last_error = None;
        self.push_sidebar_snapshot();

        if let Err(err) = host::open_url(&auth_url) {
            self.state.signing_in = false;
            self.push_sidebar_snapshot();
            return Err(err);
        }

        let wait_result = loopback.wait(180_000);
        self.state.signing_in = false;

        let Some(query) = wait_result? else {
            self.state.last_error =
                Some("Slack sign-in timed out — click Sign In with Slack to try again.".into());
            self.push_sidebar_snapshot();
            return Err(Error::Failed("OAuth sign-in timed out.".into()));
        };

        if let Some(err_code) = parse_query_param(&query, "error") {
            let msg = format!("Slack sign-in cancelled or denied ({err_code}).");
            self.state.last_error = Some(msg.clone());
            self.push_sidebar_snapshot();
            return Err(Error::Failed(msg));
        }

        let code = parse_query_param(&query, "code").ok_or_else(|| {
            let msg = "OAuth callback did not contain an authorization code.".to_owned();
            self.state.last_error = Some(msg.clone());
            self.push_sidebar_snapshot();
            Error::Failed(msg)
        })?;
        let returned_state = parse_query_param(&query, "state").unwrap_or_default();
        if returned_state != pkce.state {
            let msg = "OAuth state mismatch; aborted for safety.".to_owned();
            self.state.last_error = Some(msg.clone());
            self.push_sidebar_snapshot();
            return Err(Error::Failed(msg));
        }

        let task = host::begin_task("Signing in to Slack…", false);
        task.report(0, None, Some("Exchanging OAuth authorization code"));
        let token = match flow {
            OAuthFlow::Pkce => slack_api::exchange_oauth_pkce_code(
                &client_id,
                &code,
                &redirect_uri,
                &pkce.verifier,
            ),
            OAuthFlow::Classic => slack_api::exchange_oauth_code(&client_id, &code, &redirect_uri),
        }
        .map_err(|e| {
            let msg = e.message();
            self.state.last_error = Some(msg.clone());
            self.push_sidebar_snapshot();
            Error::Failed(msg)
        })?;

        if !host::secret_is_set(SECRET_DESKTOP_TOKEN) {
            let _ = host::secret_delete(SECRET_COOKIE_D);
        }
        host::secret_set(SECRET_USER_TOKEN, &token.access_token)?;
        if let Some(refresh) = &token.refresh_token {
            let _ = host::secret_set(SECRET_REFRESH_TOKEN, refresh);
        } else {
            let _ = host::secret_delete(SECRET_REFRESH_TOKEN);
        }
        self.record_slack_token_expiry(token.expires_in);
        self.state.auth_expired = false;
        self.state.last_error = None;
        self.state.persisted.demo_mode = false;
        self.state.persisted.conversations.clear();
        self.state.persisted.threads.clear();
        self.state.persisted.messages.clear();
        self.state.persisted.users.clear();

        task.report(50, Some(100), Some("Loading channels and direct messages"));
        if let Err(err) = self.sync_workspace() {
            self.handle_api_error(err);
        } else if let Some(ws) = &self.state.persisted.workspace {
            host::notify(
                NotificationLevel::Info,
                "Slack Connected",
                &format!("Signed in to {} as @{}.", ws.team_name, ws.user_name),
            );
        }
        let _ = host::reveal_view(SIDEBAR_VIEW_ID);
        self.state.socket_manually_disconnected = false;
        self.state.socket_reconnect_attempts = 0;
        self.push_all_open_tab_snapshots();
        self.push_sidebar_snapshot();
        self.refresh_chrome();
        self.maybe_auto_connect_realtime(None);
        self.schedule_polls();
        Ok(())
    }

    fn open_code_anchor(
        &self,
        raw_path: &str,
        line_1_based: u32,
        col_1_based: Option<u32>,
        ctx: &Invocation,
    ) {
        let line0 = line_1_based.saturating_sub(1);
        let col0 = col_1_based.unwrap_or(1).saturating_sub(1);
        // Try exact path first, then resolve filename match inside the active project via `find_files`.
        if host::open_location(raw_path, line0, col0).is_ok() {
            return;
        }
        if let Some(project) = ctx.project() {
            let file_name = raw_path.rsplit(['/', '\\']).next().unwrap_or(raw_path);
            let glob = format!("**/{file_name}");
            if let Ok(matches) = project.find_files(&glob, 10)
                && let Some(best) = matches
                    .iter()
                    .find(|p| p.ends_with(raw_path))
                    .or_else(|| matches.first())
            {
                let _ = host::open_location(best, line0, col0);
                return;
            }
        }
        host::notify(
            NotificationLevel::Warning,
            "Slack",
            &format!("Could not locate `{raw_path}` in the current project."),
        );
    }

    pub fn search_cached_messages(&self, query: &str, limit: usize) -> Vec<Message> {
        let needle = query.to_ascii_lowercase();
        let mut out = Vec::new();
        for msgs in self.state.persisted.messages.values() {
            for m in msgs.iter().rev() {
                if m.text.to_ascii_lowercase().contains(&needle)
                    || m.author_name.to_ascii_lowercase().contains(&needle)
                {
                    out.push(m.clone());
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    fn handle_sidebar_command(
        &mut self,
        cmd: SidebarCommand,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        match cmd {
            SidebarCommand::Ready => {
                self.state.ensure_media_caches_loaded();
                if self.state.is_authenticated() && !self.state.persisted.demo_mode {
                    let roots = self.effective_leveldb_roots();
                    let refs: Vec<&str> = roots.iter().map(String::as_str).collect();
                    self.state.desktop_token_auto_detected =
                        !desktop_session::scan_leveldb_roots(&refs).teams.is_empty();
                }
                self.maybe_auto_connect_realtime(ctx.project());
                self.push_sidebar_snapshot();
                self.refresh_chrome();
                self.schedule_polls();
            }
            SidebarCommand::Refresh => {
                let was_expired = self.state.auth_expired;
                if let Err(err) = self.sync_workspace() {
                    let is_exp = err.is_auth_expired();
                    self.handle_api_error(err);
                    if was_expired && is_exp {
                        self.notify_auth_expired();
                    }
                } else {
                    self.push_all_open_tab_snapshots();
                    self.schedule_polls();
                }
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::SyncSections => {
                if let Err(err) = self.sync_slack_sections(true) {
                    self.state.last_error = Some(err);
                } else {
                    self.state.last_error = None;
                }
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::LoadDemo => {
                self.state.load_demo_workspace();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::ExitDemo => {
                self.state.persisted.demo_mode = false;
                self.state.persisted.conversations.clear();
                self.state.persisted.threads.clear();
                self.state.persisted.messages.clear();
                self.state.persisted.workspace = None;
                self.state.sync_mode = if host::secret_is_set(SECRET_USER_TOKEN) {
                    SyncMode::Polling
                } else {
                    SyncMode::Disconnected
                };
                self.state.save();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::OpenSettings => {
                let _ = host::open_settings(None);
            }
            SidebarCommand::OpenPermissions => {
                let _ = host::open_permissions();
            }
            SidebarCommand::StartSessionSignIn => {
                if let Err(err) = self.sign_in_session() {
                    self.state.last_error = Some(format!("{err:?}"));
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::StartOAuth { workspace_host } => {
                if let Err(err) = self.sign_in_oauth(workspace_host) {
                    self.state.last_error = Some(format!("{err:?}"));
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::SignOut => {
                self.sign_out();
            }
            SidebarCommand::ConnectSocket => {
                if let Err(err) = self.connect_socket_mode(ctx) {
                    self.state.last_error = Some(format!("{err:?}"));
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::DisconnectSocket => {
                self.disconnect_socket_mode();
            }
            SidebarCommand::AutoConnectDesktopPush => {
                if let Err(err) = self.auto_connect_desktop_push(ctx) {
                    host::notify(
                        NotificationLevel::Warning,
                        "Slack Instant Push",
                        &format!("{err}"),
                    );
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::CopyDesktopSyncCommand => {
                if host::copy_to_clipboard(desktop_session::MACOS_COOKIE_SYNC_COMMAND).is_ok() {
                    host::notify(
                        NotificationLevel::Info,
                        "Slack Desktop Sync Command Copied",
                        "Run the copied command in Terminal, then click 'Connect from Clipboard' in the Slack sidebar.",
                    );
                }
            }
            SidebarCommand::ConnectDesktopPushFromClipboard => {
                if let Err(err) = self.connect_desktop_push_from_clipboard(ctx) {
                    host::notify(
                        NotificationLevel::Warning,
                        "Slack Desktop Push",
                        &format!("{err:?}"),
                    );
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::ConnectDesktopPush {
                cookie_d,
                token_xoxc,
            } => {
                if let Err(err) = self.configure_and_connect_desktop_push(
                    cookie_d.as_deref(),
                    token_xoxc.as_deref(),
                    ctx,
                ) {
                    host::notify(
                        NotificationLevel::Warning,
                        "Slack Desktop Push",
                        &format!("{err:?}"),
                    );
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::DisconnectDesktopPush => {
                self.disconnect_desktop_push();
            }
            SidebarCommand::ReconcileDesktopCounts => {
                if let Err(err) = self.reconcile_client_counts()
                    && err.is_auth_expired()
                {
                    self.disconnect_desktop_push_inner(false);
                    let _ = self.connect_desktop_push_with_project(ctx.project(), false);
                }
                self.push_sidebar_snapshot();
            }
            SidebarCommand::DismissDesktopPushPaused => {
                self.state.desktop_push_paused_reason = None;
                self.push_sidebar_snapshot();
            }
            SidebarCommand::ToggleDnd => {
                self.state.persisted.dnd_enabled = !self.state.persisted.dnd_enabled;
                self.state.save();
                self.refresh_all_open_tab_badges();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::MarkAllRead => {
                self.state.mark_all_read();
                self.state.save();
                self.refresh_all_open_tab_badges();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::OpenConversation { key, focus, split } => {
                if let Some(parsed) = ConversationKey::parse(&key) {
                    self.open_conversation_tab(&parsed, focus, split, ctx)?;
                }
            }
            SidebarCommand::TogglePin { key } => {
                if !self.state.persisted.pinned_keys.remove(&key) {
                    self.state.persisted.pinned_keys.insert(key.clone());
                }
                self.state.apply_repo_channel_flags();
                self.state.save();
                if let Some(parsed) = ConversationKey::parse(&key)
                    && self.state.open_tabs.contains(&key)
                {
                    self.push_tab_snapshot(&parsed);
                }
                self.push_sidebar_snapshot();
            }
            SidebarCommand::ToggleMute { key } => {
                if !self.state.persisted.muted_keys.remove(&key) {
                    self.state.persisted.muted_keys.insert(key.clone());
                }
                self.state.apply_repo_channel_flags();
                self.state.save();
                if let Some(parsed) = ConversationKey::parse(&key) {
                    self.update_open_tab_badge(&parsed);
                    if self.state.open_tabs.contains(&key) {
                        self.push_tab_snapshot(&parsed);
                    }
                }
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::MarkRead { key } => {
                if let Some(parsed) = ConversationKey::parse(&key) {
                    self.mark_conversation_read(&parsed);
                    self.push_sidebar_snapshot();
                    self.refresh_chrome();
                }
            }
            SidebarCommand::ToggleSectionCollapse { section_id } => {
                self.state.toggle_section_collapse(&section_id);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::SetSectionFilter { section_id, filter } => {
                self.state.set_section_filter(&section_id, filter);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::SetSectionSort { section_id, sort } => {
                self.state.set_section_sort(&section_id, sort);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::MarkSectionRead { section_id } => {
                let keys = self.state.keys_in_section(&section_id);
                for key in keys {
                    self.mark_conversation_read(&key);
                }
                self.state.save();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::MuteSection { section_id, mute } => {
                let keys = self.state.keys_in_section(&section_id);
                for key in keys {
                    let ks = key.as_key_string();
                    if mute {
                        self.state.persisted.muted_keys.insert(ks);
                    } else {
                        self.state.persisted.muted_keys.remove(&ks);
                    }
                    self.update_open_tab_badge(&key);
                }
                self.state.apply_repo_channel_flags();
                self.state.save();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            SidebarCommand::CreateSection { name } => {
                if self.state.create_section(&name).is_some() {
                    self.state.save();
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::RenameSection { section_id, name } => {
                self.state.rename_section(&section_id, &name);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::DeleteSection { section_id } => {
                self.state.delete_section(&section_id);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::MoveToSection {
                channel_id,
                section_id,
            } => {
                self.state.move_channel_to_section(&channel_id, &section_id);
                self.state.save();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::RefreshFiles => {
                self.sync_files();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::LoadMoreFiles => {
                self.load_more_files();
                self.push_sidebar_snapshot();
            }
            SidebarCommand::SearchFiles { query, filter } => {
                self.search_files_live(&query, &filter);
            }
            SidebarCommand::QueryFiles { params } => {
                self.query_files_live(params);
            }
            SidebarCommand::SearchFilterEntities { kind, query } => {
                self.search_filter_entities(&kind, &query);
            }
            SidebarCommand::OpenFile { file_id, split } => {
                self.open_file_tab(&file_id, None, true, split, ctx)?;
            }
            SidebarCommand::DownloadFile { file_id } => {
                let _ = self.download_slack_file(&file_id, None);
            }
            SidebarCommand::ToggleStarFile { file_id } => {
                self.toggle_and_sync_file_star(&file_id);
            }
            SidebarCommand::CreateCanvas { title } => {
                let clean = title.trim();
                if !clean.is_empty() {
                    self.create_and_open_canvas(clean, ctx)?;
                }
            }
            SidebarCommand::AuthorizeFilesScopes => {
                let extra = ["files:read", "canvases:read", "canvases:write"];
                if let Err(err) =
                    self.sign_in_oauth_with_extra_scopes(None, &extra, PkceChallenge::generate())
                {
                    self.state.last_error = Some(format!("{err:?}"));
                    self.push_sidebar_snapshot();
                } else {
                    self.sync_files();
                    self.push_sidebar_snapshot();
                }
            }
            SidebarCommand::OpenExternal { url } => {
                let _ = host::open_url(&url);
            }
        }
        Ok(())
    }

    fn handle_tab_command(
        &mut self,
        key: &ConversationKey,
        cmd: TabCommand,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        let key_str = key.as_key_string();
        match cmd {
            TabCommand::Ready => {
                self.state.ensure_media_caches_loaded();
                self.state.ensure_file_cache_loaded();
                self.state.open_tabs.insert(key_str.clone());
                // Cache-first: ALWAYS push the cached snapshot IMMEDIATELY so the tab renders
                // locally cached messages in <10ms instead of blocking on "Loading conversation…".
                self.push_tab_snapshot(key);
                // Consume any one-shot scroll target now that it has been delivered in the snapshot.
                self.state.pending_scroll_ts.remove(&key_str);

                if !self.state.persisted.demo_mode && self.state.is_authenticated() {
                    let mut updated = false;
                    let has_cache = self
                        .state
                        .persisted
                        .messages
                        .get(&key_str)
                        .is_some_and(|m| !m.is_empty());
                    let now = Self::now_epoch_sec();
                    let last_sync = self
                        .state
                        .last_conversation_sync_sec
                        .get(&key_str)
                        .copied()
                        .unwrap_or(0);

                    // Catch up incrementally (`oldest = latest_cached_ts`) on first open / restored tab
                    // or when stale (> 10s), fetching only messages newer than our local cache.
                    if !has_cache {
                        if self.sync_conversation_mode(key, 50, false).unwrap_or(false) {
                            updated = true;
                        }
                    } else if now.saturating_sub(last_sync) >= 10
                        && self.sync_conversation_mode(key, 50, true).unwrap_or(false)
                    {
                        updated = true;
                    }

                    // Hydrate any uncached `<@U...>` topic/message mentions and custom workspace
                    // emojis (`:ty:`, `:mai:`, etc.) — even when delta sync returned 0 new msgs.
                    let cached_msgs = self
                        .state
                        .persisted
                        .messages
                        .get(&key_str)
                        .cloned()
                        .unwrap_or_default();
                    if self.hydrate_conversation_topic_and_mentions(&key.channel_id, &cached_msgs) {
                        updated = true;
                    }
                    self.enqueue_canvas_previews_for_messages(key, &cached_msgs);
                    if !self.state.enrich_queue.is_empty() {
                        let _ = host::schedule(TIMER_ENRICH_DRAIN, ENRICH_DRAIN_INTERVAL_MS);
                    }

                    // Upgrade missing provider link previews at most once per conversation per session,
                    // AFTER cached messages are already displayed.
                    if self.state.preview_enriched_tabs.insert(key_str.clone())
                        && let Some(mut msgs) = self.state.persisted.messages.get(&key_str).cloned()
                    {
                        let has_upgradeable_provider = msgs.iter().rev().take(6).any(|m| {
                            let upgradeable = m.attachments.is_empty()
                                || m.attachments.iter().all(|a| {
                                    crate::state::is_stale_provider_placeholder(a)
                                        || a.auth_provider.is_some()
                                });
                            upgradeable
                                && link_preview::extract_urls(&m.text).iter().any(|u| {
                                    provider_auth::parse_github_url(u).is_some()
                                        || provider_auth::parse_datadog_url(u).is_some()
                                        || code_links::parse_permalink(u).is_some()
                                })
                        });
                        if has_upgradeable_provider {
                            let _task = host::begin_task("Updating link previews…", false);
                            self.enrich_history_link_previews(&mut msgs, 4);
                            self.hydrate_message_thumbnails(&msgs, 4, false);
                            if self.state.merge_messages(key, msgs) {
                                self.state.save();
                                updated = true;
                            }
                        }
                    }

                    if updated {
                        self.push_tab_snapshot(key);
                    }
                }
            }
            TabCommand::Refresh => {
                self.state.preview_enriched_tabs.remove(&key_str);
                if let Err(err) = self.sync_conversation_mode(key, 60, false) {
                    self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::History, err);
                } else {
                    self.schedule_polls();
                }
                self.push_tab_snapshot(key);
                self.push_sidebar_snapshot();
            }
            TabCommand::LoadOlderMessages { before_ts } => {
                if let Err(err) = self.load_older_messages(key, before_ts.as_deref(), 50) {
                    self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::History, err);
                }
                self.push_tab_snapshot(key);
            }
            TabCommand::SendMessage {
                text,
                reply_broadcast,
                unfurl_links,
                dismissed_urls,
            } => {
                if let Err(err) =
                    self.send_message(key, &text, reply_broadcast, unfurl_links, &dismissed_urls)
                {
                    let _ = host::post_tab_message(
                        key.tab_id(),
                        &key_str,
                        &serde_json::to_string(&TabOutbound::Error {
                            message: format!("{err:?}"),
                        })
                        .unwrap_or_default(),
                    );
                }
            }
            TabCommand::EditMessage { ts, text } => {
                if let Err(err) = self.edit_message(key, &ts, &text) {
                    let _ = host::post_tab_message(
                        key.tab_id(),
                        &key_str,
                        &serde_json::to_string(&TabOutbound::Error {
                            message: format!("{err:?}"),
                        })
                        .unwrap_or_default(),
                    );
                }
            }
            TabCommand::DeleteMessage { ts } => {
                if let Err(err) = self.delete_message(key, &ts) {
                    let _ = host::post_tab_message(
                        key.tab_id(),
                        &key_str,
                        &serde_json::to_string(&TabOutbound::Error {
                            message: format!("{err:?}"),
                        })
                        .unwrap_or_default(),
                    );
                }
            }
            TabCommand::SaveDraft {
                text,
                reply_broadcast,
            } => {
                if text.trim().is_empty() {
                    self.state.persisted.drafts.remove(&key_str);
                } else {
                    let from_agent = self
                        .state
                        .persisted
                        .drafts
                        .get(&key_str)
                        .is_some_and(|d| d.from_agent);
                    self.state.persisted.drafts.insert(
                        key_str,
                        DraftEntry {
                            text,
                            from_agent,
                            reply_broadcast,
                        },
                    );
                }
                self.state.save();
            }
            TabCommand::ClearAgentDraftFlag => {
                if let Some(draft) = self.state.persisted.drafts.get_mut(&key_str) {
                    draft.from_agent = false;
                    self.state.save();
                }
                self.push_tab_snapshot(key);
            }
            TabCommand::OpenThread {
                channel_id,
                thread_ts,
                split,
            } => {
                let th_key = ConversationKey::thread(channel_id, thread_ts);
                self.open_conversation_tab(&th_key, true, split, ctx)?;
            }
            TabCommand::OpenParentChannel {
                channel_id,
                message_ts,
            } => {
                self.open_parent_channel_at_message(&channel_id, message_ts.as_deref(), ctx)?;
            }
            TabCommand::ToggleReaction { ts, name, add } => {
                if !self.state.persisted.demo_mode && self.state.is_authenticated() {
                    if add {
                        self.hydrate_custom_emojis([name.clone()], 4);
                    }
                    let ws_host = self.workspace_host().map(str::to_owned);
                    if let Err(err) = slack_api::toggle_reaction(
                        ws_host.as_deref(),
                        &key.channel_id,
                        &ts,
                        &name,
                        add,
                    ) && err.is_auth_expired()
                    {
                        if self.try_refresh_slack_oauth() {
                            let _ = slack_api::toggle_reaction(
                                ws_host.as_deref(),
                                &key.channel_id,
                                &ts,
                                &name,
                                add,
                            );
                        } else {
                            self.handle_api_error(err);
                            self.push_sidebar_snapshot();
                            self.push_tab_snapshot(key);
                            return Ok(());
                        }
                    }
                }
                let my_uid = self
                    .state
                    .persisted
                    .workspace
                    .as_ref()
                    .map(|w| w.user_id.clone())
                    .filter(|s| !s.is_empty());
                if let Some(msgs) = self.state.persisted.messages.get_mut(&key_str)
                    && let Some(m) = msgs.iter_mut().find(|m| m.ts == ts)
                {
                    apply_reaction_locally(m, &name, add, true, my_uid.as_deref());
                }
                self.state.save();
                self.push_tab_snapshot(key);
            }
            TabCommand::ResolveReactionUsers { ts, name } => {
                self.resolve_reaction_users_for_message(key, &ts, &name);
            }
            TabCommand::OpenLocation { path, line, column } => {
                self.open_code_anchor(&path, line, column, ctx);
            }
            TabCommand::OpenDiff {
                title,
                file_name,
                left,
                right,
            } => {
                let diff = ContentDiff {
                    left,
                    right,
                    left_label: Some("Before".into()),
                    right_label: Some("Proposed".into()),
                    title: Some(title),
                };
                let _ = host::open_diff(&diff, file_name.as_deref());
            }
            TabCommand::AttachActiveSelection => {
                self.attach_active_selection(key, ctx);
            }
            TabCommand::LoadMentions => {
                self.load_channel_mentions(key);
                self.push_tab_snapshot(key);
            }
            TabCommand::FetchLinkPreview { url } => {
                self.resolve_and_emit_link_preview(key, &url);
            }
            TabCommand::LoadMessagePreview { ts, url } => {
                let _task = host::begin_task("Loading link thumbnail…", false);
                let maybe_preview = if code_links::parse_permalink(&url).is_some() {
                    self.resolve_slack_permalink_preview(&url)
                } else {
                    match self.fetch_provider_preview_for_url(&url) {
                        ProviderFetchResult::Preview(p) => Some(*p),
                        ProviderFetchResult::NotMatched => {
                            let (p, allowed) = link_preview::fetch_link_preview_metadata(&url);
                            self.record_preview_host_outcome(&url, allowed, true);
                            p
                        }
                    }
                };
                if let Some(mut preview) = maybe_preview
                    && let Some(msgs) = self.state.persisted.messages.get_mut(&key_str)
                    && let Some(msg) = msgs.iter_mut().find(|m| m.ts == ts)
                {
                    preview.url = url.clone();
                    if let Some(existing) = msg.attachments.iter_mut().find(|a| a.url == url) {
                        *existing = preview.clone();
                    } else {
                        msg.attachments.push(preview.clone());
                    }
                    let cloned = msg.clone();
                    self.hydrate_message_thumbnails(std::slice::from_ref(&cloned), 4, true);
                    self.state.cache_link_preview(preview);
                    self.state.save();
                    self.push_tab_snapshot(key);
                }
            }
            TabCommand::ConnectProvider {
                provider,
                url,
                message_ts,
            } => {
                self.start_provider_connect(key, &provider, &url, message_ts);
            }
            TabCommand::CancelProviderAuth { provider } => {
                if provider == "github" {
                    self.state.pending_github_auth = None;
                    host::cancel_schedule(TIMER_GITHUB_DEVICE_POLL);
                }
                self.emit_provider_auth(
                    key.tab_id(),
                    &key_str,
                    ProviderAuthState {
                        provider,
                        status: "cancelled".into(),
                        ..ProviderAuthState::default()
                    },
                );
            }
            TabCommand::DisconnectProvider { provider } => {
                self.disconnect_provider(&provider);
                self.emit_provider_auth(
                    key.tab_id(),
                    &key_str,
                    ProviderAuthState {
                        provider,
                        status: "disconnected".into(),
                        ..ProviderAuthState::default()
                    },
                );
            }
            TabCommand::CopyText { text } => {
                let _ = host::copy_to_clipboard(&text);
            }
            TabCommand::SetChatFontSize { font_size } => {
                match font_size {
                    Some(px) => {
                        self.state
                            .persisted
                            .tab_font_sizes
                            .insert(key_str.clone(), px.clamp(10, 24));
                    }
                    None => {
                        self.state.persisted.tab_font_sizes.remove(&key_str);
                    }
                }
                self.state.save();
                self.push_tab_snapshot(key);
            }
            TabCommand::TogglePin => {
                if !self.state.persisted.pinned_keys.remove(&key_str) {
                    self.state.persisted.pinned_keys.insert(key_str);
                }
                self.state.apply_repo_channel_flags();
                self.state.save();
                self.push_tab_snapshot(key);
                self.push_sidebar_snapshot();
            }
            TabCommand::ToggleMute => {
                if !self.state.persisted.muted_keys.remove(&key_str) {
                    self.state.persisted.muted_keys.insert(key_str);
                }
                self.state.apply_repo_channel_flags();
                self.state.save();
                self.update_open_tab_badge(key);
                self.push_tab_snapshot(key);
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            TabCommand::MarkRead => {
                self.mark_conversation_read(key);
                self.push_tab_snapshot(key);
                self.push_sidebar_snapshot();
                self.refresh_chrome();
            }
            TabCommand::ReauthorizeSlack => {
                let res = if !self.state.settings.oauth_client_id.is_empty()
                    && !Self::is_legacy_cookie_only_mode()
                {
                    self.sign_in_oauth(None)
                } else {
                    self.sign_in_session()
                };
                if let Err(err) = res {
                    self.state.last_error = Some(format!("{err:?}"));
                    self.push_tab_snapshot(key);
                    self.push_sidebar_snapshot();
                }
            }
            TabCommand::OpenFile {
                file_id,
                url,
                split,
            } => {
                let resolved_id = file_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| url.as_deref().and_then(slack_files::parse_slack_file_url));
                if let Some(fid) = resolved_id {
                    self.open_file_tab(&fid, url.as_deref(), true, split, ctx)?;
                } else if let Some(u) = url {
                    let _ = host::open_url(&u);
                }
            }
            TabCommand::DownloadFile { file_id, url } => {
                let resolved_id = file_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| url.as_deref().and_then(slack_files::parse_slack_file_url));
                if let Some(fid) = resolved_id {
                    let _ = self.download_slack_file(&fid, url.as_deref());
                } else if let Some(u) = url {
                    let _ = host::open_url(&u);
                }
            }
            TabCommand::OpenInSlack { url } => {
                if let Some(ref u) = url
                    && code_links::parse_permalink(u).is_some()
                {
                    self.open_slack_permalink(u, ctx)?;
                    return Ok(());
                }
                let target = url.or_else(|| {
                    self.state.persisted.workspace.as_ref().map(|w| {
                        format!(
                            "{}/archives/{}",
                            w.team_url.trim_end_matches('/'),
                            key.channel_id
                        )
                    })
                });
                if let Some(u) = target {
                    let _ = host::open_url(&u);
                }
            }
        }
        Ok(())
    }

    /// Resolves a Slack message or thread permalink (`https://*.slack.com/archives/<CH>/p<TS>`)
    /// into a native quoted-message `LinkPreview` using local cache first, falling back to a single
    /// authenticated `conversations.history` / `conversations.replies` lookup (never unauthenticated HTML!).
    pub fn resolve_slack_permalink_preview(&mut self, url: &str) -> Option<LinkPreview> {
        let parsed = code_links::parse_permalink(url)?;
        let ch_id = parsed.channel_id.clone();
        let target_ts = parsed.message_ts.clone();
        let explicit_thread_ts = parsed.thread_ts.clone();

        // 1. Cache-first lookup across thread, channel, and DM caches (0 HTTP!).
        let mut candidate_keys = Vec::new();
        if let Some(ref th) = explicit_thread_ts {
            candidate_keys.push(ConversationKey::thread(&ch_id, th).as_key_string());
        }
        candidate_keys.push(ConversationKey::thread(&ch_id, &target_ts).as_key_string());
        candidate_keys.push(ConversationKey::channel(&ch_id, false).as_key_string());
        candidate_keys.push(ConversationKey::dm(&ch_id, false).as_key_string());

        let mut target_msg: Option<Message> = None;
        for ck in &candidate_keys {
            if let Some(list) = self.state.persisted.messages.get(ck)
                && let Some(found) = list.iter().find(|m| m.ts == target_ts)
            {
                target_msg = Some(found.clone());
                break;
            }
        }

        // 2. Authenticated Slack API fallback (1 call) if not yet cached locally.
        if target_msg.is_none() && !self.state.persisted.demo_mode && self.state.is_authenticated()
        {
            let ws_host = self.workspace_host().map(str::to_owned);
            let current_uid = self
                .state
                .persisted
                .workspace
                .as_ref()
                .map(|w| w.user_id.clone())
                .unwrap_or_default();
            let team_url = self
                .state
                .persisted
                .workspace
                .as_ref()
                .map(|w| w.team_url.clone())
                .unwrap_or_else(|| "https://slack.com".into());

            if let Some(ref th_ts) = explicit_thread_ts
                && th_ts != &target_ts
            {
                if let Ok(replies) = slack_api::fetch_replies(
                    ws_host.as_deref(),
                    &ch_id,
                    th_ts,
                    30,
                    None,
                    &self.state.persisted.users,
                    &current_uid,
                    &team_url,
                ) {
                    target_msg = replies
                        .iter()
                        .find(|m| m.ts == target_ts)
                        .or_else(|| replies.first())
                        .cloned();
                }
            } else if let Ok(window) = slack_api::fetch_history_around_ts(
                ws_host.as_deref(),
                &ch_id,
                &target_ts,
                3,
                &self.state.persisted.users,
                &current_uid,
                &team_url,
            ) {
                target_msg = window.into_iter().find(|m| m.ts == target_ts);
            }
        }

        let mut msg = target_msg?;

        // Resolve author display name + avatar if missing.
        if msg.user_id != "unknown" && !msg.user_id.is_empty() {
            let needs_user = self
                .state
                .persisted
                .users
                .get(&msg.user_id)
                .is_none_or(|u| !u.profile_enriched);
            if needs_user && !self.state.persisted.demo_mode && self.state.is_authenticated() {
                let ws_host = self.workspace_host().map(str::to_owned);
                if let Ok(profile) = slack_api::fetch_user_info(ws_host.as_deref(), &msg.user_id) {
                    msg.author_name = profile.display_name.clone();
                    self.state
                        .persisted
                        .users
                        .insert(profile.id.clone(), profile);
                }
            } else if let Some(u) = self.state.persisted.users.get(&msg.user_id) {
                msg.author_name = u.display_name.clone();
            }
            self.hydrate_avatars(std::slice::from_ref(&msg.user_id), 1);
        }

        let channel_name = self
            .state
            .persisted
            .conversations
            .get(&ch_id)
            .map(crate::model::Conversation::tab_title)
            .unwrap_or_else(|| {
                if ch_id.starts_with('D') {
                    "Direct Message".into()
                } else {
                    format!("#{ch_id}")
                }
            });

        let th_key = ConversationKey::thread(&ch_id, &target_ts).as_key_string();
        let known_thread = self.state.persisted.threads.get(&th_key);
        let reply_count = msg
            .reply_count
            .max(known_thread.map(|t| t.reply_count).unwrap_or(0));
        let resolved_thread_ts = explicit_thread_ts
            .or_else(|| msg.thread_ts.clone())
            .or_else(|| (reply_count > 0 || known_thread.is_some()).then(|| target_ts.clone()));
        let is_thread = resolved_thread_ts.is_some() || reply_count > 0;
        let title = if ch_id.starts_with('D') {
            if is_thread {
                format!("Thread in {channel_name}")
            } else {
                format!("Message in {channel_name}")
            }
        } else if is_thread {
            format!("Thread in {channel_name}")
        } else {
            format!("Posted in {channel_name}")
        };

        let service_icon_url = self
            .state
            .persisted
            .users
            .get(&msg.user_id)
            .and_then(|u| u.avatar_url.clone());
        let service_icon_data_url = self.state.avatar_cache.get(&msg.user_id).cloned();

        let emoji_names = slack_files::extract_custom_emoji_names(&msg.text);
        if !emoji_names.is_empty() {
            self.hydrate_custom_emojis(emoji_names, 4);
        }

        Some(LinkPreview {
            url: url.to_owned(),
            title: Some(title),
            text: Some(msg.text),
            site_name: Some(channel_name.clone()),
            author_name: Some(msg.author_name),
            service_icon_url,
            service_icon_data_url,
            is_slack_quote: true,
            quote_channel_id: Some(ch_id),
            quote_channel_name: Some(channel_name),
            quote_message_ts: Some(target_ts),
            quote_thread_ts: resolved_thread_ts,
            quote_user_id: (!msg.user_id.is_empty() && msg.user_id != "unknown")
                .then_some(msg.user_id),
            quote_reply_count: (reply_count > 0).then_some(reply_count),
            ..LinkPreview::default()
        })
    }

    /// Opens a Slack message or thread permalink directly inside OpenIDEA:
    /// - Threads (explicit `?thread_ts=...`, cached replies, or known thread root) open in a Thread tab (`SplitRight`).
    /// - Single messages open their Channel/DM tab and scroll + highlight the exact target timestamp.
    pub fn open_slack_permalink(&mut self, url: &str, ctx: &Invocation) -> Result<(), Error> {
        let Some(parsed) = code_links::parse_permalink(url) else {
            let _ = host::open_url(url);
            return Ok(());
        };
        let th_key =
            ConversationKey::thread(&parsed.channel_id, &parsed.message_ts).as_key_string();
        let ch_key = ConversationKey::channel(&parsed.channel_id, false).as_key_string();
        let dm_key = ConversationKey::dm(&parsed.channel_id, false).as_key_string();
        let cached_msg = self
            .state
            .persisted
            .messages
            .get(&ch_key)
            .or_else(|| self.state.persisted.messages.get(&dm_key))
            .and_then(|list| list.iter().find(|m| m.ts == parsed.message_ts));
        let thread_root = parsed
            .thread_ts
            .or_else(|| cached_msg.and_then(|m| m.thread_ts.clone()))
            .or_else(|| {
                (self.state.persisted.threads.contains_key(&th_key)
                    || cached_msg.is_some_and(|m| m.reply_count > 0))
                .then(|| parsed.message_ts.clone())
            });

        if let Some(root_ts) = thread_root {
            let thread_key = ConversationKey::thread(&parsed.channel_id, root_ts);
            self.open_conversation_tab(&thread_key, true, true, ctx)
        } else {
            self.open_parent_channel_at_message(&parsed.channel_id, Some(&parsed.message_ts), ctx)
        }
    }

    fn emit_provider_auth(&self, tab_id: &str, key_str: &str, state: ProviderAuthState) {
        if let Ok(json) = serde_json::to_string(&TabOutbound::ProviderAuth {
            state: Box::new(state),
        }) {
            let _ = host::post_tab_message(tab_id, key_str, &json);
        }
    }

    fn fetch_provider_preview_for_url(&mut self, url: &str) -> ProviderFetchResult {
        let known_dashboards = self.state.known_datadog_dashboard_ids();
        let mut discovered_dash: Option<String> = None;
        let res = provider_auth::fetch_provider_preview_with_dashboards(
            url,
            &self.state.settings.datadog_site,
            self.state.persisted.datadog_oauth.as_ref(),
            &known_dashboards,
            &mut discovered_dash,
        );
        if let Some(dash_id) = discovered_dash {
            self.state.remember_datadog_dashboard(&dash_id);
        }
        if let ProviderFetchResult::Preview(ref p) = res
            && let (Some(img_key), Some(img_data)) = (&p.image_url, &p.image_data_url)
            && img_key.starts_with("datadog-chart://")
        {
            self.state
                .insert_thumb_data_url(img_key.clone(), img_data.clone());
        }
        res
    }

    fn resolve_and_emit_link_preview(&mut self, key: &ConversationKey, url: &str) {
        let key_str = key.as_key_string();
        // 1. Fast path: reuse an already-unfurled preview from cache or message history (0ms, zero prompts!).
        if let Some(cached) = self.state.find_cached_link_preview(url)
            && cached.auth_provider.is_none()
            && (cached.image_data_url.is_some()
                || cached.thumb_data_url.is_some()
                || (cached.image_url.is_none() && cached.thumb_url.is_none()))
        {
            if let Ok(json) = serde_json::to_string(&TabOutbound::LinkPreview {
                preview: Box::new(cached),
            }) {
                let _ = host::post_tab_message(key.tab_id(), &key_str, &json);
            }
            return;
        }

        // 2. Slack message/thread permalinks, specialized private-link providers (GitHub / Datadog), or OpenGraph.
        let _task = host::begin_task("Fetching link preview…", false);
        let mut preview = if code_links::parse_permalink(url).is_some() {
            match self.resolve_slack_permalink_preview(url) {
                Some(p) => p,
                None => {
                    if let Ok(json) = serde_json::to_string(&TabOutbound::LinkPreviewUnavailable {
                        url: url.to_owned(),
                    }) {
                        let _ = host::post_tab_message(key.tab_id(), &key_str, &json);
                    }
                    return;
                }
            }
        } else {
            match self.fetch_provider_preview_for_url(url) {
                ProviderFetchResult::Preview(mut p) => {
                    p.url = url.to_owned();
                    *p
                }
                ProviderFetchResult::NotMatched => {
                    let (maybe_preview, allowed) = link_preview::fetch_link_preview_metadata(url);
                    self.record_preview_host_outcome(url, allowed, true);
                    match maybe_preview {
                        Some(mut p) => {
                            p.url = url.to_owned();
                            p
                        }
                        None if allowed == Some(false) => {
                            let host_name = link_preview::host_of(url);
                            LinkPreview {
                                url: url.to_owned(),
                                site_name: host_name.clone(),
                                title: host_name.or_else(|| Some(url.to_owned())),
                                needs_permission: true,
                                ..LinkPreview::default()
                            }
                        }
                        None => {
                            if let Ok(json) =
                                serde_json::to_string(&TabOutbound::LinkPreviewUnavailable {
                                    url: url.to_owned(),
                                })
                            {
                                let _ = host::post_tab_message(key.tab_id(), &key_str, &json);
                            }
                            return;
                        }
                    }
                }
            }
        };

        // Persist any inline pre-rendered thumbnails (e.g. Datadog SVG charts) directly into thumb_cache.
        if let (Some(img_key), Some(img_data)) = (&preview.image_url, &preview.image_data_url)
            && img_key.starts_with("datadog-chart://")
        {
            self.state
                .insert_thumb_data_url(img_key.clone(), img_data.clone());
        }
        if let (Some(img_key), Some(img_data)) = (&preview.image_url, &preview.image_data_url)
            && img_key.starts_with("https://")
            && !self.state.thumb_cache.contains_key(img_key)
        {
            self.state
                .insert_thumb_data_url(img_key.clone(), img_data.clone());
        }
        for media_url in [
            preview.image_url.clone(),
            preview.thumb_url.clone(),
            preview.service_icon_url.clone(),
        ]
        .into_iter()
        .flatten()
        {
            if media_url.starts_with("datadog-chart://") {
                continue;
            }
            if !self.state.thumb_cache.contains_key(&media_url) {
                match link_preview::fetch_thumbnail_data_url(&media_url) {
                    Ok(data_url) => {
                        self.record_preview_host_outcome(&media_url, Some(true), true);
                        self.state.insert_thumb_data_url(media_url, data_url);
                    }
                    Err(err) if err.contains("Denied") => {
                        self.record_preview_host_outcome(&media_url, Some(false), true);
                        preview.needs_permission = true;
                    }
                    Err(_) => {}
                }
            }
        }
        self.state.cache_link_preview(preview.clone());
        self.state.save_thumb_cache();
        self.state.save();
        self.state.hydrate_preview_from_cache(&mut preview);
        if let Ok(json) = serde_json::to_string(&TabOutbound::LinkPreview {
            preview: Box::new(preview),
        }) {
            let _ = host::post_tab_message(key.tab_id(), &key_str, &json);
        }
    }

    fn start_provider_connect(
        &mut self,
        key: &ConversationKey,
        provider: &str,
        url: &str,
        message_ts: Option<String>,
    ) {
        let key_str = key.as_key_string();
        match provider {
            "github" => {
                let client_id = self.state.settings.github_oauth_client_id.clone();
                let _task = host::begin_task("Starting GitHub browser sign-in…", false);
                match provider_auth::begin_github_device_flow(&client_id) {
                    Ok(flow) => {
                        let _ = host::copy_to_clipboard(&flow.user_code);
                        let _ = host::open_url(&flow.verification_uri);
                        let polls = (flow.expires_in_sec / flow.interval_sec.max(5)).clamp(12, 180);
                        let user_code = flow.user_code.clone();
                        let verification_uri = flow.verification_uri.clone();
                        let interval_ms = flow.interval_sec.max(5) * 1000;
                        self.state.pending_github_auth = Some(PendingGitHubAuth {
                            client_id,
                            device_code: flow.device_code,
                            user_code: flow.user_code,
                            verification_uri: flow.verification_uri,
                            interval_sec: flow.interval_sec.max(5),
                            polls_remaining: polls,
                            tab_id: key.tab_id().to_owned(),
                            tab_key: key_str.clone(),
                            url: url.to_owned(),
                            message_ts,
                        });
                        let _ = host::schedule(TIMER_GITHUB_DEVICE_POLL, interval_ms);
                        self.emit_provider_auth(
                            key.tab_id(),
                            &key_str,
                            ProviderAuthState {
                                provider: "github".into(),
                                status: "pending".into(),
                                url: Some(url.to_owned()),
                                user_code: Some(user_code),
                                verification_uri: Some(verification_uri),
                                message: Some(
                                    "Code copied to clipboard — paste it in your browser to authorize."
                                        .into(),
                                ),
                            },
                        );
                    }
                    Err(err) => {
                        self.emit_provider_auth(
                            key.tab_id(),
                            &key_str,
                            ProviderAuthState {
                                provider: "github".into(),
                                status: "error".into(),
                                url: Some(url.to_owned()),
                                message: Some(err),
                                ..ProviderAuthState::default()
                            },
                        );
                    }
                }
            }
            "datadog" => {
                self.start_datadog_oauth(key, url, message_ts);
            }
            _ => {}
        }
    }

    fn start_datadog_oauth(
        &mut self,
        key: &ConversationKey,
        url: &str,
        message_ts: Option<String>,
    ) {
        let pkce = crate::pkce::PkceChallenge::generate();
        self.start_datadog_oauth_with_pkce(key, url, message_ts, pkce);
    }

    pub fn start_datadog_oauth_with_pkce(
        &mut self,
        key: &ConversationKey,
        url: &str,
        message_ts: Option<String>,
        pkce: crate::pkce::PkceChallenge,
    ) {
        let key_str = key.as_key_string();
        let emit_err = |this: &Self, msg: String| {
            this.emit_provider_auth(
                key.tab_id(),
                &key_str,
                ProviderAuthState {
                    provider: "datadog".into(),
                    status: "error".into(),
                    url: Some(url.to_owned()),
                    message: Some(msg),
                    ..ProviderAuthState::default()
                },
            );
        };

        self.emit_provider_auth(
            key.tab_id(),
            &key_str,
            ProviderAuthState {
                provider: "datadog".into(),
                status: "pending".into(),
                url: Some(url.to_owned()),
                message: Some("Preparing Datadog OAuth 2.1 browser authorization…".into()),
                ..ProviderAuthState::default()
            },
        );

        let task = host::begin_task("Connecting Datadog via browser…", true);
        let url_host = link_preview::host_of(url);
        let site = provider_auth::resolve_datadog_site(
            url_host.as_deref().unwrap_or("datadoghq.com"),
            &self.state.settings.datadog_site,
        );
        let disc = provider_auth::discover_datadog_oauth(&site);

        let loopback = match host::begin_loopback("oauth/callback") {
            Ok(lb) => lb,
            Err(err) => {
                emit_err(
                    self,
                    format!("Could not start local OAuth callback: {err:?}"),
                );
                return;
            }
        };
        let redirect_uri = loopback.redirect_uri();
        let client_id = match provider_auth::register_datadog_oauth_client(
            &disc.registration_endpoint,
            &redirect_uri,
            &disc.scope,
        ) {
            Ok(cid) => cid,
            Err(err) => {
                emit_err(self, err);
                return;
            }
        };

        // Prefer the pasted URL's org subdomain (e.g. `msi.datadoghq.com/oauth2/v1/authorize`)
        // so the user's existing browser SSO session goes straight to the one-click Authorize screen.
        let auth_base = match url_host.as_deref() {
            Some(h) if provider_auth::is_datadog_host(h) && !h.starts_with("api.") => {
                format!("https://{h}/oauth2/v1/authorize")
            }
            _ => disc.authorization_endpoint.clone(),
        };
        let auth_url = format!(
            "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&resource={}",
            auth_base,
            slack_api::url_encode(&client_id),
            slack_api::url_encode(&redirect_uri),
            slack_api::url_encode(&disc.scope),
            slack_api::url_encode(&pkce.state),
            slack_api::url_encode(&pkce.challenge),
            slack_api::url_encode(&disc.mcp_endpoint),
        );

        self.emit_provider_auth(
            key.tab_id(),
            &key_str,
            ProviderAuthState {
                provider: "datadog".into(),
                status: "pending".into(),
                url: Some(url.to_owned()),
                verification_uri: Some(auth_url.clone()),
                message: Some(
                    "Opened Datadog in your browser — click Authorize to connect (no API keys needed)."
                        .into(),
                ),
                ..ProviderAuthState::default()
            },
        );

        if let Err(err) = host::open_url(&auth_url) {
            emit_err(self, format!("Failed to open Datadog in browser: {err:?}"));
            return;
        }

        task.report(
            30,
            Some(100),
            Some("Waiting for Datadog browser authorization…"),
        );
        let query = match loopback.wait(180_000) {
            Ok(Some(q)) => q,
            Ok(None) => {
                emit_err(
                    self,
                    "Datadog browser sign-in timed out — click Connect Datadog to try again."
                        .into(),
                );
                return;
            }
            Err(Error::Cancelled) => {
                self.emit_provider_auth(
                    key.tab_id(),
                    &key_str,
                    ProviderAuthState {
                        provider: "datadog".into(),
                        status: "cancelled".into(),
                        url: Some(url.to_owned()),
                        ..ProviderAuthState::default()
                    },
                );
                return;
            }
            Err(err) => {
                emit_err(self, format!("Datadog OAuth callback failed: {err:?}"));
                return;
            }
        };

        if let Some(err_code) = parse_query_param(&query, "error") {
            let desc = parse_query_param(&query, "error_description").unwrap_or(err_code);
            emit_err(self, format!("Datadog authorization declined: {desc}"));
            return;
        }
        let returned_state = parse_query_param(&query, "state").unwrap_or_default();
        if returned_state != pkce.state {
            emit_err(
                self,
                "Datadog OAuth state mismatch — aborted for safety.".into(),
            );
            return;
        }
        let Some(code) = parse_query_param(&query, "code") else {
            emit_err(
                self,
                "Datadog OAuth callback did not include an authorization code.".into(),
            );
            return;
        };

        task.report(75, Some(100), Some("Exchanging Datadog OAuth token…"));
        let token = match provider_auth::exchange_datadog_oauth_code(
            &disc.token_endpoint,
            &client_id,
            &code,
            &redirect_uri,
            &pkce.verifier,
            &disc.mcp_endpoint,
        ) {
            Ok(tok) => tok,
            Err(err) => {
                emit_err(self, err);
                return;
            }
        };

        if let Err(err) = host::secret_set(SECRET_DATADOG_OAUTH_TOKEN, &token.access_token) {
            emit_err(
                self,
                format!("Failed to store Datadog token in Keychain: {err:?}"),
            );
            return;
        }
        if let Some(refresh) = &token.refresh_token {
            let _ = host::secret_set(SECRET_DATADOG_REFRESH_TOKEN, refresh);
        } else {
            let _ = host::secret_delete(SECRET_DATADOG_REFRESH_TOKEN);
        }
        self.state.persisted.datadog_oauth = Some(crate::model::DatadogOAuthMeta {
            site: disc.site.clone(),
            client_id,
            token_endpoint: disc.token_endpoint,
            mcp_endpoint: disc.mcp_endpoint,
        });
        self.state.save();

        host::notify(
            NotificationLevel::Info,
            "Datadog Connected",
            &format!(
                "Authorized Datadog ({}) via OAuth 2.1 — token saved in OS Keychain.",
                disc.site
            ),
        );
        self.emit_provider_auth(
            key.tab_id(),
            &key_str,
            ProviderAuthState {
                provider: "datadog".into(),
                status: "connected".into(),
                url: Some(url.to_owned()),
                ..ProviderAuthState::default()
            },
        );
        if let Some(ts) = message_ts {
            self.refresh_message_provider_preview(key, &ts, url);
        } else if !url.is_empty() {
            self.resolve_and_emit_link_preview(key, url);
        }
        if let Some(mut msgs) = self.state.persisted.messages.get(&key_str).cloned() {
            self.enrich_history_link_previews(&mut msgs, 6);
            self.hydrate_message_thumbnails(&msgs, 4, false);
            if self.state.merge_messages(key, msgs) {
                self.state.save();
                self.push_tab_snapshot(key);
            }
        }
    }

    fn poll_pending_github_auth(&mut self) {
        let Some(mut pending) = self.state.pending_github_auth.take() else {
            return;
        };
        if pending.polls_remaining == 0 {
            self.emit_provider_auth(
                &pending.tab_id,
                &pending.tab_key,
                ProviderAuthState {
                    provider: "github".into(),
                    status: "error".into(),
                    url: Some(pending.url),
                    message: Some(
                        "GitHub sign-in code expired — click Connect GitHub to try again.".into(),
                    ),
                    ..ProviderAuthState::default()
                },
            );
            return;
        }
        pending.polls_remaining = pending.polls_remaining.saturating_sub(1);

        match provider_auth::poll_github_device_token(
            &pending.client_id,
            &pending.device_code,
            pending.interval_sec,
        ) {
            Ok(DevicePollOutcome::Pending) => {
                let ms = pending.interval_sec.max(5) * 1000;
                self.state.pending_github_auth = Some(pending);
                let _ = host::schedule(TIMER_GITHUB_DEVICE_POLL, ms);
            }
            Ok(DevicePollOutcome::SlowDown { new_interval_sec }) => {
                pending.interval_sec = new_interval_sec.max(5);
                let ms = pending.interval_sec * 1000;
                self.state.pending_github_auth = Some(pending);
                let _ = host::schedule(TIMER_GITHUB_DEVICE_POLL, ms);
            }
            Ok(DevicePollOutcome::Authorized { access_token }) => {
                if let Err(err) = host::secret_set(SECRET_GITHUB_TOKEN, &access_token) {
                    self.emit_provider_auth(
                        &pending.tab_id,
                        &pending.tab_key,
                        ProviderAuthState {
                            provider: "github".into(),
                            status: "error".into(),
                            url: Some(pending.url),
                            message: Some(format!(
                                "Failed to save GitHub token in Keychain: {err:?}"
                            )),
                            ..ProviderAuthState::default()
                        },
                    );
                    return;
                }
                host::notify(
                    NotificationLevel::Info,
                    "GitHub Connected",
                    "GitHub token saved in OS Keychain for private link previews.",
                );
                self.emit_provider_auth(
                    &pending.tab_id,
                    &pending.tab_key,
                    ProviderAuthState {
                        provider: "github".into(),
                        status: "connected".into(),
                        url: Some(pending.url.clone()),
                        ..ProviderAuthState::default()
                    },
                );
                if let Some(key) = ConversationKey::parse(&pending.tab_key) {
                    if let Some(ts) = &pending.message_ts {
                        self.refresh_message_provider_preview(&key, ts, &pending.url);
                    } else if !pending.url.is_empty() {
                        self.resolve_and_emit_link_preview(&key, &pending.url);
                    }
                    // Also auto-enrich any cached messages in this tab containing GitHub links.
                    if let Some(mut msgs) =
                        self.state.persisted.messages.get(&pending.tab_key).cloned()
                    {
                        self.enrich_history_link_previews(&mut msgs, 4);
                        self.hydrate_message_thumbnails(&msgs, 4, false);
                        if self.state.merge_messages(&key, msgs) {
                            self.state.save();
                            self.push_tab_snapshot(&key);
                        }
                    }
                }
            }
            Ok(DevicePollOutcome::Expired) => {
                self.emit_provider_auth(
                    &pending.tab_id,
                    &pending.tab_key,
                    ProviderAuthState {
                        provider: "github".into(),
                        status: "error".into(),
                        url: Some(pending.url),
                        message: Some("GitHub authorization code expired — try again.".into()),
                        ..ProviderAuthState::default()
                    },
                );
            }
            Ok(DevicePollOutcome::Denied(msg)) | Err(msg) => {
                self.emit_provider_auth(
                    &pending.tab_id,
                    &pending.tab_key,
                    ProviderAuthState {
                        provider: "github".into(),
                        status: "error".into(),
                        url: Some(pending.url),
                        message: Some(msg),
                        ..ProviderAuthState::default()
                    },
                );
            }
        }
    }

    fn refresh_message_provider_preview(&mut self, key: &ConversationKey, ts: &str, url: &str) {
        let key_str = key.as_key_string();
        if let ProviderFetchResult::Preview(p) = self.fetch_provider_preview_for_url(url) {
            let mut preview = *p;
            preview.url = url.to_owned();
            if let Some(msgs) = self.state.persisted.messages.get_mut(&key_str)
                && let Some(msg) = msgs.iter_mut().find(|m| m.ts == ts)
            {
                if let Some(existing) = msg.attachments.iter_mut().find(|a| a.url == url) {
                    *existing = preview.clone();
                } else {
                    msg.attachments.push(preview.clone());
                }
                let cloned = msg.clone();
                self.hydrate_message_thumbnails(std::slice::from_ref(&cloned), 4, true);
                self.state.cache_link_preview(preview);
                self.state.save();
                self.push_tab_snapshot(key);
            }
        }
    }

    fn disconnect_provider(&mut self, provider: &str) {
        match provider {
            "github" => {
                self.state.pending_github_auth = None;
                host::cancel_schedule(TIMER_GITHUB_DEVICE_POLL);
                let _ = host::secret_delete(SECRET_GITHUB_TOKEN);
                self.state
                    .persisted
                    .link_preview_cache
                    .retain(|k, _| !k.starts_with("https://github.com/"));
                self.state.save();
                host::notify(
                    NotificationLevel::Info,
                    "GitHub Disconnected",
                    "Removed GitHub link preview token from OS Keychain.",
                );
            }
            "datadog" => {
                let _ = host::secret_delete(SECRET_DATADOG_OAUTH_TOKEN);
                let _ = host::secret_delete(SECRET_DATADOG_REFRESH_TOKEN);
                let _ = host::secret_delete(SECRET_DATADOG_API_KEY);
                let _ = host::secret_delete(SECRET_DATADOG_APP_KEY);
                self.state.persisted.datadog_oauth = None;
                self.state
                    .persisted
                    .link_preview_cache
                    .retain(|k, _| !k.contains("datadoghq."));
                self.state.save();
                host::notify(
                    NotificationLevel::Info,
                    "Datadog Disconnected",
                    "Removed Datadog credentials from OS Keychain.",
                );
            }
            _ => {}
        }
    }

    fn refresh_all_open_tab_badges(&self) {
        for raw in &self.state.open_tabs {
            if let Some(k) = ConversationKey::parse(raw) {
                self.update_open_tab_badge(&k);
            }
        }
    }

    /// Resolves a workspace `T...` team ID required by `search.messages` / `search.files`
    /// when using an Enterprise Grid org-level token (`workspace.team_id` starts with `E...`).
    fn resolve_search_team_id(&mut self, force_refresh: bool) -> Option<String> {
        if !force_refresh
            && let Some(tid) = self
                .state
                .persisted
                .search_team_id
                .as_deref()
                .filter(|t| t.starts_with('T'))
        {
            return Some(tid.to_owned());
        }
        if !force_refresh
            && let Some(tid) = self
                .state
                .persisted
                .workspace
                .as_ref()
                .map(|w| w.team_id.as_str())
                .filter(|t| t.starts_with('T'))
        {
            let owned = tid.to_owned();
            self.state.persisted.search_team_id = Some(owned.clone());
            return Some(owned);
        }
        let is_org_token = force_refresh
            || self.state.persisted.workspace.as_ref().is_some_and(|w| {
                w.team_id.starts_with('E')
                    || w.enterprise_id.is_some()
                    || w.team_url.contains(".enterprise.slack.com")
            });
        if is_org_token {
            let ws_host = self.workspace_host().map(str::to_owned);
            if let Ok(teams) = slack_api::list_accessible_teams(ws_host.as_deref())
                && let Some(first) = teams.into_iter().find(|t| t.starts_with('T'))
            {
                self.state.persisted.search_team_id = Some(first.clone());
                self.state.save();
                return Some(first);
            }
        }
        None
    }

    fn is_non_fatal_search_error(err: &SlackApiError) -> bool {
        matches!(
            err,
            SlackApiError::Api(msg)
                if msg.starts_with("missing_scope")
                    || msg.starts_with("not_allowed_token_type")
                    || msg.starts_with("enterprise_is_restricted")
                    || msg.starts_with("team_access_not_granted")
                    || msg.starts_with("missing_argument")
        )
    }

    /// Executes one Tier-2 `search.messages` real-time delta poll covering:
    /// 1) Workspace-wide `@mentions` (even ticks) / DMs (odd ticks) via native Slack syntax (`<@UID> after:YYYY-MM-DD` / `is:dm after:YYYY-MM-DD`)
    /// 2) Recent messages across ALL channels & DMs via `after:YYYY-MM-DD` (1 single Tier-2 call!)
    ///
    /// Automatically supplies a resolved `T...` workspace `team_id` on Enterprise Grid org tokens
    /// and disables itself silently if the token lacks `search:read` or search access.
    pub fn poll_search_delta(&mut self) -> Result<SearchPollReport, SlackApiError> {
        if self.state.persisted.demo_mode
            || !self.state.is_authenticated()
            || self.state.auth_expired
            || self.state.search_missing_scope
        {
            return Ok(SearchPollReport::default());
        }
        self.maybe_proactively_refresh_slack_oauth();
        let effective_host = self.workspace_host().map(str::to_owned);
        let current_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone())
            .unwrap_or_default();
        let team_url = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.team_url.clone())
            .unwrap_or_else(|| "https://slack.com".into());
        let mut search_team_id = self.resolve_search_team_id(false);

        let now_sec = Self::now_epoch_sec();
        let after_date = utc_date_days_ago(now_sec, 1);
        let tick = self.state.search_poll_tick;
        self.state.search_poll_tick = tick.wrapping_add(1);

        let mut report = SearchPollReport::default();
        let mut updated_tabs: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        let mut notify_samples: Vec<(String, String, String)> = Vec::new();

        // 1. Dedicated inbox query (alternating `<@MY_UID> after:YYYY-MM-DD` and `is:dm after:YYYY-MM-DD`)
        //    so high-volume channel chatter never pushes out direct mentions or 1:1 DMs.
        let inbox_query = build_inbox_search_query(&current_uid, &after_date, tick % 2 == 1);
        report.http_calls += 1;
        let inbox_res = slack_api::search_messages_sorted(
            effective_host.as_deref(),
            &inbox_query,
            20,
            search_team_id.as_deref(),
            &self.state.persisted.users,
            &current_uid,
            &team_url,
        );
        let inbox_hits = match inbox_res {
            Ok(h) => h,
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::search_messages_sorted(
                    effective_host.as_deref(),
                    &inbox_query,
                    20,
                    search_team_id.as_deref(),
                    &self.state.persisted.users,
                    &current_uid,
                    &team_url,
                )?
            }
            Err(SlackApiError::Api(ref msg))
                if msg.starts_with("missing_argument") && search_team_id.is_none() =>
            {
                // Org-level token that wasn't flagged as Enterprise yet: resolve `T...` via `auth.teams.list` and retry once.
                search_team_id = self.resolve_search_team_id(true);
                match slack_api::search_messages_sorted(
                    effective_host.as_deref(),
                    &inbox_query,
                    20,
                    search_team_id.as_deref(),
                    &self.state.persisted.users,
                    &current_uid,
                    &team_url,
                ) {
                    Ok(h) => h,
                    Err(retry_err) if Self::is_non_fatal_search_error(&retry_err) => {
                        self.state.search_missing_scope = true;
                        host::cancel_schedule(TIMER_SEARCH_POLL);
                        return Ok(report);
                    }
                    Err(retry_err) => return Err(retry_err),
                }
            }
            Err(ref err) if Self::is_non_fatal_search_error(err) => {
                self.state.search_missing_scope = true;
                host::cancel_schedule(TIMER_SEARCH_POLL);
                return Ok(report);
            }
            Err(err) => return Err(err),
        };
        self.ingest_search_hits(
            inbox_hits,
            true,
            &current_uid,
            &mut report,
            &mut updated_tabs,
            &mut notify_samples,
        );

        // 2. Single workspace-wide recent feed (`after:YYYY-MM-DD`, count=40) covering ALL open,
        //    pinned, and joined channels + DMs in 1 valid Tier-2 call (zero `OR` operator issues).
        let watched_channels = self
            .state
            .visible_tabs
            .iter()
            .chain(self.state.open_tabs.iter())
            .chain(self.state.persisted.pinned_keys.iter())
            .filter(|k| k.starts_with("ch:"))
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if watched_channels > 0 {
            let recent_query = build_workspace_recent_search_query(&after_date);
            report.channels_batched = watched_channels;
            report.http_calls += 1;
            let batch_hits = match slack_api::search_messages_sorted(
                effective_host.as_deref(),
                &recent_query,
                40,
                search_team_id.as_deref(),
                &self.state.persisted.users,
                &current_uid,
                &team_url,
            ) {
                Ok(h) => h,
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::search_messages_sorted(
                        effective_host.as_deref(),
                        &recent_query,
                        40,
                        search_team_id.as_deref(),
                        &self.state.persisted.users,
                        &current_uid,
                        &team_url,
                    )?
                }
                Err(ref err) if Self::is_non_fatal_search_error(err) => {
                    self.state.search_missing_scope = true;
                    host::cancel_schedule(TIMER_SEARCH_POLL);
                    return Ok(report);
                }
                Err(err) => return Err(err),
            };
            self.ingest_search_hits(
                batch_hits,
                false,
                &current_uid,
                &mut report,
                &mut updated_tabs,
                &mut notify_samples,
            );
        }

        // Clear any stale `missing_argument` banner once search polling succeeds cleanly.
        if self
            .state
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("missing_argument"))
        {
            self.state.last_error = None;
            self.push_sidebar_snapshot();
        }

        if report.new_messages > 0 {
            self.state.save();
            for key_str in &updated_tabs {
                if let Some(key) = ConversationKey::parse(key_str) {
                    self.update_open_tab_badge(&key);
                    if self.state.open_tabs.contains(key_str) {
                        self.push_tab_snapshot(&key);
                    }
                }
            }
            self.push_sidebar_snapshot();
            self.refresh_chrome();
            if !self.state.persisted.dnd_enabled {
                for (title, body, key_str) in notify_samples.into_iter().take(2) {
                    let _ = host::notify_with_actions(
                        NotificationLevel::Info,
                        &title,
                        &body,
                        &[NotificationAction {
                            label: "Open in Slack Tab".into(),
                            command: "open-conversation".into(),
                            argument: Some(key_str),
                        }],
                    );
                }
            }
        }
        report.updated_keys = updated_tabs.into_iter().collect();
        Ok(report)
    }

    fn ingest_search_hits(
        &mut self,
        mut hits: Vec<slack_api::SearchHit>,
        is_inbox: bool,
        current_uid: &str,
        report: &mut SearchPollReport,
        updated_tabs: &mut std::collections::BTreeSet<String>,
        notify_samples: &mut Vec<(String, String, String)>,
    ) {
        // Process oldest-first so watermarks and chronological ordering stay monotonic.
        hits.sort_by(|a, b| a.message.ts.cmp(&b.message.ts));
        let prev_watermark = if is_inbox {
            self.state.last_search_inbox_ts.clone()
        } else {
            self.state.last_search_channels_ts.clone()
        };
        let mut max_ts = prev_watermark.clone();

        for hit in hits {
            let msg = hit.message;
            if msg.channel_id.is_empty() || msg.ts.is_empty() {
                continue;
            }
            if max_ts.as_deref().is_none_or(|m| msg.ts.as_str() > m) {
                max_ts = Some(msg.ts.clone());
            }

            let seen_id = format!("{}:{}", msg.channel_id, msg.ts);
            if !self.state.search_seen_keys.insert(seen_id) {
                continue;
            }
            if self.state.search_seen_keys.len() > 600
                && let Some(first) = self.state.search_seen_keys.iter().next().cloned()
            {
                self.state.search_seen_keys.remove(&first);
            }

            let existing_conv = self.state.persisted.conversations.get(&msg.channel_id);
            let is_dm = hit.is_im
                || hit.is_mpim
                || msg.channel_id.starts_with('D')
                || existing_conv.is_some_and(|c| c.kind.is_dm());
            let is_private = hit.is_private
                || msg.channel_id.starts_with('G')
                || existing_conv.is_some_and(|c| c.kind == ConversationKind::PrivateChannel);

            let key = if let Some(ref th) = msg.thread_ts
                && th != &msg.ts
            {
                ConversationKey::thread(&msg.channel_id, th)
            } else if is_dm {
                ConversationKey::dm(&msg.channel_id, hit.is_mpim)
            } else {
                ConversationKey::channel(&msg.channel_id, is_private)
            };
            let key_str = key.as_key_string();

            // Already cached in this conversation -> skip.
            if self
                .state
                .persisted
                .messages
                .get(&key_str)
                .is_some_and(|list| list.iter().any(|m| m.ts == msg.ts))
            {
                continue;
            }

            // Decide whether this search hit is genuinely new (vs historical backlog on first poll).
            let last_read_ts = existing_conv.and_then(|c| c.last_read_ts.as_deref());
            let latest_cached_ts = self.state.latest_cached_message_ts(&key);
            let is_strictly_newer = if let Some(ref wm) = prev_watermark {
                msg.ts.as_str() > wm.as_str()
            } else if let Some(lr) = last_read_ts {
                msg.ts.as_str() > lr
            } else if let Some(ref lt) = latest_cached_ts {
                msg.ts.as_str() > lt.as_str()
            } else {
                false
            };
            if !is_strictly_newer {
                continue;
            }

            // Ensure unknown background channels/DMs have a sidebar entry so unread badges show up.
            if !self
                .state
                .persisted
                .conversations
                .contains_key(&msg.channel_id)
            {
                let kind = if hit.is_mpim {
                    ConversationKind::GroupDm
                } else if is_dm {
                    ConversationKind::Dm
                } else if is_private {
                    ConversationKind::PrivateChannel
                } else {
                    ConversationKind::Channel
                };
                let label = if is_dm {
                    if !msg.author_name.is_empty() && msg.author_name != "unknown" {
                        format!("@{}", msg.author_name)
                    } else if !hit.channel_name.is_empty() {
                        format!("@{}", hit.channel_name.trim_start_matches('@'))
                    } else {
                        format!("@{}", msg.channel_id)
                    }
                } else if !hit.channel_name.is_empty() {
                    format!("#{}", hit.channel_name.trim_start_matches('#'))
                } else {
                    format!("#{}", msg.channel_id)
                };
                self.state.persisted.conversations.insert(
                    msg.channel_id.clone(),
                    crate::model::Conversation {
                        id: msg.channel_id.clone(),
                        kind,
                        name: label,
                        topic: None,
                        purpose: None,
                        peer_user_id: (kind == ConversationKind::Dm
                            && msg.user_id != current_uid
                            && msg.user_id != "unknown")
                            .then(|| msg.user_id.clone()),
                        online: false,
                        peer_dnd: false,
                        peer_avatar_data_url: None,
                        peer_status_emoji: None,
                        peer_status_text: None,
                        is_ext_shared: false,
                        unread_count: 0,
                        mention_count: 0,
                        last_read_ts: None,
                        latest_ts: Some(msg.ts.clone()),
                        latest_preview: None,
                        is_repo_channel: false,
                        is_pinned: false,
                        is_muted: false,
                        member_count: None,
                    },
                );
            }

            let is_self = !current_uid.is_empty() && msg.user_id == current_uid;
            let is_visible = self.state.visible_tabs.contains(&key_str);
            let is_muted = self.state.persisted.muted_keys.contains(&key_str);
            let is_mention_or_dm = msg.mentions_me || is_dm;
            let author = msg.author_name.clone();
            let preview = msg.text.clone();
            let conv_title = self
                .state
                .persisted
                .conversations
                .get(&msg.channel_id)
                .map(crate::model::Conversation::tab_title)
                .unwrap_or_else(|| format!("#{}", msg.channel_id));

            self.state.record_incoming_message(&key, msg);
            let now = Self::now_epoch_sec();
            self.state.record_conversation_activity(&key_str, now);
            if matches!(key.kind, ConversationKind::Thread) {
                self.state.promote_thread(&key_str, now);
            }
            report.new_messages += 1;
            updated_tabs.insert(key_str.clone());

            if !is_self && is_mention_or_dm {
                report.new_mentions_or_dms += 1;
                if !is_visible && !is_muted {
                    let title = if is_dm {
                        format!("Slack DM from {author}")
                    } else {
                        format!("Slack mention in {conv_title}")
                    };
                    let snippet: String = preview.chars().take(120).collect();
                    notify_samples.push((title, format!("{author}: {snippet}"), key_str));
                }
            }
        }

        if is_inbox {
            self.state.last_search_inbox_ts = max_ts;
        } else {
            self.state.last_search_channels_ts = max_ts;
        }
    }

    fn handle_timer_event(&mut self, id: &str) {
        if id == TIMER_ACTIVE_POLL {
            // Poll at most one eligible tab (visible tabs + recently promoted active threads;
            // dormant threads are excluded) per tick so multiple open split tabs never burst 429s.
            let now = Self::now_epoch_sec();
            self.state.prune_expired_thread_promotions(now);
            let eligible = self.state.eligible_poll_keys(now);
            if !eligible.is_empty() {
                let idx = self.state.active_poll_cursor % eligible.len();
                self.state.active_poll_cursor = idx.wrapping_add(1);
                if let Some(key) = ConversationKey::parse(&eligible[idx]) {
                    match self.sync_conversation_mode(&key, 15, true) {
                        Ok(true) => self.push_tab_snapshot(&key),
                        Ok(false) => {}
                        Err(err) => {
                            self.handle_api_error_for_bucket(
                                crate::rate_limit::RateBucket::History,
                                err,
                            );
                            self.push_sidebar_snapshot();
                            return;
                        }
                    }
                }
            }
            self.schedule_polls();
        } else if id == TIMER_SEARCH_POLL {
            match self.poll_search_delta() {
                Ok(_) => {
                    self.state
                        .rate_limiter
                        .record_success(crate::rate_limit::RateBucket::Search);
                    self.schedule_polls();
                }
                Err(err) => {
                    self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::Search, err);
                    self.push_sidebar_snapshot();
                }
            }
        } else if id == TIMER_ENRICH_DRAIN {
            let _ = self.drain_enrichment_batch(DRAIN_BATCH_HTTP_BUDGET);
        } else if id == TIMER_GITHUB_DEVICE_POLL {
            self.poll_pending_github_auth();
        } else if id == TIMER_SOCKET_RECONNECT {
            self.maybe_auto_connect_realtime(None);
        } else if id == TIMER_RTM_RECONCILE {
            if self.socket_transport == Some(SocketTransport::DesktopRtm)
                && let Err(err) = self.reconcile_client_counts()
                && err.is_auth_expired()
            {
                self.disconnect_desktop_push_inner(false);
            }
        } else if id == TIMER_RTM_PING {
            if self.socket_transport == Some(SocketTransport::DesktopRtm) {
                // If an API fetch detected a rotated desktop session and cleared `desktop_api_preferred`,
                // immediately self-heal via LevelDB refresh or gracefully pause to OAuth polling!
                if !self.state.rtm_using_user_token && !slack_api::is_desktop_api_preferred() {
                    if let Some(ws) = self.socket.take() {
                        let _ = ws.close();
                    }
                    self.socket_transport = None;
                    let _ = self.connect_desktop_push_with_project(None, false);
                    return;
                }
                // Drain any pending frames (detects silent closes without sending a binary-opcode
                // JSON frame that text-only WebSocket servers may reject; RFC 6455 Ping/Pong is
                // handled natively by OpenIDEA's WebSocket host).
                self.drain_socket_events();
                if self.socket.is_some()
                    && self.socket_transport == Some(SocketTransport::DesktopRtm)
                {
                    self.state.rtm_ping_id = self.state.rtm_ping_id.wrapping_add(1);
                    let _ = host::schedule(TIMER_RTM_PING, RTM_PING_INTERVAL_MS);
                }
            }
        } else if id == TIMER_CANVAS_LIVE_SYNC {
            let ids: Vec<String> = std::mem::take(&mut self.state.pending_canvas_sync_ids)
                .into_iter()
                .collect();
            for fid in ids {
                if self.state.open_file_tabs.contains(&fid) {
                    self.refresh_open_canvas_live(&fid);
                }
            }
        } else if id == TIMER_FAVORITES_SYNC {
            self.sync_file_favorites(true);
        } else if id == TIMER_CANVAS_POLL {
            let ids: Vec<String> = self.state.visible_file_tabs.iter().cloned().collect();
            for fid in ids {
                if self
                    .state
                    .persisted
                    .files
                    .get(&fid)
                    .is_none_or(|f| f.is_canvas)
                {
                    self.refresh_open_canvas_live(&fid);
                }
            }
            self.sync_file_favorites(false);
            if !self.state.visible_file_tabs.is_empty() && !self.state.auth_expired {
                let _ = host::schedule(TIMER_CANVAS_POLL, CANVAS_LIVE_POLL_INTERVAL_MS);
            }
        } else if id == TIMER_UNFURL_REFRESH {
            if let Some(key_str) = self.state.pending_unfurl_key.take()
                && let Some(key) = ConversationKey::parse(&key_str)
                && self.sync_conversation(&key, 15).is_ok()
            {
                self.push_tab_snapshot(&key);
            }
        } else if id == TIMER_BG_POLL {
            let mut rate_limited_or_expired = false;
            match self.sync_workspace() {
                Ok(()) => {
                    self.state
                        .rate_limiter
                        .record_success(crate::rate_limit::RateBucket::Metadata);
                }
                Err(err) => {
                    rate_limited_or_expired =
                        matches!(err, SlackApiError::RateLimited { .. }) || err.is_auth_expired();
                    self.handle_api_error_for_bucket(crate::rate_limit::RateBucket::Metadata, err);
                }
            }
            self.push_sidebar_snapshot();
            self.refresh_chrome();
            if !rate_limited_or_expired {
                self.schedule_polls();
            }
        }
    }
    /// Syncs Slack Canvases and Files into the Files hub inside a 60s background task
    /// (matching Slack Desktop's `search.modules.files` `sort=last_engaged` browser when
    /// Desktop `xoxc-` is active, falling back to `files.list` + `search.files` `type:quip`).
    pub fn sync_files(&mut self) {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        self.state.files_exhausted = false;
        let _task = host::begin_task("Loading Slack files and canvases…", false);
        self.maybe_proactively_refresh_slack_oauth();
        self.ensure_desktop_org_token_probed();
        let ws_host = self.workspace_host().map(str::to_owned);
        let search_host = self.enterprise_search_host();
        let mut collected: Vec<SlackFile> = Vec::new();
        let mut missing_scope: Option<String> = None;
        let mut total_count: Option<u64> = None;

        // 1. Native Slack Desktop fast path (`search.modules.files`, `sort=last_engaged`, `count=50`):
        //    returns the user's exact All Files + Canvases across the whole Enterprise Grid org + real `total_count`!
        let mut used_desktop_modules = false;
        let desktop_all_q = slack_api::DEFAULT_DESKTOP_FILES_TYPES_QUERY;
        if let Ok((all_items, all_total)) = slack_api::search_modules_files(
            search_host.as_deref(),
            desktop_all_q,
            1,
            50,
            "last_engaged",
            &self.state.persisted.users,
        ) {
            used_desktop_modules = true;
            if let Some(t) = all_total {
                total_count = Some(t);
            }
            self.state.files_loaded_page = 1;
            self.state.files_has_more =
                all_items.len() >= 50 || all_total.is_some_and(|t| t > all_items.len() as u64);
            collected.extend(all_items);
            if let Ok((canvases, _)) = slack_api::search_modules_files(
                search_host.as_deref(),
                "type:quip",
                1,
                50,
                "last_engaged",
                &self.state.persisted.users,
            ) {
                collected.extend(canvases);
            }
        }

        // 2. Standard OAuth fallback (`files.list` + `search.files` `type:quip`).
        if !used_desktop_modules {
            for types in ["spaces", "all"] {
                let res = slack_api::list_files(
                    ws_host.as_deref(),
                    types,
                    100,
                    &self.state.persisted.users,
                );
                let res = match res {
                    Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                        slack_api::list_files(
                            ws_host.as_deref(),
                            types,
                            100,
                            &self.state.persisted.users,
                        )
                    }
                    other => other,
                };
                match res {
                    Ok(files) => {
                        collected.extend(files);
                    }
                    Err(SlackApiError::Api(ref code)) if code == "missing_scope" => {
                        missing_scope = Some("files:read".into());
                        break;
                    }
                    Err(SlackApiError::RateLimited { .. }) => {
                        break;
                    }
                    Err(_) => {}
                }
            }

            let search_tid = self.resolve_search_team_id(false);
            if let Ok((extra_canvases, extra_total)) = slack_api::search_files_sorted(
                ws_host.as_deref(),
                "type:quip",
                50,
                1,
                "timestamp",
                search_tid.as_deref(),
                &self.state.persisted.users,
            ) {
                if let Some(t) = extra_total {
                    total_count = Some(total_count.map_or(t, |cur| cur.max(t)));
                }
                if !extra_canvases.is_empty() {
                    collected.extend(extra_canvases);
                    if missing_scope.is_some() {
                        missing_scope = None;
                    }
                }
            }

            if collected.is_empty()
                && missing_scope.is_some()
                && let Ok(found) = slack_api::search_files(
                    ws_host.as_deref(),
                    "*",
                    40,
                    search_tid.as_deref(),
                    &self.state.persisted.users,
                )
                && !found.is_empty()
            {
                collected.extend(found);
                missing_scope = None;
            }
            self.state.files_loaded_page = 1;
            self.state.files_has_more = total_count
                .is_some_and(|t| t > self.state.persisted.files.len().max(collected.len()) as u64);
        }

        // Seed `recent_file_ids` from Slack's `last_read` timestamps if empty.
        if self.state.persisted.recent_file_ids.is_empty() {
            let mut viewed: Vec<(i64, String)> = collected
                .iter()
                .filter_map(|f| f.last_viewed_at.map(|ts| (ts, f.id.clone())))
                .collect();
            viewed.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (_, id) in viewed.into_iter().take(12) {
                if !self.state.persisted.recent_file_ids.contains(&id) {
                    self.state.persisted.recent_file_ids.push(id);
                }
            }
        }

        if let Some(t) = total_count {
            self.state.persisted.files_total_count = Some(t);
        }
        self.state.persisted.files_missing_scope = missing_scope;
        if !collected.is_empty() {
            self.state.upsert_files(collected);
        }
        // Pull authoritative starred files from Slack (`files.favorites.list`) so stars & unstars
        // performed in native Slack stay mutually synced.
        self.sync_file_favorites(true);

        // Lazily resolve up to 8 unknown file author user IDs synchronously for immediate display,
        // and enqueue all remaining unresolved file authors onto `TIMER_ENRICH_DRAIN` so no raw
        // `U0...` IDs remain in the Files hub.
        let author_ids: Vec<String> = self
            .state
            .persisted
            .files
            .values()
            .map(|f| f.user_id.clone())
            .filter(|uid| {
                !uid.is_empty()
                    && uid != "USLACKBOT"
                    && self
                        .state
                        .persisted
                        .users
                        .get(uid)
                        .is_none_or(|u| u.display_name.is_empty() || u.display_name == *uid)
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(8)
            .collect();
        for uid in author_ids {
            if let Ok(profile) = slack_api::fetch_user_info(ws_host.as_deref(), &uid) {
                self.state.persisted.users.insert(uid, profile);
            }
        }
        self.backfill_and_enqueue_file_authors();

        // Hydrate custom workspace emojis referenced in file titles (e.g. `:slack:`, `:linear:`, `:claude:`, `:mai:`).
        let mut title_blob = String::new();
        for f in self.state.persisted.files.values() {
            title_blob.push_str(&f.title);
            title_blob.push(' ');
        }
        let title_emojis = slack_files::extract_custom_emoji_names(&title_blob);
        self.hydrate_custom_emojis(title_emojis, 8);

        self.state.save();
    }

    /// Backfills already-cached user display names onto `persisted.files` and enqueues any
    /// remaining unresolved file author `U...` IDs onto the non-blocking `TIMER_ENRICH_DRAIN`
    /// micro-batch queue so raw user IDs resolve cleanly in the background.
    fn backfill_and_enqueue_file_authors(&mut self) {
        let now_sec = Self::now_epoch_sec();
        let mut missing_uids = std::collections::BTreeSet::new();
        for f in self.state.persisted.files.values_mut() {
            if let Some(u) = self.state.persisted.users.get(&f.user_id)
                && !u.display_name.is_empty()
                && u.display_name != f.user_id
            {
                f.author_name = u.display_name.clone();
            } else if !f.user_id.is_empty()
                && f.user_id != "USLACKBOT"
                && (f.author_name.is_empty() || f.author_name == f.user_id)
            {
                missing_uids.insert(f.user_id.clone());
            }
        }
        let mut queued_any = false;
        for uid in missing_uids {
            if self
                .state
                .enqueue_enrich(crate::state::EnrichItem::UserInfo(uid), "", now_sec)
            {
                queued_any = true;
            }
        }
        if queued_any && !self.state.enrich_queue.is_empty() {
            let _ = host::schedule(TIMER_ENRICH_DRAIN, ENRICH_DRAIN_INTERVAL_MS);
        }
    }

    /// Loads the next page of workspace Files & Canvases (`page = files_loaded_page + 1`)
    /// triggered automatically by Files-tab infinite scroll.
    pub fn load_more_files(&mut self) {
        if self.state.persisted.demo_mode
            || !self.state.is_authenticated()
            || self.state.files_exhausted
        {
            return;
        }
        if self.state.persisted.files.len() >= 600 {
            self.state.files_has_more = false;
            self.state.files_exhausted = true;
            return;
        }
        let _task = host::begin_task("Loading more Slack files…", false);
        self.maybe_proactively_refresh_slack_oauth();
        self.ensure_desktop_org_token_probed();
        let ws_host = self.workspace_host().map(str::to_owned);
        let search_host = self.enterprise_search_host();
        let next_page = self.state.files_loaded_page.max(1).saturating_add(1);
        let desktop_all_q = slack_api::DEFAULT_DESKTOP_FILES_TYPES_QUERY;

        let apply_page = |this: &mut Self, items: Vec<SlackFile>, total: Option<u64>| {
            if let Some(t) = total {
                this.state.persisted.files_total_count = Some(t);
            }
            this.state.files_loaded_page = next_page;
            let added_new = items
                .iter()
                .filter(|f| !this.state.persisted.files.contains_key(&f.id))
                .count();
            let got_full_page = items.len() >= 50;
            if !items.is_empty() {
                this.state.upsert_files(items);
                this.backfill_and_enqueue_file_authors();
                this.state.save();
            }
            let reached_end =
                !got_full_page || added_new == 0 || this.state.persisted.files.len() >= 600;
            this.state.files_has_more = !reached_end;
            this.state.files_exhausted = reached_end;
        };

        if let Ok((items, total)) = slack_api::search_modules_files(
            search_host.as_deref(),
            desktop_all_q,
            next_page,
            50,
            "last_engaged",
            &self.state.persisted.users,
        ) {
            apply_page(self, items, total);
            return;
        }

        let search_tid = self.resolve_search_team_id(false);
        if let Ok((items, total)) = slack_api::search_files_sorted(
            ws_host.as_deref(),
            "type:quip",
            50,
            next_page,
            "timestamp",
            search_tid.as_deref(),
            &self.state.persisted.users,
        ) {
            apply_page(self, items, total);
        } else {
            self.state.files_has_more = false;
            self.state.files_exhausted = true;
        }
    }

    /// Executes a live backend Slack Files & Canvases search inside a 60s task budget
    /// (`search.autocomplete.files` + `search.modules.files` when Desktop `xoxc-` is active,
    /// with automatic `search.files` + `assistant.search.context` fallback), upserts
    /// discovered items into state, and pushes `SidebarOutbound::FileSearchResults`.
    pub fn search_files_live(&mut self, query: &str, filter: &str) {
        let q = query.trim();
        let eff_filter = if filter.is_empty() { "all" } else { filter };
        if q.is_empty() || self.state.persisted.demo_mode || !self.state.is_authenticated() {
            let out = SidebarOutbound::FileSearchResults {
                query: q.to_owned(),
                filter: eff_filter.to_owned(),
                files: Vec::new(),
                page: None,
                has_more: None,
                total_count: None,
                request_id: None,
                error: None,
            };
            if let Ok(json) = serde_json::to_string(&out) {
                let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
            }
            return;
        }

        let _task = host::begin_task(&format!("Searching Slack files for \"{q}\"…"), false);
        self.maybe_proactively_refresh_slack_oauth();
        let ws_host = self.workspace_host().map(str::to_owned);
        let search_tid = self.resolve_search_team_id(false);

        let res = slack_api::search_files_workspace(
            ws_host.as_deref(),
            q,
            eff_filter,
            search_tid.as_deref(),
            &self.state.persisted.users,
        );
        let res = match res {
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::search_files_workspace(
                    ws_host.as_deref(),
                    q,
                    eff_filter,
                    search_tid.as_deref(),
                    &self.state.persisted.users,
                )
            }
            other => other,
        };

        let (mut found, err_msg) = match res {
            Ok(files) => (files, None),
            Err(err) => (Vec::new(), Some(err.message())),
        };

        // Resolve up to 6 missing author display names so remote hits show real people.
        let missing_authors: Vec<String> = found
            .iter()
            .map(|f| f.user_id.clone())
            .filter(|uid| !uid.is_empty() && !self.state.persisted.users.contains_key(uid))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(6)
            .collect();
        for uid in missing_authors {
            if let Ok(profile) = slack_api::fetch_user_info(ws_host.as_deref(), &uid) {
                self.state
                    .persisted
                    .users
                    .insert(profile.id.clone(), profile);
            }
        }
        for f in &mut found {
            if let Some(u) = self.state.persisted.users.get(&f.user_id) {
                f.author_name = u.display_name.clone();
            }
            if self.state.persisted.starred_file_ids.contains(&f.id) {
                f.is_starred = true;
            }
        }

        if !found.is_empty() {
            let mut title_blob = String::new();
            for f in &found {
                title_blob.push_str(&f.title);
                title_blob.push(' ');
            }
            let title_emojis = slack_files::extract_custom_emoji_names(&title_blob);
            self.hydrate_custom_emojis(title_emojis, 8);
            self.state.upsert_files(found.clone());
            self.backfill_and_enqueue_file_authors();
            self.state.save();
            // Refresh sidebar snapshot custom emojis if any new emoji was hydrated.
            self.push_sidebar_snapshot();
        }

        let out = SidebarOutbound::FileSearchResults {
            query: q.to_owned(),
            filter: eff_filter.to_owned(),
            files: found,
            page: None,
            has_more: None,
            total_count: None,
            request_id: None,
            error: err_msg,
        };
        if let Ok(json) = serde_json::to_string(&out) {
            let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
        }
    }

    /// Executes a structured native-Slack Files browser query (scope pills, multi-select `Types`,
    /// `Sort`, and `Filter by` modal `From` / `In` / `Date`, plus infinite-scroll pagination).
    pub fn query_files_live(&mut self, params: crate::protocol::FilesFilterParams) {
        let page = params.page.max(1);
        let scope = if params.scope.is_empty() {
            "all".to_owned()
        } else {
            params.scope.clone()
        };
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            let out = SidebarOutbound::FileSearchResults {
                query: params.query.trim().to_owned(),
                filter: scope,
                files: Vec::new(),
                page: Some(page),
                has_more: Some(false),
                total_count: None,
                request_id: Some(params.request_id),
                error: None,
            };
            if let Ok(json) = serde_json::to_string(&out) {
                let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
            }
            return;
        }

        let label = if params.query.trim().is_empty() {
            "Filtering Slack files…".to_owned()
        } else {
            format!("Searching Slack files for \"{}\"…", params.query.trim())
        };
        let _task = host::begin_task(&label, false);
        self.maybe_proactively_refresh_slack_oauth();
        self.ensure_desktop_org_token_probed();
        let ws_host = self.enterprise_search_host();
        let search_tid = self.resolve_search_team_id(false);
        let self_uid = self
            .state
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.clone());
        let dm_peer_map: std::collections::BTreeMap<String, String> = self
            .state
            .persisted
            .conversations
            .values()
            .filter_map(|c| c.peer_user_id.as_ref().map(|u| (c.id.clone(), u.clone())))
            .collect();
        let resolve_dm = |cid: &str| dm_peer_map.get(cid).cloned();

        let res = slack_api::query_files_filtered(
            ws_host.as_deref(),
            &params,
            self_uid.as_deref(),
            search_tid.as_deref(),
            &self.state.persisted.users,
            resolve_dm,
        );
        let res = match res {
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::query_files_filtered(
                    ws_host.as_deref(),
                    &params,
                    self_uid.as_deref(),
                    search_tid.as_deref(),
                    &self.state.persisted.users,
                    resolve_dm,
                )
            }
            other => other,
        };

        let (mut found, total_count, has_more, err_msg) = match res {
            Ok((files, total, more)) => (files, total, more, None),
            Err(err) => (Vec::new(), None, false, Some(err.message())),
        };

        // Resolve up to 6 missing author display names synchronously for crisp filtered rows.
        let missing_authors: Vec<String> = found
            .iter()
            .map(|f| f.user_id.clone())
            .filter(|uid| {
                !uid.is_empty()
                    && uid != "USLACKBOT"
                    && !self.state.persisted.users.contains_key(uid)
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(6)
            .collect();
        for uid in missing_authors {
            if let Ok(profile) = slack_api::fetch_user_info(ws_host.as_deref(), &uid) {
                self.state
                    .persisted
                    .users
                    .insert(profile.id.clone(), profile);
            }
        }
        for f in &mut found {
            if let Some(u) = self.state.persisted.users.get(&f.user_id)
                && !u.display_name.is_empty()
                && u.display_name != f.user_id
            {
                f.author_name = u.display_name.clone();
            }
            f.is_starred = self.state.persisted.starred_file_ids.contains(&f.id);
        }

        if !found.is_empty() {
            let mut title_blob = String::new();
            for f in &found {
                title_blob.push_str(&f.title);
                title_blob.push(' ');
            }
            let title_emojis = slack_files::extract_custom_emoji_names(&title_blob);
            self.hydrate_custom_emojis(title_emojis, 6);
            self.state.upsert_files(found.clone());
            self.backfill_and_enqueue_file_authors();
            self.state.save();
            self.push_sidebar_snapshot();
        }

        let out = SidebarOutbound::FileSearchResults {
            query: params.query.trim().to_owned(),
            filter: scope,
            files: found,
            page: Some(page),
            has_more: Some(has_more),
            total_count,
            request_id: Some(params.request_id),
            error: err_msg,
        };
        if let Ok(json) = serde_json::to_string(&out) {
            let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
        }
    }

    /// Searches workspace people and channels for the Files `Filter by` modal (`From` / `In`),
    /// blending local cached users/conversations with live `search.modules.people` and
    /// `search.modules.channels` results when Desktop `xoxc-` is active.
    pub fn search_filter_entities(&mut self, kind: &str, query: &str) {
        let q = query.trim();
        let q_lower = q.to_ascii_lowercase();
        let include_channels = kind == "in";
        self.state.ensure_avatar_cache_loaded();

        let mut seen_users = std::collections::BTreeSet::new();
        let mut users_out: Vec<crate::model::UserView> = Vec::new();
        let mut seen_channels = std::collections::BTreeSet::new();
        let mut channels_out: Vec<crate::model::CanvasChannelOption> = Vec::new();

        // 1. Live Slack workspace search when typing 1+ chars on Desktop `xoxc-`.
        if !q.is_empty() && !self.state.persisted.demo_mode && self.state.is_authenticated() {
            self.ensure_desktop_org_token_probed();
            let ws_host = self.enterprise_search_host();
            if let Ok(profiles) = slack_api::search_modules_people(ws_host.as_deref(), q, 10) {
                let mut avatar_uids = Vec::new();
                for p in profiles {
                    let uid = p.id.clone();
                    if uid == "USLACKBOT" {
                        continue;
                    }
                    if let Some(existing) = self.state.persisted.users.get(&uid) {
                        let mut merged = p;
                        merged.online = existing.online;
                        self.state.persisted.users.insert(uid.clone(), merged);
                    } else {
                        self.state.persisted.users.insert(uid.clone(), p);
                    }
                    avatar_uids.push(uid);
                }
                self.hydrate_avatars(&avatar_uids, 4);
                for uid in avatar_uids {
                    if seen_users.insert(uid.clone())
                        && let Some(view) = self.state.user_view(&uid)
                    {
                        users_out.push(view);
                    }
                }
            }
            if include_channels
                && let Ok(chans) = slack_api::search_modules_channels(ws_host.as_deref(), q, 10)
            {
                for ch in chans {
                    if seen_channels.insert(ch.id.clone()) {
                        channels_out.push(ch);
                    }
                }
            }
        }

        // 2. Supplement with local cached workspace users (prioritizing DM peers first, then others).
        let mut dm_peer_ids = Vec::new();
        for conv in self.state.persisted.conversations.values() {
            if let Some(uid) = conv.peer_user_id.as_ref()
                && !uid.is_empty()
                && uid != "USLACKBOT"
            {
                dm_peer_ids.push(uid.clone());
            }
        }
        let mut candidate_uids: Vec<String> = dm_peer_ids;
        for uid in self.state.persisted.users.keys() {
            if uid != "USLACKBOT" && !candidate_uids.contains(uid) {
                candidate_uids.push(uid.clone());
            }
        }
        for uid in candidate_uids {
            if users_out.len() >= 18 {
                break;
            }
            if seen_users.contains(&uid) {
                continue;
            }
            if let Some(view) = self.state.user_view(&uid) {
                if view.display_name.is_empty() || view.display_name == view.id {
                    continue;
                }
                let matches = q_lower.is_empty()
                    || view.display_name.to_ascii_lowercase().contains(&q_lower)
                    || view.username.to_ascii_lowercase().contains(&q_lower)
                    || view
                        .title
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(&q_lower));
                if matches && seen_users.insert(uid) {
                    users_out.push(view);
                }
            }
        }

        // 3. Supplement with local channels and group DMs for `In`.
        if include_channels {
            for conv in self.state.persisted.conversations.values() {
                if channels_out.len() >= 18 {
                    break;
                }
                if !matches!(
                    conv.kind,
                    ConversationKind::Channel
                        | ConversationKind::PrivateChannel
                        | ConversationKind::GroupDm
                ) {
                    continue;
                }
                if seen_channels.contains(&conv.id) {
                    continue;
                }
                let clean = conv.name.trim_start_matches('#').to_owned();
                let matches = q_lower.is_empty() || clean.to_ascii_lowercase().contains(&q_lower);
                if matches && seen_channels.insert(conv.id.clone()) {
                    channels_out.push(crate::model::CanvasChannelOption {
                        id: conv.id.clone(),
                        name: clean,
                        is_private: matches!(
                            conv.kind,
                            ConversationKind::PrivateChannel | ConversationKind::GroupDm
                        ),
                    });
                }
            }
        }

        if let Ok(json) = serde_json::to_string(&SidebarOutbound::FilterEntityResults {
            kind: kind.to_owned(),
            query: q.to_owned(),
            users: users_out,
            channels: channels_out,
        }) {
            let _ = host::post_view_message(SIDEBAR_VIEW_ID, &json);
        }
    }

    /// Indexes any Slack Files or Canvases attached or linked inside synced channel/DM messages.
    pub fn harvest_files_from_messages(&mut self, msgs: &[Message]) {
        let mut discovered: Vec<SlackFile> = Vec::new();
        for msg in msgs {
            for att in &msg.attachments {
                let fid = att
                    .file_id
                    .clone()
                    .or_else(|| slack_files::parse_slack_file_url(&att.url));
                if let Some(id) = fid {
                    let is_canvas = att.badge.as_deref() == Some("Canvas")
                        || att.url.contains("/docs/")
                        || att.url.contains("/canvas/");
                    let kind = if is_canvas {
                        SlackFileKind::Canvas
                    } else if att.badge.as_deref() == Some("PDF") {
                        SlackFileKind::Pdf
                    } else if att.image_url.is_some() {
                        SlackFileKind::Image
                    } else {
                        SlackFileKind::Document
                    };
                    discovered.push(SlackFile {
                        id,
                        title: att.title.clone().unwrap_or_else(|| {
                            if is_canvas {
                                "Slack Canvas".into()
                            } else {
                                "Slack File".into()
                            }
                        }),
                        name: att.title.clone().unwrap_or_default(),
                        kind,
                        filetype: if is_canvas {
                            "quip".into()
                        } else {
                            String::new()
                        },
                        pretty_type: att.site_name.clone().unwrap_or_else(|| {
                            if is_canvas {
                                "Canvas".into()
                            } else {
                                "File".into()
                            }
                        }),
                        mimetype: if is_canvas {
                            "application/vnd.slack-docs".into()
                        } else {
                            String::new()
                        },
                        size: 0,
                        user_id: msg.user_id.clone(),
                        author_name: msg.author_name.clone(),
                        created: msg
                            .ts
                            .split('.')
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        updated: msg
                            .ts
                            .split('.')
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        url_private: None,
                        url_private_download: None,
                        permalink: (!att.url.is_empty()).then(|| att.url.clone()),
                        preview_text: att.text.clone(),
                        channels: vec![msg.channel_id.clone()],
                        is_starred: false,
                        is_canvas,
                        read_time_min: None,
                        last_viewed_at: None,
                        header_image_url: None,
                        ..SlackFile::default()
                    });
                }
            }
            for url in link_preview::extract_urls(&msg.text) {
                if let Some(id) = slack_files::parse_slack_file_url(&url)
                    && !self.state.persisted.files.contains_key(&id)
                    && !discovered.iter().any(|f| f.id == id)
                {
                    let is_canvas = url.contains("/docs/") || url.contains("/canvas/");
                    discovered.push(SlackFile {
                        id: id.clone(),
                        title: if is_canvas {
                            format!("Slack Canvas ({id})")
                        } else {
                            format!("Slack File ({id})")
                        },
                        kind: if is_canvas {
                            SlackFileKind::Canvas
                        } else {
                            SlackFileKind::Document
                        },
                        filetype: if is_canvas {
                            "quip".into()
                        } else {
                            String::new()
                        },
                        pretty_type: if is_canvas {
                            "Canvas".into()
                        } else {
                            "File".into()
                        },
                        user_id: msg.user_id.clone(),
                        author_name: msg.author_name.clone(),
                        created: msg
                            .ts
                            .split('.')
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        updated: msg
                            .ts
                            .split('.')
                            .next()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        permalink: Some(url),
                        channels: vec![msg.channel_id.clone()],
                        is_canvas,
                        ..SlackFile::default()
                    });
                }
            }
        }
        if !discovered.is_empty() {
            self.state.upsert_files(discovered);
        }
    }

    /// Opens a Slack Canvas or File as a keyed, splittable OpenIDEA editor tab (`web/file.html`).
    pub fn open_file_tab(
        &mut self,
        file_id: &str,
        fallback_url: Option<&str>,
        focus: bool,
        split: bool,
        _ctx: &Invocation,
    ) -> Result<(), Error> {
        self.state.ensure_loaded();
        self.state.ensure_file_cache_loaded();
        let fid = file_id.trim();
        if fid.is_empty() {
            return Err(Error::Invalid("file id must not be empty".into()));
        }
        if !self.state.persisted.files.contains_key(fid) {
            let is_canvas =
                fallback_url.is_none_or(|u| u.contains("/docs/") || u.contains("/canvas/"));
            self.state.upsert_files(vec![SlackFile {
                id: fid.to_owned(),
                title: if is_canvas {
                    format!("Slack Canvas ({fid})")
                } else {
                    format!("Slack File ({fid})")
                },
                kind: if is_canvas {
                    SlackFileKind::Canvas
                } else {
                    SlackFileKind::Document
                },
                pretty_type: if is_canvas {
                    "Canvas".into()
                } else {
                    "File".into()
                },
                permalink: fallback_url.map(str::to_owned),
                is_canvas,
                ..SlackFile::default()
            }]);
        }
        self.state.record_file_viewed(fid, Self::now_epoch_sec());
        self.state.save();

        let tab_key = format!("file:{fid}");
        let initial_title = slack_files::format_tab_title(
            &self
                .state
                .persisted
                .files
                .get(fid)
                .map(|f| f.title.clone())
                .unwrap_or_else(|| format!("Slack File {fid}")),
        );
        let mut tab = WebTab::new(FILE_TAB_ID, &tab_key, &initial_title);
        tab.params = Some(
            serde_json::json!({
                "tabKey": tab_key,
                "fileId": fid,
            })
            .to_string(),
        );
        tab.focus = focus;
        tab.placement = if split {
            TabPlacement::SplitRight
        } else {
            TabPlacement::Active
        };
        host::open_web_tab(&tab)?;
        self.state.open_file_tabs.insert(fid.to_owned());
        self.state.visible_file_tabs.insert(fid.to_owned());
        self.register_canvas_live_watch(fid);

        // Cache-first: immediately push whatever is already cached in memory / `files_cache.json`
        // so reopening a previously viewed Canvas renders in <10ms with zero loading screen.
        let already_cached =
            self.state.file_contents.get(fid).is_some_and(|c| {
                c.loaded && (c.has_preview_content() || c.missing_scope.is_some())
            });
        self.push_file_tab_snapshot(fid);

        if !already_cached {
            self.load_file_content(fid, false);
            if let Some(updated_raw) = self.state.persisted.files.get(fid).map(|f| f.title.clone())
            {
                let updated_title = slack_files::format_tab_title(&updated_raw);
                if updated_title != initial_title {
                    let _ = host::update_web_tab(
                        FILE_TAB_ID,
                        &tab_key,
                        &WebTabPatch {
                            title: Some(updated_title),
                            ..WebTabPatch::default()
                        },
                    );
                }
            }
            self.push_file_tab_snapshot(fid);
        }
        self.sync_file_favorites(false);
        self.push_sidebar_snapshot();
        Ok(())
    }

    pub fn push_file_tab_snapshot(&self, file_id: &str) {
        self.push_file_tab_snapshot_inner(file_id, true);
    }

    pub fn push_file_tab_snapshot_metadata_only(&self, file_id: &str) {
        self.push_file_tab_snapshot_inner(file_id, false);
    }

    fn push_file_tab_snapshot_inner(&self, file_id: &str, send_media_chunks: bool) {
        const INLINE_MEDIA_DATA_URL_LIMIT: usize = 3 * 1024 * 1024;
        const MEDIA_CHUNK_BYTES: usize = 2 * 1024 * 1024;

        let mut snap = self.state.file_tab_snapshot(file_id);
        let tab_key = format!("file:{file_id}");
        let mut chunked_transfer: Option<(String, String, String)> = None;

        if let Some(ref data_url) = snap.media_data_url
            && data_url.len() > INLINE_MEDIA_DATA_URL_LIMIT
            && let Some((prefix, b64)) = data_url.split_once(";base64,")
        {
            let mime = prefix
                .strip_prefix("data:")
                .unwrap_or("application/pdf")
                .to_owned();
            let transfer_id = format!("{file_id}:{}", b64.len());
            snap.media_chunked = true;
            snap.media_mime = Some(mime.clone());
            snap.media_transfer_id = Some(transfer_id.clone());
            if send_media_chunks {
                chunked_transfer = Some((transfer_id, mime, b64.to_owned()));
            }
            snap.media_data_url = None;
        }

        if let Ok(json) = serde_json::to_string(&FileTabOutbound::State {
            snapshot: Box::new(snap),
        }) {
            let _ = host::post_tab_message(FILE_TAB_ID, &tab_key, &json);
        }

        if let Some((transfer_id, mime, b64)) = chunked_transfer {
            let bytes = b64.as_bytes();
            let total_chunks = bytes.len().div_ceil(MEDIA_CHUNK_BYTES).max(1) as u32;
            for (idx, slice) in bytes.chunks(MEDIA_CHUNK_BYTES).enumerate() {
                if let Ok(chunk_str) = std::str::from_utf8(slice)
                    && let Ok(json) = serde_json::to_string(&FileTabOutbound::MediaChunk {
                        transfer_id: transfer_id.clone(),
                        mime: mime.clone(),
                        chunk_index: idx as u32,
                        total_chunks,
                        data: chunk_str.to_owned(),
                    })
                {
                    let _ = host::post_tab_message(FILE_TAB_ID, &tab_key, &json);
                }
            }
        }
    }

    /// Registers a live Canvas viewer (`files.open`) when Desktop `xoxc-` is active and arms
    /// the lightweight 4-second visible-Canvas sync timer so edits made in native Slack on
    /// another laptop sync automatically into open OpenIDEA Canvas tabs.
    fn register_canvas_live_watch(&mut self, file_id: &str) {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        let is_canvas = self
            .state
            .persisted
            .files
            .get(file_id)
            .is_none_or(|f| f.is_canvas);
        if !is_canvas {
            return;
        }
        if slack_api::is_desktop_api_preferred()
            && self
                .state
                .subscribed_canvas_files
                .insert(file_id.to_owned())
        {
            let ws_host = self.workspace_host().map(str::to_owned);
            let now_ms = Self::now_epoch_sec().saturating_mul(1_000);
            let _ = slack_api::open_canvas_viewer(ws_host.as_deref(), file_id, now_ms);
        }
        let _ = host::schedule(TIMER_CANVAS_POLL, CANVAS_LIVE_POLL_INTERVAL_MS);
    }

    /// Lightweight background refresh for an open Canvas tab triggered by RTM `document_update`
    /// / `file_change`: re-downloads fresh Canvas HTML (`url_private_download`) and pushes updated
    /// state to the open tab without wiping existing linked-file/image metadata.
    pub fn refresh_open_canvas_live(&mut self, file_id: &str) {
        self.state.ensure_file_cache_loaded();
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        let Some(download_url) = self.state.persisted.files.get(file_id).and_then(|f| {
            f.url_private_download
                .clone()
                .or_else(|| f.url_private.clone())
        }) else {
            return;
        };
        let _task = host::begin_task("Syncing live Canvas update…", false);
        let Ok((bytes, _)) = slack_api::download_private_file(&download_url) else {
            return;
        };
        let raw = String::from_utf8_lossy(&bytes);
        let clean_html = slack_files::sanitize_canvas_html(&raw);
        let md = slack_files::canvas_html_to_markdown(&raw);
        if clean_html.is_empty() && md.is_empty() {
            return;
        }
        let mut entry = self
            .state
            .file_contents
            .get(file_id)
            .cloned()
            .unwrap_or_default();
        if entry.content_html.as_deref() == Some(clean_html.as_str())
            && entry.content_markdown.as_deref() == Some(md.as_str())
        {
            return;
        }
        entry.loaded = true;
        entry.last_error = None;
        if !clean_html.is_empty() {
            entry.content_html = Some(clean_html);
        }
        if !md.is_empty() {
            let mins = slack_files::estimate_read_time_min(&md);
            if let Some(f) = self.state.persisted.files.get_mut(file_id) {
                f.updated = Self::now_epoch_sec();
                f.read_time_min = Some(mins);
            }
            entry.content_markdown = Some(md);
        }
        self.state.file_contents.insert(file_id.to_owned(), entry);
        self.state.save_file_cache();
        self.state.save();
        self.push_file_tab_snapshot(file_id);
    }

    /// Synchronizes the user's authoritative starred File & Canvas IDs from Slack
    /// (`files.favorites.list`) and pushes updated snapshots to the sidebar and open file tabs.
    pub fn sync_file_favorites(&mut self, force: bool) {
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        let now = Self::now_epoch_sec();
        if !force && now.saturating_sub(self.state.last_favorites_sync_sec) < 8 {
            return;
        }
        self.state.last_favorites_sync_sec = now;
        let ws_host = self.workspace_host().map(str::to_owned);
        let Ok(ids) = slack_api::list_file_favorites(ws_host.as_deref()) else {
            return;
        };
        if self.state.apply_remote_file_favorites(ids) {
            self.state.save();
            self.push_sidebar_snapshot();
            let open_ids: Vec<String> = self.state.open_file_tabs.iter().cloned().collect();
            for fid in open_ids {
                self.push_file_tab_snapshot_metadata_only(&fid);
            }
        }
    }

    /// Optimistically toggles a file/Canvas star locally and persists the change to Slack
    /// (`files.favorites.add` / `files.favorites.remove`, with `stars.add` / `stars.remove`
    /// fallback), rolling back cleanly if Slack rejects the write.
    pub fn toggle_and_sync_file_star(&mut self, file_id: &str) {
        let next_starred = self.state.toggle_file_star(file_id);
        self.state.save();
        self.push_sidebar_snapshot();
        // Always push to the file tab key even if `open_file_tabs` was cleared by a plugin reload
        // (the host safely ignores tab messages when no matching tab is currently open).
        self.push_file_tab_snapshot_metadata_only(file_id);
        if self.state.persisted.demo_mode || !self.state.is_authenticated() {
            return;
        }
        self.maybe_proactively_refresh_slack_oauth();
        let ws_host = self.workspace_host().map(str::to_owned);
        let res = slack_api::set_file_favorite(ws_host.as_deref(), file_id, next_starred);
        let res = match res {
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::set_file_favorite(ws_host.as_deref(), file_id, next_starred)
            }
            other => other,
        };
        if let Err(err) = res {
            // Roll back optimistic star if Slack rejected the update.
            self.state.set_file_starred(file_id, !next_starred);
            self.state.save();
            self.push_sidebar_snapshot();
            self.push_file_tab_snapshot_metadata_only(file_id);
            let tab_key = format!("file:{file_id}");
            let _ = host::post_tab_message(
                FILE_TAB_ID,
                &tab_key,
                &serde_json::to_string(&FileTabOutbound::Error {
                    message: format!("Could not sync star with Slack: {}", err.message()),
                })
                .unwrap_or_default(),
            );
        }
    }

    pub fn load_file_content(&mut self, file_id: &str, force: bool) {
        self.state.ensure_file_cache_loaded();
        if self.state.persisted.demo_mode {
            return;
        }
        if !force
            && self
                .state
                .file_contents
                .get(file_id)
                .is_some_and(|c| c.loaded && (c.has_preview_content() || c.missing_scope.is_some()))
        {
            return;
        }
        if !self.state.is_authenticated() {
            return;
        }
        self.maybe_proactively_refresh_slack_oauth();
        let _task = host::begin_task("Loading Slack Canvas / File…", false);
        let ws_host = self.workspace_host().map(str::to_owned);

        let info_res =
            slack_api::fetch_file_info(ws_host.as_deref(), file_id, &self.state.persisted.users);
        let info_res = match info_res {
            Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                slack_api::fetch_file_info(ws_host.as_deref(), file_id, &self.state.persisted.users)
            }
            other => other,
        };
        let mut content = CachedFileContent {
            loaded: true,
            ..CachedFileContent::default()
        };
        match info_res {
            Ok(file) => {
                self.state.upsert_files(vec![file]);
                self.state.persisted.files_missing_scope = None;
            }
            Err(SlackApiError::Api(ref code)) if code == "missing_scope" => {
                content.missing_scope = Some("files:read".into());
                self.state.persisted.files_missing_scope = Some("files:read".into());
                self.state.file_contents.insert(file_id.to_owned(), content);
                self.state.save();
                return;
            }
            Err(err) if err.is_auth_expired() => {
                self.handle_api_error(err);
                content.last_error =
                    Some("Slack session expired — re-sign in to load this file.".into());
                self.state.file_contents.insert(file_id.to_owned(), content);
                return;
            }
            Err(err) => {
                content.last_error = Some(err.message());
            }
        }

        let Some(file) = self.state.persisted.files.get(file_id).cloned() else {
            self.state.file_contents.insert(file_id.to_owned(), content);
            return;
        };

        let mut download_candidates: Vec<String> = Vec::new();
        if let Some(u) = file.url_private_download.clone() {
            download_candidates.push(u);
        }
        if let Some(u) = file.url_private.clone()
            && !download_candidates.iter().any(|existing| existing == &u)
        {
            download_candidates.push(u);
        }

        let mut download_res = None;
        for url in &download_candidates {
            let res = slack_api::download_private_file(url);
            let ok = res.is_ok();
            download_res = Some(res);
            if ok {
                break;
            }
        }

        if let Some(res) = download_res {
            match res {
                Ok((bytes, resp_mime)) => {
                    if file.is_canvas {
                        let raw = String::from_utf8_lossy(&bytes);
                        let clean_html = slack_files::sanitize_canvas_html(&raw);
                        if !clean_html.is_empty() {
                            content.content_html = Some(clean_html.clone());
                        }
                        let md = slack_files::canvas_html_to_markdown(&raw);
                        if !md.is_empty() {
                            let mins = slack_files::estimate_read_time_min(&md);
                            if let Some(stored) = self.state.persisted.files.get_mut(file_id) {
                                stored.read_time_min = Some(mins);
                            }
                            content.content_markdown = Some(md);
                            content.last_error = None;
                        } else if clean_html.is_empty() && content.last_error.is_none() {
                            content.last_error = Some(
                                "Slack returned an empty Canvas response — click Refresh or reconnect Instant Push.".into(),
                            );
                        }

                        // Pre-populate already-cached linked file titles & custom emojis with ZERO network calls.
                        let linked_ids = slack_files::extract_canvas_file_ids(&clean_html, file_id);
                        let mut missing_linked_ids = Vec::new();
                        for rid in linked_ids.into_iter().take(24) {
                            if let Some(f) = self.state.persisted.files.get(&rid) {
                                content.linked_files.insert(
                                    rid,
                                    crate::model::LinkedFileRef {
                                        id: f.id.clone(),
                                        title: f.title.clone(),
                                        is_canvas: f.is_canvas,
                                        permalink: f.permalink.clone(),
                                    },
                                );
                            } else {
                                missing_linked_ids.push(rid);
                            }
                        }
                        // Phase 1 fast render: push the sanitized Canvas immediately so even large
                        // 24-min Canvases appear on screen right away instead of blocking on hydration!
                        self.state
                            .file_contents
                            .insert(file_id.to_owned(), content.clone());
                        self.push_file_tab_snapshot(file_id);

                        // Phase 2 bounded progressive hydration (stops immediately on HTTP 429 / auth expiry).
                        for rid in missing_linked_ids.into_iter().take(8) {
                            match slack_api::fetch_file_info(
                                ws_host.as_deref(),
                                &rid,
                                &self.state.persisted.users,
                            ) {
                                Ok(f) => {
                                    self.state.upsert_files(vec![f.clone()]);
                                    content.linked_files.insert(
                                        rid,
                                        crate::model::LinkedFileRef {
                                            id: f.id,
                                            title: f.title,
                                            is_canvas: f.is_canvas,
                                            permalink: f.permalink,
                                        },
                                    );
                                }
                                Err(SlackApiError::RateLimited { .. }) => break,
                                Err(err) if err.is_auth_expired() => break,
                                Err(_) => {}
                            }
                        }

                        // Hydrate Canvas header/cover image if present on `files.info`.
                        if let Some(ref cover_url) = file.header_image_url
                            && let Some(data_url) = slack_api::fetch_slack_asset_data_url(cover_url)
                        {
                            content.cover_image_data_url = Some(data_url);
                        }

                        // Resolve Canvas author + `@U...` mentions via `users.info` (capped at 8 calls).
                        let mut mention_uids = slack_files::extract_canvas_user_ids(&clean_html);
                        if !file.user_id.is_empty()
                            && !mention_uids.iter().any(|u| u == &file.user_id)
                        {
                            mention_uids.insert(0, file.user_id.clone());
                        }
                        let mut fetched_users = 0usize;
                        for uid in mention_uids {
                            if self.state.persisted.users.contains_key(&uid) || fetched_users >= 8 {
                                continue;
                            }
                            fetched_users += 1;
                            match slack_api::fetch_user_info(ws_host.as_deref(), &uid) {
                                Ok(profile) => {
                                    self.state.persisted.users.insert(uid, profile);
                                }
                                Err(SlackApiError::RateLimited { .. }) => break,
                                Err(err) if err.is_auth_expired() => break,
                                Err(_) => {}
                            }
                        }
                        if !file.user_id.is_empty()
                            && let Some(author) = self.state.persisted.users.get(&file.user_id)
                            && let Some(stored) = self.state.persisted.files.get_mut(file_id)
                        {
                            stored.author_name = author.display_name.clone();
                        }

                        // Resolve `#C...` channel mentions via `conversations.info` (capped at 10 calls).
                        let mut fetched_channels = 0usize;
                        for cid in slack_files::extract_canvas_channel_ids(&clean_html) {
                            if self.state.persisted.conversations.contains_key(&cid)
                                || content.resolved_channels.contains_key(&cid)
                            {
                                continue;
                            }
                            if fetched_channels >= 10 {
                                break;
                            }
                            fetched_channels += 1;
                            match slack_api::fetch_channel_name(ws_host.as_deref(), &cid) {
                                Ok(name) => {
                                    content.resolved_channels.insert(cid, name);
                                }
                                Err(SlackApiError::RateLimited { .. }) => break,
                                Err(err) if err.is_auth_expired() => break,
                                Err(_) => {}
                            }
                        }

                        // Hydrate inline `<img>` assets from Slack hosts into CSP-safe `data:` URLs (max 6).
                        for img_url in slack_files::extract_canvas_image_urls(&clean_html)
                            .into_iter()
                            .take(6)
                        {
                            if let Some(data_url) = slack_api::fetch_slack_asset_data_url(&img_url)
                            {
                                content.inline_images.insert(img_url, data_url);
                            }
                        }

                        // Hydrate uncached custom workspace emojis referenced in title/body/linked titles.
                        let mut emoji_scan =
                            String::with_capacity(file.title.len() + clean_html.len() + 256);
                        emoji_scan.push_str(&file.title);
                        emoji_scan.push(' ');
                        for lf in content.linked_files.values() {
                            emoji_scan.push_str(&lf.title);
                            emoji_scan.push(' ');
                        }
                        emoji_scan.push_str(&clean_html);
                        let emoji_names = slack_files::extract_custom_emoji_names(&emoji_scan);
                        self.hydrate_custom_emojis(emoji_names, 16);
                    } else if file.kind == SlackFileKind::Image {
                        let mime = if resp_mime.starts_with("image/") {
                            resp_mime
                        } else {
                            slack_api::sniff_image_mime(&bytes).to_owned()
                        };
                        content.media_data_url = Some(format!(
                            "data:{mime};base64,{}",
                            slack_api::base64_standard_encode(&bytes)
                        ));
                        content.last_error = None;
                    } else if file.kind == SlackFileKind::Pdf {
                        let head = &bytes[..bytes.len().min(1024)];
                        let has_pdf_magic = head.windows(5).any(|w| w == b"%PDF-");
                        if has_pdf_magic {
                            content.media_data_url = Some(format!(
                                "data:application/pdf;base64,{}",
                                slack_api::base64_standard_encode(&bytes)
                            ));
                            content.last_error = None;
                        } else {
                            content.last_error = Some(
                                "Slack did not return valid PDF bytes — click Refresh or Open in Slack."
                                    .into(),
                            );
                        }
                    } else if slack_files::is_text_like_file(&file) {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        if matches!(
                            file.filetype.to_ascii_lowercase().as_str(),
                            "markdown" | "md" | "post"
                        ) {
                            content.content_markdown = Some(text);
                        } else {
                            content.content_code = Some(text);
                        }
                        content.last_error = None;
                    }
                }
                Err(err) => {
                    if content.last_error.is_none() {
                        content.last_error = Some(err.message());
                    }
                }
            }
        }
        if content.content_markdown.is_none()
            && content.content_code.is_none()
            && content.media_data_url.is_none()
            && let Some(prev) = &file.preview_text
        {
            if file.is_canvas {
                content.content_markdown = Some(prev.clone());
            } else {
                content.content_code = Some(prev.clone());
            }
        }

        self.state.file_contents.insert(file_id.to_owned(), content);
        self.state.save_file_cache();
        self.state.save();
    }

    /// Downloads a Slack file (PDF, PNG, image, document, code, or Markdown export of a Canvas)
    /// directly into `~/Downloads`, deconflicting existing filenames (`name (1).ext`) and reusing
    /// already-cached bytes when available.
    pub fn download_slack_file(
        &mut self,
        file_id: &str,
        fallback_url: Option<&str>,
    ) -> Result<(String, String), String> {
        self.state.ensure_file_cache_loaded();
        let _task = host::begin_task("Downloading Slack file…", false);

        if !self.state.persisted.demo_mode && self.state.is_authenticated() {
            let needs_info = self
                .state
                .persisted
                .files
                .get(file_id)
                .is_none_or(|f| f.url_private_download.is_none() && f.url_private.is_none());
            if needs_info {
                self.maybe_proactively_refresh_slack_oauth();
                let ws_host = self.workspace_host().map(str::to_owned);
                let res = slack_api::fetch_file_info(
                    ws_host.as_deref(),
                    file_id,
                    &self.state.persisted.users,
                );
                let res = match res {
                    Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                        slack_api::fetch_file_info(
                            ws_host.as_deref(),
                            file_id,
                            &self.state.persisted.users,
                        )
                    }
                    other => other,
                };
                if let Ok(fresh) = res {
                    self.state.upsert_files(vec![fresh]);
                    self.state.save();
                }
            }
        }

        let file = self
            .state
            .persisted
            .files
            .get(file_id)
            .cloned()
            .unwrap_or_else(|| SlackFile {
                id: file_id.to_owned(),
                title: file_id.to_owned(),
                url_private_download: fallback_url.map(str::to_owned),
                ..SlackFile::default()
            });

        let bytes: Vec<u8> = if file.is_canvas {
            if self
                .state
                .file_contents
                .get(file_id)
                .and_then(|c| c.content_markdown.as_deref())
                .is_none()
            {
                self.load_file_content(file_id, false);
            }
            self.state
                .file_contents
                .get(file_id)
                .and_then(|c| c.content_markdown.as_deref())
                .map(|md| md.as_bytes().to_vec())
                .ok_or_else(|| {
                    "Could not export Canvas Markdown — click Refresh and try again.".to_owned()
                })?
        } else if let Some(cached_bytes) = self
            .state
            .file_contents
            .get(file_id)
            .and_then(|c| c.media_data_url.as_deref())
            .and_then(slack_files::base64_standard_decode)
        {
            cached_bytes
        } else if let Some(cached_text) = self
            .state
            .file_contents
            .get(file_id)
            .and_then(|c| c.content_code.as_deref().or(c.content_markdown.as_deref()))
        {
            cached_text.as_bytes().to_vec()
        } else if self.state.persisted.demo_mode {
            format!("Demo Slack file: {}\n", file.title).into_bytes()
        } else {
            let mut candidates: Vec<String> = Vec::new();
            for u in [
                file.url_private_download.as_deref(),
                file.url_private.as_deref(),
                fallback_url,
            ]
            .into_iter()
            .flatten()
            {
                if u.starts_with("https://") && !candidates.iter().any(|c| c == u) {
                    candidates.push(u.to_owned());
                }
            }
            if candidates.is_empty() {
                if let Some(perm) = file.permalink.as_deref() {
                    let _ = host::open_url(perm);
                }
                return Err("No downloadable URL available for this Slack file.".into());
            }
            let mut downloaded: Option<Vec<u8>> = None;
            let mut last_err: Option<SlackApiError> = None;
            for url in &candidates {
                match slack_api::download_private_file(url) {
                    Ok((b, _)) if !b.is_empty() => {
                        downloaded = Some(b);
                        break;
                    }
                    Ok(_) => {
                        last_err = Some(SlackApiError::Transport(
                            "Slack returned empty file bytes.".into(),
                        ));
                    }
                    Err(err) => {
                        last_err = Some(err);
                    }
                }
            }
            match downloaded {
                Some(b) => b,
                None => {
                    let msg = last_err
                        .map(|e| e.message())
                        .unwrap_or_else(|| "Failed to download file from Slack.".into());
                    if msg.contains("16 MiB")
                        && let Some(u) = candidates.first().or(file.permalink.as_ref())
                    {
                        let _ = host::open_url(u);
                        host::notify(
                            NotificationLevel::Info,
                            "Opening Large File in Browser",
                            "File exceeds 16 MiB plugin limit — opened in browser to download.",
                        );
                    }
                    return Err(msg);
                }
            }
        };

        let downloads_dir = self
            .state
            .downloads_dir_override
            .as_deref()
            .unwrap_or("~/Downloads")
            .trim_end_matches('/');
        let base_name = slack_files::sanitize_download_filename(
            &file.name,
            &file.title,
            &file.filetype,
            &file.mimetype,
            file.is_canvas,
        );
        let (stem, ext) = slack_files::split_filename_for_suffix(&base_name);
        let mut chosen_name = base_name.clone();
        let mut dest_path = format!("{downloads_dir}/{chosen_name}");
        for n in 1..=99u32 {
            match host::fs::stat(&dest_path) {
                Ok(_) => {
                    chosen_name = format!("{stem} ({n}){ext}");
                    dest_path = format!("{downloads_dir}/{chosen_name}");
                }
                Err(_) => break,
            }
        }

        match host::fs::write_bytes(&dest_path, &bytes) {
            Ok(()) => {
                host::notify(
                    NotificationLevel::Info,
                    "Downloaded to ~/Downloads",
                    &chosen_name,
                );
                Ok((dest_path, chosen_name))
            }
            Err(Error::Denied(_)) => {
                let _ = host::open_permissions();
                let msg =
                    "Grant ~/Downloads write access in Plugin Permissions to download Slack files."
                        .to_owned();
                host::notify(
                    NotificationLevel::Warning,
                    "Downloads Permission Needed",
                    &msg,
                );
                Err(msg)
            }
            Err(err) => {
                let msg = format!("Could not save {chosen_name}: {err:?}");
                host::notify(NotificationLevel::Error, "Slack Download Failed", &msg);
                Err(msg)
            }
        }
    }

    fn create_and_open_canvas(&mut self, title: &str, ctx: &Invocation) -> Result<(), Error> {
        let initial_md = format!("# {title}\n\n## Context\n\n");
        let canvas_id = if self.state.persisted.demo_mode {
            self.state.next_demo_seq += 1;
            let id = format!("F0DEMO_{}", self.state.next_demo_seq);
            let now = Self::now_epoch_sec();
            self.state.upsert_files(vec![SlackFile {
                id: id.clone(),
                title: title.to_owned(),
                name: format!("{title}.canvas"),
                kind: SlackFileKind::Canvas,
                filetype: "quip".into(),
                pretty_type: "Canvas".into(),
                mimetype: "application/vnd.slack-docs".into(),
                size: initial_md.len() as u64,
                user_id: "U_ME".into(),
                author_name: "You".into(),
                created: now,
                updated: now,
                is_canvas: true,
                read_time_min: Some(1),
                ..SlackFile::default()
            }]);
            self.state.file_contents.insert(
                id.clone(),
                CachedFileContent {
                    content_markdown: Some(initial_md),
                    loaded: true,
                    ..CachedFileContent::default()
                },
            );
            id
        } else {
            self.maybe_proactively_refresh_slack_oauth();
            let ws_host = self.workspace_host().map(str::to_owned);
            let res = slack_api::create_canvas(ws_host.as_deref(), title, &initial_md);
            let res = match res {
                Err(err) if err.is_auth_expired() && self.try_refresh_slack_oauth() => {
                    slack_api::create_canvas(ws_host.as_deref(), title, &initial_md)
                }
                other => other,
            };
            match res {
                Ok(id) => {
                    let now = Self::now_epoch_sec();
                    let me_uid = self
                        .state
                        .persisted
                        .workspace
                        .as_ref()
                        .map(|w| w.user_id.clone())
                        .unwrap_or_default();
                    let me_name = self
                        .state
                        .persisted
                        .workspace
                        .as_ref()
                        .map(|w| w.user_name.clone())
                        .unwrap_or_else(|| "You".into());
                    self.state.upsert_files(vec![SlackFile {
                        id: id.clone(),
                        title: title.to_owned(),
                        kind: SlackFileKind::Canvas,
                        filetype: "quip".into(),
                        pretty_type: "Canvas".into(),
                        mimetype: "application/vnd.slack-docs".into(),
                        size: initial_md.len() as u64,
                        user_id: me_uid,
                        author_name: me_name,
                        created: now,
                        updated: now,
                        is_canvas: true,
                        read_time_min: Some(1),
                        ..SlackFile::default()
                    }]);
                    self.state.file_contents.insert(
                        id.clone(),
                        CachedFileContent {
                            content_markdown: Some(initial_md),
                            loaded: true,
                            ..CachedFileContent::default()
                        },
                    );
                    id
                }
                Err(SlackApiError::Api(ref code)) if code == "missing_scope" => {
                    self.state.persisted.files_missing_scope = Some("canvases:write".into());
                    self.state.save();
                    self.push_sidebar_snapshot();
                    return Err(Error::Failed(
                        "Missing Slack `canvases:write` scope — click Grant Files & Canvases access in the Files tab."
                            .into(),
                    ));
                }
                Err(err) => {
                    let msg = err.message();
                    self.handle_api_error(err);
                    self.push_sidebar_snapshot();
                    return Err(Error::Failed(msg));
                }
            }
        };
        self.open_file_tab(&canvas_id, None, true, false, ctx)
    }

    fn pick_file_id(&self, title: &str) -> Result<Option<String>, Error> {
        let items: Vec<PickItem> = self
            .state
            .sorted_files()
            .into_iter()
            .map(|f| PickItem {
                key: f.id,
                label: f.title,
                description: Some(format!("{} · {}", f.pretty_type, f.author_name)),
            })
            .collect();
        if items.is_empty() {
            host::notify(
                NotificationLevel::Info,
                "Slack Files",
                "No Slack Canvases or Files synced yet. Open the Slack Sidebar › Files tab to load them.",
            );
            return Ok(None);
        }
        host::pick(title, &items)
    }

    fn handle_file_tab_command(
        &mut self,
        file_id: &str,
        cmd: FileTabCommand,
        ctx: &Invocation,
    ) -> Result<(), Error> {
        self.state.ensure_file_cache_loaded();
        // Receiving any message from a file tab proves it is open (handles tabs that remained open
        // across a plugin reload without re-emitting `Ready`).
        self.state.open_file_tabs.insert(file_id.to_owned());
        let tab_key = format!("file:{file_id}");
        match cmd {
            FileTabCommand::Ready => {
                self.state.open_file_tabs.insert(file_id.to_owned());
                self.state.visible_file_tabs.insert(file_id.to_owned());
                // Cache-first: ALWAYS push the cached snapshot immediately (instant open from
                // `files_cache.json` or memory, zero blocking on "Loading Slack Canvas / File…").
                self.push_file_tab_snapshot(file_id);
                if !self.state.file_contents.get(file_id).is_some_and(|c| {
                    c.loaded
                        && (c.has_preview_content()
                            || c.missing_scope.is_some()
                            || c.last_error.is_some())
                }) {
                    self.load_file_content(file_id, false);
                    self.push_file_tab_snapshot(file_id);
                }
                self.register_canvas_live_watch(file_id);
            }
            FileTabCommand::Refresh => {
                self.load_file_content(file_id, true);
                if let Some(raw_title) = self
                    .state
                    .persisted
                    .files
                    .get(file_id)
                    .map(|f| f.title.clone())
                {
                    let _ = host::update_web_tab(
                        FILE_TAB_ID,
                        &tab_key,
                        &WebTabPatch {
                            title: Some(slack_files::format_tab_title(&raw_title)),
                            ..WebTabPatch::default()
                        },
                    );
                }
                self.push_file_tab_snapshot(file_id);
                self.push_sidebar_snapshot();
            }
            FileTabCommand::ToggleStar => {
                self.toggle_and_sync_file_star(file_id);
            }
            FileTabCommand::SaveCanvas {
                markdown,
                operations,
                title,
            } => {
                let _task = host::begin_task("Saving Slack Canvas…", false);
                let prev_title = self
                    .state
                    .persisted
                    .files
                    .get(file_id)
                    .map(|f| f.title.clone())
                    .unwrap_or_default();
                let next_title = title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let body_markdown = strip_duplicate_canvas_title_heading(
                    &markdown,
                    next_title.as_deref().or(Some(&prev_title)),
                );

                if !self.state.persisted.demo_mode && self.state.is_authenticated() {
                    self.maybe_proactively_refresh_slack_oauth();
                    let ws_host = self.workspace_host().map(str::to_owned);

                    let run_op = |this: &mut Self, op: &crate::protocol::CanvasEditOperation| {
                        let res = slack_api::edit_canvas_change(ws_host.as_deref(), file_id, op);
                        match res {
                            Err(err) if err.is_auth_expired() && this.try_refresh_slack_oauth() => {
                                slack_api::edit_canvas_change(ws_host.as_deref(), file_id, op)
                            }
                            other => other,
                        }
                    };

                    let mut res: Result<(), SlackApiError> = Ok(());
                    let mut used_surgical = false;
                    if !operations.is_empty() {
                        used_surgical = true;
                        for op in &operations {
                            if let Err(err) = run_op(self, op) {
                                res = Err(err);
                                break;
                            }
                        }
                    }

                    // If no surgical ops were supplied, OR a section-level edit failed because
                    // a section ID moved concurrently, fall back cleanly to full-document replace.
                    let needs_full_fallback = !used_surgical
                        || matches!(
                            &res,
                            Err(err)
                                if matches!(
                                    err.api_code(),
                                    Some("canvas_editing_failed" | "section_not_found")
                                )
                        );
                    if needs_full_fallback {
                        if let Some(ref nt) = next_title
                            && nt != &prev_title
                        {
                            let rename_op = crate::protocol::CanvasEditOperation {
                                operation: "rename".into(),
                                section_id: None,
                                markdown: Some(nt.clone()),
                            };
                            let _ = run_op(self, &rename_op);
                        }
                        let replace_op = crate::protocol::CanvasEditOperation {
                            operation: "replace".into(),
                            section_id: None,
                            markdown: Some(body_markdown.clone()),
                        };
                        res = run_op(self, &replace_op);
                    }

                    if let Err(err) = res {
                        if matches!(err.api_code(), Some("missing_scope")) {
                            let entry = self
                                .state
                                .file_contents
                                .entry(file_id.to_owned())
                                .or_default();
                            entry.missing_scope = Some("canvases:write".into());
                            self.push_file_tab_snapshot(file_id);
                        }
                        let msg = if matches!(err.api_code(), Some("missing_scope")) {
                            "Missing `canvases:write` scope — click Grant Files & Canvases Access to save edits."
                                .to_owned()
                        } else if err.is_auth_expired() {
                            "Slack OAuth token expired (needed for canvases.edit) — click Re-sign In to refresh."
                                .to_owned()
                        } else {
                            err.message()
                        };
                        let _ = host::post_tab_message(
                            FILE_TAB_ID,
                            &tab_key,
                            &serde_json::to_string(&FileTabOutbound::Error { message: msg })
                                .unwrap_or_default(),
                        );
                        return Ok(());
                    }
                }

                let mins = slack_files::estimate_read_time_min(&markdown);
                let mut title_changed = false;
                if let Some(f) = self.state.persisted.files.get_mut(file_id) {
                    f.updated = Self::now_epoch_sec();
                    f.read_time_min = Some(mins);
                    if let Some(ref nt) = next_title
                        && nt != &f.title
                    {
                        f.title = nt.clone();
                        title_changed = true;
                    }
                }
                if title_changed && let Some(ref nt) = next_title {
                    let _ = host::update_web_tab(
                        FILE_TAB_ID,
                        &tab_key,
                        &WebTabPatch {
                            title: Some(slack_files::format_tab_title(nt)),
                            ..WebTabPatch::default()
                        },
                    );
                }

                // Preserve existing rich metadata (linked files, inline images, resolved channels,
                // custom emojis) while updating cached Markdown & refreshing fresh Canvas HTML/section IDs
                // only if Slack's CDN already reflects the updated HTML (never clobbering freshly saved
                // Markdown with a stale pre-edit CDN snapshot).
                let mut updated_cache = self
                    .state
                    .file_contents
                    .get(file_id)
                    .cloned()
                    .unwrap_or_default();
                let prev_html = updated_cache.content_html.clone();
                updated_cache.loaded = true;
                updated_cache.last_error = None;
                updated_cache.missing_scope = None;
                updated_cache.content_markdown = Some(markdown);
                if !self.state.persisted.demo_mode
                    && let Some(download_url) =
                        self.state.persisted.files.get(file_id).and_then(|f| {
                            f.url_private_download
                                .clone()
                                .or_else(|| f.url_private.clone())
                        })
                    && let Ok((bytes, _)) = slack_api::download_private_file(&download_url)
                {
                    let raw = String::from_utf8_lossy(&bytes);
                    let clean_html = slack_files::sanitize_canvas_html(&raw);
                    if !clean_html.is_empty() && prev_html.as_deref() != Some(clean_html.as_str()) {
                        updated_cache.content_html = Some(clean_html);
                    } else if operations.is_empty() {
                        updated_cache.content_html = None;
                    }
                } else if operations.is_empty() {
                    updated_cache.content_html = None;
                }
                self.state
                    .file_contents
                    .insert(file_id.to_owned(), updated_cache);
                self.state.save_file_cache();
                self.state.save();
                let _ = host::post_tab_message(
                    FILE_TAB_ID,
                    &tab_key,
                    &serde_json::to_string(&FileTabOutbound::Saved).unwrap_or_default(),
                );
                self.push_file_tab_snapshot(file_id);
                self.push_sidebar_snapshot();
            }
            FileTabCommand::SetCanvasFontSize { font_size } => {
                match font_size {
                    Some(px) => {
                        self.state
                            .persisted
                            .tab_font_sizes
                            .insert(tab_key.clone(), px.clamp(10, 28));
                    }
                    None => {
                        self.state.persisted.tab_font_sizes.remove(&tab_key);
                    }
                }
                self.state.save();
                self.push_file_tab_snapshot(file_id);
            }
            FileTabCommand::CopyText { text } => {
                let _ = host::copy_to_clipboard(&text);
            }
            FileTabCommand::OpenExternal { url } => {
                let _ = host::open_url(&url);
            }
            FileTabCommand::OpenFile {
                file_id: target_id,
                url,
                split,
            } => {
                let resolved = target_id
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| url.as_deref().and_then(slack_files::parse_slack_file_url));
                if let Some(fid) = resolved {
                    self.open_file_tab(&fid, url.as_deref(), true, split, ctx)?;
                } else if let Some(u) = url {
                    let _ = host::open_url(&u);
                }
            }
            FileTabCommand::DownloadFile => match self.download_slack_file(file_id, None) {
                Ok((path, filename)) => {
                    if let Ok(json) =
                        serde_json::to_string(&FileTabOutbound::Downloaded { path, filename })
                    {
                        let _ = host::post_tab_message(FILE_TAB_ID, &tab_key, &json);
                    }
                }
                Err(message) => {
                    if let Ok(json) = serde_json::to_string(&FileTabOutbound::Error { message }) {
                        let _ = host::post_tab_message(FILE_TAB_ID, &tab_key, &json);
                    }
                }
            },
            FileTabCommand::SearchMentions { kind, query } => {
                let q = query.trim();
                let mut found_users = Vec::new();
                let mut found_channels = Vec::new();
                if !q.is_empty() && !self.state.persisted.demo_mode && self.state.is_authenticated()
                {
                    self.ensure_desktop_org_token_probed();
                    let ws_host = self.enterprise_search_host();
                    if kind == "user" {
                        if let Ok(profiles) =
                            slack_api::search_modules_people(ws_host.as_deref(), q, 12)
                        {
                            self.state.ensure_avatar_cache_loaded();
                            let mut avatar_uids = Vec::new();
                            for p in profiles {
                                let uid = p.id.clone();
                                if let Some(existing) = self.state.persisted.users.get(&uid) {
                                    let mut merged = p;
                                    merged.online = existing.online;
                                    self.state.persisted.users.insert(uid.clone(), merged);
                                } else {
                                    self.state.persisted.users.insert(uid.clone(), p);
                                }
                                avatar_uids.push(uid);
                            }
                            self.hydrate_avatars(&avatar_uids, 4);
                            for uid in &avatar_uids {
                                if let Some(view) = self.state.user_view(uid) {
                                    found_users.push(view);
                                }
                            }
                        }
                    } else if kind == "channel"
                        && let Ok(chans) =
                            slack_api::search_modules_channels(ws_host.as_deref(), q, 12)
                    {
                        found_channels = chans;
                    }
                }
                if let Ok(json) = serde_json::to_string(&FileTabOutbound::MentionSearchResults {
                    kind,
                    query: q.to_owned(),
                    users: found_users,
                    channels: found_channels,
                }) {
                    let _ = host::post_tab_message(FILE_TAB_ID, &tab_key, &json);
                }
            }
            FileTabCommand::AuthorizeFilesScopes => {
                let needs_files_read = self
                    .state
                    .file_contents
                    .get(file_id)
                    .and_then(|c| c.missing_scope.as_deref())
                    == Some("files:read");
                let extra: &[&str] = if needs_files_read {
                    &["files:read", "canvases:read", "canvases:write"]
                } else {
                    &["canvases:read", "canvases:write"]
                };
                if self
                    .sign_in_oauth_with_extra_scopes(None, extra, PkceChallenge::generate())
                    .is_ok()
                {
                    if let Some(c) = self.state.file_contents.get_mut(file_id) {
                        c.missing_scope = None;
                        c.last_error = None;
                    }
                    self.load_file_content(file_id, true);
                    self.push_file_tab_snapshot(file_id);
                    self.push_sidebar_snapshot();
                }
            }
        }
        Ok(())
    }
}

/// Strips a leading `# <title>` heading when performing a full-document `canvases.edit` `replace`
/// (without `section_id`) so Slack does not duplicate the Canvas title above the body.
fn strip_duplicate_canvas_title_heading(markdown: &str, title: Option<&str>) -> String {
    let trimmed = markdown.trim();
    let Some(expected) = title.map(str::trim).filter(|s| !s.is_empty()) else {
        return trimmed.to_owned();
    };
    let mut lines = trimmed.lines();
    let Some(first) = lines.next() else {
        return String::new();
    };
    if let Some(h1) = first.trim().strip_prefix("# ")
        && h1.trim().eq_ignore_ascii_case(expected)
    {
        let rest: String = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
        if !rest.is_empty() {
            return rest;
        }
    }
    trimmed.to_owned()
}

impl Plugin for SlackPlugin {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        self.state.ensure_loaded();
        let _ = host::subscribe(EventKind::SettingsChanged);
        let _ = host::subscribe(EventKind::WebsocketReady);
        if self.state.is_authenticated() && !self.state.persisted.demo_mode {
            if self.state.persisted.conversations.is_empty() {
                let _ = self.sync_workspace();
            }
            self.maybe_auto_connect_realtime(None);
        }
        self.refresh_chrome();
        self.schedule_polls();
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.state.ensure_loaded();
        match id {
            "open-sidebar" => {
                host::reveal_view(SIDEBAR_VIEW_ID)?;
                self.push_sidebar_snapshot();
                Ok(None)
            }
            "open-conversation" => {
                let key = if let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) {
                    ConversationKey::parse(raw)
                } else {
                    self.pick_conversation_key("Open Slack Conversation")?
                };
                if let Some(k) = key {
                    self.open_conversation_tab(&k, true, false, ctx)?;
                }
                Ok(None)
            }
            "open-file" => {
                let file_id = if let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) {
                    let stripped = raw.strip_prefix("file:").unwrap_or(raw);
                    if slack_files::is_slack_file_id(stripped)
                        || self.state.persisted.files.contains_key(stripped)
                    {
                        Some(stripped.to_owned())
                    } else {
                        slack_files::parse_slack_file_url(raw)
                    }
                } else {
                    self.pick_file_id("Open Slack Canvas or File")?
                };
                if let Some(fid) = file_id {
                    self.open_file_tab(&fid, None, true, false, ctx)?;
                }
                Ok(None)
            }
            "create-canvas" => {
                let title = if let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) {
                    Some(raw.to_owned())
                } else {
                    host::input("New Slack Canvas title", None)?
                };
                if let Some(t) = title.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
                    self.create_and_open_canvas(&t, ctx)?;
                }
                Ok(None)
            }
            "share-selection" => {
                self.share_selection(ctx)?;
                Ok(None)
            }
            "toggle-dnd" => {
                self.state.persisted.dnd_enabled = !self.state.persisted.dnd_enabled;
                self.state.save();
                self.refresh_all_open_tab_badges();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
                Ok(None)
            }
            "sync-now" => {
                if let Err(err) = self.sync_workspace() {
                    self.handle_api_error(err);
                }
                let visible: Vec<String> = self.state.visible_tabs.iter().cloned().collect();
                for key_str in visible {
                    if let Some(key) = ConversationKey::parse(&key_str) {
                        if let Err(err) = self.sync_conversation(&key, 50) {
                            self.handle_api_error(err);
                            break;
                        }
                        self.push_tab_snapshot(&key);
                    }
                }
                self.push_sidebar_snapshot();
                self.refresh_chrome();
                Ok(None)
            }
            "sync-sections" => {
                let _ = self.sync_slack_sections(true);
                self.push_sidebar_snapshot();
                self.refresh_chrome();
                Ok(None)
            }
            "sign-in-session" => {
                self.sign_in_session()?;
                Ok(None)
            }
            "sign-in-oauth" => {
                self.sign_in_oauth(arg.map(str::to_owned))?;
                Ok(None)
            }
            "sign-out" => {
                self.sign_out();
                Ok(None)
            }
            "connect-desktop-push" => {
                if host::secret_is_set(SECRET_COOKIE_D) && host::secret_is_set(SECRET_DESKTOP_TOKEN)
                {
                    self.connect_desktop_push(ctx)?;
                } else {
                    self.auto_connect_desktop_push(ctx)?;
                }
                Ok(None)
            }
            "disconnect-desktop-push" => {
                self.disconnect_desktop_push();
                Ok(None)
            }
            "connect-socket" => {
                self.connect_socket_mode(ctx)?;
                Ok(None)
            }
            "disconnect-socket" => {
                self.disconnect_socket_mode();
                Ok(None)
            }
            "mark-all-read" => {
                self.state.mark_all_read();
                self.state.save();
                self.refresh_all_open_tab_badges();
                self.push_sidebar_snapshot();
                self.refresh_chrome();
                Ok(None)
            }
            "connect-github" => {
                let key = self
                    .state
                    .active_tab_key
                    .as_deref()
                    .and_then(ConversationKey::parse)
                    .unwrap_or_else(|| ConversationKey::channel("github", false));
                self.start_provider_connect(&key, "github", arg.unwrap_or(""), None);
                Ok(None)
            }
            "disconnect-github" => {
                self.disconnect_provider("github");
                Ok(None)
            }
            "connect-datadog" => {
                let key = self
                    .state
                    .active_tab_key
                    .as_deref()
                    .and_then(ConversationKey::parse)
                    .unwrap_or_else(|| ConversationKey::channel("datadog", false));
                self.start_provider_connect(&key, "datadog", arg.unwrap_or(""), None);
                Ok(None)
            }
            "disconnect-datadog" => {
                self.disconnect_provider("datadog");
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("unknown Slack command {id:?}"))),
        }
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        self.state.ensure_loaded();
        for event in events {
            match event {
                Event::Other { kind, .. } if kind == "settings-changed" => {
                    self.state.reload_settings();
                    if self.state.settings.enable_desktop_push
                        && self.socket.is_none()
                        && host::secret_is_set(SECRET_COOKIE_D)
                        && host::secret_is_set(SECRET_DESKTOP_TOKEN)
                    {
                        let _ = self.connect_desktop_push(ctx);
                    } else if !self.state.settings.enable_desktop_push
                        && self.socket_transport == Some(SocketTransport::DesktopRtm)
                    {
                        self.disconnect_desktop_push();
                    } else if self.state.settings.enable_socket_mode
                        && self.socket.is_none()
                        && host::secret_is_set(SECRET_APP_TOKEN)
                    {
                        let _ = self.connect_socket_mode(ctx);
                    } else if !self.state.settings.enable_socket_mode
                        && self.socket_transport == Some(SocketTransport::SocketMode)
                    {
                        self.disconnect_socket_mode();
                    }
                    self.refresh_all_open_tab_badges();
                    self.push_sidebar_snapshot();
                    self.refresh_chrome();
                    self.schedule_polls();
                }
                Event::WebSocketReady(_) => {
                    self.drain_socket_events();
                }
                Event::Other { kind, .. } if kind == "websocket-ready" => {
                    self.drain_socket_events();
                }
                Event::Timer(id) => {
                    self.handle_timer_event(id);
                }
                Event::Other { kind, data } if kind == "timer" => {
                    let id = serde_json::from_str::<String>(data).unwrap_or_else(|_| data.clone());
                    self.handle_timer_event(&id);
                }
                _ => {}
            }
        }
    }
}

impl Views for SlackPlugin {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        Ok(View::message("Slack"))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        self.state.ensure_loaded();
        if view == SIDEBAR_VIEW_ID {
            if let ViewEvent::Message(raw) = event
                && let Ok(cmd) = serde_json::from_str::<SidebarCommand>(&raw)
            {
                self.handle_sidebar_command(cmd, ctx)?;
            }
            return Ok(());
        }

        // Web tab events (`file`, `channel`, `thread`, `dm`).
        if view == FILE_TAB_ID {
            if let Some(msg) = event.tab_message() {
                let file_id = msg.key.strip_prefix("file:").unwrap_or(&msg.key);
                if let Ok(cmd) = serde_json::from_str::<FileTabCommand>(&msg.text) {
                    self.handle_file_tab_command(file_id, cmd, ctx)?;
                }
                return Ok(());
            }
            if let Some(vis) = event.tab_visibility() {
                let file_id = vis.key.strip_prefix("file:").unwrap_or(&vis.key);
                if vis.visible {
                    self.state.ensure_file_cache_loaded();
                    self.state.open_file_tabs.insert(file_id.to_owned());
                    self.state.visible_file_tabs.insert(file_id.to_owned());
                    self.push_file_tab_snapshot(file_id);
                    self.register_canvas_live_watch(file_id);
                } else {
                    self.state.visible_file_tabs.remove(file_id);
                    if self.state.visible_file_tabs.is_empty() {
                        host::cancel_schedule(TIMER_CANVAS_POLL);
                    }
                }
                return Ok(());
            }
            if let Some(closed_key) = event.tab_closed() {
                let file_id = closed_key.strip_prefix("file:").unwrap_or(&closed_key);
                self.state.open_file_tabs.remove(file_id);
                self.state.visible_file_tabs.remove(file_id);
                if self.state.subscribed_canvas_files.remove(file_id)
                    && !self.state.persisted.demo_mode
                    && slack_api::is_desktop_api_preferred()
                {
                    let ws_host = self.workspace_host().map(str::to_owned);
                    let _ = slack_api::close_canvas_viewer(ws_host.as_deref(), file_id);
                }
                if self.state.visible_file_tabs.is_empty() {
                    host::cancel_schedule(TIMER_CANVAS_POLL);
                }
                return Ok(());
            }
            return Ok(());
        }

        if let Some(msg) = event.tab_message() {
            if let Some(key) = ConversationKey::parse(&msg.key)
                && let Ok(cmd) = serde_json::from_str::<TabCommand>(&msg.text)
            {
                self.handle_tab_command(&key, cmd, ctx)?;
            }
            return Ok(());
        }
        if let Some(vis) = event.tab_visibility() {
            if vis.visible {
                self.state.open_tabs.insert(vis.key.clone());
                self.state.visible_tabs.insert(vis.key.clone());
                self.state.active_tab_key = Some(vis.key.clone());
                if let Some(key) = ConversationKey::parse(&vis.key) {
                    self.mark_conversation_read(&key);
                    self.push_tab_snapshot(&key);
                }
            } else {
                self.state.visible_tabs.remove(&vis.key);
                if self.state.active_tab_key.as_deref() == Some(vis.key.as_str()) {
                    self.state.active_tab_key = self.state.visible_tabs.iter().next().cloned();
                }
            }
            self.push_sidebar_snapshot();
            self.refresh_chrome();
            self.schedule_polls();
            return Ok(());
        }
        if let Some(closed_key) = event.tab_closed() {
            self.state.open_tabs.remove(&closed_key);
            self.state.visible_tabs.remove(&closed_key);
            if self.state.active_tab_key.as_deref() == Some(closed_key.as_str()) {
                self.state.active_tab_key = self.state.visible_tabs.iter().next().cloned();
            }
            self.push_sidebar_snapshot();
            self.schedule_polls();
        }
        Ok(())
    }
}

impl SearchProvider for SlackPlugin {
    fn search(
        &mut self,
        category: &str,
        query: &str,
        limit: u32,
        _ctx: &Invocation,
    ) -> Result<SearchPage, Error> {
        self.state.ensure_loaded();
        if category != "slack" {
            return Ok(SearchPage::default());
        }
        let q = query.trim().to_ascii_lowercase();
        let max = (limit as usize).clamp(1, 50);
        let mut items = Vec::new();
        let snap = self.state.sidebar_snapshot();

        for c in snap.channels.iter().chain(snap.dms.iter()) {
            let name_match = q.is_empty()
                || c.name.to_ascii_lowercase().contains(&q)
                || c.topic
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(&q));
            if name_match {
                let key = c.key().as_key_string();
                items.push(SearchItem {
                    id: key.clone(),
                    title: c.tab_title(),
                    description: c.topic.clone().or_else(|| c.latest_preview.clone()),
                    target: SearchTarget::Command {
                        id: "open-conversation".into(),
                        arg: Some(key),
                    },
                });
                if items.len() >= max {
                    return Ok(SearchPage {
                        items,
                        has_more: true,
                    });
                }
            }
        }

        for f in &snap.files {
            let f_match = q.is_empty()
                || f.title.to_ascii_lowercase().contains(&q)
                || f.author_name.to_ascii_lowercase().contains(&q)
                || f.pretty_type.to_ascii_lowercase().contains(&q);
            if f_match {
                items.push(SearchItem {
                    id: format!("file:{}", f.id),
                    title: f.title.clone(),
                    description: Some(format!("{} · {}", f.pretty_type, f.author_name)),
                    target: SearchTarget::Command {
                        id: "open-file".into(),
                        arg: Some(f.id.clone()),
                    },
                });
                if items.len() >= max {
                    return Ok(SearchPage {
                        items,
                        has_more: true,
                    });
                }
            }
        }
        for th in &snap.threads {
            if q.is_empty()
                || th.root_preview.to_ascii_lowercase().contains(&q)
                || th.channel_name.to_ascii_lowercase().contains(&q)
            {
                let key = th.key().as_key_string();
                items.push(SearchItem {
                    id: key.clone(),
                    title: th.tab_title(),
                    description: Some(format!(
                        "Thread by {} · {} replies",
                        th.root_author, th.reply_count
                    )),
                    target: SearchTarget::Command {
                        id: "open-conversation".into(),
                        arg: Some(key),
                    },
                });
                if items.len() >= max {
                    return Ok(SearchPage {
                        items,
                        has_more: true,
                    });
                }
            }
        }
        if !q.is_empty() {
            for m in self.search_cached_messages(&q, max.saturating_sub(items.len())) {
                let key = if let Some(th) = &m.thread_ts {
                    ConversationKey::thread(&m.channel_id, th).as_key_string()
                } else {
                    ConversationKey::channel(&m.channel_id, false).as_key_string()
                };
                items.push(SearchItem {
                    id: format!("msg:{}:{}", m.channel_id, m.ts),
                    title: format!("{}: {}", m.author_name, state::first_line(&m.text, 72)),
                    description: Some(format!("Message in {}", m.channel_id)),
                    target: SearchTarget::Command {
                        id: "open-conversation".into(),
                        arg: Some(key),
                    },
                });
                if items.len() >= max {
                    return Ok(SearchPage {
                        items,
                        has_more: true,
                    });
                }
            }
        }
        Ok(SearchPage {
            items,
            has_more: false,
        })
    }
}

impl McpProvider for SlackPlugin {
    fn call(&mut self, tool: &str, arguments: &str, ctx: &Invocation) -> Result<String, Error> {
        mcp::dispatch(self, tool, arguments, ctx)
    }
}

fn apply_reaction_locally(
    msg: &mut Message,
    name: &str,
    add: bool,
    is_me: bool,
    actor_uid: Option<&str>,
) {
    if let Some(pos) = msg.reactions.iter().position(|r| r.name == name) {
        if add {
            let already_tracked =
                actor_uid.is_some_and(|u| msg.reactions[pos].users.iter().any(|x| x == u));
            if !already_tracked && (!is_me || !msg.reactions[pos].reacted_by_me) {
                msg.reactions[pos].count = msg.reactions[pos].count.saturating_add(1);
            }
            if let Some(uid) = actor_uid.filter(|s| !s.is_empty())
                && !msg.reactions[pos].users.iter().any(|x| x == uid)
            {
                msg.reactions[pos].users.push(uid.to_owned());
            }
            if is_me {
                msg.reactions[pos].reacted_by_me = true;
            }
        } else {
            let was_tracked =
                actor_uid.is_some_and(|u| msg.reactions[pos].users.iter().any(|x| x == u));
            if was_tracked || !is_me || msg.reactions[pos].reacted_by_me {
                msg.reactions[pos].count = msg.reactions[pos].count.saturating_sub(1);
            }
            if let Some(uid) = actor_uid.filter(|s| !s.is_empty()) {
                msg.reactions[pos].users.retain(|x| x != uid);
            }
            if is_me {
                msg.reactions[pos].reacted_by_me = false;
            }
            if msg.reactions[pos].count == 0 {
                msg.reactions.remove(pos);
            }
        }
    } else if add {
        let mut users = Vec::new();
        if let Some(uid) = actor_uid.filter(|s| !s.is_empty()) {
            users.push(uid.to_owned());
        }
        msg.reactions.push(crate::model::Reaction {
            name: name.to_owned(),
            count: 1,
            reacted_by_me: is_me,
            users,
        });
    }
}

fn extract_selection_text(doc: &str, selections: &[openidea_plugin::Range]) -> (String, u32, u32) {
    let lines: Vec<&str> = doc.lines().collect();
    if lines.is_empty() {
        return (String::new(), 1, 1);
    }
    let Some(sel) = selections.first() else {
        return (lines[0].to_owned(), 1, 1);
    };
    let start_line = (sel.start.line as usize).min(lines.len().saturating_sub(1));
    let end_line = (sel.end.line as usize).min(lines.len().saturating_sub(1));
    if sel.start == sel.end {
        return (
            lines[start_line].to_owned(),
            start_line as u32 + 1,
            start_line as u32 + 1,
        );
    }
    let slice = lines[start_line..=end_line].join("\n");
    (slice, start_line as u32 + 1, end_line as u32 + 1)
}

fn parse_query_param(query: &str, name: &str) -> Option<String> {
    query.trim_start_matches('?').split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == name {
            Some(percent_decode(v))
        } else {
            None
        }
    })
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

register_plugin!(SlackPlugin, views, search, mcp);
