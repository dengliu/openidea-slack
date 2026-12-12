//! Domain model for the OpenIDEA Slack plugin: conversations (channels,
//! threads, 1:1 & group DMs), messages, code anchors, drafts, settings, and
//! serializable snapshots pushed to the sidebar and conversation editor tabs.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Logical kind of a Slack conversation shown as a keyed editor tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversationKind {
    Channel,
    PrivateChannel,
    Thread,
    Dm,
    GroupDm,
}

impl ConversationKind {
    /// The `[[contributes.webTabs]]` template `id` backing this conversation kind.
    pub fn web_tab_id(self) -> &'static str {
        match self {
            Self::Channel | Self::PrivateChannel => "channel",
            Self::Thread => "thread",
            Self::Dm | Self::GroupDm => "dm",
        }
    }

    pub fn is_dm(self) -> bool {
        matches!(self, Self::Dm | Self::GroupDm)
    }
}

/// Canonical tab key identifying a channel, thread, or DM tab uniquely.
///
/// Format:
/// - Channel / PrivateChannel: `ch:<channel_id>`
/// - Thread: `th:<channel_id>:<thread_ts>`
/// - DM / GroupDM: `dm:<channel_id>`
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationKey {
    pub kind: ConversationKind,
    pub channel_id: String,
    pub thread_ts: Option<String>,
}

impl ConversationKey {
    pub fn channel(channel_id: impl Into<String>, private: bool) -> Self {
        Self {
            kind: if private {
                ConversationKind::PrivateChannel
            } else {
                ConversationKind::Channel
            },
            channel_id: channel_id.into(),
            thread_ts: None,
        }
    }

    pub fn thread(channel_id: impl Into<String>, thread_ts: impl Into<String>) -> Self {
        Self {
            kind: ConversationKind::Thread,
            channel_id: channel_id.into(),
            thread_ts: Some(thread_ts.into()),
        }
    }

    pub fn dm(channel_id: impl Into<String>, group: bool) -> Self {
        Self {
            kind: if group {
                ConversationKind::GroupDm
            } else {
                ConversationKind::Dm
            },
            channel_id: channel_id.into(),
            thread_ts: None,
        }
    }

    pub fn tab_id(&self) -> &'static str {
        self.kind.web_tab_id()
    }

    pub fn as_key_string(&self) -> String {
        match (&self.kind, &self.thread_ts) {
            (ConversationKind::Thread, Some(ts)) => format!("th:{}:{ts}", self.channel_id),
            (ConversationKind::Dm | ConversationKind::GroupDm, _) => {
                format!("dm:{}", self.channel_id)
            }
            _ => format!("ch:{}", self.channel_id),
        }
    }

    /// Parses a tab key (`ch:<id>`, `th:<id>:<ts>`, `dm:<id>`).
    pub fn parse(raw: &str) -> Option<Self> {
        if let Some(rest) = raw.strip_prefix("th:") {
            let (channel_id, thread_ts) = rest.split_once(':')?;
            if channel_id.is_empty() || thread_ts.is_empty() {
                return None;
            }
            return Some(Self::thread(channel_id, thread_ts));
        }
        if let Some(channel_id) = raw.strip_prefix("dm:") {
            if channel_id.is_empty() {
                return None;
            }
            return Some(Self::dm(channel_id, false));
        }
        if let Some(channel_id) = raw.strip_prefix("ch:") {
            if channel_id.is_empty() {
                return None;
            }
            return Some(Self::channel(channel_id, false));
        }
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub team_id: String,
    #[serde(default)]
    pub enterprise_id: Option<String>,
    pub team_name: String,
    pub team_url: String,
    pub user_id: String,
    pub user_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub title: Option<String>,
    pub online: bool,
    pub is_bot: bool,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub status_emoji: Option<String>,
    #[serde(default)]
    pub status_text: Option<String>,
    #[serde(default)]
    pub status_expiration: Option<u64>,
    #[serde(default)]
    pub dnd_snoozed: bool,
    #[serde(default)]
    pub profile_enriched: bool,
}

/// Rich user view pushed to webviews (with hydrated `data:` avatar URL for sandboxed CSP).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: String,
    #[serde(default)]
    pub username: String,
    pub display_name: String,
    pub title: Option<String>,
    pub online: bool,
    pub dnd_snoozed: bool,
    pub is_bot: bool,
    pub avatar_data_url: Option<String>,
    pub status_emoji: Option<String>,
    pub status_text: Option<String>,
}

