//! Bidirectional JSON message protocol between the Rust Wasm actor, the
//! Slack sidebar web view (`web/sidebar.html`), and individual keyed
//! conversation web tabs (`web/chat.html`).
use crate::model::{SidebarSnapshot, TabSnapshot};
use serde::{Deserialize, Serialize};

/// Messages sent from the Slack sidebar (`web/sidebar.html`) to the Rust Wasm plugin.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SidebarCommand {
    Ready,
    Refresh,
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
    Error { message: String },
}

fn default_true() -> bool {
    true
}
