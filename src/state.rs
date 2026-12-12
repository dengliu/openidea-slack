//! Persistent cache and in-memory state manager for the OpenIDEA Slack plugin.
//!
//! Because Wasm plugin instances are reclaimed when idle or after a trap,
//! durable preferences (pinned conversations, muted conversations, unsent drafts,
//! demo mode flag, DND flag, workspace info, cached conversations & messages)
//! are persisted in `host::storage` (well within the 64 MiB limit).
use crate::code_links::{extract_code_anchors, extract_diff_blocks};
use crate::model::{
    BadgeMode, Conversation, ConversationKey, ConversationKind, DraftEntry, FileTabSnapshot,
    Message, OAuthFlow, PluginSettings, Reaction, SectionFilter, SectionSort, SectionSource,
    SectionType, SidebarSection, SidebarSnapshot, SlackFile, SlackFileKind, SyncMode, TabSnapshot,
    ThreadSummary, UserProfile, UserView, WorkspaceInfo,
};
use crate::slack_sections::SyncedSectionConfig;
use openidea_plugin::host;
use openidea_plugin::views::TabBadge;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const STORAGE_STATE_KEY: &str = "slack.state.v1";
const AVATAR_CACHE_FILENAME: &str = "avatars.json";
const THUMB_CACHE_FILENAME: &str = "thumbs.json";
const FILE_CACHE_FILENAME: &str = "files_cache.json";
const EMOJI_CACHE_FILENAME: &str = "emojis.json";
const MAX_CACHED_FILE_CONTENTS: usize = 24;
const MAX_CACHED_CUSTOM_EMOJIS: usize = 300;
const MAX_PERSISTED_MEDIA_DATA_URL_BYTES: usize = 512 * 1024;
const MAX_PERSISTED_THUMB_BYTES: usize = 160 * 1024;
const MAX_PERSISTED_EMOJI_BYTES: usize = 64 * 1024;
const MAX_CACHED_AVATARS: usize = 300;
const MAX_CACHED_THUMBS: usize = 40;
const MAX_CACHED_MESSAGES_PER_KEY: usize = 120;
const MAX_IN_MEMORY_MESSAGES_PER_KEY: usize = 1000;
/// 1-hour negative cache TTL for missing users, custom emojis, and failed thumbnails.
pub const NEGATIVE_CACHE_TTL_SEC: i64 = 3600;
const MAX_ENRICH_QUEUE_ITEMS: usize = 400;

/// One deferred enrichment work item drained in small micro-batches so a single Wasm turn
/// never executes an unbounded synchronous HTTP waterfall.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EnrichItem {
    UserInfo(String),
    Avatar(String),
    CustomEmoji(String),
    Thumb(String),
    CanvasPreview(String),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub workspace: Option<WorkspaceInfo>,
    #[serde(default)]
    pub preferred_workspace_host: Option<String>,
    /// Resolved workspace ID (`T...`) used for Enterprise Grid org-token `search.messages` / `search.files`.
    #[serde(default)]
    pub search_team_id: Option<String>,
    pub demo_mode: bool,
    pub dnd_enabled: bool,
    pub pinned_keys: BTreeSet<String>,
    pub muted_keys: BTreeSet<String>,
    pub drafts: BTreeMap<String, DraftEntry>,
    pub users: BTreeMap<String, UserProfile>,
    pub conversations: BTreeMap<String, Conversation>,
    pub threads: BTreeMap<String, ThreadSummary>,
    /// Synced & locally customized sidebar sections (matching Slack Desktop).
    #[serde(default)]
    pub sections: Vec<SidebarSection>,
    #[serde(default)]
    pub sections_source: Option<String>,
    /// Third-party hosts the user previously allowed for link preview / thumbnail fetches.
    #[serde(default)]
    pub approved_preview_hosts: BTreeSet<String>,
    /// Cached link preview metadata keyed by normalized URL (max 100 entries).
    #[serde(default)]
    pub link_preview_cache: BTreeMap<String, crate::model::LinkPreview>,
    /// Legacy global chat/canvas font sizes kept for serde backward compatibility; per-tab sizes live in `tab_font_sizes`.
    #[serde(default)]
    pub chat_font_size: Option<u8>,
    #[serde(default)]
    pub canvas_font_size: Option<u8>,
    /// Per-tab user-configured font sizes in px keyed by tab key (`ch:...`, `th:...`, `dm:...`, `file:...`).
    #[serde(default)]
    pub tab_font_sizes: BTreeMap<String, u8>,
    #[serde(default)]
    pub datadog_oauth: Option<crate::model::DatadogOAuthMeta>,
    /// Epoch seconds when the current rotating Slack OAuth access token expires (used for proactive refresh).
    #[serde(default)]
    pub slack_token_expires_at: Option<i64>,
    /// Recently seen/resolved Datadog dashboard IDs (newest first, max 12) for fast `/s/` widget title lookup.
    #[serde(default)]
    pub recent_datadog_dashboards: Vec<String>,
    /// Slack Canvases & Files indexed by file ID (`F...`).
    #[serde(default)]
    pub files: BTreeMap<String, SlackFile>,
    /// Total accessible files/Canvases reported by Slack (`pagination.total_count`).
    #[serde(default)]
    pub files_total_count: Option<u64>,
    /// Locally starred Slack File / Canvas IDs.
    #[serde(default)]
    pub starred_file_ids: BTreeSet<String>,
    /// Recently opened Slack File / Canvas IDs (newest first, max 20).
    #[serde(default)]
    pub recent_file_ids: Vec<String>,
    /// Missing OAuth scope reported by `files.list` (e.g. `"files:read"`), if any.
    #[serde(default)]
    pub files_missing_scope: Option<String>,
    /// Cached messages keyed by `ConversationKey::as_key_string()` (`ch:...`, `th:...`, `dm:...`).
    pub messages: BTreeMap<String, Vec<Message>>,
}

/// Loaded content for an open Slack Canvas or File editor tab (cached in memory and persisted
/// to `plugin_dir/files_cache.json` so previously opened Canvases render instantaneously).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CachedFileContent {
    #[serde(default)]
    pub content_html: Option<String>,
    #[serde(default)]
    pub content_markdown: Option<String>,
    #[serde(default)]
    pub content_code: Option<String>,
    #[serde(default)]
    pub media_data_url: Option<String>,
    #[serde(default)]
    pub cover_image_data_url: Option<String>,
    #[serde(default)]
    pub inline_images: BTreeMap<String, String>,
    #[serde(default)]
    pub linked_files: BTreeMap<String, crate::model::LinkedFileRef>,
    #[serde(default)]
    pub resolved_channels: BTreeMap<String, String>,
    #[serde(default)]
    pub custom_emojis: BTreeMap<String, String>,
    #[serde(default)]
    pub missing_scope: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub loaded: bool,
}

