//! Bidirectional JSON message protocol between the Rust Wasm actor, the
//! Slack sidebar web view (`web/sidebar.html`), and individual keyed
//! conversation web tabs (`web/chat.html`).
use crate::model::{
    LinkPreview, ProviderAuthState, SectionFilter, SectionSort, SidebarSnapshot, TabSnapshot,
};
use serde::{Deserialize, Serialize};

/// Messages sent from the Slack sidebar (`web/sidebar.html`) to the Rust Wasm plugin.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SidebarCommand {
    Ready,
    Refresh,
    SyncSections,
    LoadDemo,
    ExitDemo,
    OpenSettings,
    OpenPermissions,
    StartSessionSignIn,
    StartOAuth {
        #[serde(default)]
        workspace_host: Option<String>,
    },
    SignOut,
    ConnectSocket,
    DisconnectSocket,
    ToggleDnd,
    MarkAllRead,
    OpenConversation {
        key: String,
        #[serde(default = "default_true")]
        focus: bool,
        #[serde(default)]
        split: bool,
    },
    TogglePin {
        key: String,
    },
    ToggleMute {
        key: String,
    },
    MarkRead {
        key: String,
    },
    ToggleSectionCollapse {
        section_id: String,
    },
    SetSectionFilter {
        section_id: String,
        filter: SectionFilter,
    },
    SetSectionSort {
        section_id: String,
        sort: SectionSort,
    },
    MarkSectionRead {
        section_id: String,
    },
    MuteSection {
        section_id: String,
        mute: bool,
    },
    CreateSection {
        name: String,
    },
    RenameSection {
        section_id: String,
        name: String,
    },
    DeleteSection {
        section_id: String,
    },
    MoveToSection {
        channel_id: String,
        section_id: String,
    },
    OpenExternal {
        url: String,
    },
}

/// Messages sent from an individual Channel / Thread / DM editor tab (`web/chat.html`) to Rust Wasm.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TabCommand {
    Ready,
    Refresh,
    SendMessage {
        text: String,
        #[serde(default)]
        reply_broadcast: bool,
        #[serde(default = "default_true")]
        unfurl_links: bool,
        #[serde(default)]
        dismissed_urls: Vec<String>,
    },
    SaveDraft {
        text: String,
        #[serde(default)]
        reply_broadcast: bool,
    },
    ClearAgentDraftFlag,
    OpenThread {
        channel_id: String,
        thread_ts: String,
        #[serde(default = "default_true")]
        split: bool,
    },
    ToggleReaction {
        ts: String,
        name: String,
        add: bool,
    },
    OpenLocation {
        path: String,
        /// 1-based line number from extracted CodeAnchor.
        line: u32,
        column: Option<u32>,
    },
    OpenDiff {
        title: String,
        file_name: Option<String>,
        left: String,
        right: String,
    },
    InvestigateInAgent,
    AttachActiveSelection,
    LoadMentions,
    FetchLinkPreview {
        url: String,
    },
    LoadMessagePreview {
        ts: String,
        url: String,
    },
    ConnectProvider {
        provider: String,
        url: String,
        #[serde(default)]
        message_ts: Option<String>,
    },
    SaveProviderKeys {
        provider: String,
        api_key: String,
        app_key: String,
        url: String,
        #[serde(default)]
        message_ts: Option<String>,
    },
    CancelProviderAuth {
        provider: String,
    },
    DisconnectProvider {
        provider: String,
    },
    CopyText {
        text: String,
    },
    SetChatFontSize {
        font_size: Option<u8>,
    },
    TogglePin,
    ToggleMute,
    MarkRead,
    OpenInSlack {
        url: Option<String>,
    },
}

/// Outbound envelopes pushed from Rust Wasm to `web/sidebar.html`.
#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SidebarOutbound {
    State { snapshot: Box<SidebarSnapshot> },
    Toast { level: String, message: String },
}

/// Outbound envelopes pushed from Rust Wasm to a specific `web/chat.html` tab instance.
#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TabOutbound {
    State { snapshot: Box<TabSnapshot> },
    SelectionAttached { snippet: String },
    LinkPreview { preview: Box<LinkPreview> },
    LinkPreviewUnavailable { url: String },
    ProviderAuth { state: Box<ProviderAuthState> },
    Error { message: String },
}

fn default_true() -> bool {
    true
}