/// Slack sidebar section category matching Slack Desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionType {
    Stars,
    Standard,
    SlackConnect,
    UserGroup,
    Channels,
    DirectMessages,
    Threads,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionFilter {
    #[default]
    All,
    ActiveOnly,
    UnreadsOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionSort {
    #[default]
    Alpha,
    Recent,
    Priority,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionSource {
    SlackApi,
    SlackDesktop,
    #[default]
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarSection {
    pub id: String,
    pub kind: SectionType,
    pub name: String,
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub channel_ids: Vec<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub filter: SectionFilter,
    #[serde(default)]
    pub sort: SectionSort,
    #[serde(default)]
    pub source: SectionSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    pub name: String,
    pub count: u32,
    pub reacted_by_me: bool,
    /// Slack user IDs (`U...`) who added this reaction, in Slack's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeAnchor {
    /// Raw matched label shown on the chip (e.g. `OrderService.java:142`).
    pub label: String,
    /// Relative or file path extracted from the message.
    pub path: String,
    /// 1-based line number (converted to 0-based when calling `host::open_location`).
    pub line: u32,
    /// Optional 1-based column.
    pub column: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffBlock {
    pub title: String,
    pub file_name: Option<String>,
    pub left: String,
    pub right: String,
}

/// Rich link unfurl card or image file preview attached to a Slack message (or live composer draft).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreview {
    pub url: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub site_name: Option<String>,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub footer: Option<String>,
    #[serde(default)]
    pub service_icon_url: Option<String>,
    #[serde(default)]
    pub service_icon_data_url: Option<String>,
    #[serde(default)]
    pub thumb_url: Option<String>,
    #[serde(default)]
    pub thumb_data_url: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub image_data_url: Option<String>,
    #[serde(default)]
    pub is_file: bool,
    /// Slack File or Canvas ID (`F...`) when this attachment represents a Slack File/Canvas openable in an editor tab.
    #[serde(default)]
    pub file_id: Option<String>,
    /// Rich Markdown excerpt of a Canvas document rendered inside native Slack's chat preview card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas_preview_markdown: Option<String>,
    /// True when this attachment represents a quoted Slack message / thread permalink.
    #[serde(default)]
    pub is_slack_quote: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_channel_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_message_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_thread_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_reply_count: Option<u32>,
    #[serde(default)]
    pub needs_permission: bool,
    /// Provider ID (`"github"` | `"datadog"`) when inline sign-in is available to preview a private link.
    #[serde(default)]
    pub auth_provider: Option<String>,
    #[serde(default)]
    pub auth_prompt: Option<String>,
}

/// Non-secret Datadog OAuth 2.1 client registration & endpoint metadata (tokens live only in OS Keychain).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatadogOAuthMeta {
    pub site: String,
    pub client_id: String,
    pub token_endpoint: String,
    pub mcp_endpoint: String,
}

/// Live status of an inline private-link provider authorization flow (e.g., GitHub Device Flow or Datadog OAuth 2.1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthState {
    pub provider: String,
    pub status: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub user_code: Option<String>,
    #[serde(default)]
    pub verification_uri: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub ts: String,
    pub channel_id: String,
    pub thread_ts: Option<String>,
    pub user_id: String,
    pub author_name: String,
    pub text: String,
    pub reply_count: u32,
    pub latest_reply_ts: Option<String>,
    #[serde(default)]
    pub reply_users: Vec<String>,
    pub reactions: Vec<Reaction>,
    pub mentions_me: bool,
    pub code_anchors: Vec<CodeAnchor>,
    pub diff_blocks: Vec<DiffBlock>,
    #[serde(default)]
    pub attachments: Vec<LinkPreview>,
    pub permalink: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub kind: ConversationKind,
    /// Display name: `#backend-alerts` for channels, `@alex` for 1:1 DMs, etc.
    pub name: String,
    pub topic: Option<String>,
    pub purpose: Option<String>,
    pub peer_user_id: Option<String>,
    pub online: bool,
    #[serde(default)]
    pub peer_dnd: bool,
    #[serde(default)]
    pub peer_avatar_data_url: Option<String>,
    #[serde(default)]
    pub peer_status_emoji: Option<String>,
    #[serde(default)]
    pub peer_status_text: Option<String>,
    #[serde(default)]
    pub is_ext_shared: bool,
    pub unread_count: u32,
    pub mention_count: u32,
    pub last_read_ts: Option<String>,
    pub latest_ts: Option<String>,
    pub latest_preview: Option<String>,
    pub is_repo_channel: bool,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub member_count: Option<u32>,
}

impl Conversation {
    pub fn key(&self) -> ConversationKey {
        match self.kind {
            ConversationKind::Dm => ConversationKey::dm(&self.id, false),
            ConversationKind::GroupDm => ConversationKey::dm(&self.id, true),
            ConversationKind::PrivateChannel => ConversationKey::channel(&self.id, true),
            ConversationKind::Channel => ConversationKey::channel(&self.id, false),
            ConversationKind::Thread => {
                ConversationKey::thread(&self.id, self.latest_ts.as_deref().unwrap_or("0"))
            }
        }
    }

    pub fn tab_title(&self) -> String {
        match self.kind {
            ConversationKind::Channel | ConversationKind::PrivateChannel => {
                if self.name.starts_with('#') {
                    self.name.clone()
                } else {
                    format!("#{}", self.name)
                }
            }
            ConversationKind::Dm => {
                if self.name.starts_with('@') {
                    self.name.clone()
                } else {
                    format!("@{}", self.name)
                }
            }
            ConversationKind::GroupDm | ConversationKind::Thread => self.name.clone(),
        }
    }
}

/// Summary of an active thread shown in the sidebar's "Threads" section and openable as a `thread` tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub channel_id: String,
    pub channel_name: String,
    pub thread_ts: String,
    pub root_author: String,
    pub root_preview: String,
    pub reply_count: u32,
    pub latest_reply_ts: String,
    pub unread_count: u32,
    pub mention_count: u32,
    pub is_pinned: bool,
    pub is_muted: bool,
}