impl CachedFileContent {
    pub fn has_preview_content(&self) -> bool {
        self.content_html.is_some()
            || self.content_markdown.is_some()
            || self.content_code.is_some()
            || self.media_data_url.is_some()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedFileCache {
    #[serde(default)]
    files: BTreeMap<String, CachedFileContent>,
    #[serde(default)]
    custom_emojis: BTreeMap<String, String>,
}

#[derive(Default)]
pub struct SlackState {
    pub persisted: PersistedState,
    /// User avatar `data:image/...;base64,...` cache persisted to `plugin_dir/avatars.json`.
    pub avatar_cache: BTreeMap<String, String>,
    pub avatar_cache_dirty: bool,
    /// Link/file thumbnail `data:image/...;base64,...` cache persisted to `plugin_dir/thumbs.json`.
    pub thumb_cache: BTreeMap<String, String>,
    pub thumb_cache_dirty: bool,
    /// Hosts declined during this session so we never re-prompt via `net:ask`.
    pub declined_preview_hosts: BTreeSet<String>,
    /// Active non-blocking GitHub OAuth Device Flow (kept in memory only).
    pub pending_github_auth: Option<crate::provider_auth::PendingGitHubAuth>,
    /// Cached channel member user IDs (`channel_id -> [user_id, ...]`) for `@` mention autocomplete.
    pub channel_members: BTreeMap<String, Vec<String>>,
    /// Tab key waiting for a delayed unfurl refresh after sending a message with a link.
    pub pending_unfurl_key: Option<String>,
    pub settings: PluginSettings,
    pub sync_mode: SyncMode,
    pub open_tabs: BTreeSet<String>,
    pub open_file_tabs: BTreeSet<String>,
    /// Currently visible open file/Canvas tabs (drives lightweight 4s live-sync polling).
    pub visible_file_tabs: BTreeSet<String>,
    /// Canvas IDs for which `files.open` viewer registration was sent to Slack's RTM gateway.
    pub subscribed_canvas_files: BTreeSet<String>,
    /// Open Canvas file IDs queued for debounced live reload after RTM `document_update` / `file_change`.
    pub pending_canvas_sync_ids: BTreeSet<String>,
    pub files_loaded_page: u32,
    pub files_has_more: bool,
    pub files_exhausted: bool,
    /// Last epoch second `files.favorites.list` was synced from Slack (throttles background sync).
    pub last_favorites_sync_sec: i64,
    pub file_contents: BTreeMap<String, CachedFileContent>,
    pub custom_emoji_urls: BTreeMap<String, String>,
    pub custom_emoji_data_urls: BTreeMap<String, String>,
    pub custom_emojis_fetched: bool,
    pub visible_tabs: BTreeSet<String>,
    pub active_tab_key: Option<String>,
    /// One-shot target message timestamp to scroll/highlight when a tab next renders or mounts.
    pub pending_scroll_ts: BTreeMap<String, String>,
    /// Whether Slack reports earlier history before the oldest currently loaded message per tab key.
    pub history_has_more: BTreeMap<String, bool>,
    /// Tier-2 `search.messages` delta polling watermarks and deduplication state.
    pub last_search_inbox_ts: Option<String>,
    pub last_search_channels_ts: Option<String>,
    pub search_seen_keys: BTreeSet<String>,
    pub search_missing_scope: bool,
    pub search_poll_tick: u64,
    /// Lazy-load guards so heavy caches (`files_cache.json`, `avatars.json`, `thumbs.json`) don't block `activate()`.
    pub file_cache_loaded: bool,
    pub avatar_cache_loaded: bool,
    pub thumb_cache_loaded: bool,
    pub emoji_cache_dirty: bool,
    /// Per-method-tier token-bucket & 429 rate-limit coordinator.
    pub rate_limiter: crate::rate_limit::RateLimiter,
    /// Per-conversation last send/receive activity epoch sec (for burst -> decay polling).
    pub last_activity_sec: BTreeMap<String, i64>,
    /// Two-level thread promotion table (`th:{channel}:{ts}` -> last promoted epoch sec).
    pub promoted_threads: BTreeMap<String, i64>,
    /// Deferred micro-batch enrichment queue & O(1) deduplication set.
    pub enrich_queue: VecDeque<EnrichItem>,
    pub enrich_queued: BTreeSet<EnrichItem>,
    pub enrich_dirty_tabs: BTreeSet<String>,
    /// 1-hour negative caches preventing repeated lookups for missing/failing users, emojis, or thumbs.
    pub failed_user_lookups: BTreeMap<String, i64>,
    pub failed_emoji_lookups: BTreeMap<String, i64>,
    pub failed_thumb_lookups: BTreeMap<String, i64>,
    pub failed_canvas_lookups: BTreeMap<String, i64>,
    pub last_error: Option<String>,
    pub auth_expired: bool,
    pub rate_limited_hint: Option<String>,
    pub rate_limited_until_sec: i64,
    pub consecutive_rate_limits: u32,
    pub last_presence_sync_sec: i64,
    pub last_sections_sync_sec: i64,
    /// Per-conversation last history/delta sync epoch seconds (for tab-switch cooldowns).
    pub last_conversation_sync_sec: BTreeMap<String, i64>,
    /// Conversations whose cached provider previews were already checked this session.
    pub preview_enriched_tabs: BTreeSet<String>,
    pub active_poll_cursor: usize,
    pub socket_manually_disconnected: bool,
    pub socket_reconnect_attempts: u32,
    pub desktop_push_manually_disconnected: bool,
    /// True once we have checked local Slack Desktop LevelDB for an Enterprise Grid `E...` org token this session.
    pub desktop_org_token_checked: bool,
    pub desktop_push_paused_reason: Option<String>,
    pub desktop_token_auto_detected: bool,
    pub desktop_leveldb_roots_override: Option<Vec<String>>,
    pub desktop_cookie_paths_override: Option<Vec<String>>,
    pub downloads_dir_override: Option<String>,
    pub rtm_ping_id: u64,
    pub rtm_using_user_token: bool,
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
        self.load_emoji_cache();
        if self.persisted.demo_mode {
            self.sync_mode = SyncMode::Demo;
        } else if host::secret_is_set(crate::slack_api::SECRET_USER_TOKEN) {
            self.sync_mode = SyncMode::Polling;
        }
        self.apply_repo_channel_flags();
    }

    pub fn ensure_avatar_cache_loaded(&mut self) {
        if self.avatar_cache_loaded {
            return;
        }
        self.avatar_cache_loaded = true;
        self.load_avatar_cache();
    }

    pub fn ensure_thumb_cache_loaded(&mut self) {
        if self.thumb_cache_loaded {
            return;
        }
        self.thumb_cache_loaded = true;
        self.load_thumb_cache();
    }

    pub fn ensure_media_caches_loaded(&mut self) {
        self.ensure_avatar_cache_loaded();
        self.ensure_thumb_cache_loaded();
    }

    pub fn load_emoji_cache(&mut self) {
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{EMOJI_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = host::fs::read_file(&path)
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&raw)
            {
                for (name, data_url) in map {
                    self.custom_emoji_data_urls.insert(name, data_url);
                }
            }
        }
    }

    pub fn save_emoji_cache(&mut self) {
        let Ok(dir) = host::fs::plugin_dir() else {
            return;
        };
        let path = format!("{}/{EMOJI_CACHE_FILENAME}", dir.trim_end_matches('/'));
        let filtered: BTreeMap<String, String> = self
            .custom_emoji_data_urls
            .iter()
            .filter(|(_, v)| v.len() <= MAX_PERSISTED_EMOJI_BYTES)
            .take(MAX_CACHED_CUSTOM_EMOJIS)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if let Ok(raw) = serde_json::to_string(&filtered)
            && host::fs::write_file(&path, &raw).is_ok()
        {
            self.emoji_cache_dirty = false;
        }
    }

    pub fn ensure_file_cache_loaded(&mut self) {
        if self.file_cache_loaded {
            return;
        }
        self.file_cache_loaded = true;
        self.load_file_cache();
    }

