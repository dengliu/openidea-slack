//! Bidirectional JSON message protocol between the Rust Wasm actor, the
//! Slack sidebar web view (`web/sidebar.html`), and individual keyed
//! conversation web tabs (`web/chat.html`).
use crate::model::{
    FileTabSnapshot, LinkPreview, ProviderAuthState, SectionFilter, SectionSort, SidebarSnapshot,
    TabSnapshot,
};
use serde::{Deserialize, Serialize};

/// A channel, group DM, or person target selected in the Files `Filter by → In` field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInTarget {
    pub id: String,
    /// `"channel"` | `"privateChannel"` | `"groupDm"` | `"dm"` | `"user"`
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
}

/// Structured native-Slack Files filter & sort query parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesFilterParams {
    #[serde(default)]
    pub query: String,
    /// `"all"` | `"createdByYou"` | `"sharedWithYou"` | `"starred"`
    #[serde(default)]
    pub scope: String,
    /// Selected Slack `type:` values (e.g. `["lists", "quip", "documents", ...]`).
    /// Empty means all types (no `type:` restriction).
    #[serde(default)]
    pub types: Vec<String>,
    /// `"last_engaged"` (Recently viewed) | `"timestamp"` (Last updated) | `"score"` (Most relevant)
    #[serde(default)]
    pub sort: String,
    /// Author user IDs for `from:<@U...>`
    #[serde(default)]
    pub from_users: Vec<String>,
    /// Channels, group DMs, or people for `in:<#C...|name>` / `in:<@U...>`
    #[serde(default)]
    pub in_targets: Vec<FileInTarget>,
    /// Exclusive `YYYY-MM-DD` lower bound (`after:YYYY-MM-DD`)
    #[serde(default)]
    pub after_date: Option<String>,
    /// Exclusive `YYYY-MM-DD` upper bound (`before:YYYY-MM-DD`)
    #[serde(default)]
    pub before_date: Option<String>,
    /// 1-based page number for infinite scroll (defaults to 1).
    #[serde(default)]
    pub page: u32,
    /// Monotonic client request token echoed back so stale responses are ignored.
    #[serde(default)]
    pub request_id: u32,
}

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
    AutoConnectDesktopPush,
    CopyDesktopSyncCommand,
    ConnectDesktopPushFromClipboard,
    ConnectDesktopPush {
        #[serde(default)]
        cookie_d: Option<String>,
        #[serde(default)]
        token_xoxc: Option<String>,
    },
    DisconnectDesktopPush,
    ReconcileDesktopCounts,
    DismissDesktopPushPaused,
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
    RefreshFiles,
    LoadMoreFiles,
    SearchFiles {
        query: String,
        #[serde(default)]
        filter: String,
    },
    QueryFiles {
        #[serde(flatten)]
        params: FilesFilterParams,
    },
    SearchFilterEntities {
        /// `"from"` (people only) or `"in"` (channels, private channels, group DMs, and people).
        kind: String,
        query: String,
    },
    OpenFile {
        file_id: String,
        #[serde(default)]
        split: bool,
    },
    DownloadFile {
        file_id: String,
    },
    ToggleStarFile {
        file_id: String,
    },
    CreateCanvas {
        title: String,
    },
    AuthorizeFilesScopes,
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
    LoadOlderMessages {
        #[serde(default)]
        before_ts: Option<String>,
    },
    SendMessage {
        text: String,
        #[serde(default)]
        reply_broadcast: bool,
        #[serde(default = "default_true")]
        unfurl_links: bool,
        #[serde(default)]
        dismissed_urls: Vec<String>,
    },
    EditMessage {
        ts: String,
        text: String,
    },
    DeleteMessage {
        ts: String,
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
    OpenParentChannel {
        channel_id: String,
        #[serde(default)]
        message_ts: Option<String>,
    },
    ToggleReaction {
        ts: String,
        name: String,
        add: bool,
    },
    ResolveReactionUsers {
        ts: String,
        name: String,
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
    ReauthorizeSlack,
    OpenFile {
        #[serde(default)]
        file_id: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        split: bool,
    },
    DownloadFile {
        #[serde(default)]
        file_id: Option<String>,
        #[serde(default)]
        url: Option<String>,
    },
    OpenInSlack {
        url: Option<String>,
    },
}

/// A single Slack `canvases.edit` operation emitted by the rich in-place Canvas editor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasEditOperation {
    /// `"replace"`, `"insert_after"`, `"insert_before"`, `"delete"`, `"insert_at_start"`,
    /// `"insert_at_end"`, or `"rename"`.
    pub operation: String,
    #[serde(default)]
    pub section_id: Option<String>,
    #[serde(default)]
    pub markdown: Option<String>,
}

/// Messages sent from a Slack Canvas / File editor tab (`web/file.html`) to Rust Wasm.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FileTabCommand {
    Ready,
    Refresh,
    ToggleStar,
    SaveCanvas {
        markdown: String,
        #[serde(default)]
        operations: Vec<CanvasEditOperation>,
        #[serde(default)]
        title: Option<String>,
    },
    SetCanvasFontSize {
        #[serde(default)]
        font_size: Option<u8>,
    },
    CopyText {
        text: String,
    },
    OpenExternal {
        url: String,
    },
    OpenFile {
        #[serde(default)]
        file_id: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        split: bool,
    },
    DownloadFile,
    SearchMentions {
        /// `"user"` for `@` mentions or `"channel"` for `#` mentions.
        kind: String,
        query: String,
    },
    AuthorizeFilesScopes,
}

/// Outbound envelopes pushed from Rust Wasm to a keyed `web/file.html` tab instance.
#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FileTabOutbound {
    State {
        snapshot: Box<FileTabSnapshot>,
    },
    MediaChunk {
        transfer_id: String,
        mime: String,
        chunk_index: u32,
        total_chunks: u32,
        data: String,
    },
    MentionSearchResults {
        kind: String,
        query: String,
        users: Vec<crate::model::UserView>,
        channels: Vec<crate::model::CanvasChannelOption>,
    },
    Saved,
    Downloaded {
        path: String,
        filename: String,
    },
    Error {
        message: String,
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
    State {
        snapshot: Box<SidebarSnapshot>,
    },
    FileSearchResults {
        query: String,
        filter: String,
        files: Vec<crate::model::SlackFile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        has_more: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_count: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    FilterEntityResults {
        kind: String,
        query: String,
        users: Vec<crate::model::UserView>,
        channels: Vec<crate::model::CanvasChannelOption>,
    },
    Toast {
        level: String,
        message: String,
    },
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
    ScrollToMessage { ts: String },
    SelectionAttached { snippet: String },
    LinkPreview { preview: Box<LinkPreview> },
    LinkPreviewUnavailable { url: String },
    ProviderAuth { state: Box<ProviderAuthState> },
    Error { message: String },
}

fn default_true() -> bool {
    true
}