impl ThreadSummary {
    pub fn key(&self) -> ConversationKey {
        ConversationKey::thread(&self.channel_id, &self.thread_ts)
    }

    pub fn tab_title(&self) -> String {
        let ch = if self.channel_name.starts_with('#') {
            self.channel_name.clone()
        } else {
            format!("#{}", self.channel_name)
        };
        let snippet: String = self.root_preview.chars().take(36).collect();
        let trimmed = snippet.trim();
        if trimmed.is_empty() {
            format!("{ch}: Thread")
        } else {
            format!("{ch}: {trimmed}")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    #[default]
    Disconnected,
    Polling,
    SocketMode,
    DesktopRtm,
    Demo,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BadgeMode {
    #[default]
    Mentions,
    All,
    None,
}

impl BadgeMode {
    pub fn from_setting(s: &str) -> Self {
        match s.trim().trim_matches('"') {
            "all" => Self::All,
            "none" => Self::None,
            _ => Self::Mentions,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OAuthFlow {
    #[default]
    Pkce,
    Classic,
}

impl OAuthFlow {
    pub fn from_setting(s: &str) -> Self {
        match s.trim().trim_matches('"') {
            "classic" => Self::Classic,
            _ => Self::Pkce,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettings {
    pub workspace_host: String,
    pub repo_channels: Vec<String>,
    pub active_poll_interval_sec: u32,
    pub search_poll_interval_sec: u32,
    pub background_poll_interval_sec: u32,
    pub enable_desktop_push: bool,
    pub enable_socket_mode: bool,
    pub badge_mode: BadgeMode,
    pub redact_secrets_on_share: bool,
    pub oauth_client_id: String,
    pub oauth_flow: OAuthFlow,
    pub oauth_loopback_port: u16,
    pub oauth_redirect_proxy_url: String,
    pub github_oauth_client_id: String,
    pub datadog_site: String,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            workspace_host: String::new(),
            repo_channels: Vec::new(),
            active_poll_interval_sec: 60,
            search_poll_interval_sec: 15,
            background_poll_interval_sec: 300,
            enable_desktop_push: true,
            enable_socket_mode: true,
            badge_mode: BadgeMode::Mentions,
            redact_secrets_on_share: true,
            oauth_client_id: String::new(),
            oauth_flow: OAuthFlow::Pkce,
            oauth_loopback_port: 3118,
            oauth_redirect_proxy_url: String::new(),
            github_oauth_client_id: String::new(),
            datadog_site: String::new(),
        }
    }
}

/// Unsent draft saved per conversation tab key (`ch:...`, `th:...`, `dm:...`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftEntry {
    pub text: String,
    pub from_agent: bool,
    pub reply_broadcast: bool,
}

/// Snapshot pushed to the right-hand Slack Sidebar tool window (`web/sidebar.html`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarSnapshot {
    pub authenticated: bool,
    pub demo_mode: bool,
    pub signing_in: bool,
    pub workspace_host: String,
    pub oauth_ready: bool,
    pub has_app_token: bool,
    #[serde(default)]
    pub desktop_push_configured: bool,
    #[serde(default)]
    pub desktop_api_active: bool,
    #[serde(default)]
    pub desktop_token_auto_detected: bool,
    #[serde(default)]
    pub desktop_push_paused_reason: Option<String>,
    #[serde(default)]
    pub desktop_push_sync_command: String,
    pub sync_mode: SyncMode,
    pub dnd_enabled: bool,
    pub rate_limited_until_hint: Option<String>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub auth_expired: bool,
    pub workspace: Option<WorkspaceInfo>,
    pub total_mentions: u32,
    pub total_unread: u32,
    pub active_tab_key: Option<String>,
    pub open_tab_keys: Vec<String>,
    pub sections: Vec<SidebarSection>,
    pub sections_source: Option<String>,
    pub channels: Vec<Conversation>,
    pub threads: Vec<ThreadSummary>,
    pub dms: Vec<Conversation>,
    #[serde(default)]
    pub files: Vec<SlackFile>,
    #[serde(default)]
    pub files_total_count: Option<u64>,
    #[serde(default)]
    pub files_has_more: bool,
    #[serde(default)]
    pub recent_file_ids: Vec<String>,
    #[serde(default)]
    pub files_missing_scope: Option<String>,
    #[serde(default)]
    pub custom_emojis: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlackFileKind {
    Canvas,
    Pdf,
    Image,
    Code,
    Document,
    #[default]
    Other,
}

/// Metadata for a Slack Canvas or File shown in the Sidebar Files hub and openable in an OpenIDEA editor tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlackFile {
    pub id: String,
    pub title: String,
    pub name: String,
    pub kind: SlackFileKind,
    pub filetype: String,
    pub pretty_type: String,
    pub mimetype: String,
    pub size: u64,
    pub user_id: String,
    pub author_name: String,
    pub created: i64,
    pub updated: i64,
    #[serde(default)]
    pub url_private: Option<String>,
    #[serde(default)]
    pub url_private_download: Option<String>,
    #[serde(default)]
    pub permalink: Option<String>,
    #[serde(default)]
    pub preview_text: Option<String>,
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub is_starred: bool,
    #[serde(default)]
    pub is_canvas: bool,
    #[serde(default)]
    pub read_time_min: Option<u32>,
    #[serde(default)]
    pub last_viewed_at: Option<i64>,
    #[serde(default)]
    pub header_image_url: Option<String>,
    #[serde(default)]
    pub editable: Option<bool>,
    #[serde(default)]
    pub non_owner_editable: Option<bool>,
    #[serde(default)]
    pub access: Option<String>,
    #[serde(default)]
    pub org_access: Option<String>,
    #[serde(default)]
    pub editors: Vec<String>,
}

impl SlackFile {
    /// Returns whether `current_user_id` has write/edit permission on this Canvas according to
    /// Slack's `files.info` access metadata (`editable`, `access`, `non_owner_editable`, `editors`,
    /// and `org_or_workspace_access`). Defaults to `false` (View only) when unspecified.
    pub fn can_edit_by(&self, current_user_id: &str) -> bool {
        if !self.is_canvas {
            return false;
        }
        if self.editable == Some(false) {
            return false;
        }
        if let Some(acc) = self.access.as_deref() {
            match acc.to_ascii_lowercase().as_str() {
                "read" | "view" | "none" => return false,
                "write" | "edit" | "owner" | "admin" => return true,
                _ => {}
            }
        }
        if !current_user_id.is_empty()
            && (self.user_id == current_user_id
                || self.editors.iter().any(|uid| uid == current_user_id))
        {
            return true;
        }
        if self.non_owner_editable == Some(false) {
            return false;
        }
        if let Some(org_acc) = self.org_access.as_deref() {
            match org_acc.to_ascii_lowercase().as_str() {
                "write" | "edit" => return true,
                "read" | "view" | "none" => return false,
                _ => {}
            }
        }
        self.editable == Some(true) && self.non_owner_editable == Some(true)
    }
}

/// Lightweight metadata for a Slack Canvas / File referenced inside another Canvas.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkedFileRef {
    pub id: String,
    pub title: String,
    pub is_canvas: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permalink: Option<String>,
}

/// Lightweight channel option surfaced to a Canvas tab for `#channel` mention autocomplete.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CanvasChannelOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_private: bool,
}

/// Snapshot pushed to a keyed Slack Canvas / File editor tab (`web/file.html`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTabSnapshot {
    pub tab_key: String,
    pub file: SlackFile,
    #[serde(default)]
    pub content_html: Option<String>,
    #[serde(default)]
    pub content_markdown: Option<String>,
    #[serde(default)]
    pub content_code: Option<String>,
    #[serde(default)]
    pub media_data_url: Option<String>,
    /// True when binary media (>3 MiB base64, e.g. large PDFs) is delivered out-of-band via
    /// `FileTabOutbound::MediaChunk` to stay well under OpenIDEA's 8 MiB webview message cap.
    #[serde(default)]
    pub media_chunked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_transfer_id: Option<String>,
    #[serde(default)]
    pub cover_image_data_url: Option<String>,
    #[serde(default)]
    pub inline_images: BTreeMap<String, String>,
    #[serde(default)]
    pub linked_files: BTreeMap<String, LinkedFileRef>,
    #[serde(default)]
    pub custom_emojis: BTreeMap<String, String>,
    #[serde(default)]
    pub channels: BTreeMap<String, String>,
    #[serde(default)]
    pub channel_options: Vec<CanvasChannelOption>,
    #[serde(default)]
    pub workspace_host: Option<String>,
    #[serde(default)]
    pub current_user_id: Option<String>,
    #[serde(default)]
    pub canvas_member_ids: Vec<String>,
    pub can_edit: bool,
    pub loading: bool,
    #[serde(default)]
    pub missing_scope: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    pub users: BTreeMap<String, String>,
    pub user_profiles: BTreeMap<String, UserView>,
    #[serde(default)]
    pub canvas_font_size: Option<u8>,
    pub demo_mode: bool,
}

/// Snapshot pushed to an individual Channel, Thread, or DM editor tab (`web/chat.html`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    pub tab_key: String,
    pub tab_id: String,
    pub kind: ConversationKind,
    pub channel_id: String,
    pub channel_name: String,
    pub thread_ts: Option<String>,
    pub title: String,
    pub subtitle: Option<String>,
    pub online: Option<bool>,
    pub peer_profile: Option<UserView>,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub demo_mode: bool,
    pub sync_mode: SyncMode,
    pub dnd_enabled: bool,
    pub current_user_id: String,
    pub workspace_url: Option<String>,
    pub messages: Vec<Message>,
    pub draft: DraftEntry,
    pub users: BTreeMap<String, String>,
    pub user_profiles: BTreeMap<String, UserView>,
    #[serde(default)]
    pub custom_emojis: BTreeMap<String, String>,
    #[serde(default)]
    pub mention_candidates: Vec<UserView>,
    #[serde(default)]
    pub chat_font_size: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_to_ts: Option<String>,
    #[serde(default)]
    pub has_more_older: bool,
    pub last_error: Option<String>,
    #[serde(default)]
    pub auth_expired: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_key_roundtrips_all_kinds() {
        let ch = ConversationKey::channel("C123", false);
        assert_eq!(ch.as_key_string(), "ch:C123");
        assert_eq!(ch.tab_id(), "channel");
        assert_eq!(
            ConversationKey::parse("ch:C123").unwrap().channel_id,
            "C123"
        );

        let th = ConversationKey::thread("C123", "1700000000.000100");
        assert_eq!(th.as_key_string(), "th:C123:1700000000.000100");
        assert_eq!(th.tab_id(), "thread");
        let parsed_th = ConversationKey::parse("th:C123:1700000000.000100").unwrap();
        assert_eq!(parsed_th, th);

        let dm = ConversationKey::dm("D999", false);
        assert_eq!(dm.as_key_string(), "dm:D999");
        assert_eq!(dm.tab_id(), "dm");
        assert_eq!(
            ConversationKey::parse("dm:D999").unwrap().channel_id,
            "D999"
        );

        assert!(ConversationKey::parse("").is_none());
        assert!(ConversationKey::parse("th:C123:").is_none());
        assert!(ConversationKey::parse("unknown:1").is_none());
    }
}