    pub fn load_avatar_cache(&mut self) {
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{AVATAR_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = host::fs::read_file(&path)
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&raw)
            {
                self.avatar_cache = map;
            }
        }
    }

    pub fn save_avatar_cache(&mut self) {
        if !self.avatar_cache_dirty {
            return;
        }
        while self.avatar_cache.len() > MAX_CACHED_AVATARS {
            if let Some(first_key) = self.avatar_cache.keys().next().cloned() {
                self.avatar_cache.remove(&first_key);
            } else {
                break;
            }
        }
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{AVATAR_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = serde_json::to_string(&self.avatar_cache)
                && host::fs::write_file(&path, &raw).is_ok()
            {
                self.avatar_cache_dirty = false;
            }
        }
    }

    pub fn insert_avatar_data_url(&mut self, user_id: impl Into<String>, data_url: String) {
        let uid = user_id.into();
        if self.avatar_cache.get(&uid) != Some(&data_url) {
            self.avatar_cache.insert(uid, data_url);
            self.avatar_cache_dirty = true;
        }
    }

    pub fn load_thumb_cache(&mut self) {
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{THUMB_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = host::fs::read_file(&path)
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&raw)
            {
                let original_len = map.len();
                let mut had_oversized = false;
                for (k, v) in map {
                    if v.len() <= MAX_PERSISTED_THUMB_BYTES {
                        self.thumb_cache.insert(k, v);
                    } else {
                        had_oversized = true;
                    }
                }
                if had_oversized || original_len > MAX_CACHED_THUMBS {
                    self.thumb_cache_dirty = true;
                    self.save_thumb_cache();
                }
            }
        }
    }

    pub fn load_file_cache(&mut self) {
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{FILE_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = host::fs::read_file(&path)
                && let Ok(parsed) = serde_json::from_str::<PersistedFileCache>(&raw)
            {
                let mut had_legacy_bloat = !parsed.custom_emojis.is_empty();
                let mut emojis_migrated = false;
                for (name, data_url) in parsed.custom_emojis {
                    if data_url.len() <= MAX_PERSISTED_EMOJI_BYTES
                        && !self.custom_emoji_data_urls.contains_key(&name)
                    {
                        self.custom_emoji_data_urls.insert(name, data_url);
                        emojis_migrated = true;
                    }
                }
                for (id, mut content) in parsed.files {
                    if !content.custom_emojis.is_empty() {
                        had_legacy_bloat = true;
                        for (name, data_url) in std::mem::take(&mut content.custom_emojis) {
                            if data_url.len() <= MAX_PERSISTED_EMOJI_BYTES
                                && !self.custom_emoji_data_urls.contains_key(&name)
                            {
                                self.custom_emoji_data_urls.insert(name, data_url);
                                emojis_migrated = true;
                            }
                        }
                    }
                    if content
                        .cover_image_data_url
                        .as_ref()
                        .is_some_and(|m| m.len() > MAX_PERSISTED_THUMB_BYTES)
                    {
                        content.cover_image_data_url = None;
                        had_legacy_bloat = true;
                    }
                    let before_inline = content.inline_images.len();
                    content
                        .inline_images
                        .retain(|_, v| v.len() <= MAX_PERSISTED_THUMB_BYTES);
                    if content.inline_images.len() < before_inline {
                        had_legacy_bloat = true;
                    }
                    if content.loaded
                        && content.last_error.is_none()
                        && content.missing_scope.is_none()
                    {
                        self.file_contents.insert(id, content);
                    }
                }
                if emojis_migrated {
                    self.save_emoji_cache();
                }
                if had_legacy_bloat {
                    self.save_file_cache();
                }
            }
        }
    }

    pub fn save_file_cache(&self) {
        let Ok(dir) = host::fs::plugin_dir() else {
            return;
        };
        let path = format!("{}/{FILE_CACHE_FILENAME}", dir.trim_end_matches('/'));
        // Prioritize recently viewed files and skip oversized binary media blobs.
        let mut ranked_ids: Vec<(String, i64)> = self
            .file_contents
            .iter()
            .filter(|(_, c)| {
                c.loaded
                    && c.last_error.is_none()
                    && c.missing_scope.is_none()
                    && (c.content_html.is_some()
                        || c.content_markdown.is_some()
                        || c.content_code.is_some()
                        || c.media_data_url
                            .as_ref()
                            .is_some_and(|m| m.len() <= MAX_PERSISTED_MEDIA_DATA_URL_BYTES))
            })
            .map(|(id, _)| {
                let ts = self
                    .persisted
                    .files
                    .get(id)
                    .map(|f| f.last_viewed_at.unwrap_or(f.updated.max(f.created)))
                    .unwrap_or(0);
                (id.clone(), ts)
            })
            .collect();
        ranked_ids.sort_by_key(|a| std::cmp::Reverse(a.1));

        let mut files = BTreeMap::new();
        for (id, _) in ranked_ids.into_iter().take(MAX_CACHED_FILE_CONTENTS) {
            if let Some(c) = self.file_contents.get(&id) {
                let mut cloned = c.clone();
                // Never duplicate global workspace custom emojis inside every cached file entry!
                // They are persisted once in `emojis.json` and merged dynamically in `file_tab_snapshot`.
                cloned.custom_emojis.clear();
                if cloned
                    .media_data_url
                    .as_ref()
                    .is_some_and(|m| m.len() > MAX_PERSISTED_MEDIA_DATA_URL_BYTES)
                {
                    cloned.media_data_url = None;
                }
                if cloned
                    .cover_image_data_url
                    .as_ref()
                    .is_some_and(|m| m.len() > MAX_PERSISTED_THUMB_BYTES)
                {
                    cloned.cover_image_data_url = None;
                }
                cloned
                    .inline_images
                    .retain(|_, v| v.len() <= MAX_PERSISTED_THUMB_BYTES);
                files.insert(id, cloned);
            }
        }
        let payload = PersistedFileCache {
            files,
            custom_emojis: BTreeMap::new(),
        };
        if let Ok(raw) = serde_json::to_string(&payload) {
            let _ = host::fs::write_file(&path, &raw);
        }
    }

    pub fn save_thumb_cache(&mut self) {
        if !self.thumb_cache_dirty {
            return;
        }
        self.thumb_cache
            .retain(|_, v| v.len() <= MAX_PERSISTED_THUMB_BYTES);
        while self.thumb_cache.len() > MAX_CACHED_THUMBS {
            if let Some(first_key) = self.thumb_cache.keys().next().cloned() {
                self.thumb_cache.remove(&first_key);
            } else {
                break;
            }
        }
        if let Ok(dir) = host::fs::plugin_dir() {
            let path = format!("{}/{THUMB_CACHE_FILENAME}", dir.trim_end_matches('/'));
            if let Ok(raw) = serde_json::to_string(&self.thumb_cache)
                && host::fs::write_file(&path, &raw).is_ok()
            {
                self.thumb_cache_dirty = false;
            }
        }
    }

    pub fn insert_thumb_data_url(&mut self, url: impl Into<String>, data_url: String) {
        if data_url.len() > MAX_PERSISTED_THUMB_BYTES {
            return;
        }
        let u = url.into();
        if self.thumb_cache.get(&u) != Some(&data_url) {
            self.thumb_cache.insert(u, data_url);
            self.thumb_cache_dirty = true;
        }
    }

    pub fn hydrate_preview_from_cache(&self, att: &mut crate::model::LinkPreview) {
        if att.service_icon_data_url.is_none()
            && let Some(uid) = att.quote_user_id.as_deref()
            && let Some(avatar) = self.avatar_cache.get(uid)
        {
            att.service_icon_data_url = Some(avatar.clone());
        }
        if let Some(u) = &att.service_icon_url
            && let Some(d) = self.thumb_cache.get(u)
        {
            att.service_icon_data_url = Some(d.clone());
        }
        if let Some(u) = &att.thumb_url
            && let Some(d) = self.thumb_cache.get(u)
        {
            att.thumb_data_url = Some(d.clone());
        }
        if let Some(u) = &att.image_url
            && let Some(d) = self.thumb_cache.get(u)
        {
            att.image_data_url = Some(d.clone());
        }
        if let Some(fid) = crate::link_preview::canvas_file_id_of(att) {
            att.is_file = true;
            att.file_id = Some(fid.clone());
            att.badge = Some("Canvas".into());
            att.site_name = Some("Canvas".into());
            if let Some(file) = self.persisted.files.get(&fid) {
                let decoded_title = crate::slack_files::decode_html_entities(&file.title);
                if !crate::link_preview::is_generic_canvas_title(&decoded_title)
                    && att
                        .title
                        .as_deref()
                        .is_none_or(crate::link_preview::is_generic_canvas_title)
                {
                    att.title = Some(decoded_title);
                }
                if att.url.is_empty()
                    && let Some(perm) = file.permalink.as_ref()
                {
                    att.url = perm.clone();
                }
            }
            if att.canvas_preview_markdown.is_none()
                && let Some(md) = self
                    .file_contents
                    .get(&fid)
                    .and_then(|c| c.content_markdown.as_deref())
            {
                att.canvas_preview_markdown =
                    crate::link_preview::build_canvas_chat_excerpt(md, att.title.as_deref());
            }
        }
    }

    pub fn remember_datadog_dashboard(&mut self, dash_id: &str) {
        let id = dash_id.trim();
        if id.is_empty() {
            return;
        }
        self.persisted.recent_datadog_dashboards.retain(|d| d != id);
        self.persisted
            .recent_datadog_dashboards
            .insert(0, id.to_owned());
        self.persisted.recent_datadog_dashboards.truncate(12);
    }

    /// Collects known Datadog dashboard IDs (newest/most relevant first) from recent dashboard
    /// resolutions, cached link previews, and cached Slack messages so `/s/...` widget share links
    /// from the same dashboard resolve their exact original widget title in a single lookup.
    pub fn known_datadog_dashboard_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut push_id = |id: &str| {
            let trimmed = id.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) && out.len() < 12 {
                out.push(trimmed.to_owned());
            }
        };
        for id in &self.persisted.recent_datadog_dashboards {
            push_id(id);
        }
        for url in self.persisted.link_preview_cache.keys() {
            if let Some(id) = crate::provider_auth::extract_dashboard_id_from_url(url) {
                push_id(&id);
            }
        }
        for msgs in self.persisted.messages.values() {
            for m in msgs.iter().rev() {
                for att in &m.attachments {
                    if let Some(id) = crate::provider_auth::extract_dashboard_id_from_url(&att.url)
                    {
                        push_id(&id);
                    }
                }
                for url in crate::link_preview::extract_urls(&m.text) {
                    if let Some(id) = crate::provider_auth::extract_dashboard_id_from_url(&url) {
                        push_id(&id);
                    }
                }
            }
        }
        out
    }

    pub fn cache_link_preview(&mut self, mut preview: crate::model::LinkPreview) {
        if preview.auth_provider.is_some()
            || preview.needs_permission
            || is_stale_provider_placeholder(&preview)
        {
            return;
        }
        let key = normalize_preview_url(&preview.url);
        if key.is_empty() {
            return;
        }
        // Keep base64 blobs out of PersistedState storage (they live in plugin_dir/thumbs.json).
        preview.service_icon_data_url = None;
        preview.thumb_data_url = None;
        preview.image_data_url = None;
        preview.needs_permission = false;
        self.persisted.link_preview_cache.insert(key, preview);
        while self.persisted.link_preview_cache.len() > 100 {
            if let Some(first) = self.persisted.link_preview_cache.keys().next().cloned() {
                self.persisted.link_preview_cache.remove(&first);
            } else {
                break;
            }
        }
    }

    /// Looks up a previously unfurled preview for `url` in `link_preview_cache` or cached messages
    /// and hydrates any thumbnails already stored in `plugin_dir/thumbs.json`.
    pub fn find_cached_link_preview(&self, url: &str) -> Option<crate::model::LinkPreview> {
        let needle = normalize_preview_url(url);
        if needle.is_empty() {
            return None;
        }
        if let Some(cached) = self.persisted.link_preview_cache.get(&needle)
            && !is_stale_provider_placeholder(cached)
            && cached.auth_provider.is_none()
        {
            let mut out = cached.clone();
            out.url = url.to_owned();
            self.hydrate_preview_from_cache(&mut out);
            return Some(out);
        }
        // Also reuse Slack server-side unfurls already present on any cached message
        // (matching either normalized URL or shared YouTube video ID when Slack strips `&list=...`).
        let needle_yt = crate::link_preview::extract_youtube_id(url);
        let mut best: Option<crate::model::LinkPreview> = None;
        let mut best_score = 0usize;
        for msgs in self.persisted.messages.values() {
            for m in msgs.iter().rev() {
                for att in &m.attachments {
                    if is_stale_provider_placeholder(att) || att.auth_provider.is_some() {
                        continue;
                    }
                    let exact = normalize_preview_url(&att.url) == needle;
                    let same_yt = needle_yt.is_some()
                        && crate::link_preview::extract_youtube_id(&att.url) == needle_yt;
                    if exact || same_yt {
                        let score = attachments_richness(std::slice::from_ref(att));
                        if score > best_score {
                            best_score = score;
                            best = Some(att.clone());
                        }
                    }
                }
            }
        }
        best.map(|mut out| {
            out.url = url.to_owned();
            self.hydrate_preview_from_cache(&mut out);
            out
        })
    }

    pub fn user_view(&self, user_id: &str) -> Option<UserView> {
        let u = self.persisted.users.get(user_id)?;
        Some(UserView {
            id: u.id.clone(),
            username: u.username.clone(),
            display_name: u.display_name.clone(),
            title: u.title.clone(),
            online: u.online,
            dnd_snoozed: u.dnd_snoozed,
            is_bot: u.is_bot,
            avatar_data_url: self.avatar_cache.get(&u.id).cloned(),
            status_emoji: u.status_emoji.clone(),
            status_text: u.status_text.clone(),
        })
    }

    /// Applies synced Slack sections while preserving locally created custom sections
    /// and existing per-section filter/sort preferences.
    pub fn apply_synced_sections(&mut self, cfg: SyncedSectionConfig) {
        let prev_by_id: BTreeMap<String, SidebarSection> = self
            .persisted
            .sections
            .iter()
            .map(|s| (s.id.clone(), s.clone()))
            .collect();
        let local_custom: Vec<SidebarSection> = self
            .persisted
            .sections
            .iter()
            .filter(|s| s.source == SectionSource::Local && s.kind == SectionType::Standard)
            .cloned()
            .collect();

        let mut merged = Vec::with_capacity(cfg.sections.len() + local_custom.len());
        for mut sec in cfg.sections {
            if let Some(prev) = prev_by_id.get(&sec.id) {
                sec.filter = prev.filter;
                sec.sort = prev.sort;
            }
            merged.push(sec);
        }
        for local in local_custom {
            if !merged.iter().any(|s| s.id == local.id) {
                merged.push(local);
            }
        }
        self.persisted.sections = merged;
        self.persisted.sections_source = Some(cfg.source_label);

        for cid in cfg.muted_channel_ids {
            if let Some(conv) = self.persisted.conversations.get(&cid) {
                self.persisted.muted_keys.insert(conv.key().as_key_string());
            } else {
                self.persisted.muted_keys.insert(format!("ch:{cid}"));
            }
        }
        self.apply_repo_channel_flags();
    }

    pub fn ensure_default_sections(&mut self) {
        if !self.persisted.sections.is_empty() {
            return;
        }
        self.persisted.sections = vec![
            SidebarSection {
                id: "sec_stars".into(),
                kind: SectionType::Stars,
                name: "Starred".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "sec_ext".into(),
                kind: SectionType::SlackConnect,
                name: "External connections".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "sec_channels".into(),
                kind: SectionType::Channels,
                name: "Channels".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "sec_dms".into(),
                kind: SectionType::DirectMessages,
                name: "Direct messages".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Recent,
                source: SectionSource::Local,
            },
        ];
    }

    pub fn toggle_section_collapse(&mut self, section_id: &str) {
        self.ensure_default_sections();
        if let Some(sec) = self
            .persisted
            .sections
            .iter_mut()
            .find(|s| s.id == section_id)
        {
            sec.collapsed = !sec.collapsed;
        }
    }

    pub fn set_section_filter(&mut self, section_id: &str, filter: SectionFilter) {
        self.ensure_default_sections();
        if let Some(sec) = self
            .persisted
            .sections
            .iter_mut()
            .find(|s| s.id == section_id)
        {
            sec.filter = filter;
        }
    }

    pub fn set_section_sort(&mut self, section_id: &str, sort: SectionSort) {
        self.ensure_default_sections();
        if let Some(sec) = self
            .persisted
            .sections
            .iter_mut()
            .find(|s| s.id == section_id)
        {
            sec.sort = sort;
        }
    }

    pub fn create_section(&mut self, name: &str) -> Option<String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.ensure_default_sections();
        let id = format!(
            "local_sec_{}",
            self.persisted.sections.len().saturating_add(1)
        );
        let insert_idx = self
            .persisted
            .sections
            .iter()
            .position(|s| s.kind == SectionType::SlackConnect || s.kind == SectionType::Channels)
            .unwrap_or(self.persisted.sections.len());
        self.persisted.sections.insert(
            insert_idx,
            SidebarSection {
                id: id.clone(),
                kind: SectionType::Standard,
                name: trimmed.to_owned(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
        );
        Some(id)
    }

    pub fn rename_section(&mut self, section_id: &str, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(sec) = self
            .persisted
            .sections
            .iter_mut()
            .find(|s| s.id == section_id)
        {
            sec.name = trimmed.to_owned();
        }
    }

    pub fn delete_section(&mut self, section_id: &str) {
        self.persisted
            .sections
            .retain(|s| !(s.id == section_id && s.kind == SectionType::Standard));
    }

    pub fn move_channel_to_section(&mut self, channel_id: &str, target_section_id: &str) {
        self.ensure_default_sections();
        for sec in &mut self.persisted.sections {
            if matches!(sec.kind, SectionType::Standard | SectionType::Stars) {
                sec.channel_ids.retain(|id| id != channel_id);
            }
        }
        if let Some(sec) = self
            .persisted
            .sections
            .iter_mut()
            .find(|s| s.id == target_section_id)
            && matches!(
                sec.kind,
                SectionType::Standard | SectionType::Stars | SectionType::UserGroup
            )
            && !sec.channel_ids.iter().any(|id| id == channel_id)
        {
            sec.channel_ids.push(channel_id.to_owned());
        }
    }

    /// Resolves the conversation keys belonging to a sidebar section (for Mark all read / Mute section).
    pub fn keys_in_section(&self, section_id: &str) -> Vec<ConversationKey> {
        let Some(sec) = self.persisted.sections.iter().find(|s| s.id == section_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match sec.kind {
            SectionType::Stars => {
                for key_str in &self.persisted.pinned_keys {
                    if let Some(k) = ConversationKey::parse(key_str) {
                        out.push(k);
                    }
                }
                for cid in &sec.channel_ids {
                    if let Some(conv) = self.persisted.conversations.get(cid) {
                        out.push(conv.key());
                    }
                }
            }
            SectionType::Standard | SectionType::UserGroup => {
                for cid in &sec.channel_ids {
                    if let Some(conv) = self.persisted.conversations.get(cid) {
                        out.push(conv.key());
                    }
                }
            }
            SectionType::SlackConnect => {
                for conv in self.persisted.conversations.values() {
                    if conv.is_ext_shared || sec.channel_ids.contains(&conv.id) {
                        out.push(conv.key());
                    }
                }
            }
            SectionType::Channels => {
                let assigned: BTreeSet<&str> = self
                    .persisted
                    .sections
                    .iter()
                    .filter(|s| {
                        matches!(
                            s.kind,
                            SectionType::Standard | SectionType::UserGroup | SectionType::Stars
                        )
                    })
                    .flat_map(|s| s.channel_ids.iter().map(String::as_str))
                    .collect();
                for conv in self.persisted.conversations.values() {
                    if matches!(
                        conv.kind,
                        ConversationKind::Channel | ConversationKind::PrivateChannel
                    ) && !conv.is_ext_shared
                        && !assigned.contains(conv.id.as_str())
                    {
                        out.push(conv.key());
                    }
                }
            }
            SectionType::DirectMessages => {
                for conv in self.persisted.conversations.values() {
                    if conv.kind.is_dm() {
                        out.push(conv.key());
                    }
                }
            }
            SectionType::Threads => {
                for th in self.persisted.threads.values() {
                    out.push(th.key());
                }
            }
        }
        out
    }

    pub fn save(&self) {
        let needs_trim = self
            .persisted
            .messages
            .values()
            .any(|list| list.len() > MAX_CACHED_MESSAGES_PER_KEY);
        let serialized = if needs_trim {
            let mut trimmed = self.persisted.clone();
            for list in trimmed.messages.values_mut() {
                if list.len() > MAX_CACHED_MESSAGES_PER_KEY {
                    let drop_count = list.len() - MAX_CACHED_MESSAGES_PER_KEY;
                    list.drain(0..drop_count);
                }
            }
            serde_json::to_string(&trimmed)
        } else {
            serde_json::to_string(&self.persisted)
        };
        if let Ok(raw) = serialized {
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
        if let Some(raw) = host::setting("searchPollIntervalSec")
            && let Ok(v) = serde_json::from_str::<u32>(&raw)
        {
            s.search_poll_interval_sec = if v == 0 { 0 } else { v.clamp(5, 120) };
        }
        if let Some(raw) = host::setting("backgroundPollIntervalSec")
            && let Ok(v) = serde_json::from_str::<u32>(&raw)
        {
            s.background_poll_interval_sec = v.clamp(15, 300);
        }
        if let Some(raw) = host::setting("enableDesktopPush")
            && let Ok(v) = serde_json::from_str::<bool>(&raw)
        {
            s.enable_desktop_push = v;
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
        if let Some(raw) = host::setting("githubOAuthClientId")
            && let Ok(v) = serde_json::from_str::<String>(&raw)
        {
            s.github_oauth_client_id = v.trim().to_owned();
        }
        if let Some(raw) = host::setting("datadogSite")
            && let Ok(v) = serde_json::from_str::<String>(&raw)
        {
            s.datadog_site = v.trim().to_owned();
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

    /// Records recent send/receive activity on a conversation key to enter burst polling mode.
    pub fn record_conversation_activity(&mut self, key_str: &str, now_sec: i64) {
        self.last_activity_sec.insert(key_str.to_owned(), now_sec);
    }

    /// Promotes a thread key (`th:{channel}:{ts}`) into the active reply polling set.
    pub fn promote_thread(&mut self, key_str: &str, now_sec: i64) {
        if key_str.starts_with("th:") {
            self.promoted_threads.insert(key_str.to_owned(), now_sec);
        }
    }

    /// Removes expired promoted threads outside `THREAD_PROMOTION_TTL_SEC`.
    pub fn prune_expired_thread_promotions(&mut self, now_sec: i64) {
        self.promoted_threads.retain(|k, ts| {
            self.visible_tabs.contains(k)
                || now_sec.saturating_sub(*ts) <= crate::rate_limit::THREAD_PROMOTION_TTL_SEC
        });
    }

    /// Returns the prioritized set of conversation keys eligible for active polling:
    /// all currently visible tabs PLUS recently promoted (active) threads, excluding dormant threads.
    pub fn eligible_poll_keys(&self, now_sec: i64) -> Vec<String> {
        let mut out: Vec<String> = self.visible_tabs.iter().cloned().collect();
        for (k, ts) in &self.promoted_threads {
            if !out.iter().any(|existing| existing == k)
                && now_sec.saturating_sub(*ts) <= crate::rate_limit::THREAD_PROMOTION_TTL_SEC
            {
                out.push(k.clone());
            }
        }
        out
    }

    /// Computes the adaptive active-tab poll interval (seconds) across visible tabs using
    /// burst -> idle decay, taking the fastest interval among currently visible tabs.
    pub fn active_poll_interval_sec(&self, now_sec: i64) -> u32 {
        let base = self.settings.active_poll_interval_sec.clamp(3, 300);
        if self.visible_tabs.is_empty() {
            return base;
        }
        self.visible_tabs
            .iter()
            .map(|k| {
                crate::rate_limit::adaptive_poll_interval_sec(
                    base,
                    self.last_activity_sec.get(k).copied(),
                    now_sec,
                )
            })
            .min()
            .unwrap_or(base)
    }

    pub fn is_negatively_cached_user(&self, uid: &str, now_sec: i64) -> bool {
        self.failed_user_lookups
            .get(uid)
            .is_some_and(|&ts| now_sec.saturating_sub(ts) < NEGATIVE_CACHE_TTL_SEC)
    }

    pub fn is_negatively_cached_emoji(&self, name: &str, now_sec: i64) -> bool {
        self.failed_emoji_lookups
            .get(name)
            .is_some_and(|&ts| now_sec.saturating_sub(ts) < NEGATIVE_CACHE_TTL_SEC)
    }

    pub fn is_negatively_cached_thumb(&self, url: &str, now_sec: i64) -> bool {
        self.failed_thumb_lookups
            .get(url)
            .is_some_and(|&ts| now_sec.saturating_sub(ts) < NEGATIVE_CACHE_TTL_SEC)
    }

    pub fn is_negatively_cached_canvas(&self, file_id: &str, now_sec: i64) -> bool {
        self.failed_canvas_lookups
            .get(file_id)
            .is_some_and(|&ts| now_sec.saturating_sub(ts) < NEGATIVE_CACHE_TTL_SEC)
    }

    /// Enqueues a single enrichment work item if not already cached, negatively cached, or queued.
    pub fn enqueue_enrich(&mut self, item: EnrichItem, tab_key: &str, now_sec: i64) -> bool {
        if self.enrich_queue.len() >= MAX_ENRICH_QUEUE_ITEMS {
            return false;
        }
        match &item {
            EnrichItem::UserInfo(uid) => {
                if uid.is_empty()
                    || uid == "unknown"
                    || uid == "USLACKBOT"
                    || self.is_negatively_cached_user(uid, now_sec)
                    || self
                        .persisted
                        .users
                        .get(uid)
                        .is_some_and(|u| u.profile_enriched)
                {
                    return false;
                }
            }
            EnrichItem::Avatar(uid) => {
                if uid.is_empty()
                    || uid == "unknown"
                    || self.avatar_cache.contains_key(uid)
                    || self
                        .persisted
                        .users
                        .get(uid)
                        .and_then(|u| u.avatar_url.as_deref())
                        .is_none_or(|url| self.is_negatively_cached_thumb(url, now_sec))
                {
                    return false;
                }
            }
            EnrichItem::CustomEmoji(name) => {
                let norm = Self::normalize_emoji_name(name);
                if norm.is_empty()
                    || crate::slack_files::resolve_slack_emoji_unicode(&norm).is_some()
                    || self.custom_emoji_data_urls.contains_key(&norm)
                    || self.is_negatively_cached_emoji(&norm, now_sec)
                {
                    return false;
                }
            }
            EnrichItem::Thumb(url) => {
                if url.is_empty()
                    || !url.starts_with("https://")
                    || self.thumb_cache.contains_key(url)
                    || self.is_negatively_cached_thumb(url, now_sec)
                {
                    return false;
                }
            }
            EnrichItem::CanvasPreview(file_id) => {
                if file_id.is_empty()
                    || self.is_negatively_cached_canvas(file_id, now_sec)
                    || self
                        .file_contents
                        .get(file_id)
                        .and_then(|c| c.content_markdown.as_deref())
                        .is_some_and(|md| !md.trim().is_empty())
                {
                    return false;
                }
            }
        }
        if !self.enrich_queued.insert(item.clone()) {
            return false;
        }
        self.enrich_queue.push_back(item);
        if !tab_key.is_empty() {
            self.enrich_dirty_tabs.insert(tab_key.to_owned());
        }
        true
    }

    pub fn clear_enrichment_state(&mut self) {
        self.enrich_queue.clear();
        self.enrich_queued.clear();
        self.enrich_dirty_tabs.clear();
        self.failed_user_lookups.clear();
        self.failed_emoji_lookups.clear();
        self.failed_thumb_lookups.clear();
        self.failed_canvas_lookups.clear();
    }

    /// Returns the oldest cached message timestamp (`ts`) for a conversation, if any.
    pub fn oldest_cached_message_ts(&self, key: &ConversationKey) -> Option<String> {
        self.persisted
            .messages
            .get(&key.as_key_string())
            .and_then(|list| list.iter().map(|m| m.ts.as_str()).min())
            .map(str::to_owned)
    }

    /// Returns the newest cached message timestamp (`ts`) for a conversation, if any.
    pub fn latest_cached_message_ts(&self, key: &ConversationKey) -> Option<String> {
        self.persisted
            .messages
            .get(&key.as_key_string())
            .and_then(|list| list.iter().map(|m| m.ts.as_str()).max())
            .map(str::to_owned)
    }

    pub fn merge_messages(&mut self, key: &ConversationKey, incoming: Vec<Message>) -> bool {
        self.merge_messages_preserving_ts(key, incoming, None)
    }

    pub fn merge_messages_preserving_ts(
        &mut self,
        key: &ConversationKey,
        incoming: Vec<Message>,
        preserve_ts: Option<&str>,
    ) -> bool {
        let key_str = key.as_key_string();
        let list = self.persisted.messages.entry(key_str.clone()).or_default();
        let mut changed = false;
        for mut msg in incoming {
            if let Some(slot) = list.iter_mut().find(|m| m.ts == msg.ts) {
                // Preserve locally enriched OpenGraph/oEmbed previews when Slack history omits
                // attachments (e.g., masked `<url|label>` hyperlinks or 1-hour duplicate unfurl skips).
                if !slot.attachments.is_empty()
                    && (msg.attachments.is_empty()
                        || attachments_richness(&slot.attachments)
                            > attachments_richness(&msg.attachments))
                {
                    msg.attachments = slot.attachments.clone();
                }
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
            if list.len() > MAX_IN_MEMORY_MESSAGES_PER_KEY {
                let drop_count = list.len() - MAX_IN_MEMORY_MESSAGES_PER_KEY;
                if let Some(target_ts) = preserve_ts
                    && let Some(pos) = list.iter().position(|m| m.ts == target_ts)
                    && pos < drop_count
                {
                    // Keep the jumped-to thread root message (and a small slice before it) while
                    // still capping memory by trimming the middle gap between it and recent history.
                    let keep_head = (pos + 1).min(drop_count);
                    let trim_end = (keep_head + drop_count).min(list.len());
                    if keep_head < trim_end {
                        list.drain(keep_head..trim_end);
                    }
                } else {
                    list.drain(0..drop_count);
                }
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

        // Always keep sidebar preview & latest timestamp fresh even for self-sent or visible tabs;
        // only increment unread/mention badges when the message is from someone else in a hidden tab.
        if matches!(key.kind, ConversationKind::Thread) {
            if let Some(th) = self.persisted.threads.get_mut(&key_str) {
                if ts.as_str() > th.latest_reply_ts.as_str() {
                    th.latest_reply_ts = ts;
                }
                if !is_self && !is_visible {
                    th.unread_count = th.unread_count.saturating_add(1);
                    if is_mention {
                        th.mention_count = th.mention_count.saturating_add(1);
                    }
                }
            }
        } else if let Some(conv) = self.persisted.conversations.get_mut(&key.channel_id) {
            if conv
                .latest_ts
                .as_deref()
                .is_none_or(|cur| ts.as_str() >= cur)
            {
                conv.latest_ts = Some(ts);
                conv.latest_preview = Some(preview);
            }
            if !is_self && !is_visible {
                conv.unread_count = conv.unread_count.saturating_add(1);
                if is_mention {
                    conv.mention_count = conv.mention_count.saturating_add(1);
                }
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
            .map(|mut c| {
                if let Some(uid) = c.peer_user_id.as_deref()
                    && let Some(u) = self.persisted.users.get(uid)
                {
                    c.online = u.online;
                    c.peer_dnd = u.dnd_snoozed;
                    c.peer_avatar_data_url = self.avatar_cache.get(uid).cloned();
                    c.peer_status_emoji = u.status_emoji.clone();
                    c.peer_status_text = u.status_text.clone();
                }
                c
            })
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
            desktop_push_configured: host::secret_is_set(crate::slack_api::SECRET_COOKIE_D)
                && (host::secret_is_set(crate::slack_api::SECRET_DESKTOP_TOKEN)
                    || self.desktop_token_auto_detected),
            desktop_api_active: crate::slack_api::is_desktop_api_preferred(),
            desktop_token_auto_detected: self.desktop_token_auto_detected,
            desktop_push_paused_reason: self.desktop_push_paused_reason.clone(),
            desktop_push_sync_command: crate::desktop_session::MACOS_COOKIE_SYNC_COMMAND.to_owned(),
            sync_mode: self.sync_mode,
            dnd_enabled: self.persisted.dnd_enabled,
            rate_limited_until_hint: self.rate_limited_hint.clone(),
            last_error: self.last_error.clone(),
            auth_expired: self.auth_expired,
            workspace: self.persisted.workspace.clone(),
            total_mentions,
            total_unread,
            active_tab_key: self.active_tab_key.clone(),
            open_tab_keys: self.open_tabs.iter().cloned().collect(),
            sections: self.persisted.sections.clone(),
            sections_source: self.persisted.sections_source.clone(),
            channels,
            threads,
            dms,
            files: self.sorted_files(),
            files_total_count: self.persisted.files_total_count,
            files_has_more: !self.files_exhausted
                && (self.files_has_more
                    || self
                        .persisted
                        .files_total_count
                        .is_some_and(|tot| tot > self.persisted.files.len() as u64)),
            recent_file_ids: self.persisted.recent_file_ids.clone(),
            files_missing_scope: self.persisted.files_missing_scope.clone(),
            custom_emojis: self.custom_emoji_data_urls.clone(),
        }
    }

    pub fn upsert_files(&mut self, incoming: Vec<SlackFile>) {
        for mut f in incoming {
            if f.is_starred {
                self.persisted.starred_file_ids.insert(f.id.clone());
            } else if self.persisted.starred_file_ids.contains(&f.id) {
                f.is_starred = true;
            }
            if let Some(prev) = self.persisted.files.get(&f.id) {
                if (f.author_name.is_empty() || f.author_name == f.user_id)
                    && !prev.author_name.is_empty()
                    && prev.author_name != prev.user_id
                {
                    f.author_name = prev.author_name.clone();
                }
                if f.last_viewed_at.is_none() {
                    f.last_viewed_at = prev.last_viewed_at;
                }
                if f.read_time_min.is_none() {
                    f.read_time_min = prev.read_time_min;
                }
                if f.preview_text.is_none() {
                    f.preview_text = prev.preview_text.clone();
                }
                if f.url_private_download.is_none() {
                    f.url_private_download = prev.url_private_download.clone();
                }
                if f.permalink.is_none() {
                    f.permalink = prev.permalink.clone();
                }
                if f.editable.is_none() {
                    f.editable = prev.editable;
                }
                if f.non_owner_editable.is_none() {
                    f.non_owner_editable = prev.non_owner_editable;
                }
                if f.access.is_none() {
                    f.access = prev.access.clone();
                }
                if f.org_access.is_none() {
                    f.org_access = prev.org_access.clone();
                }
                if f.editors.is_empty() && !prev.editors.is_empty() {
                    f.editors = prev.editors.clone();
                }
            }
            self.persisted.files.insert(f.id.clone(), f);
        }
        // Cap catalog to 600 newest/starred files so infinite-scroll pages stay intact
        // while keeping persisted state bounded.
        if self.persisted.files.len() > 600 {
            let mut ranked: Vec<(String, bool, i64)> = self
                .persisted
                .files
                .values()
                .map(|f| {
                    (
                        f.id.clone(),
                        f.is_starred || self.persisted.starred_file_ids.contains(&f.id),
                        f.last_viewed_at.unwrap_or(f.updated.max(f.created)),
                    )
                })
                .collect();
            ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
            let keep: BTreeSet<String> = ranked.into_iter().take(600).map(|x| x.0).collect();
            self.persisted.files.retain(|k, _| keep.contains(k));
        }
    }

    pub fn record_file_viewed(&mut self, file_id: &str, now_sec: i64) {
        self.persisted.recent_file_ids.retain(|id| id != file_id);
        self.persisted.recent_file_ids.insert(0, file_id.to_owned());
        self.persisted.recent_file_ids.truncate(20);
        if let Some(f) = self.persisted.files.get_mut(file_id) {
            f.last_viewed_at = Some(now_sec);
        }
    }

    pub fn set_file_starred(&mut self, file_id: &str, starred: bool) -> bool {
        let changed = if starred {
            self.persisted.starred_file_ids.insert(file_id.to_owned())
        } else {
            self.persisted.starred_file_ids.remove(file_id)
        };
        let mut file_changed = false;
        if let Some(f) = self.persisted.files.get_mut(file_id)
            && f.is_starred != starred
        {
            f.is_starred = starred;
            file_changed = true;
        }
        changed || file_changed
    }

    pub fn toggle_file_star(&mut self, file_id: &str) -> bool {
        let next = !self.persisted.starred_file_ids.contains(file_id);
        self.set_file_starred(file_id, next);
        next
    }

    /// Replaces `starred_file_ids` with the authoritative favorite set from Slack's
    /// `files.favorites.list` and updates `is_starred` on all cached files.
    pub fn apply_remote_file_favorites(&mut self, starred_ids: BTreeSet<String>) -> bool {
        let mut changed = self.persisted.starred_file_ids != starred_ids;
        self.persisted.starred_file_ids = starred_ids;
        for f in self.persisted.files.values_mut() {
            let should_star = self.persisted.starred_file_ids.contains(&f.id);
            if f.is_starred != should_star {
                f.is_starred = should_star;
                changed = true;
            }
        }
        changed
    }

    pub fn sorted_files(&self) -> Vec<SlackFile> {
        let mut out: Vec<SlackFile> = self
            .persisted
            .files
            .values()
            .cloned()
            .map(|mut f| {
                f.title = crate::slack_files::decode_html_entities(&f.title);
                f.is_starred = f.is_starred || self.persisted.starred_file_ids.contains(&f.id);
                if !f.user_id.is_empty()
                    && let Some(u) = self.persisted.users.get(&f.user_id)
                {
                    f.author_name = u.display_name.clone();
                }
                f
            })
            .collect();
        out.sort_by(|a, b| {
            let a_ts = a.last_viewed_at.unwrap_or(a.updated.max(a.created));
            let b_ts = b.last_viewed_at.unwrap_or(b.updated.max(b.created));
            b_ts.cmp(&a_ts).then_with(|| a.title.cmp(&b.title))
        });
        out
    }

    pub fn file_tab_snapshot(&self, file_id: &str) -> FileTabSnapshot {
        let mut file = self
            .persisted
            .files
            .get(file_id)
            .cloned()
            .unwrap_or_else(|| SlackFile {
                id: file_id.to_owned(),
                title: format!("Slack File {file_id}"),
                kind: SlackFileKind::Canvas,
                pretty_type: "Canvas".into(),
                is_canvas: true,
                ..SlackFile::default()
            });
        file.title = crate::slack_files::decode_html_entities(&file.title);
        file.is_starred = file.is_starred || self.persisted.starred_file_ids.contains(file_id);
        if !file.user_id.is_empty()
            && let Some(u) = self.persisted.users.get(&file.user_id)
        {
            file.author_name = u.display_name.clone();
        }
        let cached = self.file_contents.get(file_id);
        let users = self
            .persisted
            .users
            .iter()
            .map(|(id, u)| (id.clone(), u.display_name.clone()))
            .collect();

        // Collect Canvas member IDs (author, editors, and users already mentioned in the Canvas)
        // so `@` autocomplete prioritizes Canvas members and labels non-members clearly.
        let mut canvas_member_set = BTreeSet::new();
        if !file.user_id.is_empty() {
            canvas_member_set.insert(file.user_id.clone());
        }
        for uid in &file.editors {
            if !uid.is_empty() {
                canvas_member_set.insert(uid.clone());
            }
        }
        if let Some(html) = cached.and_then(|c| c.content_html.as_deref()) {
            for uid in crate::slack_files::extract_canvas_user_ids(html) {
                canvas_member_set.insert(uid);
            }
        }
        let canvas_member_ids: Vec<String> = canvas_member_set.iter().cloned().collect();

        // Populate `user_profiles` for Canvas members first, then cached workspace users (up to 200)
        // so `@` autocomplete renders real avatars, online dots, and status text with 0 HTTP calls.
        let mut user_profiles = BTreeMap::new();
        for uid in &canvas_member_ids {
            if let Some(view) = self.user_view(uid) {
                user_profiles.insert(uid.clone(), view);
            }
        }
        for uid in self.persisted.users.keys() {
            if user_profiles.len() >= 200 {
                break;
            }
            if !user_profiles.contains_key(uid)
                && let Some(view) = self.user_view(uid)
            {
                user_profiles.insert(uid.clone(), view);
            }
        }

        let mut channels: BTreeMap<String, String> = self
            .persisted
            .conversations
            .iter()
            .map(|(id, c)| (id.clone(), c.name.clone()))
            .collect();
        if let Some(c) = cached {
            for (cid, cname) in &c.resolved_channels {
                channels.entry(cid.clone()).or_insert_with(|| cname.clone());
            }
        }
        let shared_channels: BTreeSet<&str> = file.channels.iter().map(String::as_str).collect();
        let mut channel_options: Vec<crate::model::CanvasChannelOption> = self
            .persisted
            .conversations
            .values()
            .filter(|c| {
                matches!(
                    c.kind,
                    ConversationKind::Channel | ConversationKind::PrivateChannel
                )
            })
            .map(|c| crate::model::CanvasChannelOption {
                id: c.id.clone(),
                name: c.name.trim_start_matches('#').to_owned(),
                is_private: matches!(c.kind, ConversationKind::PrivateChannel),
            })
            .collect();
        if let Some(c) = cached {
            for (cid, cname) in &c.resolved_channels {
                if !channel_options.iter().any(|ch| ch.id == *cid) {
                    channel_options.push(crate::model::CanvasChannelOption {
                        id: cid.clone(),
                        name: cname.trim_start_matches('#').to_owned(),
                        is_private: cid.starts_with('G'),
                    });
                }
            }
        }
        channel_options.sort_by(|a, b| {
            shared_channels
                .contains(b.id.as_str())
                .cmp(&shared_channels.contains(a.id.as_str()))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });

        let workspace_host = self
            .persisted
            .workspace
            .as_ref()
            .and_then(|w| {
                w.team_url
                    .strip_prefix("https://")
                    .or_else(|| w.team_url.strip_prefix("http://"))
                    .map(|s| s.split('/').next().unwrap_or("").to_owned())
            })
            .filter(|h| !h.is_empty());
        let current_uid = self
            .persisted
            .workspace
            .as_ref()
            .map(|w| w.user_id.as_str())
            .unwrap_or_default();
        let can_edit = if self.persisted.demo_mode {
            file.is_canvas
        } else {
            file.can_edit_by(current_uid)
        };
        let tab_key = format!("file:{file_id}");
        let canvas_font_size = self.persisted.tab_font_sizes.get(&tab_key).copied();
        let mut custom_emojis = self.custom_emoji_data_urls.clone();
        if let Some(c) = cached {
            for (k, v) in &c.custom_emojis {
                custom_emojis.insert(k.clone(), v.clone());
            }
        }

        FileTabSnapshot {
            tab_key,
            can_edit,
            loading: cached.is_none_or(|c| !c.loaded),
            content_html: cached.and_then(|c| c.content_html.clone()),
            content_markdown: cached.and_then(|c| c.content_markdown.clone()),
            content_code: cached.and_then(|c| c.content_code.clone()),
            media_data_url: cached.and_then(|c| c.media_data_url.clone()),
            media_chunked: false,
            media_mime: None,
            media_transfer_id: None,
            cover_image_data_url: cached.and_then(|c| c.cover_image_data_url.clone()),
            inline_images: cached.map(|c| c.inline_images.clone()).unwrap_or_default(),
            linked_files: cached.map(|c| c.linked_files.clone()).unwrap_or_default(),
            custom_emojis,
            channels,
            channel_options,
            workspace_host,
            current_user_id: (!current_uid.is_empty()).then(|| current_uid.to_owned()),
            canvas_member_ids,
            missing_scope: cached.and_then(|c| c.missing_scope.clone()),
            last_error: cached.and_then(|c| c.last_error.clone()),
            file,
            users,
            user_profiles,
            canvas_font_size,
            demo_mode: self.persisted.demo_mode,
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

        let peer_profile = conv
            .and_then(|c| c.peer_user_id.as_deref())
            .and_then(|uid| self.user_view(uid));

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
                let sub = peer_profile
                    .as_ref()
                    .and_then(|u| u.status_text.clone().or_else(|| u.title.clone()));
                (
                    t,
                    sub,
                    peer_profile
                        .as_ref()
                        .map(|u| u.online)
                        .or_else(|| conv.map(|c| c.online)),
                )
            }
            ConversationKind::Channel | ConversationKind::PrivateChannel => {
                let t = conv
                    .map(Conversation::tab_title)
                    .unwrap_or_else(|| channel_name.clone());
                let sub = conv.and_then(|c| c.topic.clone().or_else(|| c.purpose.clone()));
                (t, sub, None)
            }
        };

        let mut messages = self
            .persisted
            .messages
            .get(&key_str)
            .cloned()
            .unwrap_or_default();
        for msg in &mut messages {
            crate::link_preview::deduplicate_canvas_attachments(&mut msg.attachments);
            for att in &mut msg.attachments {
                self.hydrate_preview_from_cache(att);
            }
            crate::link_preview::deduplicate_canvas_attachments(&mut msg.attachments);
        }

        let users = self
            .persisted
            .users
            .iter()
            .map(|(id, u)| (id.clone(), u.display_name.clone()))
            .collect();

        // Include full UserView (with cached data: avatar URLs + statuses) for authors, repliers, quoted authors & DM peer.
        let mut needed_uids: BTreeSet<&str> = BTreeSet::new();
        for m in &messages {
            needed_uids.insert(m.user_id.as_str());
            for ru in &m.reply_users {
                needed_uids.insert(ru.as_str());
            }
            for rx in &m.reactions {
                for uid in &rx.users {
                    needed_uids.insert(uid.as_str());
                }
            }
            for att in &m.attachments {
                if let Some(quid) = att.quote_user_id.as_deref() {
                    needed_uids.insert(quid);
                }
            }
        }
        if let Some(p) = &peer_profile {
            needed_uids.insert(p.id.as_str());
        }
        if let Some(ws) = &self.persisted.workspace {
            needed_uids.insert(ws.user_id.as_str());
        }
        let mut user_profiles = BTreeMap::new();
        for uid in needed_uids {
            if let Some(view) = self.user_view(uid) {
                user_profiles.insert(uid.to_owned(), view);
            }
        }

        // Build prioritized `@` mention candidates:
        // 1) Recent participants & channel members (online first)
        // 2) Current user `(you)`
        // 3) Remaining cached workspace & DM users
        let mut seen_mentions: BTreeSet<String> = BTreeSet::new();
        let mut primary_ids: Vec<String> = Vec::new();
        for m in messages.iter().rev() {
            if m.user_id != "unknown" && seen_mentions.insert(m.user_id.clone()) {
                primary_ids.push(m.user_id.clone());
            }
            for ru in &m.reply_users {
                if seen_mentions.insert(ru.clone()) {
                    primary_ids.push(ru.clone());
                }
            }
        }
        if let Some(p) = &peer_profile
            && seen_mentions.insert(p.id.clone())
        {
            primary_ids.push(p.id.clone());
        }
        if let Some(members) = self.channel_members.get(&key.channel_id) {
            for uid in members {
                if seen_mentions.insert(uid.clone()) {
                    primary_ids.push(uid.clone());
                }
            }
        }
        if let Some(ws) = &self.persisted.workspace
            && !ws.user_id.is_empty()
            && seen_mentions.insert(ws.user_id.clone())
        {
            primary_ids.push(ws.user_id.clone());
        }
        let mut mention_candidates: Vec<UserView> = primary_ids
            .iter()
            .filter_map(|uid| self.user_view(uid))
            .filter(|u| !u.is_bot)
            .collect();
        mention_candidates.sort_by(|a, b| {
            b.online.cmp(&a.online).then_with(|| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
            })
        });
        let mut secondary: Vec<UserView> = self
            .persisted
            .users
            .keys()
            .filter(|uid| seen_mentions.insert((*uid).clone()))
            .filter_map(|uid| self.user_view(uid))
            .filter(|u| !u.is_bot)
            .collect();
        secondary.sort_by(|a, b| {
            b.online.cmp(&a.online).then_with(|| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
            })
        });
        mention_candidates.extend(secondary);
        mention_candidates.truncate(80);

        // Attach cached custom workspace emojis referenced by messages, reactions, statuses, or topic.
        let mut custom_emojis = BTreeMap::new();
        for name in
            Self::collect_emoji_names_for_tab(&messages, &user_profiles, subtitle.as_deref())
        {
            if let Some(val) = self.custom_emoji_data_urls.get(&name) {
                custom_emojis.insert(name, val.clone());
            }
        }

        let has_more_older =
            if self.persisted.demo_mode || matches!(key.kind, ConversationKind::Thread) {
                false
            } else if let Some(&known) = self.history_has_more.get(&key_str) {
                known
            } else {
                !messages.is_empty()
            };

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
            peer_profile,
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
            messages,
            draft: self
                .persisted
                .drafts
                .get(&key_str)
                .cloned()
                .unwrap_or_default(),
            users,
            user_profiles,
            custom_emojis,
            mention_candidates,
            chat_font_size: self.persisted.tab_font_sizes.get(&key_str).copied(),
            scroll_to_ts: self.pending_scroll_ts.get(&key_str).cloned(),
            has_more_older,
            last_error: self.last_error.clone(),
            auth_expired: self.auth_expired,
        }
    }

    pub fn normalize_emoji_name(raw: &str) -> String {
        raw.trim()
            .trim_matches(':')
            .split("::")
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }

    pub fn collect_emoji_names_for_messages(&self, messages: &[Message]) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut push = |raw: &str| {
            let name = Self::normalize_emoji_name(raw);
            if !name.is_empty() && seen.insert(name.clone()) {
                out.push(name);
            }
        };
        for m in messages {
            for r in &m.reactions {
                push(&r.name);
            }
            for sc in crate::slack_files::extract_custom_emoji_names(&m.text) {
                push(&sc);
            }
            for att in &m.attachments {
                if att.is_slack_quote
                    && let Some(ref qt) = att.text
                {
                    for sc in crate::slack_files::extract_custom_emoji_names(qt) {
                        push(&sc);
                    }
                }
            }
            if let Some(u) = self.persisted.users.get(&m.user_id)
                && let Some(se) = u.status_emoji.as_deref()
            {
                push(se);
            }
        }
        out
    }

    fn collect_emoji_names_for_tab(
        messages: &[Message],
        user_profiles: &BTreeMap<String, UserView>,
        subtitle: Option<&str>,
    ) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut push = |raw: &str| {
            let name = Self::normalize_emoji_name(raw);
            if !name.is_empty() && seen.insert(name.clone()) {
                out.push(name);
            }
        };
        if let Some(sub) = subtitle {
            for sc in crate::slack_files::extract_custom_emoji_names(sub) {
                push(&sc);
            }
        }
        for m in messages {
            for r in &m.reactions {
                push(&r.name);
            }
            for sc in crate::slack_files::extract_custom_emoji_names(&m.text) {
                push(&sc);
            }
            for att in &m.attachments {
                if att.is_slack_quote
                    && let Some(ref qt) = att.text
                {
                    for sc in crate::slack_files::extract_custom_emoji_names(qt) {
                        push(&sc);
                    }
                }
            }
        }
        for u in user_profiles.values() {
            if let Some(se) = u.status_emoji.as_deref() {
                push(se);
            }
        }
        out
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
                avatar_url: None,
                status_emoji: Some(":computer:".into()),
                status_text: Some("Coding in OpenIDEA".into()),
                status_expiration: None,
                dnd_snoozed: false,
                profile_enriched: true,
            },
            UserProfile {
                id: "U_ALEX".into(),
                username: "alex".into(),
                display_name: "Alex Rivera".into(),
                title: Some("Backend Lead".into()),
                online: true,
                is_bot: false,
                avatar_url: None,
                status_emoji: Some(":speech_balloon:".into()),
                status_text: Some("In a design review".into()),
                status_expiration: None,
                dnd_snoozed: false,
                profile_enriched: true,
            },
            UserProfile {
                id: "U_MAYA".into(),
                username: "maya".into(),
                display_name: "Maya Chen".into(),
                title: Some("SRE On-Call".into()),
                online: true,
                is_bot: false,
                avatar_url: None,
                status_emoji: Some(":headphones:".into()),
                status_text: Some("On-call triage".into()),
                status_expiration: None,
                dnd_snoozed: false,
                profile_enriched: true,
            },
            UserProfile {
                id: "U_SAM".into(),
                username: "sam".into(),
                display_name: "Sam Patel".into(),
                title: Some("Payments Engineer".into()),
                online: false,
                is_bot: false,
                avatar_url: None,
                status_emoji: Some(":palm_tree:".into()),
                status_text: Some("PTO — back Monday".into()),
                status_expiration: None,
                dnd_snoozed: true,
                profile_enriched: true,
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
                attachments: crate::link_preview::extract_urls(text)
                    .into_iter()
                    .filter_map(|u| crate::link_preview::synthesize_link_preview(&u))
                    .collect(),
                text: text.into(),
                reply_count: replies,
                latest_reply_ts: if replies > 0 {
                    Some("1765392420.000300".into())
                } else {
                    None
                },
                reply_users: if replies > 0 {
                    vec!["U_ALEX".into(), "U_MAYA".into()]
                } else {
                    Vec::new()
                },
                reactions: if replies > 0 {
                    vec![Reaction {
                        name: "eyes".into(),
                        count: 2,
                        reacted_by_me: false,
                        users: vec!["U_ALEX".into(), "U_MAYA".into()],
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
                peer_dnd: false,
                peer_avatar_data_url: None,
                peer_status_emoji: None,
                peer_status_text: None,
                is_ext_shared: false,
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
                peer_dnd: false,
                peer_avatar_data_url: None,
                peer_status_emoji: None,
                peer_status_text: None,
                is_ext_shared: false,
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
                peer_dnd: false,
                peer_avatar_data_url: None,
                peer_status_emoji: Some(":speech_balloon:".into()),
                peer_status_text: Some("In a design review".into()),
                is_ext_shared: false,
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
                peer_dnd: true,
                peer_avatar_data_url: None,
                peer_status_emoji: Some(":palm_tree:".into()),
                peer_status_text: Some("PTO — back Monday".into()),
                is_ext_shared: false,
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

        self.persisted.sections = vec![
            SidebarSection {
                id: "demo_stars".into(),
                kind: SectionType::Stars,
                name: "Starred".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "demo_mychannels".into(),
                kind: SectionType::Standard,
                name: "MyChannels".into(),
                emoji: None,
                channel_ids: vec!["C_ALERTS".into()],
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "demo_channels".into(),
                kind: SectionType::Channels,
                name: "Channels".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Alpha,
                source: SectionSource::Local,
            },
            SidebarSection {
                id: "demo_dms".into(),
                kind: SectionType::DirectMessages,
                name: "Direct messages".into(),
                emoji: None,
                channel_ids: Vec::new(),
                collapsed: false,
                filter: SectionFilter::All,
                sort: SectionSort::Recent,
                source: SectionSource::Local,
            },
        ];
        self.persisted.sections_source = Some("Demo".into());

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

        self.persisted.files.clear();
        self.persisted.starred_file_ids.clear();
        self.persisted.recent_file_ids.clear();
        self.persisted.files_missing_scope = None;
        self.file_contents.clear();

        let demo_canvas_md = "# [RFC] Tachyon new mai-dev branch and CI/CD improvement\n\n## Context\n\nIn current world, a Tachyon change reaches an MAI run through these steps:\n\n1. PR to `main`.\n2. `Tachyon-Official` publishes to `tachyonprodacr` and `Tachyon-Feed`.\n3. Manual runs the mirror pipeline in Mango or Yolo.\n\nThis RFC goal is to create a Tachyon development branch with CI/CD and a faster development/deployment path, both for faster development iteration and faster deployment to MAI runs.\n\n- A change merged to `mai-dev` is available for use in MAI PyPI servers within 1-2 hours.\n- Every change in `mai-dev` eventually lands in `main`. `mai-dev` is a staging branch, not a fork.\n\n## Overall Plan\n\n### 1. Branch Model\n\n- Create `mai-dev` from `main`. PR on `mai-dev` will require `Tachyon-PullRequest` build validation and reviewers.\n- [x] Document promotion cadence from `mai-dev` to `main`\n- [ ] Enable automated mirror trigger on merge\n\n| Stage | Branch | Publish SLA |\n| --- | --- | --- |\n| Staging | `mai-dev` | 1-2 hours |\n| Production | `main` | Daily release |\n";
        let demo_oncall_md = "# HPC Storage — On-call Rotation & Runbook\n\n## Primary Checklist\n\n- [x] Verify `pv-cleanup` CronJob health across `falcon-*` clusters\n- [ ] Check NVMe cache saturation on `aks-system-*` nodes\n\n## Quick Escalation\n\nPing `#backend-alerts` for checkout or storage SLO regressions.\n";
        let demo_files = vec![
            SlackFile {
                id: "F0DEMO_RFC".into(),
                title: "[RFC] Tachyon new mai-dev branch and CI/CD improvement".into(),
                name: "rfc-tachyon-mai-dev.canvas".into(),
                kind: SlackFileKind::Canvas,
                filetype: "quip".into(),
                pretty_type: "Canvas".into(),
                mimetype: "application/vnd.slack-docs".into(),
                size: demo_canvas_md.len() as u64,
                user_id: "U_MAYA".into(),
                author_name: "Maya Chen".into(),
                created: 1765300000,
                updated: 1765392000,
                url_private: None,
                url_private_download: None,
                permalink: Some("https://acme-eng.slack.com/docs/T0DEMO/F0DEMO_RFC".into()),
                preview_text: Some("RFC for Tachyon mai-dev staging branch and CI/CD automation".into()),
                channels: vec!["C_ALERTS".into()],
                is_starred: false,
                is_canvas: true,
                read_time_min: Some(7),
                last_viewed_at: Some(1765392500),
                header_image_url: None,
                ..SlackFile::default()
            },
            SlackFile {
                id: "F0DEMO_ONCALL".into(),
                title: "HPC Storage — On-call Rotation & Runbook".into(),
                name: "hpc-storage-oncall.canvas".into(),
                kind: SlackFileKind::Canvas,
                filetype: "quip".into(),
                pretty_type: "Canvas".into(),
                mimetype: "application/vnd.slack-docs".into(),
                size: demo_oncall_md.len() as u64,
                user_id: "U_ALEX".into(),
                author_name: "Alex Rivera".into(),
                created: 1765200000,
                updated: 1765380000,
                url_private: None,
                url_private_download: None,
                permalink: Some("https://acme-eng.slack.com/docs/T0DEMO/F0DEMO_ONCALL".into()),
                preview_text: Some("On-call rotation and pv-cleanup runbook".into()),
                channels: vec!["C_ALERTS".into()],
                is_starred: true,
                is_canvas: true,
                read_time_min: Some(3),
                last_viewed_at: Some(1765385000),
                header_image_url: None,
                ..SlackFile::default()
            },
            SlackFile {
                id: "F0DEMO_REPORT".into(),
                title: "tachyon_io_uring_report.pdf".into(),
                name: "tachyon_io_uring_report.pdf".into(),
                kind: SlackFileKind::Pdf,
                filetype: "pdf".into(),
                pretty_type: "PDF".into(),
                mimetype: "application/pdf".into(),
                size: 482_304,
                user_id: "U_SAM".into(),
                author_name: "Sam Patel".into(),
                created: 1765100000,
                updated: 1765350000,
                url_private: None,
                url_private_download: None,
                permalink: Some("https://acme-eng.slack.com/files/U_SAM/F0DEMO_REPORT/tachyon_io_uring_report.pdf".into()),
                preview_text: Some("Benchmark comparing io_uring vs epoll throughput on NVMe checkpointing.".into()),
                channels: vec!["C_REVIEWS".into()],
                is_starred: false,
                is_canvas: false,
                read_time_min: None,
                last_viewed_at: Some(1765360000),
                header_image_url: None,
                ..SlackFile::default()
            },
        ];
        self.upsert_files(demo_files);
        self.persisted.recent_file_ids = vec!["F0DEMO_RFC".into(), "F0DEMO_ONCALL".into()];
        self.file_contents.insert(
            "F0DEMO_RFC".into(),
            CachedFileContent {
                content_markdown: Some(demo_canvas_md.into()),
                loaded: true,
                ..CachedFileContent::default()
            },
        );
        self.file_contents.insert(
            "F0DEMO_ONCALL".into(),
            CachedFileContent {
                content_markdown: Some(demo_oncall_md.into()),
                loaded: true,
                ..CachedFileContent::default()
            },
        );
        self.file_contents.insert(
            "F0DEMO_REPORT".into(),
            CachedFileContent {
                content_markdown: Some(
                    "## Benchmark Summary\n\n- **io_uring** reduced p99 checkpoint write latency by **38%**.\n- Recommended buffer ring depth: `256`.".into(),
                ),
                loaded: true,
                ..CachedFileContent::default()
            },
        );

        self.save();
    }
}

pub fn is_stale_provider_placeholder(att: &crate::model::LinkPreview) -> bool {
    let stale_github = att
        .image_url
        .as_deref()
        .is_some_and(|u| u.starts_with("https://opengraph.githubassets.com/"))
        && att.author_name.is_none()
        && att.badge.is_none()
        && att.text.is_none();
    let stale_datadog = att
        .title
        .as_deref()
        .is_some_and(|t| t.starts_with("Datadog Share Link ("))
        && att
            .text
            .as_deref()
            .is_some_and(|t| t.contains("shortlinks require browser SSO"));
    // Upgrade older Datadog dashboard/monitor/shortlink cache entries that didn't yet carry a real chart
    // or still have raw metric-query fallback titles / verbose summary text / legacy table fallback.
    let stale_datadog_no_chart = att.site_name.as_deref() == Some("Datadog")
        && (att.url.contains("/dashboard/")
            || att.url.contains("/monitors/")
            || att.url.contains("/s/")
            || att.url.contains("/u/"))
        && ((att.image_url.is_none() && att.thumb_url.is_none())
            || att.title.as_deref().is_some_and(|t| {
                t.starts_with("Datadog Widget (") || t.starts_with("Datadog Share Link (")
            })
            || att.text.as_deref().is_some_and(|t| {
                t.starts_with("Rendered ") || t.contains("could not be resolved")
            })
            || att
                .image_url
                .as_deref()
                .is_some_and(|u| u.starts_with("datadog-chart://widget-"))
            || (att
                .image_url
                .as_deref()
                .is_some_and(|u| u.starts_with("datadog-chart://"))
                && !att
                    .fields
                    .iter()
                    .any(|f| f.starts_with("Latest ") || f.ends_with(" rows"))));
    let stale_slack_signin = crate::code_links::parse_permalink(&att.url).is_some()
        && !att.is_slack_quote
        && (att
            .title
            .as_deref()
            .is_some_and(|t| t.starts_with("Sign in to ") || t.contains("| Slack"))
            || att
                .text
                .as_deref()
                .is_some_and(|t| t.contains("Find and sign in to your Slack workspace"))
            || att.author_name.is_none());
    stale_github || stale_datadog || stale_datadog_no_chart || stale_slack_signin
}

fn normalize_preview_url(url: &str) -> String {
    let trimmed = url.trim().replace("&amp;", "&");
    let upgraded = if let Some(rest) = trimmed.strip_prefix("http://")
        && (crate::provider_auth::parse_github_url(&trimmed).is_some()
            || crate::provider_auth::parse_datadog_url(&trimmed).is_some())
    {
        format!("https://{rest}")
    } else {
        trimmed
    };
    upgraded.trim_end_matches('/').to_owned()
}

fn attachments_richness(list: &[crate::model::LinkPreview]) -> usize {
    list.iter()
        .map(|a| {
            if is_stale_provider_placeholder(a) {
                return 0usize;
            }
            if a.auth_provider.is_some() {
                return 1usize;
            }
            let mut score = 2usize;
            if a.title
                .as_deref()
                .is_some_and(|t| !t.is_empty() && !t.starts_with("YouTube Video ("))
            {
                score += 3;
            }
            if a.text.is_some() {
                score += 2;
            }
            if a.author_name.is_some() {
                score += 2;
            }
            if a.badge.is_some() {
                score += 4;
            }
            if a.is_slack_quote {
                score += 6;
            }
            if !a.fields.is_empty() {
                score += 2;
            }
            if a.image_url.is_some() || a.thumb_url.is_some() {
                score += 3;
            }
            score
        })
        .sum()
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
