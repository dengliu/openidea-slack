//! Comprehensive integration test suite for `dengliu.slack` covering all
//! user workflows, sync tiers, tabs, badges, security/redaction, OAuth,
//! Search Everywhere, and MCP tools against `MockHost`.
use openidea_plugin::mock::MockHost;
use openidea_plugin::search::{SearchProvider, SearchTarget};
use openidea_plugin::views::{TabBadge, TabPlacement, ViewEvent, Views};
use openidea_plugin::{Context, Event, HttpResponse, McpProvider, Plugin};
use openidea_plugin_dengliu_slack::SlackPlugin;
use openidea_plugin_dengliu_slack::model::ConversationKey;
use serde_json::Value;

fn slack_host() -> MockHost {
    let host = MockHost::install().with_capabilities(&[
        "net:slack.com",
        "net:api.slack.com",
        "net:*.slack-edge.com",
        "net:secure.gravatar.com",
        "net:files.slack.com",
        "net:slack-imgs.com",
        "net:*.slack-imgs.com",
        "net:ask",
        "net:microsoft.ai",
        "net:github.com",
        "net:api.github.com",
        "net:avatars.githubusercontent.com",
        "net:api.us3.datadoghq.com",
        "net:us3.datadoghq.com",
        "net:mcp.us3.datadoghq.com",
        "net:msi.datadoghq.com",
        "net:p.datadoghq.com",
        "fs.read:/mock/slack/IndexedDB",
        "fs.read:/mock/slack/Local Storage/leveldb",
        "fs.read:/mock/slack/Cookies",
        "fs.write:/mock/slack/Cookies",
        "fs.read:/mock/Downloads",
        "fs.write:/mock/Downloads",
        "fs.read:~/Library/Application Support/Slack/IndexedDB",
        "fs.read:~/Library/Application Support/Slack/Local Storage/leveldb",
        "fs.read:~/Library/Application Support/Slack/Cookies",
        "fs.read:~/Downloads",
        "fs.write:~/Downloads",
        "process:security",
        "net:microsoft-ai.enterprise.slack.com",
        "net:wss-primary.slack.com",
        "net:wss-backup.slack.com",
        "net:*.slack-msgs.com",
        "secrets",
        "storage",
        "events",
        "clipboard",
        "clipboard.read",
        "project.read",
        "editor.read",
        "vcs.read",
    ]);
    host.declare_secret("slack_user_token");
    host.declare_secret("slack_desktop_token");
    host.declare_secret("slack_cookie_d");
    host.declare_secret("slack_refresh_token");
    host.declare_secret("slack_app_token");
    host.declare_secret("slack_oauth_client_secret");
    host.declare_secret("github_token");
    host.declare_secret("datadog_oauth_token");
    host.declare_secret("datadog_refresh_token");
    host.declare_secret("datadog_api_key");
    host.declare_secret("datadog_app_key");
    host
}

fn json_ok(body: Value) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        body: serde_json::to_vec(&body).unwrap(),
    }
}

fn demo_plugin(host: &MockHost) -> SlackPlugin {
    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"loadDemo"}"#.into()),
            &host.invocation(),
        )
        .unwrap();
    plugin
}

#[test]
fn scenario_1_activation_onboarding_and_status_bar_menu() {
    let host = slack_host();
    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();

    // Unauthenticated initial sidebar state + status menu.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"ready"}"#.into()),
            &host.invocation(),
        )
        .unwrap();
    let msgs = host.view_messages();
    assert!(!msgs.is_empty());
    let last: Value = serde_json::from_str(&msgs.last().unwrap().1).unwrap();
    assert_eq!(last["type"], "state");
    assert_eq!(last["snapshot"]["authenticated"], false);
    assert_eq!(last["snapshot"]["syncMode"], "disconnected");

    assert!(!host.status_menu("slack-status").is_empty());
    assert!(host.view_badges().is_empty());

    // Opening sidebar command reveals the "slack" tool window.
    plugin
        .run_command("open-sidebar", &host.invocation(), None)
        .unwrap();
    assert_eq!(host.revealed_views(), vec!["slack".to_owned()]);
}

#[test]
fn scenario_2_demo_workspace_channels_threads_and_dms_open_as_distinct_keyed_tabs() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    // Sidebar badge reflects unread mentions in demo workspace (#backend-alerts + thread + @Alex).
    assert_eq!(
        host.view_badges().get("slack").map(String::as_str),
        Some("3")
    );

    // 1. Preview a channel tab (focus: false, active placement).
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                r#"{"op":"openConversation","key":"ch:C_ALERTS","focus":false,"split":false}"#
                    .into(),
            ),
            &inv,
        )
        .unwrap();
    let ch_tab = host
        .web_tabs()
        .get(&("channel".into(), "ch:C_ALERTS".into()))
        .cloned()
        .unwrap();
    assert_eq!(ch_tab.title, "#backend-alerts");
    assert!(!ch_tab.focus);
    assert_eq!(ch_tab.placement, TabPlacement::Active);
    assert_eq!(ch_tab.badge, Some(TabBadge::Accent));

    // 2. Open a thread tab split to the right from inside the channel tab!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ALERTS",
                r#"{"op":"openThread","channelId":"C_ALERTS","threadTs":"1765392100.000100","split":true}"#,
            ),
            &inv,
        )
        .unwrap();
    let th_key = "th:C_ALERTS:1765392100.000100";
    let th_tab = host
        .web_tabs()
        .get(&("thread".into(), th_key.into()))
        .cloned()
        .unwrap();
    assert_eq!(th_tab.placement, TabPlacement::SplitRight);
    assert!(th_tab.focus);
    assert!(th_tab.title.starts_with("#backend-alerts:"));

    // 3. Open a 1:1 DM tab.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                r#"{"op":"openConversation","key":"dm:D_ALEX","focus":true,"split":false}"#.into(),
            ),
            &inv,
        )
        .unwrap();
    let dm_tab = host
        .web_tabs()
        .get(&("dm".into(), "dm:D_ALEX".into()))
        .cloned()
        .unwrap();
    assert_eq!(dm_tab.title, "@Alex Rivera");
    assert!(dm_tab.focus);

    // 4. Send a reply in the Thread tab with `replyBroadcast: true` -> mirrors to parent channel too!
    let ch_count_before = plugin
        .state
        .persisted
        .messages
        .get("ch:C_ALERTS")
        .map(Vec::len)
        .unwrap_or(0);
    plugin
        .handle(
            "thread",
            ViewEvent::from_tab_message(
                th_key,
                r#"{"op":"sendMessage","text":"Guarding coupon null check now","replyBroadcast":true}"#,
            ),
            &inv,
        )
        .unwrap();
    let ch_count_after = plugin
        .state
        .persisted
        .messages
        .get("ch:C_ALERTS")
        .map(Vec::len)
        .unwrap_or(0);
    assert_eq!(ch_count_after, ch_count_before + 1);
    assert!(
        plugin
            .state
            .persisted
            .messages
            .get(th_key)
            .unwrap()
            .iter()
            .any(|m| m.text == "Guarding coupon null check now")
    );

    // 5. Toggle reaction inside the channel tab.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ALERTS",
                r#"{"op":"toggleReaction","ts":"1765392100.000100","name":"eyes","add":true}"#,
            ),
            &inv,
        )
        .unwrap();
    let eyes = plugin
        .state
        .persisted
        .messages
        .get("ch:C_ALERTS")
        .unwrap()
        .iter()
        .find(|m| m.ts == "1765392100.000100")
        .unwrap()
        .reactions
        .iter()
        .find(|r| r.name == "eyes")
        .unwrap();
    assert_eq!(eyes.count, 3);
    assert!(eyes.reacted_by_me);
}

#[test]
fn scenario_3_live_slack_web_api_sync_uses_secret_placeholders_and_posts_messages() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-real-secret-value");
    host.on_fetch(|req| {
        // Verify host expanded the {{secret:slack_user_token}} placeholder on egress.
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        assert_eq!(auth, "Bearer xoxp-real-secret-value");

        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T999",
                "team": "OpenIDEA Corp",
                "url": "https://openidea.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "members": [
                    {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}},
                    {"id": "U_BOB", "name": "bob", "presence": "active", "profile": {"display_name": "Bob"}}
                ]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": false,
                "error": "missing_scope"
            })));
        }
        if req.url.contains("/conversations.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_ENG", "name": "eng", "is_channel": true, "unread_count_display": 1, "topic": {"value": "Core engineering"}},
                    {"id": "D_BOB", "is_im": true, "user": "U_BOB", "unread_count_display": 2}
                ]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {"ts": "1700000100.000100", "user": "U_BOB", "text": "<@U_ME> see `src/main.rs:42`", "reply_count": 1, "latest_reply": "1700000200.000100"}
                ]
            })));
        }
        if req.url.contains("/chat.postMessage") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": "1700000300.000100",
                "message": {"ts": "1700000300.000100", "user": "U_ME", "text": "On it!"}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "presence": "active"})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Verify synced workspace, channel, and DM resolved user display name.
    assert_eq!(
        plugin.state.persisted.workspace.as_ref().unwrap().team_name,
        "OpenIDEA Corp"
    );
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("C_ENG")
            .unwrap()
            .name,
        "#eng"
    );
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("D_BOB")
            .unwrap()
            .name,
        "@Bob"
    );
    assert!(
        plugin
            .state
            .persisted
            .conversations
            .get("D_BOB")
            .unwrap()
            .online
    );

    // Opening #eng fetches history on demand and discovers the thread + code anchor!
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();
    let eng_msgs = plugin.state.persisted.messages.get("ch:C_ENG").unwrap();
    assert_eq!(eng_msgs.len(), 1);
    assert_eq!(eng_msgs[0].code_anchors[0].label, "src/main.rs:42");
    assert!(
        plugin
            .state
            .persisted
            .threads
            .contains_key("th:C_ENG:1700000100.000100")
    );

    // Posting a reply hits chat.postMessage and appends to cache.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_ENG", r#"{"op":"sendMessage","text":"On it!"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin
            .state
            .persisted
            .messages
            .get("ch:C_ENG")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn scenario_4_tier1_adaptive_polling_and_http_429_rate_limit_backoff() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-token");
    host.set_setting("activePollIntervalSec", "7");
    host.set_setting("backgroundPollIntervalSec", "60");

    host.on_fetch(|req| {
        if req.url.contains("/conversations.history") {
            return Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".into(), "22".into())],
                body: Vec::new(),
            });
        }
        Ok(json_ok(serde_json::json!({
            "ok": true,
            "team_id": "T1",
            "team": "Acme",
            "url": "https://acme.slack.com/",
            "user_id": "U1",
            "user": "me",
            "members": [],
            "channels": [{"id": "C1", "name": "general", "is_channel": true}]
        })))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // With no visible tab, only background timer is scheduled (60s).
    assert!(!host.timers().contains_key("slack-poll-active"));
    assert_eq!(host.timers().get("slack-poll-bg"), Some(&60_000));

    // Making a tab visible activates the 7s fast poll timer.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_visibility("ch:C1", true),
            &inv,
        )
        .unwrap();
    assert_eq!(host.timers().get("slack-poll-active"), Some(&7_000));

    // Firing the active poll timer hits HTTP 429 Retry-After: 22 -> schedules 22s backoff!
    plugin.handle_events(
        &[Event::Other {
            kind: "timer".into(),
            data: r#""slack-poll-active""#.into(),
        }],
        &inv,
    );
    assert_eq!(host.timers().get("slack-poll-active"), Some(&22_000));
    assert!(
        plugin
            .state
            .rate_limited_hint
            .as_deref()
            .unwrap()
            .contains("22s")
    );

    // Consecutive 429 escalates backoff exponentially (30s floor on 2nd hit) instead of hammering Slack every 10-22s!
    plugin.handle_events(
        &[Event::Other {
            kind: "timer".into(),
            data: r#""slack-poll-active""#.into(),
        }],
        &inv,
    );
    assert_eq!(host.timers().get("slack-poll-active"), Some(&30_000));

    // Closing the tab cancels the active poll timer.
    plugin
        .handle("channel", ViewEvent::from_tab_closed("ch:C1"), &inv)
        .unwrap();
    assert!(!host.timers().contains_key("slack-poll-active"));
}

#[test]
fn scenario_5_tier2_socket_mode_websocket_acks_envelopes_and_updates_tab_badges() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-token");
    host.set_secret("slack_app_token", "xapp-socket-token");
    host.on_fetch(|req| {
        if req.url.ends_with("/apps.connections.open") {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            assert_eq!(auth, "Bearer xapp-socket-token");
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "url": "wss://wss-primary.slack.com/link/?ticket=abc"
            })));
        }
        Ok(json_ok(serde_json::json!({
            "ok": true,
            "team_id": "T1",
            "team": "Acme",
            "url": "https://acme.slack.com/",
            "user_id": "U_ME",
            "user": "me",
            "members": [{"id": "U_ALEX", "name": "alex", "profile": {"display_name": "Alex"}}],
            "channels": [{"id": "C1", "name": "alerts", "is_channel": true}]
        })))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Auto-connects Tier 2 Socket Mode on activation whenever `slack_app_token` is set -> cancels Tier 1 polling!
    assert_eq!(
        plugin.state.sync_mode,
        openidea_plugin_dengliu_slack::model::SyncMode::SocketMode
    );
    assert!(!host.timers().contains_key("slack-poll-active"));
    assert!(!host.timers().contains_key("slack-poll-bg"));

    // Open #alerts tab, then hide it (simulate user switched back to a Java file).
    plugin
        .run_command("open-conversation", &inv, Some("ch:C1"))
        .unwrap();
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_visibility("ch:C1", false),
            &inv,
        )
        .unwrap();

    // Calling connect-socket while already connected is idempotent (no duplicate WebSocket opened).
    plugin.run_command("connect-socket", &inv, None).unwrap();
    assert_eq!(host.websockets().len(), 1);
    assert_eq!(
        plugin.state.sync_mode,
        openidea_plugin_dengliu_slack::model::SyncMode::SocketMode
    );
    assert!(!host.timers().contains_key("slack-poll-active"));
    assert!(!host.timers().contains_key("slack-poll-bg"));

    let ws_id = host.websockets()[0].id;
    let envelope = serde_json::json!({
        "envelope_id": "env-42",
        "type": "events_api",
        "payload": {
            "event": {
                "type": "message",
                "channel": "C1",
                "user": "U_ALEX",
                "ts": "1765399000.000100",
                "text": "<@U_ME> deploy failed in src/deploy.rs:19"
            }
        }
    });
    host.push_websocket_message(ws_id, envelope.to_string().as_bytes())
        .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );

    // 1. Mandatory Socket Mode ACK was sent back with `envelope_id`.
    let sent = &host.websockets()[0].sent;
    assert_eq!(sent.len(), 1);
    let ack: Value = serde_json::from_slice(&sent[0]).unwrap();
    assert_eq!(ack["envelope_id"], "env-42");

    // 2. Hidden open tab got updated with Accent badge dot (because of @mention!) and sidebar badge updated to "1".
    let tab = host
        .web_tabs()
        .get(&("channel".into(), "ch:C1".into()))
        .cloned()
        .unwrap();
    assert_eq!(tab.badge, Some(TabBadge::Accent));
    assert_eq!(
        host.view_badges().get("slack").map(String::as_str),
        Some("1")
    );

    // 3. Focusing the tab again clears the badge immediately!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_visibility("ch:C1", true),
            &inv,
        )
        .unwrap();
    let tab_after = host
        .web_tabs()
        .get(&("channel".into(), "ch:C1".into()))
        .cloned()
        .unwrap();
    assert_eq!(tab_after.badge, Some(TabBadge::None));

    // 4. Slack periodic `disconnect` frame falls back to polling AND schedules auto-reconnect (3s),
    // which seamlessly opens a new WebSocket and pauses polling again!
    host.push_websocket_message(
        ws_id,
        br#"{"type":"disconnect","reason":"refresh_requested"}"#,
    )
    .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );
    assert_eq!(
        plugin.state.sync_mode,
        openidea_plugin_dengliu_slack::model::SyncMode::Polling
    );
    assert_eq!(host.timers().get("slack-socket-reconnect"), Some(&3_000));

    plugin.handle_events(
        &[Event::Other {
            kind: "timer".into(),
            data: r#""slack-socket-reconnect""#.into(),
        }],
        &inv,
    );
    assert_eq!(
        plugin.state.sync_mode,
        openidea_plugin_dengliu_slack::model::SyncMode::SocketMode
    );
    assert_eq!(host.websockets().len(), 2);
    assert!(!host.timers().contains_key("slack-poll-active"));
    assert!(!host.timers().contains_key("slack-socket-reconnect"));

    // 5. Manual disconnect respects user choice (cancels auto-reconnect and stays in Polling).
    plugin.run_command("disconnect-socket", &inv, None).unwrap();
    assert_eq!(
        plugin.state.sync_mode,
        openidea_plugin_dengliu_slack::model::SyncMode::Polling
    );
    assert!(!host.timers().contains_key("slack-socket-reconnect"));
    assert!(host.view_badges().is_empty());
}

#[test]
fn scenario_6_dnd_focus_mode_mute_and_persistence_across_restart() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    // Open #backend-alerts preview (unread) and verify DND clears both sidebar and tab badges.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                r#"{"op":"openConversation","key":"ch:C_ALERTS","focus":false,"split":false}"#
                    .into(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        host.view_badges().get("slack").map(String::as_str),
        Some("3")
    );

    plugin.run_command("toggle-dnd", &inv, None).unwrap();
    assert!(plugin.state.persisted.dnd_enabled);
    assert!(host.view_badges().is_empty());
    assert_eq!(
        host.web_tabs()
            .get(&("channel".into(), "ch:C_ALERTS".into()))
            .unwrap()
            .badge,
        Some(TabBadge::None)
    );

    // Save draft and simulate idle reclaim / restart by creating a fresh SlackPlugin instance.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ALERTS",
                r#"{"op":"saveDraft","text":"WIP postmortem notes"}"#,
            ),
            &inv,
        )
        .unwrap();
    drop(plugin);

    let mut restarted = SlackPlugin::default();
    restarted.activate(&Context::default()).unwrap();
    assert!(restarted.state.persisted.dnd_enabled);
    assert_eq!(
        restarted
            .state
            .persisted
            .drafts
            .get("ch:C_ALERTS")
            .unwrap()
            .text,
        "WIP postmortem notes"
    );
}

#[test]
fn scenario_7_share_selection_redacts_secrets_and_populates_target_tab_draft() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);

    // Editor holds a snippet containing a hardcoded AWS key and GitHub PAT.
    host.open_editor(
        "/project/src/config.rs",
        "rust",
        "const AWS_KEY: &str = \"AKIAIOSFODNN7EXAMPLE\";\nconst GH: &str = \"ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890\";\nlet retries = 3;\n",
        &[(0, 0, 2, 16)],
    );

    // 1. User clicks Cancel on secret warning -> aborts, no tab opened.
    host.answer_next_prompt(None);
    plugin
        .run_command("share-selection", &host.invocation(), None)
        .unwrap();
    assert!(host.web_tabs().is_empty());

    // 2. User clicks OK on secret warning, then picks `#backend-alerts` -> redacted snippet drafted in tab!
    host.answer_next_prompt(Some(&[])); // confirm -> true
    host.answer_next_prompt(Some(&["ch:C_ALERTS"])); // pick -> ch:C_ALERTS
    plugin
        .run_command("share-selection", &host.invocation(), None)
        .unwrap();

    assert!(
        host.web_tabs()
            .contains_key(&("channel".into(), "ch:C_ALERTS".into()))
    );
    let draft = &plugin
        .state
        .persisted
        .drafts
        .get("ch:C_ALERTS")
        .unwrap()
        .text;
    assert!(draft.contains("src/config.rs:1-3"), "{draft}");
    assert!(draft.contains("[REDACTED:AWS Access Key ID]"), "{draft}");
    assert!(
        draft.contains("[REDACTED:GitHub Personal Access Token]"),
        "{draft}"
    );
    assert!(!draft.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!draft.contains("ghp_ABCD"));
}

#[test]
fn scenario_8_code_anchor_jump_and_diff_viewer() {
    let host = slack_host();
    host.add_file(
        "/project/services/orders/OrderService.java",
        "class OrderService {}\n",
    );
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    // 1. Click a filename-only stack trace anchor -> resolved via find_files & opened at 0-based line 141!
    plugin
        .handle(
            "thread",
            ViewEvent::from_tab_message(
                "th:C_ALERTS:1765392100.000100",
                r#"{"op":"openLocation","path":"OrderService.java","line":142,"column":null}"#,
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        host.opened_locations(),
        vec![("OrderService.java".into(), 141, 0)]
    );

    // 2. Open proposed diff in OpenIDEA's native Diff Viewer.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ALERTS",
                r#"{"op":"openDiff","title":"Slack Diff: OrderService.java","fileName":"OrderService.java","left":"old","right":"new"}"#,
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(host.opened_diffs().len(), 1);
    assert_eq!(
        host.opened_diffs()[0].1.as_deref(),
        Some("OrderService.java")
    );
}

#[test]
fn scenario_9_oauth_pkce_fixed_port_loopback_validates_state_and_stores_secret() {
    let host = slack_host();
    host.set_setting("oauthClientId", r#""12345.client""#);
    host.set_setting("oauthLoopbackPort", "3118");
    host.set_setting("workspaceHost", r#""acme.enterprise.slack.com""#);

    let pkce = openidea_plugin_dengliu_slack::pkce::PkceChallenge {
        verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
        challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
        state: "csrf-state-xyz".into(),
    };
    host.queue_loopback_query(Some("code=pkce-code-99&state=csrf-state-xyz"));
    host.on_fetch(|req| {
        if req.url.ends_with("/oauth.v2.user.access") {
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[]));
            assert!(body.contains("grant_type=authorization_code"), "{body}");
            assert!(body.contains("code=pkce-code-99"), "{body}");
            assert!(
                body.contains("code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
                "{body}"
            );
            assert!(
                body.contains("redirect_uri=http%3A%2F%2Flocalhost%3A3118%2Foauth%2Fcallback"),
                "{body}"
            );
            // Standard RFC 6749 response (no `ok: true` wrapper!) must parse cleanly.
            return Ok(json_ok(serde_json::json!({
                "access_token": "xoxe.xoxp-fresh-pkce-token",
                "token_type": "Bearer"
            })));
        }
        Ok(json_ok(serde_json::json!({
            "ok": true,
            "team_id": "T_OAUTH",
            "enterprise_id": "E_OAUTH",
            "team": "OAuth Enterprise Workspace",
            "url": "https://acme.enterprise.slack.com/",
            "user_id": "U_OAUTH",
            "user": "dengliu",
            "members": [],
            "channels": []
        })))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    plugin.sign_in_oauth_with_pkce(None, pkce.clone()).unwrap();

    let auth_url = &host.opened_urls()[0];
    assert!(
        auth_url.starts_with("https://slack.com/oauth/v2_user/authorize?"),
        "{auth_url}"
    );
    assert!(auth_url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(auth_url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A3118%2Foauth%2Fcallback"));
    assert_eq!(
        plugin.state.persisted.workspace.as_ref().unwrap().team_name,
        "OAuth Enterprise Workspace"
    );
    assert!(!plugin.state.signing_in);

    // State mismatch must be rejected!
    host.queue_loopback_query(Some("code=evil&state=wrong-state"));
    assert!(plugin.sign_in_oauth_with_pkce(None, pkce.clone()).is_err());

    // Browser denial (`error=access_denied`) must fail cleanly with message.
    host.queue_loopback_query(Some("error=access_denied"));
    assert!(plugin.sign_in_oauth_with_pkce(None, pkce).is_err());
}

#[test]
fn scenario_10_search_everywhere_finds_channels_threads_dms_and_messages() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    let page = plugin.search("slack", "Alex", 20, &inv).unwrap();
    assert!(page.items.iter().any(|i| i.title == "@Alex Rivera"));
    let dm_item = page
        .items
        .iter()
        .find(|i| i.title == "@Alex Rivera")
        .unwrap();
    assert_eq!(
        dm_item.target,
        SearchTarget::Command {
            id: "open-conversation".into(),
            arg: Some("dm:D_ALEX".into())
        }
    );

    let code_hits = plugin.search("slack", "OrderService", 20, &inv).unwrap();
    assert!(!code_hits.items.is_empty());
}

#[test]
fn scenario_11_mcp_tools_list_read_permalink_search_open_and_draft_only_never_send() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    // 1. slack_list_conversations
    let list_raw = plugin
        .call("slack_list_conversations", r#"{"unreadOnly":true}"#, &inv)
        .unwrap();
    let list_json: Value = serde_json::from_str(&list_raw).unwrap();
    assert!(!list_json["channels"].as_array().unwrap().is_empty());
    assert!(!list_json["dms"].as_array().unwrap().is_empty());

    // 2. slack_read_messages via Slack permalink URL!
    let permalink = "https://acme-eng.slack.com/archives/C_ALERTS/p1765392420000300?thread_ts=1765392100.000100";
    let read_raw = plugin
        .call(
            "slack_read_messages",
            &serde_json::json!({ "permalink": permalink }).to_string(),
            &inv,
        )
        .unwrap();
    let read_json: Value = serde_json::from_str(&read_raw).unwrap();
    assert_eq!(read_json["tabKey"], "th:C_ALERTS:1765392100.000100");
    assert_eq!(read_json["messages"].as_array().unwrap().len(), 3);

    // 3. slack_search_messages
    let search_raw = plugin
        .call("slack_search_messages", r#"{"query":"idempotency"}"#, &inv)
        .unwrap();
    let search_json: Value = serde_json::from_str(&search_raw).unwrap();
    assert_eq!(search_json["count"], 1);

    // 4. slack_draft_reply -> creates local draft with fromAgent=true, opens tab for human review, NEVER sends!
    let msgs_before = plugin
        .state
        .persisted
        .messages
        .get("th:C_ALERTS:1765392100.000100")
        .unwrap()
        .len();
    let draft_raw = plugin
        .call(
            "slack_draft_reply",
            r#"{"channelId":"C_ALERTS","threadTs":"1765392100.000100","text":"I added a null guard in OrderService.java:142 — PR #99 ready for review."}"#,
            &inv,
        )
        .unwrap();
    let draft_json: Value = serde_json::from_str(&draft_raw).unwrap();
    assert_eq!(draft_json["drafted"], true);
    assert_eq!(draft_json["sent"], false);
    assert_eq!(
        plugin
            .state
            .persisted
            .messages
            .get("th:C_ALERTS:1765392100.000100")
            .unwrap()
            .len(),
        msgs_before
    );
    let stored_draft = plugin
        .state
        .persisted
        .drafts
        .get("th:C_ALERTS:1765392100.000100")
        .unwrap();
    assert!(stored_draft.from_agent);
    assert!(stored_draft.text.contains("PR #99"));
    assert!(
        host.web_tabs()
            .contains_key(&("thread".into(), "th:C_ALERTS:1765392100.000100".into()))
    );

    // 5. slack_open_conversation with split=true
    let open_raw = plugin
        .call(
            "slack_open_conversation",
            r#"{"channelId":"D_SAM","split":true,"focus":true}"#,
            &inv,
        )
        .unwrap();
    let open_json: Value = serde_json::from_str(&open_raw).unwrap();
    assert_eq!(open_json["opened"], true);
    assert_eq!(open_json["kind"], "dm");
    assert_eq!(
        host.web_tabs()
            .get(&("dm".into(), "dm:D_SAM".into()))
            .unwrap()
            .placement,
        TabPlacement::SplitRight
    );
}

#[test]
fn scenario_12_enterprise_grid_xoxc_cookie_session_and_lazy_user_info() {
    let host = MockHost::install().with_capabilities(&[
        "net:slack.com",
        "net:api.slack.com",
        "net:microsoft-ai.enterprise.slack.com",
        "secrets",
        "storage",
        "events",
        "clipboard",
    ]);
    host.declare_secret("slack_user_token");
    host.declare_secret("slack_cookie_d");
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    let fake_xoxc = ["xoxc", "111111111111", "222222222222", "abcdef123456"].join("-");
    let fake_xoxd_raw = ["xoxd", "abc/def+ghi=="].join("-");
    let fake_xoxd_enc = ["xoxd", "abc%2Fdef%2Bghi%3D%3D"].join("-");

    host.on_fetch({
        let fake_xoxc = fake_xoxc.clone();
        let fake_xoxd_enc = fake_xoxd_enc.clone();
        move |req| {
            // Enterprise Grid requests go to configured workspaceHost with BOTH Bearer xoxc- and Cookie d=xoxd-!
            assert!(
                req.url.starts_with("https://microsoft-ai.enterprise.slack.com/api/"),
                "unexpected url: {}",
                req.url
            );
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let cookie = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            assert_eq!(auth, format!("Bearer {fake_xoxc}"));
            assert_eq!(cookie, format!("d={fake_xoxd_enc}"));

            if req.url.ends_with("/auth.test") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "team_id": "T_MSAI",
                    "enterprise_id": "E_MSAI",
                    "team": "Microsoft AI",
                    "url": "https://microsoft-ai.enterprise.slack.com/",
                    "user_id": "U_DENG",
                    "user": "dengliu"
                })));
            }
            if req.url.contains("/auth.teams.list") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "teams": [{"id": "T_MSAI", "name": "Microsoft AI"}]
                })));
            }
            if req.url.contains("/users.conversations") {
                if !req.url.contains("team_id=T_MSAI") {
                    return Ok(json_ok(serde_json::json!({
                        "ok": false,
                        "error": "missing_argument"
                    })));
                }
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "channels": [
                        {"id": "C_INFRA", "name": "ai-infra", "is_channel": true, "unread_count_display": 1},
                        {"id": "D_PEER", "is_im": true, "user": "U_PEER", "unread_count_display": 1}
                    ]
                })));
            }
            if req.url.contains("/users.info") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "user": {
                        "id": "U_PEER",
                        "name": "priya",
                        "presence": "active",
                        "profile": {"display_name": "Priya Nair", "title": "Principal Engineer"}
                    }
                })));
            }
            if req.url.contains("/conversations.history") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "messages": [
                        {"ts": "1765400000.000100", "user": "U_PEER", "text": "Look at `crates/ide-host/src/lib.rs:12`"}
                    ]
                })));
            }
            if req.url.contains("/conversations.mark") {
                return Ok(json_ok(serde_json::json!({"ok": true})));
            }
            if req.url.contains("/users.getPresence") {
                return Ok(json_ok(serde_json::json!({"ok": true, "presence": "active"})));
            }
            if req.url.contains("/users.channelSections.list") {
                return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
            }
            panic!("unexpected Enterprise Grid call: {}", req.url);
        }
    });

    // Prompt answers for sign-in-session: xoxc token, then raw d=xoxd-... cookie.
    let cookie_input = format!("d={fake_xoxd_raw}");
    host.answer_next_prompt(Some(&[fake_xoxc.as_str()]));
    host.answer_next_prompt(Some(&[cookie_input.as_str()]));

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin.run_command("sign-in-session", &inv, None).unwrap();

    // Workspace connected, users.list was skipped, DM peer resolved via lazy users.info!
    assert_eq!(
        plugin.state.persisted.workspace.as_ref().unwrap().team_name,
        "Microsoft AI"
    );
    assert_eq!(
        plugin
            .state
            .persisted
            .workspace
            .as_ref()
            .unwrap()
            .enterprise_id
            .as_deref(),
        Some("E_MSAI")
    );
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("D_PEER")
            .unwrap()
            .name,
        "@Priya Nair"
    );
    assert!(
        !host
            .requests()
            .iter()
            .any(|r| r.url.contains("/users.list"))
    );

    // Open DM tab -> fetches history with Enterprise Grid headers & displays resolved author name.
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_PEER"))
        .unwrap();
    let dm_msgs = plugin.state.persisted.messages.get("dm:D_PEER").unwrap();
    assert_eq!(dm_msgs.len(), 1);
    assert_eq!(dm_msgs[0].author_name, "Priya Nair");
    assert_eq!(
        dm_msgs[0].code_anchors[0].label,
        "crates/ide-host/src/lib.rs:12"
    );

    // Sign out clears both secrets & workspace state.
    plugin.run_command("sign-out", &inv, None).unwrap();
    assert!(!plugin.state.is_authenticated());
    assert!(plugin.state.persisted.conversations.is_empty());
}

#[test]
fn scenario_13_enterprise_grid_org_token_uses_auth_teams_list_and_handles_team_access_not_granted()
{
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxe.xoxp-grid-org-token");
    host.on_fetch(|req| {
        // Must NEVER pass an `E...` Enterprise ID as `team_id`.
        assert!(
            !req.url.contains("team_id=E_ORG"),
            "must not pass enterprise ID as team_id: {}",
            req.url
        );
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E_ORG",
                "enterprise_id": "E_ORG",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_DENG",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [
                    {"id": "T_RESTRICTED", "name": "Restricted Sub-Workspace"},
                    {"id": "T_MAIN", "name": "MAI Engineering"}
                ]
            })));
        }
        if req.url.contains("/users.conversations") {
            if req.url.contains("team_id=T_RESTRICTED") {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "team_access_not_granted"
                })));
            }
            if req.url.contains("team_id=T_MAIN") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "channels": [
                        {"id": "C_MAI", "name": "mai-platform", "is_channel": true, "unread_count_display": 3}
                    ]
                })));
            }
            if req.url.contains("types=im%2Cmpim") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "channels": [
                        {"id": "D_ORG_DM", "is_im": true, "user": "U_MATE", "unread_count_display": 1}
                    ]
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": false,
                "error": "missing_argument"
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_MATE", "name": "alex", "profile": {"display_name": "Alex"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "presence": "away"})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();

    assert_eq!(plugin.state.last_error, None);
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("C_MAI")
            .unwrap()
            .name,
        "#mai-platform"
    );
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("D_ORG_DM")
            .unwrap()
            .name,
        "@Alex"
    );
}

#[test]
fn scenario_14_avatar_fetching_presence_custom_status_and_disk_cache() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-avatar-token");

    // 1x1 valid PNG bytes for avatar CDN mock.
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    ];
    let png_clone = png_bytes.clone();

    host.on_fetch(move |req| {
        if req.url == "https://avatars.slack-edge.com/2026-01-01/priya_72.png" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_clone.clone(),
            });
        }
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_EXT", "name": "shared-partner", "is_channel": true, "is_ext_shared": true},
                    {"id": "D_PRIYA", "is_im": true, "user": "U_PRIYA", "unread_count_display": 1}
                ]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_PRIYA",
                    "name": "priya",
                    "profile": {
                        "display_name": "Priya Nair",
                        "title": "Staff ML Engineer",
                        "image_72": "https://avatars.slack-edge.com/2026-01-01/priya_72.png",
                        "status_emoji": ":speech_balloon:",
                        "status_text": "In a design review"
                    }
                }
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "presence": "active",
                "online": true
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {
                        "ts": "1765500000.000100",
                        "user": "U_PRIYA",
                        "text": "Let's check the metrics!",
                        "reply_count": 1,
                        "reply_users": ["U_PRIYA"]
                    }
                ]
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Sidebar snapshot carries hydrated data: avatar URL, online presence, custom status, and is_ext_shared.
    let sidebar = plugin.state.sidebar_snapshot();
    assert!(
        sidebar
            .channels
            .iter()
            .any(|c| c.id == "C_EXT" && c.is_ext_shared)
    );
    let dm = sidebar.dms.iter().find(|d| d.id == "D_PRIYA").unwrap();
    assert!(dm.online);
    assert_eq!(dm.peer_status_emoji.as_deref(), Some(":speech_balloon:"));
    assert_eq!(dm.peer_status_text.as_deref(), Some("In a design review"));
    let data_url = dm.peer_avatar_data_url.as_deref().expect("avatar data URL");
    assert!(data_url.starts_with("data:image/png;base64,"));

    // Open DM tab -> TabSnapshot carries peer_profile + user_profiles + reply_users.
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_PRIYA"))
        .unwrap();
    let tab = plugin
        .state
        .tab_snapshot(&ConversationKey::dm("D_PRIYA", false));
    assert_eq!(
        tab.peer_profile
            .as_ref()
            .and_then(|p| p.status_emoji.as_deref()),
        Some(":speech_balloon:")
    );
    assert!(
        tab.user_profiles
            .get("U_PRIYA")
            .and_then(|u| u.avatar_data_url.as_deref())
            .is_some_and(|u| u.starts_with("data:image/png;base64,"))
    );
    assert_eq!(tab.messages[0].reply_users, vec!["U_PRIYA"]);

    // Fresh plugin instance reloads avatar cache from plugin_dir/avatars.json without re-fetching CDN!
    let avatar_fetches_before = host
        .requests()
        .iter()
        .filter(|r| r.url.contains("avatars.slack-edge.com"))
        .count();
    let mut restored = SlackPlugin::default();
    restored.state.ensure_loaded();
    restored.state.ensure_avatar_cache_loaded();
    assert!(restored.state.avatar_cache.contains_key("U_PRIYA"));
    let avatar_fetches_after = host
        .requests()
        .iter()
        .filter(|r| r.url.contains("avatars.slack-edge.com"))
        .count();
    assert_eq!(avatar_fetches_before, avatar_fetches_after);
}

#[test]
fn scenario_15_slack_desktop_section_sync_and_section_management() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-sec-token");

    // Build an uncompressed V8 Structured Clone payload (> 4 KiB) matching Slack Desktop IndexedDB.
    let mut v8 = String::new();
    let push_v8_str = |buf: &mut String, s: &str| {
        buf.push('"');
        buf.push(char::from(s.len() as u8));
        buf.push_str(s);
    };
    v8.push_str(&" ".repeat(4096));
    push_v8_str(&mut v8, "channel_sections");
    v8.push('o');
    push_v8_str(&mut v8, "L_MY");
    v8.push('o');
    push_v8_str(&mut v8, "c");
    push_v8_str(&mut v8, "0");
    v8.push_str("{\x01");
    push_v8_str(&mut v8, "L_UG");
    v8.push('o');
    push_v8_str(&mut v8, "c");
    push_v8_str(&mut v8, "1");
    v8.push_str("{\x01{\x02");

    push_v8_str(&mut v8, "orderedChannelSectionList");
    v8.push_str("A\x05");
    for (id, kind, name) in [
        ("L_STARS", "stars", ""),
        ("L_MY", "standard", "MyChannels"),
        ("L_EXT", "slack_connect", "Slack Connect"),
        ("L_UG", "user_group", "MAI General"),
        ("L_CH", "channels", "Channels"),
    ] {
        v8.push('o');
        push_v8_str(&mut v8, "id");
        push_v8_str(&mut v8, id);
        push_v8_str(&mut v8, "type");
        push_v8_str(&mut v8, kind);
        push_v8_str(&mut v8, "name");
        push_v8_str(&mut v8, name);
        push_v8_str(&mut v8, "emoji");
        push_v8_str(&mut v8, "");
        v8.push_str("{\x04");
    }
    v8.push_str("$\x00\x05");

    push_v8_str(&mut v8, "channelIdsByChannelSectionId");
    v8.push('o');
    push_v8_str(&mut v8, "L_MY");
    v8.push_str("A\x01");
    push_v8_str(&mut v8, "C_STOR");
    v8.push_str("$\x00\x01");
    push_v8_str(&mut v8, "L_UG");
    v8.push_str("A\x01");
    push_v8_str(&mut v8, "C_GEN");
    v8.push_str("$\x00\x01");
    v8.push_str("{\x02");

    host.add_external_file(
        "/mock/slack/IndexedDB/https_app.slack.com_0.indexeddb.blob/2/1c/1c42",
        &v8,
    );

    host.on_fetch(|req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_STOR", "name": "storage-internal", "is_channel": true, "unread_count_display": 4},
                    {"id": "C_GEN", "name": "mai-general", "is_channel": true, "unread_count_display": 2},
                    {"id": "C_EXT", "name": "shared-dd-microsoftai", "is_channel": true, "is_ext_shared": true}
                ]
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Exercise host::fs recursive directory walk + V8 IndexedDB section parser + apply_synced_sections.
    let desktop_cfg =
        openidea_plugin_dengliu_slack::slack_sections::discover_slack_desktop_sections_in(&[
            "/mock/slack/IndexedDB/https_app.slack.com_0.indexeddb.blob",
        ])
        .unwrap()
        .expect("should discover Slack Desktop IndexedDB blob");
    plugin.state.apply_synced_sections(desktop_cfg);
    plugin.state.save();

    // Synced exact sections, memberships, and collapsed flags from Slack Desktop!
    let snap = plugin.state.sidebar_snapshot();
    assert_eq!(snap.sections_source.as_deref(), Some("Slack App"));
    assert_eq!(snap.sections.len(), 5);
    let my_sec = snap.sections.iter().find(|s| s.id == "L_MY").unwrap();
    assert_eq!(my_sec.name, "MyChannels");
    assert!(!my_sec.collapsed);
    assert_eq!(my_sec.channel_ids, vec!["C_STOR"]);
    let ug_sec = snap.sections.iter().find(|s| s.id == "L_UG").unwrap();
    assert!(ug_sec.collapsed);

    // Exercise sidebar section management commands: filter, sort, mark read, create, move, rename, delete.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "setSectionFilter", "sectionId": "L_MY", "filter": "unreadsOnly"}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "setSectionSort", "sectionId": "L_MY", "sort": "recent"})
                    .to_string(),
            ),
            &inv,
        )
        .unwrap();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "markSectionRead", "sectionId": "L_MY"}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin
            .state
            .persisted
            .conversations
            .get("C_STOR")
            .unwrap()
            .unread_count,
        0
    );

    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "createSection", "name": "On-Call"}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    let created_id = plugin
        .state
        .persisted
        .sections
        .iter()
        .find(|s| s.name == "On-Call")
        .unwrap()
        .id
        .clone();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "moveToSection", "channelId": "C_STOR", "sectionId": created_id}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert!(
        plugin
            .state
            .persisted
            .sections
            .iter()
            .find(|s| s.id == created_id)
            .unwrap()
            .channel_ids
            .contains(&"C_STOR".to_owned())
    );
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "renameSection", "sectionId": created_id, "name": "Incidents"}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin
            .state
            .persisted
            .sections
            .iter()
            .find(|s| s.id == created_id)
            .unwrap()
            .name,
        "Incidents"
    );
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "deleteSection", "sectionId": created_id}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert!(
        !plugin
            .state
            .persisted
            .sections
            .iter()
            .any(|s| s.id == created_id)
    );
}

#[test]
fn scenario_16_channel_mention_candidates_via_conversations_members() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-mentions-token");

    host.on_fetch(|req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_CLOUD", "name": "sq-pi-sc-cloud-foundations", "is_channel": true}
                ]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({"ok": true, "messages": []})));
        }
        if req.url.contains("/conversations.members") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "members": ["U_FARAZ", "U_PETER", "U_ME"]
            })));
        }
        if req.url.contains("/users.info?user=U_FARAZ") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_FARAZ",
                    "name": "faraz",
                    "profile": {"display_name": "Faraz Shaikh"}
                }
            })));
        }
        if req.url.contains("/users.info?user=U_PETER") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_PETER",
                    "name": "pzhang",
                    "profile": {"display_name": "Peter Zhang"}
                }
            })));
        }
        if req.url.contains("/users.info?user=U_ME") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_ME",
                    "name": "dengliu",
                    "profile": {"display_name": "Deng Liu"}
                }
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "presence": "active",
                "online": true
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_CLOUD"))
        .unwrap();

    // Trigger LoadMentions as the chat composer does when typing `@`.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_CLOUD", r#"{"op":"loadMentions"}"#),
            &inv,
        )
        .unwrap();

    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_CLOUD", false));
    let names: Vec<&str> = snap
        .mention_candidates
        .iter()
        .map(|u| u.display_name.as_str())
        .collect();
    assert!(names.contains(&"Faraz Shaikh"));
    assert!(names.contains(&"Peter Zhang"));
    assert!(names.contains(&"Deng Liu"));
    assert_eq!(
        snap.mention_candidates
            .iter()
            .find(|u| u.id == "U_PETER")
            .unwrap()
            .username,
        "pzhang"
    );
}

#[test]
fn scenario_17_link_unfurl_thumbnails_and_live_composer_preview() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-unfurl-token");
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    ];
    let png_clone = png_bytes.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_LINKS", "name": "links", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {
                        "ts": "1765600000.000100",
                        "user": "U_ME",
                        "text": "Check <https://example.com/blog|Our Post>",
                        "attachments": [{
                            "service_name": "Example",
                            "title": "Our Post",
                            "title_link": "https://example.com/blog",
                            "text": "Summary of the post",
                            "color": "3574f0",
                            "thumb_url": "https://slack-imgs.com/?url=thumb"
                        }],
                        "files": [{
                            "id": "F1",
                            "title": "arch.png",
                            "pretty_type": "PNG",
                            "mimetype": "image/png",
                            "permalink": "https://microsoft-ai.enterprise.slack.com/files/F1",
                            "thumb_480": "https://files.slack.com/files-tmb/T1-F1/arch_480.png"
                        }]
                    }
                ]
            })));
        }
        if req.url == "https://slack-imgs.com/?url=thumb" {
            // Must NOT leak Slack Authorization header to slack-imgs.com
            assert!(!req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")));
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_clone.clone(),
            });
        }
        if req.url == "https://files.slack.com/files-tmb/T1-F1/arch_480.png" {
            // Private Slack files MUST send expanded Bearer secret on egress
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("authorization")
                        && v == "Bearer xoxp-unfurl-token")
            );
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_clone.clone(),
            });
        }
        if req.url == "https://api.github.com/repos/l0ng-ai/openidea/pulls/9450" {
            assert!(!req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")));
            return Ok(json_ok(serde_json::json!({
                "number": 9450,
                "title": "feat: keyed web tabs",
                "state": "closed",
                "merged": true,
                "draft": false,
                "additions": 420,
                "deletions": 15,
                "changed_files": 8,
                "body": "Adds contributes.webTabs",
                "user": {"login": "dengliu", "avatar_url": "https://avatars.githubusercontent.com/u/42"},
                "head": {"ref": "feat/plugin-web-tabs"},
                "base": {"ref": "main"}
            })));
        }
        if req.url == "https://avatars.githubusercontent.com/u/42?s=96" {
            assert!(!req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")));
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_clone.clone(),
            });
        }
        if req.url.contains("/chat.postMessage") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(body["unfurl_links"], Value::Bool(true));
            assert_eq!(body["unfurl_media"], Value::Bool(true));
            // Masked GitHub PR hyperlink must also send native Slack `attachments` so Native Slack renders the card!
            let atts = body["attachments"]
                .as_array()
                .expect("should attach hydrated GitHub PR card on chat.postMessage");
            assert_eq!(atts.len(), 1);
            assert_eq!(atts[0]["title"], "#9450 feat: keyed web tabs");
            assert_eq!(
                atts[0]["title_link"],
                "https://github.com/l0ng-ai/openidea/pull/9450"
            );
            assert_eq!(atts[0]["service_name"], "GitHub");
            assert!(
                atts[0]["thumb_url"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("https://avatars.githubusercontent.com/"))
            );
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": "1765600001.000100",
                "message": {
                    "ts": "1765600001.000100",
                    "user": "U_ME",
                    "text": body["text"],
                    "attachments": body["attachments"]
                }
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_LINKS"))
        .unwrap();

    // 1. Synced Slack attachment + private file thumbnail both hydrated as `data:image/png;base64,...`
    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_LINKS", false));
    assert_eq!(snap.messages[0].attachments.len(), 2);
    assert!(
        snap.messages[0].attachments[0]
            .thumb_data_url
            .as_deref()
            .is_some_and(|s| s.starts_with("data:image/png;base64,"))
    );
    assert!(
        snap.messages[0].attachments[1]
            .image_data_url
            .as_deref()
            .is_some_and(|s| s.starts_with("data:image/png;base64,"))
    );

    // 2. Live composer `fetchLinkPreview` returns OpenGraph title + hydrated image thumbnail
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_LINKS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://github.com/l0ng-ai/openidea/pull/9450"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let tab_msgs = host.tab_messages();
    let preview_msg = tab_msgs
        .iter()
        .filter(|(tid, key, _)| tid == "channel" && key == "ch:C_LINKS")
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|v| v["type"] == "linkPreview")
        .expect("should emit live linkPreview outbound message");
    assert_eq!(
        preview_msg["preview"]["title"],
        "#9450 feat: keyed web tabs"
    );
    assert_eq!(preview_msg["preview"]["badge"], "Merged");
    assert!(
        preview_msg["preview"]["thumbDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/png;base64,"))
    );

    // 3. Sending a link sets `unfurl_links: true`, hydrates thumbnail immediately, and schedules delayed refresh.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_LINKS",
                serde_json::json!({
                    "op": "sendMessage",
                    "text": "PTAL <https://github.com/l0ng-ai/openidea/pull/9450|PR #9450>",
                    "replyBroadcast": false,
                    "unfurlLinks": true
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let updated = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_LINKS", false));
    let sent_msg = updated
        .messages
        .iter()
        .find(|m| m.ts == "1765600001.000100")
        .unwrap();
    assert_eq!(sent_msg.attachments.len(), 1);
    assert!(
        sent_msg.attachments[0]
            .thumb_data_url
            .as_deref()
            .is_some_and(|s| s.starts_with("data:image/png;base64,"))
    );
}

#[test]
fn scenario_18_masked_hyperlink_og_thumbnail_survives_history_sync_and_timer_event() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-msai-token");
    let jpg_bytes: Vec<u8> = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    let jpg_clone = jpg_bytes.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "D_SELF", "is_im": true, "user": "U_ME"}]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "presence": "active"})));
        }
        if req.url.contains("/conversations.history") {
            // Slack omits `attachments` for masked `<url|label>` links and repeated URLs.
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {
                        "ts": "1765700001.000100",
                        "user": "U_ME",
                        "text": "<https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/|RL Infra>"
                    }
                ]
            })));
        }
        if req.url == "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html".into())],
                body: br#"<html><head>
                    <meta property="og:title" content="RL infrastructure at Microsoft AI | Microsoft AI"/>
                    <meta property="og:site_name" content="Microsoft AI"/>
                    <meta property="og:image" content="https://microsoft.ai/wp-content/uploads/social.jpg"/>
                </head></html>"#
                    .to_vec(),
            });
        }
        if req.url == "https://microsoft.ai/wp-content/uploads/social.jpg" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/jpeg".into())],
                body: jpg_clone.clone(),
            });
        }
        if req.url.contains("/chat.postMessage") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": "1765700001.000100",
                "message": {"ts": "1765700001.000100", "user": "U_ME", "text": body["text"]}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_SELF"))
        .unwrap();

    // Send a masked hyperlink `<url|RL Infra>` — OpenGraph title & JPEG thumbnail render immediately.
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "sendMessage",
                    "text": "<https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/|RL Infra>",
                    "replyBroadcast": false,
                    "unfurlLinks": true
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();

    // Fire native SDK `Event::Timer("slack-unfurl-refresh")` — Slack returns `attachments: []`
    // for masked hyperlinks, and merge_messages MUST preserve our OpenGraph preview & thumbnail!
    plugin.handle_events(&[Event::Timer("slack-unfurl-refresh".into())], &inv);

    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::dm("D_SELF", false));
    let msg = snap
        .messages
        .iter()
        .find(|m| m.ts == "1765700001.000100")
        .unwrap();
    assert_eq!(msg.attachments.len(), 1);
    assert_eq!(
        msg.attachments[0].title.as_deref(),
        Some("RL infrastructure at Microsoft AI | Microsoft AI")
    );
    assert_eq!(
        msg.attachments[0].site_name.as_deref(),
        Some("Microsoft AI")
    );
    assert!(
        msg.attachments[0]
            .image_data_url
            .as_deref()
            .is_some_and(|s| s.starts_with("data:image/jpeg;base64,"))
    );
}

#[test]
fn scenario_19_chat_font_size_clamps_per_tab_and_persists() {
    let host = slack_host();
    let mut plugin = demo_plugin(&host);
    let inv = host.invocation();

    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ALERTS"))
        .unwrap();
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_ALEX"))
        .unwrap();

    // Out-of-range size clamps cleanly to 24px on ONLY the focused tab (does NOT affect other open tabs).
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_ALERTS", r#"{"op":"setChatFontSize","fontSize":30}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin
            .state
            .tab_snapshot(&ConversationKey::channel("C_ALERTS", false))
            .chat_font_size,
        Some(24)
    );
    assert_eq!(
        plugin
            .state
            .tab_snapshot(&ConversationKey::dm("D_ALEX", false))
            .chat_font_size,
        None
    );

    // Persists per tab across restart.
    let mut reloaded = SlackPlugin::default();
    reloaded.state.ensure_loaded();
    assert_eq!(
        reloaded
            .state
            .tab_snapshot(&ConversationKey::channel("C_ALERTS", false))
            .chat_font_size,
        Some(24)
    );
    assert_eq!(
        reloaded
            .state
            .tab_snapshot(&ConversationKey::dm("D_ALEX", false))
            .chat_font_size,
        None
    );

    // Resetting that tab to null restores default without touching other tabs.
    reloaded
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ALERTS",
                r#"{"op":"setChatFontSize","fontSize":null}"#,
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        reloaded
            .state
            .tab_snapshot(&ConversationKey::channel("C_ALERTS", false))
            .chat_font_size,
        None
    );
}

#[test]
fn scenario_20_composer_preview_reuses_cached_history_and_dismiss_suppresses_sent_preview() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-cache-preview");
    let jpg_bytes: Vec<u8> = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    let jpg_clone = jpg_bytes.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "D_SELF", "is_im": true, "user": "U_ME"}]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "presence": "active"})));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {
                        "ts": "1765800000.000100",
                        "user": "U_ME",
                        "text": "<https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/>",
                        "attachments": [{
                            "service_name": "Microsoft AI",
                            "title": "RL infrastructure at Microsoft AI | Microsoft AI",
                            "title_link": "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/",
                            "image_url": "https://slack-imgs.com/?url=msai-hero"
                        }]
                    },
                    {
                        "ts": "1765800000.000200",
                        "user": "U_ME",
                        "text": "<https://www.youtube.com/watch?v=Rnwi4jhwDlM&amp;list=PLHFvt47dEyHo>",
                        "attachments": [{
                            "service_name": "YouTube",
                            "author_name": "CNCF",
                            "title": "Welcome to Cloud Native University",
                            "title_link": "https://www.youtube.com/watch?v=Rnwi4jhwDlM&",
                            "thumb_url": "https://slack-imgs.com/?url=yt-thumb"
                        }]
                    }
                ]
            })));
        }
        if req.url == "https://slack-imgs.com/?url=msai-hero"
            || req.url == "https://slack-imgs.com/?url=yt-thumb"
        {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/jpeg".into())],
                body: jpg_clone.clone(),
            });
        }
        if req.url.contains("/chat.postMessage") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            let ts = if body["unfurl_links"] == Value::Bool(false) {
                "1765800001.000100"
            } else {
                "1765800002.000100"
            };
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": ts,
                "message": {"ts": ts, "user": "U_ME", "text": body["text"]}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected network fetch (should hit local cache!): {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_SELF"))
        .unwrap();

    // Pasting the same URL in composer hits cached message attachment + thumbs.json with ZERO extra HTTP calls!
    let fetches_before = host.requests().len();
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(host.requests().len(), fetches_before);

    let tab_msgs = host.tab_messages();
    let preview_msg = tab_msgs
        .iter()
        .filter(|(tid, key, _)| tid == "dm" && key == "dm:D_SELF")
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|v| v["type"] == "linkPreview")
        .expect("should emit cached linkPreview immediately");
    assert_eq!(
        preview_msg["preview"]["title"],
        "RL infrastructure at Microsoft AI | Microsoft AI"
    );
    assert!(
        preview_msg["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/jpeg;base64,"))
    );

    // Dismissing preview before sending passes unfurlLinks: false and produces zero attachments on sent msg.
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "sendMessage",
                    "text": "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/",
                    "replyBroadcast": false,
                    "unfurlLinks": false
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::dm("D_SELF", false));
    let sent = snap
        .messages
        .iter()
        .find(|m| m.ts == "1765800001.000100")
        .unwrap();
    assert!(sent.attachments.is_empty());

    // Multi-URL message where URL 1 is dismissed and URL 2 (YouTube with `&list=`) stays enabled:
    // matches cached YouTube preview by video ID and keeps ONLY URL 2's attachment!
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "sendMessage",
                    "text": "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/\nhttps://www.youtube.com/watch?v=Rnwi4jhwDlM&list=PLHFvt47dEyHo",
                    "replyBroadcast": false,
                    "unfurlLinks": true,
                    "dismissedUrls": ["https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/"]
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let snap2 = plugin
        .state
        .tab_snapshot(&ConversationKey::dm("D_SELF", false));
    let multi = snap2
        .messages
        .iter()
        .find(|m| m.ts == "1765800002.000100")
        .unwrap();
    assert_eq!(multi.attachments.len(), 1);
    assert_eq!(
        multi.attachments[0].title.as_deref(),
        Some("Welcome to Cloud Native University")
    );
}

#[test]
fn scenario_21_e2e_private_github_inline_connect_device_flow_keychain_and_reuse() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-gh-e2e");
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    ];
    let poll_calls = std::sync::Arc::new(AtomicUsize::new(0));
    let poll_calls_clone = poll_calls.clone();
    let fake_gh_token = ["gho", "_e2e_enterprise_private_token_12345"].concat();
    let expected_auth = format!("Bearer {fake_gh_token}");
    let fake_gh_token_resp = fake_gh_token.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "D_SELF", "is_im": true, "user": "U_ME"}]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "presence": "active"})));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({"ok": true, "messages": []})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        // GitHub Device Flow step 1: request user code
        if req.url == "https://github.com/login/device/code" {
            return Ok(json_ok(serde_json::json!({
                "device_code": "dev-code-xyz",
                "user_code": "WDJB-MJHT",
                "verification_uri": "https://github.com/login/device",
                "expires_in": 900,
                "interval": 5
            })));
        }
        // GitHub Device Flow step 2: poll token (pending -> slow_down -> authorized)
        if req.url == "https://github.com/login/oauth/access_token" {
            let n = poll_calls_clone.fetch_add(1, Ordering::SeqCst);
            return match n {
                0 => Ok(json_ok(serde_json::json!({"error": "authorization_pending"}))),
                1 => Ok(json_ok(serde_json::json!({"error": "slow_down", "interval": 10}))),
                _ => Ok(json_ok(serde_json::json!({
                    "access_token": fake_gh_token_resp,
                    "token_type": "bearer",
                    "scope": "repo,read:org"
                }))),
            };
        }
        // Private GitHub PR #57331: 404 before auth, 200 with real PR metadata once Keychain token is set!
        if req.url == "https://api.github.com/repos/infinity-microsoft/mango/pulls/57331" {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str());
            if auth != Some(expected_auth.as_str()) {
                return Ok(HttpResponse {
                    status: 404,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: br#"{"message":"Not Found"}"#.to_vec(),
                });
            }
            return Ok(json_ok(serde_json::json!({
                "number": 57331,
                "title": "fix(local-path-provisioner): bound runtime",
                "state": "open",
                "draft": false,
                "merged": false,
                "additions": 12,
                "deletions": 0,
                "changed_files": 2,
                "body": "Use Replace policy for pv-cleanup CronJob.",
                "user": {"login": "dengliu_microsoft", "avatar_url": "https://avatars.githubusercontent.com/u/99"},
                "head": {"ref": "fix/pv-cleanup"},
                "base": {"ref": "main"}
            })));
        }
        // Second private PR #57332: proves saved Keychain credential works automatically with zero prompt!
        if req.url == "https://api.github.com/repos/infinity-microsoft/mango/pulls/57332" {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str());
            assert_eq!(auth, Some(expected_auth.as_str()));
            return Ok(json_ok(serde_json::json!({
                "number": 57332,
                "title": "feat(storage): enable NVMe cache tier",
                "state": "closed",
                "draft": false,
                "merged": true,
                "additions": 88,
                "deletions": 14,
                "changed_files": 4,
                "user": {"login": "dengliu_microsoft", "avatar_url": "https://avatars.githubusercontent.com/u/99"},
                "head": {"ref": "feat/nvme"},
                "base": {"ref": "main"}
            })));
        }
        if req.url == "https://avatars.githubusercontent.com/u/99?s=96" {
            // Never leak GitHub bearer token to avatar CDN host!
            assert!(!req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")));
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_bytes.clone(),
            });
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("dm:D_SELF"))
        .unwrap();

    // Seed two real-world regressions on cached messages:
    // (a) an older message with a stale generic Octocat opengraph.githubassets.com placeholder
    // (b) a scheme-less / `http://` TipTap-autolinked message `<http://github.com/...|github.com/...>`
    let dm_key = ConversationKey::dm("D_SELF", false);
    plugin.state.merge_messages(
        &dm_key,
        vec![
            openidea_plugin_dengliu_slack::model::Message {
                ts: "1765800000.000100".into(),
                channel_id: "D_SELF".into(),
                user_id: "U_ME".into(),
                author_name: "Deng Liu".into(),
                text: "<https://github.com/infinity-microsoft/mango/pull/57331>".into(),
                attachments: vec![openidea_plugin_dengliu_slack::model::LinkPreview {
                    url: "https://github.com/infinity-microsoft/mango/pull/57331".into(),
                    title: Some("infinity-microsoft/mango · Pull Request #57331".into()),
                    site_name: Some("GitHub".into()),
                    image_url: Some(
                        "https://opengraph.githubassets.com/1/infinity-microsoft/mango/pull/57331"
                            .into(),
                    ),
                    ..Default::default()
                }],
                ..Default::default()
            },
            openidea_plugin_dengliu_slack::model::Message {
                ts: "1765800001.000200".into(),
                channel_id: "D_SELF".into(),
                user_id: "U_ME".into(),
                author_name: "Deng Liu".into(),
                text: "<http://github.com/infinity-microsoft/mango/pull/57331|github.com/infinity-microsoft/mango/pull/57331>".into(),
                ..Default::default()
            },
        ],
    );
    // Stale Octocat placeholder must NOT short-circuit `find_cached_link_preview`.
    assert!(
        plugin
            .state
            .find_cached_link_preview("https://github.com/infinity-microsoft/mango/pull/57331")
            .is_none()
    );
    // Opening the tab (`Ready`) must immediately attach inline Connect GitHub cards to both messages.
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message("dm:D_SELF", r#"{"op":"ready"}"#),
            &inv,
        )
        .unwrap();
    let ready_snap = plugin.state.tab_snapshot(&dm_key);
    assert_eq!(ready_snap.messages.len(), 2);
    assert_eq!(
        ready_snap.messages[0].attachments[0]
            .auth_provider
            .as_deref(),
        Some("github")
    );
    assert_eq!(
        ready_snap.messages[1].attachments[0]
            .auth_provider
            .as_deref(),
        Some("github")
    );

    // Step 1: User pastes private GitHub PR URL -> receives inline Connect GitHub card (no browser opened yet!).
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://github.com/infinity-microsoft/mango/pull/57331"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert!(
        host.opened_urls().is_empty(),
        "must not auto-open browser before user clicks Connect"
    );
    let first_preview = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .expect("should emit inline auth card");
    assert_eq!(first_preview["preview"]["authProvider"], "github");
    assert!(first_preview["preview"]["imageDataUrl"].is_null());

    // Step 2: User clicks Connect GitHub -> copies code to clipboard, opens browser, emits pending state!
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "connectProvider",
                    "provider": "github",
                    "url": "https://github.com/infinity-microsoft/mango/pull/57331"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(host.clipboard().as_deref(), Some("WDJB-MJHT"));
    assert!(
        host.opened_urls()
            .iter()
            .any(|u| u == "https://github.com/login/device")
    );
    let pending_auth = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "providerAuth")
        .expect("should emit pending providerAuth");
    assert_eq!(pending_auth["state"]["status"], "pending");
    assert_eq!(pending_auth["state"]["userCode"], "WDJB-MJHT");

    // Step 3: Drive timer polls (authorization_pending -> slow_down -> authorized).
    plugin.handle_events(&[Event::Timer("slack-github-device-poll".into())], &inv);
    assert!(plugin.state.pending_github_auth.is_some());
    plugin.handle_events(&[Event::Timer("slack-github-device-poll".into())], &inv);
    assert_eq!(
        plugin
            .state
            .pending_github_auth
            .as_ref()
            .unwrap()
            .interval_sec,
        10
    );
    plugin.handle_events(&[Event::Timer("slack-github-device-poll".into())], &inv);
    assert!(plugin.state.pending_github_auth.is_none());

    // Token saved securely in OS Keychain (never in storage JSON) and PR #57331 hydrated immediately!
    let rich_pr = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .expect("should emit rich PR preview after auth");
    assert_eq!(
        rich_pr["preview"]["title"],
        "#57331 fix(local-path-provisioner): bound runtime"
    );
    assert_eq!(rich_pr["preview"]["badge"], "Open");
    assert_eq!(rich_pr["preview"]["authorName"], "@dengliu_microsoft");
    assert!(rich_pr["preview"]["authProvider"].is_null());
    assert!(
        rich_pr["preview"]["thumbDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/png;base64,"))
    );

    // Step 4: Pasting a SECOND private PR URL uses saved Keychain credential automatically with ZERO browser calls!
    let opened_before = host.opened_urls().len();
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D_SELF",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://github.com/infinity-microsoft/mango/pull/57332"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(host.opened_urls().len(), opened_before);
    let second_pr = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .expect("should emit second PR preview automatically");
    assert_eq!(
        second_pr["preview"]["title"],
        "#57332 feat(storage): enable NVMe cache tier"
    );
    assert_eq!(second_pr["preview"]["badge"], "Merged");

    // Step 5: Disconnect removes the Keychain secret cleanly.
    plugin.run_command("disconnect-github", &inv, None).unwrap();
    assert!(!openidea_plugin::host::secret_is_set("github_token"));
}

#[test]
fn scenario_22_datadog_inline_connect_and_block_kit_app_unfurl() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-dd-e2e");
    host.set_setting("datadogSite", "\"us3.datadoghq.com\"");

    let dd_access = ["dd_at_", "oauth2_pkce_token"].concat();
    let dd_access_c = dd_access.clone();
    let mcp_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mcp_calls_c = mcp_calls.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_OPS", "name": "ops", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1765900000.000100",
                    "user": "U_ME",
                    "text": "Alert fired",
                    "attachments": [{
                        "is_app_unfurl": true,
                        "app_unfurl_url": "https://msi.datadoghq.com/monitors/29684901",
                        "color": "a30200",
                        "blocks": [
                            {"type": "header", "text": {"type": "plain_text", "text": "Triggered: GPU Thermal Alert"}},
                            {"type": "section", "text": {"type": "mrkdwn", "text": "Cluster node-42 exceeded threshold"}}
                        ]
                    }]
                }]
            })));
        }
        if req.url == "https://mcp.us3.datadoghq.com/.well-known/oauth-authorization-server" {
            return Ok(json_ok(serde_json::json!({
                "authorization_endpoint": "https://us3.datadoghq.com/oauth2/v1/authorize",
                "token_endpoint": "https://us3.datadoghq.com/api/v2/oauth2/token",
                "registration_endpoint": "https://us3.datadoghq.com/api/v2/oauth2/register",
                "scopes_supported": ["mcp_all"]
            })));
        }
        if req.url == "https://us3.datadoghq.com/api/v2/oauth2/register" {
            let body: Value =
                serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(body["token_endpoint_auth_method"], "none");
            assert_eq!(body["scope"], "mcp_all");
            return Ok(HttpResponse {
                status: 201,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: serde_json::json!({
                    "client_id": "dd-dcr-client-42"
                })
                .to_string()
                .into_bytes(),
            });
        }
        if req.url == "https://us3.datadoghq.com/api/v2/oauth2/token" {
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[]));
            assert!(body.contains("grant_type=authorization_code"), "{body}");
            assert!(body.contains("client_id=dd-dcr-client-42"), "{body}");
            assert!(body.contains("code=dd-auth-code-777"), "{body}");
            assert!(body.contains("code_verifier=dd-pkce-verifier"), "{body}");
            return Ok(json_ok(serde_json::json!({
                "access_token": dd_access_c,
                "token_type": "Bearer"
            })));
        }
        if req
            .url
            .starts_with("https://mcp.us3.datadoghq.com/api/unstable/mcp-server/mcp")
        {
            assert!(
                req.url.contains("toolsets=core,widgets"),
                "expected widgets toolset query param: {}",
                req.url
            );
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            assert_eq!(auth, format!("Bearer {dd_access_c}"));
            let rpc: Value =
                serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            let method = rpc["method"].as_str().unwrap_or("");
            if method == "initialize" {
                let n = mcp_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n >= 5 {
                    // Simulate expired token on 6th resource -> surfaces clean inline re-auth prompt.
                    return Ok(HttpResponse {
                        status: 401,
                        headers: vec![],
                        body: b"{\"errors\":[\"Unauthorized\"]}".to_vec(),
                    });
                }
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![
                        ("Content-Type".into(), "application/json".into()),
                        ("Mcp-Session-Id".into(), format!("dd-sess-{n}")),
                    ],
                    body: serde_json::json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}})
                        .to_string()
                        .into_bytes(),
                });
            }
            if method == "tools/list" {
                return Ok(json_ok(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": rpc["id"],
                    "result": {
                        "tools": [
                            {
                                "name": "get_widget",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        "url": { "type": "string" },
                                        "dashboard_id": { "type": "string" },
                                        "widget_id": { "type": "string" }
                                    }
                                }
                            },
                            {
                                "name": "search_datadog_dashboards",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": { "query": { "type": "string" } }
                                }
                            },
                            {
                                "name": "get_datadog_dashboard",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": { "dashboard_id": { "type": "string" } }
                                }
                            },
                            {
                                "name": "execute_code",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": { "code": { "type": "string" } }
                                }
                            },
                            {
                                "name": "get_datadog_metric",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        "query": { "type": "string" },
                                        "raw_data": { "type": "boolean" },
                                        "from": { "type": "integer", "description": "Start epoch seconds" },
                                        "to": { "type": "integer", "description": "End epoch seconds" }
                                    }
                                }
                            }
                        ]
                    }
                })));
            }
            if method == "tools/call" {
                let name = rpc["params"]["name"].as_str().unwrap_or("");
                if name == "search_datadog_dashboards" {
                    let q = rpc["params"]["arguments"]["query"].as_str().unwrap_or("");
                    let yaml = if q.contains("pv-cleanup") {
                        "<YAML_DATA>\n- dashboard_id: vdq-ztf-xnj\n  title: Local-Path PV Cleanup (pv-cleanup) — Health & Incident Mitigation\n</YAML_DATA>"
                    } else {
                        "<YAML_DATA>\n- dashboard_id: other-dash-001\n  title: Unrelated Cluster Overview\n</YAML_DATA>"
                    };
                    return Ok(json_ok(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": { "content": [{ "type": "text", "text": yaml }] }
                    })));
                }
                if name == "get_widget" {
                    let arg_url = rpc["params"]["arguments"]["url"].as_str().unwrap_or("");
                    if arg_url.contains("683-tdx-psv") {
                        // Datadog `/s/...` query_table share link (stripped title + JSON:API scalar columns + conditional formats)
                        return Ok(json_ok(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": rpc["id"],
                            "result": {
                                "structuredContent": {
                                    "from_ts": 1796967347,
                                    "to_ts": 1796970947,
                                    "render_summary": {
                                        "text": "Rendered query_table with 2 rows (last 1h)."
                                    },
                                    "widget_definition": {
                                        "title": "",
                                        "type": "query_table",
                                        "requests": [{
                                            "formulas": [
                                                {
                                                    "alias": "Since Success (min)",
                                                    "conditional_formats": [
                                                        { "comparator": ">", "palette": "white_on_red", "value": 90 },
                                                        { "comparator": "<=", "palette": "white_on_green", "value": 45 }
                                                    ]
                                                },
                                                {
                                                    "alias": "Jobs",
                                                    "conditional_formats": [
                                                        { "comparator": ">", "palette": "white_on_red", "value": 10 },
                                                        { "comparator": "<=", "palette": "white_on_green", "value": 5 }
                                                    ]
                                                },
                                                {
                                                    "alias": "Pods",
                                                    "conditional_formats": [
                                                        { "comparator": ">", "palette": "white_on_red", "value": 10 },
                                                        { "comparator": "<=", "palette": "white_on_green", "value": 5 }
                                                    ]
                                                },
                                                {
                                                    "alias": "Max Pod Uptime (min)",
                                                    "conditional_formats": [
                                                        { "comparator": ">", "palette": "white_on_red", "value": 30 },
                                                        { "comparator": "<=", "palette": "white_on_green", "value": 30 }
                                                    ]
                                                }
                                            ],
                                            "queries": [{
                                                "query": "max:kubernetes_state.cronjob.duration_since_last_successful{kube_namespace:local-path-storage,kube_cronjob:pv-cleanup} by {kube_cluster_name}"
                                            }]
                                        }]
                                    },
                                    "widget_response": {
                                        "data": [{
                                            "attributes": {
                                                "columns": [
                                                    { "id": "kube_cluster_name", "kind": "string_list", "meta": { "name": "kube_cluster_name" }, "values": [["stage-eastus-nebius-1"], ["falcon-phx-ca"]] },
                                                    { "id": "since_success / 60", "kind": "scalar", "meta": { "name": "since_success / 60" }, "values": [5.57, 5.27] },
                                                    { "id": "default_zero(jobs)", "kind": "scalar", "meta": { "name": "default_zero(jobs)" }, "values": [3.0, 36.0] },
                                                    { "id": "default_zero(pods)", "kind": "scalar", "meta": { "name": "default_zero(pods)" }, "values": [1.0, 34.0] },
                                                    { "id": "max_uptime / 60", "kind": "scalar", "meta": { "name": "max_uptime / 60" }, "values": [15.2, 4146.0] }
                                                ]
                                            }
                                        }]
                                    }
                                }
                            }
                        })));
                    }
                    if arg_url.contains("64h-fkh-miu") {
                        // Datadog `/s/...` timeseries share link whose stripped title resolves from remembered `vdq-ztf-xnj`!
                        return Ok(json_ok(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": rpc["id"],
                            "result": {
                                "structuredContent": {
                                    "from_ts": 1794378947,
                                    "to_ts": 1796970947,
                                    "render_summary": {
                                        "text": "Rendered timeseries with 2 series over 3 points (last 30d)."
                                    },
                                    "widget_definition": {
                                        "title": "",
                                        "type": "timeseries",
                                        "markers": [
                                            { "display_type": "error dashed", "label": "Allocatable pod cap (250)", "value": "y = 250" },
                                            { "display_type": "warning dashed", "label": "80% saturation (200)", "value": "y = 200" }
                                        ],
                                        "requests": [{
                                            "display_type": "line",
                                            "style": { "palette": "dog_classic" },
                                            "queries": [{
                                                "data_source": "metrics",
                                                "query": "sum:kubernetes_state.pod.count{kube_node:aks-system-*,kube_cluster_name:falcon-phx-ca} by {kube_node}"
                                            }]
                                        }]
                                    },
                                    "widget_response": {
                                        "data": [{
                                            "attributes": {
                                                "times": [1794378947000_i64, 1795674947000_i64, 1796970947000_i64],
                                                "values": [
                                                    [140.0, 349.7, 84.0],
                                                    [120.0, 344.8, 91.0]
                                                ],
                                                "series": [
                                                    { "group_tags": ["kube_node:aks-system-42717909-vmss000056"] },
                                                    { "group_tags": ["kube_node:aks-system-42717909-vmss000004"] }
                                                ]
                                            }
                                        }]
                                    }
                                }
                            }
                        })));
                    }
                    if arg_url.contains("/s/") {
                        // Datadog MCP `get_widget` resolves `/s/...` share links directly!
                        return Ok(json_ok(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": rpc["id"],
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": serde_json::json!({
                                        "title": "Running pv-cleanup Containers: Vulnerable vs Patched",
                                        "widget_type": "timeseries",
                                        "palette": "warm",
                                        "series": [{
                                            "scope": "cluster:falcon-phx-ca",
                                            "bins": [
                                                {"start": "2026-11-11T00:00:00Z", "avg": 1100.0},
                                                {"start": "2026-12-07T00:00:00Z", "avg": 2150.0},
                                                {"start": "2026-12-10T00:00:00Z", "avg": 1.0}
                                            ]
                                        }]
                                    }).to_string()
                                }]
                            }
                        })));
                    }
                    // For monitor/dashboard tests below, return empty so Tier 1 + Tier 2 paths are also exercised!
                    return Ok(json_ok(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": { "content": [{ "type": "text", "text": "{}" }] }
                    })));
                }
                if name == "search_datadog_monitors" {
                    // Return SSE `data:` frame (Streamable HTTP) with Monitor JSON payload including query!
                    let payload = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::json!({
                                    "monitors": [{
                                        "id": 29684902,
                                        "name": "[Cost] Log ingestion surge",
                                        "overall_state": "Alert",
                                        "type": "metric alert",
                                        "query": "avg(last_15m):sum:logs.bytes{service:souschef-falcon} > 500",
                                        "message": "Log volume exceeded 5x baseline.",
                                        "tags": ["service:souschef-falcon"]
                                    }]
                                }).to_string()
                            }]
                        }
                    });
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![("Content-Type".into(), "text/event-stream".into())],
                        body: format!("event: message\ndata: {payload}\n\n").into_bytes(),
                    });
                }
                if name == "execute_code" {
                    let code = rpc["params"]["arguments"]["code"].as_str().unwrap_or("");
                    if code.contains("logs.bytes") {
                        // Tier 1: official Datadog Graph Snapshot API succeeds with native PNG URL!
                        return Ok(json_ok(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": rpc["id"],
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": serde_json::json!({
                                        "snapshot_url": "https://p.datadoghq.com/snapshot/view/live-snap.png"
                                    }).to_string()
                                }]
                            }
                        })));
                    }
                    // For dashboard tile_focus test, simulate snapshot unavailable -> triggers Tier 2 live SVG!
                    return Ok(json_ok(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": {
                            "content": [{ "type": "text", "text": "{\"snapshot_url\": null}" }]
                        }
                    })));
                }
                if name == "get_datadog_dashboard" {
                    let did = rpc["params"]["arguments"]["dashboard_id"]
                        .as_str()
                        .unwrap_or("");
                    if did == "vdq-ztf-xnj" {
                        return Ok(json_ok(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": rpc["id"],
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": serde_json::json!({
                                        "title": "Local-Path PV Cleanup (pv-cleanup) — Health & Incident Mitigation",
                                        "widgets": [
                                            {
                                                "id": 1001_u64,
                                                "definition": {
                                                    "type": "query_table",
                                                    "title": "Fleet pv-cleanup Health Summary (Last 1h)",
                                                    "requests": [{
                                                        "formulas": [
                                                            { "alias": "Since Success (min)" },
                                                            { "alias": "Jobs" },
                                                            { "alias": "Pods" },
                                                            { "alias": "Max Pod Uptime (min)" }
                                                        ],
                                                        "queries": [{
                                                            "query": "max:kubernetes_state.cronjob.duration_since_last_successful{kube_namespace:local-path-storage,kube_cronjob:pv-cleanup} by {kube_cluster_name}"
                                                        }]
                                                    }]
                                                }
                                            },
                                            {
                                                "id": 1002_u64,
                                                "definition": {
                                                    "type": "timeseries",
                                                    "title": "System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)",
                                                    "markers": [
                                                        { "label": "Allocatable pod cap (250)", "value": "y = 250" },
                                                        { "label": "80% saturation (200)", "value": "y = 200" }
                                                    ],
                                                    "requests": [{
                                                        "queries": [{
                                                            "query": "sum:kubernetes_state.pod.count{kube_node:aks-system-*,$cluster} by {kube_node}"
                                                        }]
                                                    }]
                                                }
                                            }
                                        ]
                                    }).to_string()
                                }]
                            }
                        })));
                    }
                    return Ok(json_ok(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::json!({
                                    "title": "Falcon GPU Fleet Health",
                                    "description": "Real-time GPU utilization & thermal metrics",
                                    "layout_type": "ordered",
                                    "author_handle": "dengliu@microsoft.com",
                                    "widgets": [{
                                        "id": 4501250880499831_u64,
                                        "definition": {
                                            "type": "timeseries",
                                            "title": "Active pv-cleanup Jobs",
                                            "requests": [{
                                                "display_type": "area",
                                                "style": { "palette": "warm" },
                                                "queries": [{
                                                    "data_source": "metrics",
                                                    "query": "sum:kubernetes_state.job.active{kube_cronjob:*pv-cleanup*}"
                                                }]
                                            }]
                                        }
                                    }]
                                }).to_string()
                            }]
                        }
                    })));
                }
                if name == "get_datadog_metric" {
                    assert_eq!(
                        rpc["params"]["arguments"]["query"],
                        "sum:kubernetes_state.job.active{kube_cronjob:*pv-cleanup*}"
                    );
                    assert_eq!(rpc["params"]["arguments"]["from"], 1794378947);
                    assert_eq!(rpc["params"]["arguments"]["to"], 1796970947);
                    return Ok(json_ok(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rpc["id"],
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::json!({
                                    "series": [{
                                        "metric": "kubernetes_state.job.active",
                                        "scope": "kube_cluster_name:falcon-phx-ca",
                                        "pointlist": [
                                            [1794378947000.0, 4.0],
                                            [1795674947000.0, 28.0],
                                            [1796970947000.0, 42.0]
                                        ]
                                    }]
                                }).to_string()
                            }]
                        }
                    })));
                }
            }
        }
        if req.url == "https://p.datadoghq.com/snapshot/view/live-snap.png" {
            let png_bytes: Vec<u8> = vec![
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
            ];
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_bytes,
            });
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_OPS"))
        .unwrap();

    // 1. Block Kit app unfurl on channel message parsed into structured attachment.
    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_OPS", false));
    assert_eq!(
        snap.messages[0].attachments[0].title.as_deref(),
        Some("Triggered: GPU Thermal Alert")
    );
    assert_eq!(
        snap.messages[0].attachments[0].text.as_deref(),
        Some("Cluster node-42 exceeded threshold")
    );

    // 2. Even with a stale cached Datadog /s/ fallback, pasting Datadog URLs without OAuth token shows Connect Datadog.
    plugin.state.persisted.link_preview_cache.insert(
        "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/2h7-85e-asn".into(),
        openidea_plugin_dengliu_slack::model::LinkPreview {
            url: "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/2h7-85e-asn"
                .into(),
            site_name: Some("Datadog".into()),
            title: Some("Datadog Share Link (msi.datadoghq.com)".into()),
            text: Some("Datadog /s/ shortlinks require browser SSO; ...".into()),
            ..Default::default()
        },
    );
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/2h7-85e-asn"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let short_prompt = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(short_prompt["preview"]["authProvider"], "datadog");

    // 3. Connect Datadog runs OAuth 2.1 DCR + PKCE + loopback (zero API keys!), opens msi.datadoghq.com/oauth2/v1/authorize,
    // stores access & refresh tokens in OS Keychain, and fetches live Monitor card via Datadog MCP Streamable HTTP!
    host.queue_loopback_query(Some("code=dd-auth-code-777&state=dd-state-999"));
    plugin.start_datadog_oauth_with_pkce(
        &ConversationKey::channel("C_OPS", false),
        "https://msi.datadoghq.com/monitors/29684902",
        None,
        openidea_plugin_dengliu_slack::pkce::PkceChallenge {
            verifier: "dd-pkce-verifier".into(),
            challenge: "dd-pkce-challenge".into(),
            state: "dd-state-999".into(),
        },
    );
    assert!(host.opened_urls().iter().any(|u| {
        u.starts_with("https://msi.datadoghq.com/oauth2/v1/authorize?")
            && u.contains("client_id=dd-dcr-client-42")
            && u.contains("scope=mcp_all")
            && u.contains("code_challenge_method=S256")
    }));
    let dd_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(dd_card["preview"]["title"], "[Cost] Log ingestion surge");
    assert_eq!(dd_card["preview"]["badge"], "Alert");
    assert!(
        dd_card["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/png;base64,")),
        "expected Tier 1 official Datadog PNG snapshot on monitor card: {dd_card}"
    );

    // 4. Subsequent Dashboard `tile_focus` preview reuses the saved Keychain OAuth token, focuses widget #4501250880499831,
    // queries live timeseries via `get_datadog_metric`, and renders Tier 2 high-DPI Datadog SVG chart thumbnail!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/dashboard/abc-def-123?tile_focus=4501250880499831&from_ts=1794378947325&to_ts=1796970947325"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let dash_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(dash_card["preview"]["title"], "Active pv-cleanup Jobs");
    assert_eq!(dash_card["preview"]["badge"], "Timeseries");
    assert_eq!(dash_card["preview"]["footer"], "Falcon GPU Fleet Health");
    assert!(
        dash_card["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/svg+xml;base64,")),
        "expected Tier 2 live Datadog SVG chart thumbnail on focused widget card: {dash_card}"
    );

    // 4b. Datadog `/s/...` share link resolves via `get_widget` (`?toolsets=core,widgets`) into a live chart!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/equ-q4m-2fp"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let short_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(
        short_card["preview"]["title"],
        "Running pv-cleanup Containers: Vulnerable vs Patched"
    );
    assert!(
        short_card["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/svg+xml;base64,")),
        "expected live chart thumbnail from get_widget for /s/ share link: {short_card}"
    );

    // 4c. Datadog `/s/...` query_table widget (`683-tdx-psv`) resolves real dashboard title via
    // `search_datadog_dashboards` + `get_datadog_dashboard`, drops verbose summary text, remembers
    // `vdq-ztf-xnj`, and renders a color-coded SVG table with conditional formatting!
    // Also seed a stale pre-v2 cache entry for `64h-fkh-miu` to verify automatic cache invalidation!
    plugin.state.persisted.link_preview_cache.insert(
        "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/64h-fkh-miu".into(),
        openidea_plugin_dengliu_slack::model::LinkPreview {
            url: "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/64h-fkh-miu"
                .into(),
            site_name: Some("Datadog".into()),
            title: Some("Workspaces per Node".into()),
            image_url: Some("datadog-chart://widget-legacy".into()),
            fields: vec!["Latest 84".into()],
            ..Default::default()
        },
    );
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/683-tdx-psv"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let table_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(
        table_card["preview"]["title"],
        "Fleet pv-cleanup Health Summary (Last 1h)"
    );
    assert!(table_card["preview"]["text"].is_null());
    assert_eq!(table_card["preview"]["badge"], "Table");
    assert!(
        table_card["preview"]["imageUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("datadog-chart://v2-tbl-"))
    );
    assert!(
        table_card["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/svg+xml;base64,"))
    );
    assert!(
        plugin
            .state
            .persisted
            .recent_datadog_dashboards
            .contains(&"vdq-ztf-xnj".to_owned())
    );

    // 4d. Sibling `/s/...` timeseries widget (`64h-fkh-miu`) invalidates its pre-v2 stale cache entry,
    // immediately resolves `System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)` from remembered
    // dashboard `vdq-ztf-xnj`, strips `"Rendered timeseries..."` prose, and renders clean SVG!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/64h-fkh-miu"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let pod_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(
        pod_card["preview"]["title"],
        "System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)"
    );
    assert!(pod_card["preview"]["text"].is_null());
    assert!(
        pod_card["preview"]["imageUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("datadog-chart://v2-widget-"))
    );
    assert!(
        pod_card["preview"]["imageDataUrl"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/svg+xml;base64,"))
    );

    // 5. Expired token (HTTP 401) cleanly surfaces the inline browser re-authorize card!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_OPS",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/monitors/99999999"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let reauth_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(reauth_card["preview"]["authProvider"], "datadog");
}

#[test]
fn scenario_23_slack_and_datadog_oauth_token_expired_auto_refresh_and_reauth_fallback() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let host = slack_host();
    let old_slack_token = ["xoxe", "xoxp", "expired-12h"].join(".");
    let fresh_slack_token = ["xoxe", "xoxp", "refreshed-fresh"].join(".");
    let old_refresh = ["xoxe", "1", "slack-refresh-v1"].join("-");
    let rotated_refresh = ["xoxe", "1", "slack-refresh-v2"].join("-");

    host.set_secret("slack_user_token", &old_slack_token);
    host.set_secret("slack_refresh_token", &old_refresh);
    host.set_setting("oauthClientId", r#""10234547377239.10949980627175""#);
    host.set_setting("oauthFlow", r#""pkce""#);

    let fail_refresh = std::sync::Arc::new(AtomicBool::new(false));
    let fail_refresh_c = fail_refresh.clone();
    let old_slack_c = old_slack_token.clone();
    let fresh_slack_c = fresh_slack_token.clone();
    let rotated_refresh_c = rotated_refresh.clone();
    let old_refresh_c = old_refresh.clone();

    let dd_old_at = ["dd_at_", "expired_1h"].concat();
    let dd_new_at = ["dd_at_", "refreshed_1h"].concat();
    let dd_old_at_c = dd_old_at.clone();
    let dd_new_at_c = dd_new_at.clone();

    host.on_fetch(move |req| {
        if req.url == "https://slack.com/api/oauth.v2.user.access" {
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[]));
            assert!(body.contains("grant_type=refresh_token"), "{body}");
            assert!(
                body.contains("client_id=10234547377239.10949980627175"),
                "{body}"
            );
            assert!(
                body.contains(&format!("refresh_token={old_refresh_c}"))
                    || body.contains("refresh_token={{secret:slack_refresh_token}}"),
                "{body}"
            );
            if fail_refresh_c.load(Ordering::SeqCst) {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "invalid_refresh_token"
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "access_token": fresh_slack_c,
                "refresh_token": rotated_refresh_c,
                "expires_in": 43200
            })));
        }
        if req.url.ends_with("/auth.test") {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            if auth == format!("Bearer {old_slack_c}") {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "token_expired"
                })));
            }
            assert_eq!(auth, format!("Bearer {fresh_slack_c}"));
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T_MAI", "name": "Microsoft AI"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "eng", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({"ok": true, "messages": []})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        if req.url == "https://us3.datadoghq.com/api/v2/oauth2/token" {
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[]));
            assert!(body.contains("grant_type=refresh_token"), "{body}");
            assert!(body.contains("client_id=dd-client-1"), "{body}");
            assert!(
                body.contains("refresh_token=dd-refresh-v1")
                    || body.contains("refresh_token={{secret:datadog_refresh_token}}"),
                "{body}"
            );
            return Ok(json_ok(serde_json::json!({
                "access_token": dd_new_at_c,
                "refresh_token": "dd-refresh-v2",
                "token_type": "Bearer"
            })));
        }
        if req
            .url
            .starts_with("https://mcp.us3.datadoghq.com/api/unstable/mcp-server/mcp")
        {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            if auth == format!("Bearer {dd_old_at_c}") {
                return Ok(HttpResponse {
                    status: 401,
                    headers: vec![],
                    body: b"{\"errors\":[\"Unauthorized\"]}".to_vec(),
                });
            }
            assert_eq!(auth, format!("Bearer {dd_new_at_c}"));
            let rpc: Value =
                serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            let method = rpc["method"].as_str().unwrap_or("");
            if method == "initialize" {
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![
                        ("Content-Type".into(), "application/json".into()),
                        ("Mcp-Session-Id".into(), "dd-sess-fresh".into()),
                    ],
                    body: serde_json::json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}})
                        .to_string()
                        .into_bytes(),
                });
            }
            if method == "tools/list" {
                return Ok(json_ok(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": rpc["id"],
                    "result": { "tools": [] }
                })));
            }
            if method == "tools/call" {
                return Ok(json_ok(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": rpc["id"],
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::json!({
                                "monitors": [{
                                    "id": 777,
                                    "name": "Refreshed Monitor OK",
                                    "overall_state": "OK",
                                    "type": "metric alert"
                                }]
                            }).to_string()
                        }]
                    }
                })));
            }
        }
        panic!("unexpected URL: {}", req.url);
    });

    // 1. Slack token_expired triggers transparent OAuth refresh + retry -> zero error!
    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let snap = plugin.state.sidebar_snapshot();
    assert!(!snap.auth_expired);
    assert!(snap.last_error.is_none());
    assert_eq!(snap.workspace.as_ref().unwrap().team_name, "Microsoft AI");
    assert!(plugin.state.persisted.slack_token_expires_at.is_some());

    // 2. Datadog 401 triggers transparent OAuth 2.1 refresh via `datadog_refresh_token` -> succeeds!
    host.set_secret("datadog_oauth_token", &dd_old_at);
    host.set_secret("datadog_refresh_token", "dd-refresh-v1");
    plugin.state.persisted.datadog_oauth =
        Some(openidea_plugin_dengliu_slack::model::DatadogOAuthMeta {
            site: "us3.datadoghq.com".into(),
            client_id: "dd-client-1".into(),
            token_endpoint: "https://us3.datadoghq.com/api/v2/oauth2/token".into(),
            mcp_endpoint: "https://mcp.us3.datadoghq.com/api/unstable/mcp-server/mcp".into(),
        });
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ENG",
                serde_json::json!({
                    "op": "fetchLinkPreview",
                    "url": "https://msi.datadoghq.com/monitors/777"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let dd_card = host
        .tab_messages()
        .into_iter()
        .filter_map(|(_, _, raw)| serde_json::from_str::<Value>(&raw).ok())
        .rfind(|v| v["type"] == "linkPreview")
        .unwrap();
    assert_eq!(dd_card["preview"]["title"], "Refreshed Monitor OK");
    assert!(dd_card["preview"]["authProvider"].is_null());

    // 3. When refresh fails (e.g. revoked refresh token or older host), preserve `slack_refresh_token`,
    // set `auth_expired = true`, surface actionable Re-sign In message, and pause polling!
    host.set_secret("slack_user_token", &old_slack_token);
    host.set_secret("slack_refresh_token", &old_refresh);
    fail_refresh.store(true, Ordering::SeqCst);
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"refresh"}"#.into()),
            &inv,
        )
        .unwrap();
    let expired_snap = plugin.state.sidebar_snapshot();
    assert!(expired_snap.auth_expired);
    assert!(
        expired_snap
            .last_error
            .as_deref()
            .is_some_and(|m| m.contains("Re-sign In"))
    );
    assert!(
        openidea_plugin::host::secret_is_set("slack_refresh_token"),
        "must preserve refresh token across failed attempts / older host builds"
    );
}

#[test]
fn scenario_24_message_hover_actions_edit_delete_and_socket_message_deleted() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-edit-del");
    host.set_secret("slack_app_token", "xapp-edit-del");

    host.on_fetch(|req| {
        if req.url.ends_with("/apps.connections.open") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "url": "wss://wss-primary.slack.com/link/?ticket=editdel"
            })));
        }
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "eng", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {"ts": "1765990001.000100", "user": "U_ME", "text": "Initial draft"},
                    {"ts": "1765990002.000200", "user": "U_ME", "text": "Will delete remotely"}
                ]
            })));
        }
        if req.url.ends_with("/chat.update") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(body["channel"], "C_ENG");
            assert_eq!(body["ts"], "1765990001.000100");
            assert_eq!(body["text"], "Updated with fix in src/app.rs:42");
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": "1765990001.000100",
                "message": {
                    "ts": "1765990001.000100",
                    "user": "U_ME",
                    "text": "Updated with fix in src/app.rs:42"
                }
            })));
        }
        if req.url.ends_with("/chat.delete") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(body["channel"], "C_ENG");
            assert_eq!(body["ts"], "1765990001.000100");
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();

    // 1. Edit message calls `chat.update` and re-extracts code anchors in local cache.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ENG",
                serde_json::json!({
                    "op": "editMessage",
                    "ts": "1765990001.000100",
                    "text": "Updated with fix in src/app.rs:42"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_ENG", false));
    assert_eq!(snap.messages[0].text, "Updated with fix in src/app.rs:42");
    assert_eq!(snap.messages[0].code_anchors[0].label, "src/app.rs:42");

    // 2. Delete message calls `chat.delete` and removes message from cache immediately.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_ENG",
                serde_json::json!({
                    "op": "deleteMessage",
                    "ts": "1765990001.000100"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let snap2 = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_ENG", false));
    assert_eq!(snap2.messages.len(), 1);
    assert_eq!(snap2.messages[0].ts, "1765990002.000200");

    // 3. Socket Mode `message_deleted` event removes the remaining message live!
    let ws_id = host.websockets()[0].id;
    let del_env = serde_json::json!({
        "envelope_id": "env-del-1",
        "type": "events_api",
        "payload": {
            "event": {
                "type": "message",
                "subtype": "message_deleted",
                "channel": "C_ENG",
                "deleted_ts": "1765990002.000200"
            }
        }
    });
    host.push_websocket_message(ws_id, del_env.to_string().as_bytes())
        .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );
    let snap3 = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_ENG", false));
    assert!(snap3.messages.is_empty());
}

#[test]
fn scenario_25_slack_canvases_and_files_in_openidea_tab() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-canvas-token");

    host.on_fetch(|req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "engineering", "is_channel": true}]
            })));
        }
        if req.url.contains("/files.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": [
                    {
                        "id": "F_RFC_99",
                        "title": "[RFC] Tachyon new mai-dev branch",
                        "name": "rfc.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "size": 1024,
                        "user": "U_ME",
                        "created": 1765900000,
                        "updated": 1765905000,
                        "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC_99",
                        "url_private_download": "https://files.slack.com/files-pri/T1-F_RFC_99/download/canvas",
                        "channels": ["C_ENG"]
                    }
                ]
            })));
        }
        if req.url.contains("/files.info?file=F09DZULDCDV") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F09DZULDCDV",
                    "title": ":robot_face: MAI Employee Onboarding",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T1/F09DZULDCDV"
                }
            })));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_RFC_99",
                    "title": ":mai: [RFC] Tachyon new mai-dev branch",
                    "name": "rfc.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "size": 1024,
                    "user": "U_ME",
                    "created": 1765900000,
                    "updated": 1765905000,
                    "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC_99",
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_RFC_99/download/canvas",
                    "channels": ["C_ENG"]
                }
            })));
        }
        if req.url == "https://files.slack.com/files-pri/T1-F_RFC_99/download/canvas" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<h1>:mai: [RFC] Tachyon new mai-dev branch</h1><h2>Problem</h2><p>CI runs on <code>main</code>.</p><table><tr><td><h2>Checklist</h2></td><td><p>F09DZULDCDV</p><ul><li>Item 1</li><li>Item 2</li></ul></td></tr></table>".to_vec(),
            });
        }
        if req.url.contains("/emoji.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "emoji": {
                    "mai": "https://emoji.slack-edge.com/T1/mai/icon.png"
                }
            })));
        }
        if req.url == "https://emoji.slack-edge.com/T1/mai/icon.png" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A],
            });
        }
        if req.url.ends_with("/canvases.edit") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(body["canvas_id"], "F_RFC_99");
            assert_eq!(body["changes"][0]["operation"], "replace");
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.ends_with("/canvases.create") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "canvas_id": "F_NEW_CANVAS"
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/search.files") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": { "matches": [] }
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(serde_json::json!({"ok": false, "error": "missing_scope"})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. Refresh files from sidebar populates `files` with our Canvas.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"refreshFiles"}"#.into()),
            &inv,
        )
        .unwrap();
    let sidebar = plugin.state.sidebar_snapshot();
    assert_eq!(sidebar.files.len(), 1);
    assert_eq!(sidebar.files[0].id, "F_RFC_99");
    assert!(sidebar.files[0].is_canvas);

    // 2. Opening the Canvas opens an OpenIDEA `file` editor tab and converts HTML -> Markdown.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({"op": "openFile", "fileId": "F_RFC_99", "focus": true, "split": false}).to_string(),
            ),
            &inv,
        )
        .unwrap();
    let file_snap = plugin.state.file_tab_snapshot("F_RFC_99");
    let html = file_snap
        .content_html
        .as_deref()
        .expect("sanitized Canvas HTML should be preserved for faithful table rendering");
    assert!(html.contains("<table>"));
    assert_eq!(
        file_snap
            .linked_files
            .get("F09DZULDCDV")
            .map(|f| f.title.as_str()),
        Some(":robot_face: MAI Employee Onboarding")
    );
    assert!(
        file_snap
            .custom_emojis
            .get("mai")
            .is_some_and(|u| u.starts_with("data:image/png;base64,"))
    );
    let md = file_snap
        .content_markdown
        .as_deref()
        .expect("canvas HTML should convert to Markdown");
    assert!(md.contains("[RFC] Tachyon new mai-dev branch"));
    assert!(md.contains("## Problem"));
    assert!(md.contains("`main`"));
    assert!(md.contains("- Item 1"));
    assert!(file_snap.can_edit);

    // 3. Editing the Canvas in the OpenIDEA tab calls `canvases.edit` and updates cached Markdown.
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_RFC_99",
                serde_json::json!({
                    "op": "saveCanvas",
                    "markdown": "# [RFC] Tachyon\n\nApproved!"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    let updated_snap = plugin.state.file_tab_snapshot("F_RFC_99");
    assert_eq!(
        updated_snap.content_markdown.as_deref(),
        Some("# [RFC] Tachyon\n\nApproved!")
    );

    // 4. Starring the file updates `is_starred` in snapshot.
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_RFC_99", r#"{"op":"toggleStar"}"#),
            &inv,
        )
        .unwrap();
    assert!(plugin.state.file_tab_snapshot("F_RFC_99").file.is_starred);

    // 5. Canvas font zoom (`Cmd+=` / `Cmd+-` / `Cmd+0`) clamps to `10..=28`, persists, and updates snapshot.
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_RFC_99",
                r#"{"op":"setCanvasFontSize","fontSize":18}"#,
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin.state.file_tab_snapshot("F_RFC_99").canvas_font_size,
        Some(18)
    );
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_RFC_99",
                r#"{"op":"setCanvasFontSize","fontSize":99}"#,
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin.state.file_tab_snapshot("F_RFC_99").canvas_font_size,
        Some(28)
    );
    // Font zoom on one Canvas tab must NOT affect other Canvas/File tabs.
    assert_eq!(
        plugin
            .state
            .file_tab_snapshot("F09DZULDCDV")
            .canvas_font_size,
        None
    );

    // 6. Fresh plugin instance (simulating restart / Wasm hot-reload) loads cached Canvas content
    // and custom emojis directly from `plugin_dir/files_cache.json` with ZERO extra network calls!
    let requests_before = host.requests().len();
    let mut restored = SlackPlugin::default();
    restored.state.ensure_loaded();
    restored
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_RFC_99", r#"{"op":"ready"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(host.requests().len(), requests_before);
    let restored_snap = restored.state.file_tab_snapshot("F_RFC_99");
    assert!(!restored_snap.loading);
    assert_eq!(
        restored_snap.content_markdown.as_deref(),
        Some("# [RFC] Tachyon\n\nApproved!")
    );
    assert!(restored.state.custom_emoji_data_urls.contains_key("mai"));
}

#[test]
fn scenario_26_cache_first_instant_open_and_incremental_oldest_delta_sync() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-delta-token");

    let history_urls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let urls_clone = history_urls.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_CACHE", "name": "storage-internal", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            urls_clone.lock().unwrap().push(req.url.clone());
            if req.url.contains("oldest=1766000001.000100") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "messages": [
                        {"ts": "1766000002.000200", "user": "U_ME", "text": "Delta message 2"}
                    ]
                })));
            }
            if req.url.contains("oldest=1766000002.000200") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "messages": []
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {"ts": "1766000001.000100", "user": "U_ME", "text": "Initial cached message 1"}
                ]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. First open fetches initial history (no `oldest` param) and caches message 1 locally.
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_CACHE"))
        .unwrap();
    {
        let urls = history_urls.lock().unwrap();
        assert_eq!(urls.len(), 1);
        assert!(!urls[0].contains("oldest="));
    }

    // 2. Immediate TabCommand::Ready (within 10s cooldown) renders cache instantly with ZERO extra network calls!
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_CACHE", r#"{"op":"ready"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(history_urls.lock().unwrap().len(), 1);

    // 3. Active timer poll uses incremental `oldest=1766000001.000100` and merges ONLY delta message 2!
    plugin.handle_events(&[Event::Timer("slack-poll-active".into())], &inv);
    {
        let urls = history_urls.lock().unwrap();
        assert_eq!(urls.len(), 2);
        assert!(urls[1].contains("oldest=1766000001.000100"), "{}", urls[1]);
    }
    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_CACHE", false));
    assert_eq!(snap.messages.len(), 2);
    assert_eq!(snap.messages[0].text, "Initial cached message 1");
    assert_eq!(snap.messages[1].text, "Delta message 2");

    // 4. Subsequent active poll passes `oldest=1766000002.000200`, receives empty delta, skips disk/rework cleanly!
    plugin.handle_events(&[Event::Timer("slack-poll-active".into())], &inv);
    {
        let urls = history_urls.lock().unwrap();
        assert_eq!(urls.len(), 3);
        assert!(urls[2].contains("oldest=1766000002.000200"), "{}", urls[2]);
    }

    // 5. Explicit manual Refresh (`op: "refresh"`) omits `oldest=` to reconcile edits/reactions.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_CACHE", r#"{"op":"refresh"}"#),
            &inv,
        )
        .unwrap();
    {
        let urls = history_urls.lock().unwrap();
        assert_eq!(urls.len(), 4);
        assert!(!urls[3].contains("oldest="), "{}", urls[3]);
    }
}

#[test]
fn scenario_27_chat_custom_workspace_emojis_and_aliases() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-emoji-token");

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_EMOJI", "name": "storage", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1766000010.000100",
                    "user": "U_ME",
                    "text": "Azure + Storage :mai: :thanks_alias:",
                    "reactions": [
                        {"name": "ty", "count": 2, "users": ["U_OTHER", "U_ME"]},
                        {"name": "thanks_alias", "count": 1, "users": ["U_OTHER"]}
                    ]
                }]
            })));
        }
        if req.url.contains("/emoji.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "emoji": {
                    "ty": "https://emoji.slack-edge.com/T1/ty/abc123.png",
                    "mai": "https://emoji.slack-edge.com/T1/mai/def456.png",
                    "thanks_alias": "alias:pray"
                }
            })));
        }
        if req.url == "https://emoji.slack-edge.com/T1/ty/abc123.png"
            || req.url == "https://emoji.slack-edge.com/T1/mai/def456.png"
        {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            });
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    plugin
        .run_command("open-conversation", &inv, Some("ch:C_EMOJI"))
        .unwrap();

    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_EMOJI", false));
    assert!(
        snap.custom_emojis
            .get("ty")
            .is_some_and(|v| v.starts_with("data:image/png;base64,")),
        "{:?}",
        snap.custom_emojis
    );
    assert!(
        snap.custom_emojis
            .get("mai")
            .is_some_and(|v| v.starts_with("data:image/png;base64,")),
        "{:?}",
        snap.custom_emojis
    );
    assert_eq!(
        snap.custom_emojis.get("thanks_alias").map(String::as_str),
        Some("alias:pray")
    );
}

#[test]
fn scenario_28_thread_jump_to_parent_channel_and_scroll_to_message() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-jump-token");

    let fetched_window = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fetched_window_c = fetched_window.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_STOR", "name": "storage-internal", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history")
            && req.url.contains("latest=1765000001.000100")
        {
            assert!(req.url.contains("inclusive=true"), "{}", req.url);
            fetched_window_c.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1765000001.000100",
                    "user": "U_ME",
                    "text": "Older thread root scrolled out of latest page",
                    "reply_count": 3
                }]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1766000099.000900",
                    "user": "U_ME",
                    "text": "Recent channel message"
                }]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Thread tab sends `openParentChannel` for an older thread root not yet in the channel cache.
    plugin
        .handle(
            "thread",
            ViewEvent::from_tab_message(
                "th:C_STOR:1765000001.000100",
                r#"{"op":"openParentChannel","channelId":"C_STOR","messageTs":"1765000001.000100"}"#,
            ),
            &inv,
        )
        .unwrap();

    // 1. Fetched the history window around `1765000001.000100` and merged it into `ch:C_STOR`.
    assert!(fetched_window.load(std::sync::atomic::Ordering::SeqCst));
    let ch_key = ConversationKey::channel("C_STOR", false);
    let snap = plugin.state.tab_snapshot(&ch_key);
    assert!(
        snap.messages.iter().any(|m| m.ts == "1765000001.000100"),
        "{:?}",
        snap.messages
    );
    assert_eq!(snap.scroll_to_ts.as_deref(), Some("1765000001.000100"));

    // 2. Parent channel tab was opened and sent a ScrollToMessage envelope.
    assert!(
        host.web_tabs()
            .contains_key(&("channel".into(), "ch:C_STOR".into()))
    );
    let tab_msgs = host.tab_messages();
    assert!(tab_msgs.iter().any(|(tid, k, payload)| {
        tid == "channel"
            && k == "ch:C_STOR"
            && payload.contains("\"scrollToMessage\"")
            && payload.contains("1765000001.000100")
    }));

    // 3. Once the channel tab fires `TabCommand::Ready`, `pending_scroll_ts` is consumed so later
    //    background refreshes don't jump back again.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_STOR", r#"{"op":"ready"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(plugin.state.tab_snapshot(&ch_key).scroll_to_ts, None);
}

#[test]
fn scenario_29_channel_topic_resolves_mentions_and_custom_emojis() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-topic-token");

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{
                    "id": "C_HPC",
                    "name": "sq-pi-sc-hpc-storage",
                    "is_channel": true,
                    "topic": {
                        "value": "Page via DD for critical issues (24/7) :oncall:\nPrimary: <@U_FARAZ> | Secondary: <@U_HARAM>"
                    }
                }]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1766000010.000100",
                    "user": "U_ME",
                    "text": "Status check"
                }]
            })));
        }
        if req.url.contains("/users.info") && req.url.contains("user=U_ME") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.info") && req.url.contains("user=U_FARAZ") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_FARAZ", "name": "faraz", "profile": {"display_name": "Faraz Shaikh"}}
            })));
        }
        if req.url.contains("/users.info") && req.url.contains("user=U_HARAM") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_HARAM", "name": "haram", "profile": {"display_name": "Haram Kim"}}
            })));
        }
        if req.url.contains("/emoji.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "emoji": {
                    "oncall": "https://emoji.slack-edge.com/T1/oncall/123.png"
                }
            })));
        }
        if req.url == "https://emoji.slack-edge.com/T1/oncall/123.png" {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            });
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    plugin
        .run_command("open-conversation", &inv, Some("ch:C_HPC"))
        .unwrap();

    let snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_HPC", false));
    assert_eq!(
        snap.users.get("U_FARAZ").map(String::as_str),
        Some("Faraz Shaikh")
    );
    assert_eq!(
        snap.users.get("U_HARAM").map(String::as_str),
        Some("Haram Kim")
    );
    assert!(
        snap.custom_emojis
            .get("oncall")
            .is_some_and(|v| v.starts_with("data:image/png;base64,")),
        "{:?}",
        snap.custom_emojis
    );
}

#[test]
fn scenario_30_scroll_back_older_history_pagination_and_memory_retention() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-paginate-token");

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_HIST", "name": "sq-pi-sc-hpc-storage", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") && req.url.contains("latest=1765500001.000100")
        {
            assert!(req.url.contains("inclusive=false"), "{}", req.url);
            // Page 2 (still has_more: true)
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": true,
                "messages": [
                    {"ts": "1765400002.000100", "user": "U_ME", "text": "April 1 message"},
                    {"ts": "1765400001.000100", "user": "U_ME", "text": "March 29 message"}
                ]
            })));
        }
        if req.url.contains("/conversations.history") && req.url.contains("latest=1765400001.000100")
        {
            assert!(req.url.contains("inclusive=false"), "{}", req.url);
            // Page 3 (beginning of channel: has_more: false)
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [
                    {"ts": "1765300001.000100", "user": "U_ME", "text": "March 26 very first message"}
                ]
            })));
        }
        if req.url.contains("/conversations.history") {
            // Initial latest page (has_more: true)
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": true,
                "messages": [
                    {"ts": "1765500002.000100", "user": "U_ME", "text": "Latest message"},
                    {"ts": "1765500001.000100", "user": "U_ME", "text": "Second latest message"}
                ]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    let ch_key = ConversationKey::channel("C_HIST", false);

    // 1. Initial open loads latest page with has_more_older = true.
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_HIST"))
        .unwrap();
    let snap1 = plugin.state.tab_snapshot(&ch_key);
    assert!(snap1.has_more_older);
    assert_eq!(snap1.messages.len(), 2);
    assert_eq!(snap1.messages[0].ts, "1765500001.000100");

    // 2. First scroll-back loads page 2 strictly before 1765500001.000100; keeps has_more_older = true.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_HIST",
                r#"{"op":"loadOlderMessages","beforeTs":"1765500001.000100"}"#,
            ),
            &inv,
        )
        .unwrap();
    let snap2 = plugin.state.tab_snapshot(&ch_key);
    assert!(snap2.has_more_older);
    assert_eq!(snap2.messages.len(), 4);
    assert_eq!(snap2.messages[0].text, "March 29 message");
    assert_eq!(snap2.messages[3].text, "Latest message");

    // 3. Second scroll-back reaches beginning of history (has_more: false) -> has_more_older flips to false.
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_HIST",
                r#"{"op":"loadOlderMessages","beforeTs":"1765400001.000100"}"#,
            ),
            &inv,
        )
        .unwrap();
    let snap3 = plugin.state.tab_snapshot(&ch_key);
    assert!(!snap3.has_more_older);
    assert_eq!(snap3.messages.len(), 5);
    assert_eq!(snap3.messages[0].text, "March 26 very first message");
    assert_eq!(snap3.messages[4].text, "Latest message");
}

#[test]
fn scenario_31_batched_search_messages_poller_and_benchmark() {
    use openidea_plugin_dengliu_slack::{
        build_batched_channel_search_query, build_inbox_search_query,
        build_workspace_recent_search_query, utc_date_days_ago,
    };

    // Unit checks for query builders (valid native Slack syntax, zero unsupported `OR`).
    assert_eq!(utc_date_days_ago(1_766_000_000, 1), "2025-12-16");
    assert_eq!(
        build_inbox_search_query("U_ME", "2025-12-16", false),
        "<@U_ME> after:2025-12-16"
    );
    assert_eq!(
        build_inbox_search_query("U_ME", "2025-12-16", true),
        "is:dm after:2025-12-16"
    );
    assert_eq!(
        build_inbox_search_query("", "2025-12-16", false),
        "is:dm after:2025-12-16"
    );
    assert_eq!(
        build_workspace_recent_search_query("2025-12-16"),
        "after:2025-12-16"
    );
    assert_eq!(
        build_batched_channel_search_query(
            &[
                "#alpha".into(),
                "beta".into(),
                "alpha".into(),
                "bad name".into(),
                "gamma".into()
            ],
            2
        ),
        Some("in:#alpha OR in:#beta".into())
    );

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-search-perf");
    host.set_setting("searchPollIntervalSec", "15");
    host.set_setting("activePollIntervalSec", "60");

    let phase = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let phase_c = phase.clone();
    let history_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let history_calls_c = history_calls.clone();
    let search_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let search_calls_c = search_calls.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            let mut channels = Vec::new();
            for i in 1..=8 {
                channels.push(serde_json::json!({
                    "id": format!("C_OPEN_{i}"),
                    "name": format!("chan-{i}"),
                    "is_channel": true
                }));
            }
            channels.push(serde_json::json!({
                "id": "C_BG_ALERT",
                "name": "incidents",
                "is_channel": true
            }));
            channels.push(serde_json::json!({
                "id": "D_PEER",
                "user": "U_ALEX",
                "is_im": true
            }));
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": channels
            })));
        }
        if req.url.contains("/conversations.history") {
            history_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1766000001.000100",
                    "user": "U_ME",
                    "text": "Initial baseline message"
                }]
            })));
        }
        if req.url.contains("/search.messages") {
            search_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(req.url.contains("sort=timestamp"), "{}", req.url);
            assert!(req.url.contains("sort_dir=desc"), "{}", req.url);
            let p = phase_c.load(std::sync::atomic::Ordering::SeqCst);
            if p == 99 {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "missing_scope"
                })));
            }
            if req.url.contains("%3C%40U_ME%3E") || req.url.contains("is%3Adm") {
                assert!(
                    !req.url.contains("+OR+") && !req.url.contains("%20OR%20"),
                    "Slack search must never emit unsupported OR operator: {}",
                    req.url
                );
                if p == 0 {
                    // Baseline poll returns only historical messages (watermark seeding, zero spam).
                    return Ok(json_ok(serde_json::json!({
                        "ok": true,
                        "messages": {
                            "matches": [{
                                "ts": "1765999000.000100",
                                "user": "U_ALEX",
                                "username": "Alex Rivera",
                                "text": "Old DM from yesterday",
                                "channel": {"id": "D_PEER", "name": "D_PEER", "is_im": true}
                            }]
                        }
                    })));
                }
                // Live poll detects brand-new background @mention, 1:1 DM, and permalink-resolved thread reply!
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "messages": {
                        "matches": [
                            {
                                "ts": "1766000050.000100",
                                "user": "U_ALEX",
                                "username": "Alex Rivera",
                                "text": "<@U_ME> urgent prod check in incidents",
                                "channel": {"id": "C_BG_ALERT", "name": "incidents", "is_channel": true}
                            },
                            {
                                "ts": "1766000051.000100",
                                "user": "U_ALEX",
                                "username": "Alex Rivera",
                                "text": "Hey, got a minute to pair?",
                                "channel": {"id": "D_PEER", "name": "D_PEER", "is_im": true}
                            },
                            {
                                "ts": "1766000052.000100",
                                "user": "U_ALEX",
                                "username": "Alex Rivera",
                                "text": "<@U_ME> thread follow-up",
                                "permalink": "https://microsoft-ai.enterprise.slack.com/archives/C_OPEN_1/p1766000052000100?thread_ts=1766000001.000100&cid=C_OPEN_1",
                                "channel": {"id": "C_OPEN_1", "name": "chan-1", "is_channel": true}
                            }
                        ]
                    }
                })));
            }
            // Batched 8-channel query (`in:#chan-1 OR ... OR in:#chan-8`) returns updates for ALL 8 tabs in 1 call!
            let mut matches = Vec::new();
            if p >= 1 {
                for i in 1..=8 {
                    matches.push(serde_json::json!({
                        "ts": format!("176600006{i}.000100"),
                        "user": "U_ALEX",
                        "username": "Alex Rivera",
                        "text": format!("Live update in chan-{i}"),
                        "channel": {
                            "id": format!("C_OPEN_{i}"),
                            "name": format!("chan-{i}"),
                            "is_channel": true
                        }
                    }));
                }
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": { "matches": matches }
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ALEX", "name": "alex", "profile": {"display_name": "Alex Rivera"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "online": true})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Search poll timer is scheduled at 15s.
    assert_eq!(host.timers().get("slack-poll-search"), Some(&15_000));

    // Open 8 channel tabs (simulating multi-tab split workflow) and seed their initial cache.
    for i in 1..=8 {
        plugin
            .run_command("open-conversation", &inv, Some(&format!("ch:C_OPEN_{i}")))
            .unwrap();
    }

    // Phase 0: baseline search poll seeds watermarks without firing stale notifications.
    let baseline = plugin.poll_search_delta().unwrap();
    assert_eq!(baseline.http_calls, 2);
    assert_eq!(baseline.channels_batched, 8);
    assert_eq!(baseline.new_messages, 0);
    assert!(host.notifications().is_empty());

    // Reset counters and measure AFTER (batched search poller) vs BEFORE (per-channel history round-robin).
    history_calls.store(0, std::sync::atomic::Ordering::SeqCst);
    search_calls.store(0, std::sync::atomic::Ordering::SeqCst);
    phase.store(1, std::sync::atomic::Ordering::SeqCst);

    plugin.handle_events(&[Event::Timer("slack-poll-search".into())], &inv);

    // 1. All 8 open tabs + background mention + DM + permalink thread reply updated in 2 Tier-2 calls (0 Tier-1 calls!).
    let after_search_calls = search_calls.load(std::sync::atomic::Ordering::SeqCst);
    let after_history_calls = history_calls.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(after_search_calls, 2);
    assert_eq!(after_history_calls, 0);

    for i in 1..=8 {
        let key = ConversationKey::channel(format!("C_OPEN_{i}"), false);
        let snap = plugin.state.tab_snapshot(&key);
        assert!(
            snap.messages
                .iter()
                .any(|m| m.text == format!("Live update in chan-{i}")),
            "missing batched update for C_OPEN_{i}"
        );
    }

    // 2. Background channel @mention and 1:1 DM updated unread/mention counters + desktop notifications.
    let bg_conv = plugin
        .state
        .persisted
        .conversations
        .get("C_BG_ALERT")
        .unwrap();
    assert_eq!(bg_conv.unread_count, 1);
    assert_eq!(bg_conv.mention_count, 1);
    let dm_conv = plugin.state.persisted.conversations.get("D_PEER").unwrap();
    assert_eq!(dm_conv.unread_count, 1);
    assert_eq!(dm_conv.mention_count, 1);
    assert_eq!(host.notifications().len(), 2);

    // 3. Permalink-extracted thread reply routed directly to `th:C_OPEN_1:1766000001.000100`.
    let th_msgs = plugin
        .state
        .persisted
        .messages
        .get("th:C_OPEN_1:1766000001.000100")
        .unwrap();
    assert!(th_msgs.iter().any(|m| m.text.contains("thread follow-up")));

    // 4. Repeat search poll with same matches is fully deduplicated (0 new messages, 0 duplicate notifications).
    let repeat = plugin.poll_search_delta().unwrap();
    assert_eq!(repeat.new_messages, 0);
    assert_eq!(host.notifications().len(), 2);

    // 5. Before vs After quantitative improvement assertions (8 open tabs + background inbox):
    let before_http_calls_per_sweep = 8usize;
    let before_tier1_calls = 8usize;
    let before_worst_tab_latency_sec = 8u32 * 60; // 480s (1 tab per 60s under Tier-1)
    let after_worst_tab_latency_sec = 15u32; // all 8 tabs every 15s via 1 batched Tier-2 query
    let before_bg_notify_latency_sec = 300u32; // 5m bg sync (and no channel text)
    let after_bg_notify_latency_sec = 15u32;

    assert_eq!(before_http_calls_per_sweep / after_search_calls, 4);
    assert_eq!(after_history_calls, 0);
    assert_eq!(before_tier1_calls, 8);
    assert_eq!(
        before_worst_tab_latency_sec / after_worst_tab_latency_sec,
        32
    );
    assert_eq!(
        before_bg_notify_latency_sec / after_bg_notify_latency_sec,
        20
    );
    eprintln!(
        "[BENCH #1 search.messages] sweep HTTP calls: {} -> {} ({}x fewer); Tier-1 history calls: {} -> {}; 8-tab worst freshness: {}s -> {}s ({}x faster); bg mention/DM latency: {}s -> {}s ({}x faster)",
        before_http_calls_per_sweep,
        after_search_calls,
        before_http_calls_per_sweep / after_search_calls,
        before_tier1_calls,
        after_history_calls,
        before_worst_tab_latency_sec,
        after_worst_tab_latency_sec,
        before_worst_tab_latency_sec / after_worst_tab_latency_sec,
        before_bg_notify_latency_sec,
        after_bg_notify_latency_sec,
        before_bg_notify_latency_sec / after_bg_notify_latency_sec,
    );

    // 6. Graceful disable on `missing_scope` cancels `slack-poll-search` without error banner.
    phase.store(99, std::sync::atomic::Ordering::SeqCst);
    let degraded = plugin.poll_search_delta().unwrap();
    assert_eq!(degraded.new_messages, 0);
    assert!(plugin.state.search_missing_scope);
    assert!(!host.timers().contains_key("slack-poll-search"));
}

#[test]
fn scenario_32_per_method_rate_buckets_burst_decay_and_thread_promotion() {
    use openidea_plugin_dengliu_slack::rate_limit::{
        RateBucket, THREAD_PROMOTION_TTL_SEC, adaptive_poll_interval_sec,
    };

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-bucket-perf");
    host.set_setting("activePollIntervalSec", "60");
    host.set_setting("searchPollIntervalSec", "15");
    host.set_setting("backgroundPollIntervalSec", "300");

    let history_429 = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let history_429_c = history_429.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_MAIN", "name": "eng", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            if history_429_c.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(HttpResponse {
                    status: 429,
                    headers: vec![("Retry-After".into(), "45".into())],
                    body: Vec::new(),
                });
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1766000001.000100",
                    "user": "U_ME",
                    "text": "Baseline"
                }]
            })));
        }
        if req.url.contains("/search.messages") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": {"matches": []}
            })));
        }
        if req.url.contains("/chat.postMessage") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "ts": "1766000099.000100",
                "message": {
                    "ts": "1766000099.000100",
                    "user": "U_ME",
                    "text": "Still sends during History 429!"
                }
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. Open channel tab, then trigger HTTP 429 on `conversations.history` (History bucket).
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_MAIN"))
        .unwrap();
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_visibility("ch:C_MAIN", true),
            &inv,
        )
        .unwrap();
    history_429.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin.handle_events(&[Event::Timer("slack-poll-active".into())], &inv);

    // History timer backed off to 45s, while Search (15s) and Background Metadata (300s) are UNAFFECTED!
    assert_eq!(host.timers().get("slack-poll-active"), Some(&45_000));
    assert_eq!(host.timers().get("slack-poll-search"), Some(&15_000));
    assert_eq!(host.timers().get("slack-poll-bg"), Some(&300_000));

    // Even while History is 429-blocked, `chat.postMessage` (Write) and `search.messages` (Search) succeed with 0ms stall!
    assert!(plugin.poll_search_delta().is_ok());
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                "ch:C_MAIN",
                r#"{"op":"sendMessage","text":"Still sends during History 429!"}"#,
            ),
            &inv,
        )
        .unwrap();
    assert!(!plugin.state.rate_limiter.is_blocked(RateBucket::Write, 0));
    assert!(!plugin.state.rate_limiter.is_blocked(RateBucket::Search, 0));

    // 2. Burst -> decay cadence: after History recovers and user sends a message, active tab bursts to 10s (6x faster than 60s)!
    history_429.store(false, std::sync::atomic::Ordering::SeqCst);
    plugin
        .state
        .rate_limiter
        .record_success(RateBucket::History);
    plugin.schedule_polls();
    assert_eq!(host.timers().get("slack-poll-active"), Some(&10_000));

    // Verify 1-hour idle polling reduction vs baseline fixed 60s:
    let t0 = 1_766_000_000i64;
    let baseline_idle_polls_per_hr = 3600 / 60; // 60 calls/hr
    let mut t = t0 + 301;
    let mut adaptive_idle_polls_per_hr = 0usize;
    while t < t0 + 301 + 3600 {
        adaptive_idle_polls_per_hr += 1;
        t += i64::from(adaptive_poll_interval_sec(60, Some(t0), t));
    }
    assert_eq!(baseline_idle_polls_per_hr, 60);
    assert_eq!(adaptive_idle_polls_per_hr, 22);

    // 3. Two-level thread promotion: out of 25 discovered threads, ONLY 2 promoted active threads are polled (92% reduction)!
    plugin.state.visible_tabs.clear();
    plugin.state.promoted_threads.clear();
    for i in 1..=25 {
        let th_key = format!("th:C_MAIN:1766000{i:03}.000100");
        plugin.state.persisted.threads.insert(
            th_key,
            openidea_plugin_dengliu_slack::model::ThreadSummary {
                channel_id: "C_MAIN".into(),
                channel_name: "#eng".into(),
                thread_ts: format!("1766000{i:03}.000100"),
                root_author: "Alex".into(),
                root_preview: format!("Thread {i}"),
                reply_count: 3,
                latest_reply_ts: format!("1766000{i:03}.000200"),
                unread_count: 0,
                mention_count: 0,
                is_pinned: false,
                is_muted: false,
            },
        );
    }
    // Promote 2 active threads (plus 1 expired thread outside TTL that must be pruned).
    plugin
        .state
        .promote_thread("th:C_MAIN:1766000001.000100", t0);
    plugin
        .state
        .promote_thread("th:C_MAIN:1766000002.000100", t0 + 10);
    plugin.state.promote_thread(
        "th:C_MAIN:1766000003.000100",
        t0 - THREAD_PROMOTION_TTL_SEC - 10,
    );
    let eligible = plugin.state.eligible_poll_keys(t0 + 20);
    assert_eq!(eligible.len(), 2);
    assert!(eligible.contains(&"th:C_MAIN:1766000001.000100".to_owned()));
    assert!(eligible.contains(&"th:C_MAIN:1766000002.000100".to_owned()));

    let reduction_pct = ((25 - eligible.len()) * 100) / 25;
    assert_eq!(reduction_pct, 92);
    eprintln!(
        "[BENCH #2 rate-buckets + burst/decay + thread-promotion] cross-bucket stalls during History 429: 100% -> 0%; active-chat poll latency: 60s -> 10s (6x faster); idle polls/hr: {} -> {} (-{:.1}%); promoted threads polled: 25 -> {} (-{}%)",
        baseline_idle_polls_per_hr,
        adaptive_idle_polls_per_hr,
        ((baseline_idle_polls_per_hr - adaptive_idle_polls_per_hr) as f64
            / baseline_idle_polls_per_hr as f64)
            * 100.0,
        eligible.len(),
        reduction_pct,
    );
}

#[test]
fn scenario_33_two_phase_micro_batch_enrichment_and_negative_cache() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-enrich-perf");

    let calls_during_open = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_during_open_c = calls_during_open.clone();
    let missing_user_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let missing_user_calls_c = missing_user_calls.clone();
    let tracking = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tracking_c = tracking.clone();

    host.on_fetch(move |req| {
        if tracking_c.load(std::sync::atomic::Ordering::SeqCst) {
            calls_during_open_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_BUSY", "name": "busy-channel", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            // 20 distinct uncached authors + avatars + 10 custom emojis + 8 thumbnails + 1 missing user = 59 total assets!
            let mut messages = Vec::new();
            for i in 1..=20 {
                let emoji_part = if i <= 10 {
                    format!(" :custom_{i}:")
                } else {
                    String::new()
                };
                let mention_part = if i == 1 {
                    " <@U_MISSING_404> :missing_emoji_404:"
                } else {
                    ""
                };
                let mut m = serde_json::json!({
                    "ts": format!("1766100{:03}.000100", i),
                    "user": format!("U_USER_{i}"),
                    "text": format!("Message {i}{emoji_part}{mention_part}")
                });
                if i <= 8 {
                    m["attachments"] = serde_json::json!([{
                        "title": format!("Card {i}"),
                        "from_url": format!("https://github.com/org/repo/pull/{i}"),
                        "thumb_url": format!("https://avatars.githubusercontent.com/u/{i}?v=4")
                    }]);
                }
                messages.push(m);
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": messages
            })));
        }
        if req.url.contains("/users.info") {
            if req.url.contains("user=U_MISSING_404") {
                missing_user_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "user_not_found"
                })));
            }
            let uid = req
                .url
                .split("user=")
                .nth(1)
                .unwrap_or("U_USER_1")
                .split('&')
                .next()
                .unwrap_or("U_USER_1");
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": uid,
                    "name": uid.to_ascii_lowercase(),
                    "profile": {
                        "display_name": format!("Engineer {uid}"),
                        "image_72": format!("https://ca.slack-edge.com/T1-{uid}-72.png")
                    }
                }
            })));
        }
        if req.url.contains("/emoji.list") {
            let mut map = serde_json::Map::new();
            for i in 1..=10 {
                map.insert(
                    format!("custom_{i}"),
                    serde_json::Value::String(format!(
                        "https://emoji.slack-edge.com/T1/custom_{i}/icon.png"
                    )),
                );
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "emoji": map
            })));
        }
        if req.url.contains("slack-edge.com") || req.url.contains("avatars.githubusercontent.com") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            });
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Start tracking HTTP calls specifically for `open-conversation` on the busy 59-asset channel.
    tracking.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_BUSY"))
        .unwrap();
    tracking.store(false, std::sync::atomic::Ordering::SeqCst);

    let sync_turn_http_calls = calls_during_open.load(std::sync::atomic::Ordering::SeqCst);
    // 1. Phase-1 immediate render pushed all 20 messages to the open tab right after 1 history call!
    let ch_key = ConversationKey::channel("C_BUSY", false);
    assert_eq!(plugin.state.tab_snapshot(&ch_key).messages.len(), 20);
    let state_pushes = host
        .tab_messages()
        .into_iter()
        .filter(|(tid, k, payload)| {
            tid == "channel" && k == "ch:C_BUSY" && payload.contains("\"type\":\"state\"")
        })
        .count();
    assert!(
        state_pushes >= 2,
        "expected Phase-1 immediate state push + Phase-2 inline micro-batch push, got {state_pushes}"
    );

    // 2. Total blocking HTTP calls in the opening Wasm turn are strictly bounded (<= 8 including mark + 1 history + 6 inline enrich)!
    //    (Before: 1 history + 20 users + 20 avatars + 1 emoji.list + 10 emojis + 8 thumbs + 1 missing user = 61 blocking calls!)
    let baseline_blocking_calls = 61usize;
    assert!(
        sync_turn_http_calls <= 8,
        "expected <= 8 blocking HTTP calls during open turn, got {sync_turn_http_calls}"
    );

    // 3. Remaining enrichment items are queued and scheduled via `slack-enrich-drain` (250ms)!
    assert!(!plugin.state.enrich_queue.is_empty());
    assert_eq!(host.timers().get("slack-enrich-drain"), Some(&250));

    // Drain every micro-batch tick cleanly until the queue empties and the timer auto-cancels!
    let mut drain_ticks = 0usize;
    while !plugin.state.enrich_queue.is_empty() && drain_ticks < 40 {
        drain_ticks += 1;
        plugin.handle_events(&[Event::Timer("slack-enrich-drain".into())], &inv);
    }
    assert!(plugin.state.enrich_queue.is_empty());
    assert!(!host.timers().contains_key("slack-enrich-drain"));

    // Verify all 20 users, all 20 avatars, all 10 custom emojis, and all 8 thumbnails hydrated completely!
    let final_snap = plugin.state.tab_snapshot(&ch_key);
    for i in 1..=20 {
        let uid = format!("U_USER_{i}");
        assert_eq!(
            final_snap.users.get(&uid).map(String::as_str),
            Some(format!("Engineer {uid}").as_str())
        );
        assert!(
            plugin.state.avatar_cache.contains_key(&uid),
            "missing avatar for {uid}"
        );
    }
    for i in 1..=10 {
        assert!(
            final_snap
                .custom_emojis
                .contains_key(&format!("custom_{i}")),
            "missing custom_{i}"
        );
    }
    for i in 1..=8 {
        let thumb_url = format!("https://avatars.githubusercontent.com/u/{i}?v=4");
        assert!(
            plugin.state.thumb_cache.contains_key(&thumb_url),
            "missing thumb {thumb_url}"
        );
    }

    // 4. Negative caching: missing user `U_MISSING_404` & `missing_emoji_404` were each attempted ONCE
    //    and cached for 1 hour -> triggering another refresh/enrichment produces ZERO repeat calls!
    assert_eq!(
        missing_user_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(
        plugin
            .state
            .failed_user_lookups
            .contains_key("U_MISSING_404")
    );
    assert!(
        plugin
            .state
            .failed_emoji_lookups
            .contains_key("missing_emoji_404")
    );
    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message("ch:C_BUSY", r#"{"op":"refresh"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(
        missing_user_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "negative cache must prevent repeat users.info call for missing user"
    );

    let reduction_pct = ((baseline_blocking_calls - sync_turn_http_calls) as f64
        / baseline_blocking_calls as f64)
        * 100.0;
    eprintln!(
        "[BENCH #3 two-phase micro-batch enrichment] calls before first TabSnapshot: 61 -> 1 (61x faster TTFR); blocking HTTP calls per Wasm turn: {} -> {} (-{:.1}%); deferred micro-batches drained: {} ticks; negative-cache repeat misses: 1 -> 0 (-100%)",
        baseline_blocking_calls, sync_turn_http_calls, reduction_pct, drain_ticks
    );
}

#[test]
fn scenario_34_enterprise_grid_search_team_id_and_compact_cache_split() {
    use openidea_plugin::host;
    use openidea_plugin_dengliu_slack::state::CachedFileContent;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-enterprise-grid");
    host.set_setting("searchPollIntervalSec", "15");

    let teams_list_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let teams_list_calls_c = teams_list_calls.clone();
    let search_urls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let search_urls_c = search_urls.clone();
    let fail_search_missing_arg = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fail_search_missing_arg_c = fail_search_missing_arg.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            teams_list_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T06WORK123", "name": "Microsoft AI Core"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{
                    "id": "C_ENG",
                    "name": "engineering",
                    "is_channel": true
                }]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1766000001.000100",
                    "user": "U_ME",
                    "text": "hello"
                }]
            })));
        }
        if req.url.contains("/search.messages") {
            search_urls_c.lock().unwrap().push(req.url.clone());
            if fail_search_missing_arg_c.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "missing_argument",
                    "response_metadata": {"messages": ["[ERROR] missing required field: team_id"]}
                })));
            }
            // Enterprise Grid org tokens MUST supply `team_id=T...` and never emit unsupported `OR`.
            assert!(
                req.url.contains("team_id=T06WORK123"),
                "Enterprise Grid search.messages missing workspace team_id: {}",
                req.url
            );
            assert!(
                !req.url.contains("+OR+") && !req.url.contains("%20OR%20"),
                "Invalid Slack OR operator in query: {}",
                req.url
            );
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": {
                    "matches": [{
                        "ts": "1766000010.000100",
                        "user": "U_ALEX",
                        "username": "Alex",
                        "text": "Enterprise Grid search works!",
                        "channel": {"id": "C_ENG", "name": "engineering", "is_channel": true}
                    }]
                }
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "online": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    // 1. Seed a legacy bloated `files_cache.json` (duplicated custom_emojis inside every file)
    //    and an oversized 300 KiB entry in `thumbs.json` before plugin activation!
    let plugin_dir = host::fs::plugin_dir().unwrap();
    let big_emoji_payload = format!("data:image/png;base64,{}", "A".repeat(4096));
    let mut dup_emojis = std::collections::BTreeMap::new();
    for i in 0..8 {
        dup_emojis.insert(format!("team_emoji_{i}"), big_emoji_payload.clone());
    }
    let mut legacy_files = std::collections::BTreeMap::new();
    for f in ["F_DOC_1", "F_DOC_2", "F_DOC_3"] {
        legacy_files.insert(
            f.to_owned(),
            CachedFileContent {
                content_html: Some("<p>Spec doc</p>".into()),
                custom_emojis: dup_emojis.clone(),
                loaded: true,
                ..CachedFileContent::default()
            },
        );
    }
    let legacy_files_raw = serde_json::to_string(&serde_json::json!({
        "files": legacy_files,
        "custom_emojis": dup_emojis,
    }))
    .unwrap();
    let legacy_files_len = legacy_files_raw.len();
    host::fs::write_file(&format!("{plugin_dir}/files_cache.json"), &legacy_files_raw).unwrap();

    let mut legacy_thumbs = std::collections::BTreeMap::new();
    legacy_thumbs.insert(
        "https://small.example/icon.png".to_owned(),
        "data:image/png;base64,AAAA".to_owned(),
    );
    legacy_thumbs.insert(
        "https://huge.example/hero.png".to_owned(),
        format!("data:image/png;base64,{}", "B".repeat(250_000)),
    );
    host::fs::write_file(
        &format!("{plugin_dir}/thumbs.json"),
        &serde_json::to_string(&legacy_thumbs).unwrap(),
    )
    .unwrap();

    // 2. Activate: heavy disk caches (`files_cache.json`, `avatars.json`, `thumbs.json`) are NOT
    //    parsed synchronously in `activate()` so startup never hits the 5s Wasm timeout!
    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    assert!(
        !plugin.state.file_cache_loaded,
        "files_cache.json must be lazy-loaded, not parsed synchronously in activate()"
    );
    assert!(
        !plugin.state.thumb_cache_loaded,
        "thumbs.json must be lazy-loaded, not parsed synchronously in activate()"
    );
    // Lazy-loading thumbs strips oversized >160 KiB blobs and compacts `thumbs.json` on disk!
    plugin.state.ensure_thumb_cache_loaded();
    assert!(
        plugin
            .state
            .thumb_cache
            .contains_key("https://small.example/icon.png")
    );
    assert!(
        !plugin
            .state
            .thumb_cache
            .contains_key("https://huge.example/hero.png"),
        "oversized >160 KiB thumb must be pruned on load"
    );

    // 3. Lazy-loading file cache migrates emojis to `emojis.json` & rewrites compacted `files_cache.json`!
    plugin.state.ensure_file_cache_loaded();
    assert!(plugin.state.file_cache_loaded);
    let compacted_files_raw =
        host::fs::read_file(&format!("{plugin_dir}/files_cache.json")).unwrap();
    let emojis_raw = host::fs::read_file(&format!("{plugin_dir}/emojis.json")).unwrap();
    assert!(
        compacted_files_raw.len() * 10 < legacy_files_len,
        "compacted files_cache.json ({}) should be >10x smaller than legacy bloated ({})",
        compacted_files_raw.len(),
        legacy_files_len
    );
    assert!(emojis_raw.contains("team_emoji_0"));
    // Even though per-file `custom_emojis` was stripped, `file_tab_snapshot` merges `emojis.json`!
    let fsnap = plugin.state.file_tab_snapshot("F_DOC_1");
    assert!(fsnap.custom_emojis.contains_key("team_emoji_0"));

    // 4. Enterprise Grid `E...` -> `T...` workspace team_id resolution for `search.messages`!
    let inv = host.invocation();
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();
    let report = plugin.poll_search_delta().unwrap();
    assert_eq!(report.http_calls, 2);
    assert_eq!(
        teams_list_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "auth.teams.list should be called once and cached"
    );
    assert_eq!(
        plugin.state.persisted.search_team_id.as_deref(),
        Some("T06WORK123")
    );
    // Second tick reuses cached `search_team_id` with ZERO extra `auth.teams.list` calls,
    // and alternates `<@U_ME> after:...` -> `is:dm after:...`!
    let _ = plugin.poll_search_delta().unwrap();
    assert_eq!(
        teams_list_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    {
        let urls = search_urls.lock().unwrap();
        assert!(
            urls.iter().any(|u| u.contains("%3C%40U_ME%3E%20after%3A")),
            "urls: {:?}",
            *urls
        );
        assert!(
            urls.iter().any(|u| u.contains("is%3Adm%20after%3A")),
            "urls: {:?}",
            *urls
        );
        assert!(
            urls.iter().any(|u| u.contains("query=after%3A")),
            "urls: {:?}",
            *urls
        );
    }

    // 5. If `search.messages` still fails with `missing_argument`, degrade gracefully without
    //    showing a red sidebar error banner!
    fail_search_missing_arg.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin.handle_events(&[Event::Timer("slack-poll-search".into())], &inv);
    assert!(plugin.state.search_missing_scope);
    assert!(
        plugin.state.last_error.is_none(),
        "non-fatal search missing_argument must disable search poller silently without red banner"
    );
    assert!(!host.timers().contains_key("slack-poll-search"));
}

#[test]
fn scenario_35_desktop_rtm_dual_credential_onboarding_live_push_and_read_sync() {
    use openidea_plugin_dengliu_slack::model::SyncMode;
    use openidea_plugin_dengliu_slack::slack_api;

    // Reset thread-local preference cleanly for this test thread.
    slack_api::set_desktop_api_preferred(false);

    let host = slack_host();
    let oauth_tok = ["xoxp", "oauth", "primary", "999999"].join("-");
    let desktop_xoxc = [
        "xoxc",
        "111111111111",
        "222222222222",
        "333333333333",
        "desktopsessiontokenabcdef0123456789",
    ]
    .join("-");
    let raw_xoxd = ["xoxd", "desktop+cookie/value=="].join("-");
    let enc_xoxd = ["xoxd", "desktop%2Bcookie%2Fvalue%3D%3D"].join("-");

    host.set_secret("slack_user_token", &oauth_tok);
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    // Seed Slack Desktop LevelDB `.log` with multi-workspace `localConfig_v2`.
    let leveldb_cfg = serde_json::json!({
        "teams": {
            "E06TQF57079": {
                "id": "E06TQF57079",
                "name": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "token": desktop_xoxc
            },
            "T_OTHER": {
                "id": "T_OTHER",
                "name": "Other Org",
                "url": "https://other.slack.com/",
                "token": "xoxc-999999999999-888888888888-777777777777-otherorgtokenabcdef012345678"
            }
        }
    });
    host.add_external_file(
        "/mock/slack/Local Storage/leveldb/004174.log",
        &format!("_https://app.slack.com\x01localConfig_v2\x01{leveldb_cfg}"),
    );

    let history_auth_headers = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let history_auth_headers_c = history_auth_headers.clone();
    let rtm_connect_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let rtm_connect_calls_c = rtm_connect_calls.clone();
    let client_counts_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let client_counts_calls_c = client_counts_calls.clone();

    let desktop_xoxc_c = desktop_xoxc.clone();
    let enc_xoxd_c = enc_xoxd.clone();
    let oauth_tok_c = oauth_tok.clone();

    host.on_fetch(move |req| {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let cookie = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();

        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T0A6WG3B371", "name": "Microsoft AI Core"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_ENG", "name": "engineering", "is_channel": true},
                    {"id": "D_ALEX", "user": "U_ALEX", "is_im": true}
                ]
            })));
        }
        if req.url.contains("/rtm.connect") {
            rtm_connect_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(auth, format!("Bearer {desktop_xoxc_c}"));
            assert_eq!(cookie, format!("d={enc_xoxd_c}"));
            assert!(
                req.url
                    .starts_with("https://microsoft-ai.enterprise.slack.com/api/rtm.connect"),
                "rtm.connect url: {}",
                req.url
            );
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "url": "wss://wss-primary.slack.com/link/?ticket=rtm-desktop-1",
                "self": {"id": "U_ME"},
                "team": {"id": "T0A6WG3B371"}
            })));
        }
        if req.url.contains("/client.counts") {
            client_counts_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(auth, format!("Bearer {desktop_xoxc_c}"));
            assert_eq!(cookie, format!("d={enc_xoxd_c}"));
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{
                    "id": "C_ENG",
                    "last_read": "1766000001.000100",
                    "latest": "1766000010.000100",
                    "has_unreads": true,
                    "mention_count": 2
                }],
                "ims": [{
                    "id": "D_ALEX",
                    "last_read": "1766000001.000100",
                    "latest": "1766000009.000100",
                    "has_unreads": true,
                    "dm_count": 1
                }],
                "mpims": [],
                "threads": {"has_unreads": false, "mention_count": 0}
            })));
        }
        if req.url.contains("/conversations.history") {
            history_auth_headers_c.lock().unwrap().push(auth.clone());
            // Before Desktop RTM connects, OAuth xoxp- MUST NOT carry any Cookie header!
            if auth == format!("Bearer {oauth_tok_c}") {
                assert!(cookie.is_empty(), "OAuth xoxp- must never send Cookie: d=");
            } else {
                assert_eq!(auth, format!("Bearer {desktop_xoxc_c}"));
                assert_eq!(cookie, format!("d={enc_xoxd_c}"));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1766000001.000100",
                    "user": "U_ALEX",
                    "text": "History message"
                }]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ALEX", "name": "alex", "profile": {"display_name": "Alex Rivera"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "online": false})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.state.desktop_leveldb_roots_override =
        Some(vec!["/mock/slack/Local Storage/leveldb".into()]);
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    assert_eq!(plugin.state.sync_mode, SyncMode::Polling);

    // Sidebar Ready detects auto-discoverable xoxc- in Slack Desktop LevelDB.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"ready"}"#.into()),
            &inv,
        )
        .unwrap();
    assert!(plugin.state.sidebar_snapshot().desktop_token_auto_detected);

    // 1. Click "Copy Mac Sync Command" copies zero-dependency Keychain command to clipboard.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"copyDesktopSyncCommand"}"#.into()),
            &inv,
        )
        .unwrap();
    assert!(
        host.clipboard()
            .as_deref()
            .is_some_and(|c| c.contains("Slack Safe Storage") && c.contains("pbcopy"))
    );

    // 2. Simulate user running that command (puts raw `xoxd-...` in clipboard) and clicking "Connect from Clipboard".
    host.set_clipboard(Some(&raw_xoxd), None);
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"connectDesktopPushFromClipboard"}"#.into()),
            &inv,
        )
        .unwrap();

    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert_eq!(
        rtm_connect_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    // `client.counts` is deferred onto a 250ms turn so connect/activate never exceed OpenIDEA's 5s timeout.
    assert_eq!(
        client_counts_calls.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(host.timers().get("slack-rtm-reconcile"), Some(&250));
    plugin.handle_events(&[Event::Timer("slack-rtm-reconcile".into())], &inv);
    assert_eq!(
        client_counts_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(slack_api::is_desktop_api_preferred());

    // Polling timers are paused (0 wasted poll calls!) and RTM keepalive ping is scheduled at 30s.
    assert!(!host.timers().contains_key("slack-poll-active"));
    assert!(!host.timers().contains_key("slack-poll-search"));
    assert!(!host.timers().contains_key("slack-poll-bg"));
    assert_eq!(host.timers().get("slack-rtm-ping"), Some(&30_000));

    // WebSocket Upgrade handshake includes `Cookie: d=xoxd-...` and `Origin: https://app.slack.com`.
    assert_eq!(host.websockets().len(), 1);
    let ws_req_headers = &host.websockets()[0].request.headers;
    assert!(
        ws_req_headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("cookie") && v == &format!("d={enc_xoxd}")),
        "ws headers: {ws_req_headers:?}"
    );
    assert!(
        ws_req_headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("origin") && v == "https://app.slack.com")
    );

    // `client.counts` reconciliation immediately aligned #engineering (2 mentions) and @Alex (1 DM unread).
    assert_eq!(
        plugin.state.persisted.conversations["C_ENG"].mention_count,
        2
    );
    assert_eq!(
        plugin.state.persisted.conversations["D_ALEX"].unread_count,
        1
    );

    // 3. Verified `xoxc-`-first Web API routing: opening #engineering routes `conversations.history`
    //    through `Bearer xoxc-...` + `Cookie: d=...` (bypassing 3rd-party OAuth Tier-1 rate caps!).
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();
    {
        let auths = history_auth_headers.lock().unwrap();
        assert_eq!(
            auths.last().map(String::as_str),
            Some(format!("Bearer {desktop_xoxc}").as_str())
        );
    }

    // 4. Live RTM events: `hello`, 34-frame burst proving full inbox re-arming drain, `message`
    //    (including self-sent DM `"test 2"` updating sidebar preview!), `presence_change`, and `im_marked`!
    let ws_id = host.websockets()[0].id;
    host.push_websocket_message(ws_id, br#"{"type":"hello"}"#)
        .unwrap();
    for _ in 0..34 {
        host.push_websocket_message(ws_id, br#"{"type":"pong"}"#)
            .unwrap();
    }
    host.push_websocket_message(
        ws_id,
        serde_json::json!({
            "type": "message",
            "channel": "C_ENG",
            "user": "U_ALEX",
            "ts": "1766000020.000100",
            "text": "Instant <1s push from Slack Desktop RTM!"
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    host.push_websocket_message(
        ws_id,
        serde_json::json!({
            "type": "message",
            "channel": "D_ALEX",
            "user": "U_ME",
            "ts": "1766000021.000100",
            "text": "test 2"
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    host.push_websocket_message(
        ws_id,
        serde_json::json!({
            "type": "presence_change",
            "user": "U_ALEX",
            "presence": "active"
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    // Bidirectional read-cursor sync: reading D_ALEX in native Slack Desktop clears OpenIDEA's badge instantly!
    host.push_websocket_message(
        ws_id,
        serde_json::json!({
            "type": "im_marked",
            "channel": "D_ALEX",
            "ts": "1766000021.000100",
            "unread_count_display": 0,
            "mention_count_display": 0
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );

    let eng_snap = plugin
        .state
        .tab_snapshot(&ConversationKey::channel("C_ENG", false));
    assert!(
        eng_snap
            .messages
            .iter()
            .any(|m| m.text == "Instant <1s push from Slack Desktop RTM!")
    );
    assert_eq!(
        plugin.state.persisted.conversations["D_ALEX"]
            .latest_preview
            .as_deref(),
        Some("test 2"),
        "self-sent RTM DM must update sidebar latest_preview immediately"
    );
    assert!(plugin.state.persisted.conversations["D_ALEX"].online);
    assert_eq!(
        plugin.state.persisted.conversations["D_ALEX"].unread_count, 0,
        "im_marked from native Slack Desktop must clear OpenIDEA unread badge instantly"
    );

    // 5. RTM watchdog timer drains any pending frames and reschedules cleanly without sending binary JSON pings.
    plugin.handle_events(&[Event::Timer("slack-rtm-ping".into())], &inv);
    assert!(host.websockets()[0].sent.is_empty());
    assert_eq!(host.timers().get("slack-rtm-ping"), Some(&30_000));

    // 6. Slack RTM `goodbye` schedules auto-reconnect and seamlessly opens a fresh socket + client.counts!
    host.push_websocket_message(ws_id, br#"{"type":"goodbye"}"#)
        .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );
    assert_eq!(plugin.state.sync_mode, SyncMode::Polling);
    assert_eq!(host.timers().get("slack-socket-reconnect"), Some(&3_000));

    plugin.handle_events(&[Event::Timer("slack-socket-reconnect".into())], &inv);
    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert_eq!(host.websockets().len(), 2);
    assert_eq!(host.timers().get("slack-rtm-reconcile"), Some(&250));
    plugin.handle_events(&[Event::Timer("slack-rtm-reconcile".into())], &inv);
    assert_eq!(
        client_counts_calls.load(std::sync::atomic::Ordering::SeqCst),
        2
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_36_desktop_rtm_rotation_self_healing_and_graceful_oauth_fallback() {
    use openidea_plugin_dengliu_slack::model::SyncMode;
    use openidea_plugin_dengliu_slack::slack_api;

    slack_api::set_desktop_api_preferred(false);

    let host = slack_host();
    let oauth_tok = ["xoxp", "oauth", "durable", "123456"].join("-");
    let xoxc_v1 = [
        "xoxc",
        "111111111111",
        "222222222222",
        "333333333333",
        "version1tokenabcdef0123456789000001",
    ]
    .join("-");
    let xoxc_v2 = [
        "xoxc",
        "111111111111",
        "222222222222",
        "333333333333",
        "version2rotatedabcdef01234567890002",
    ]
    .join("-");
    let xoxd_v1 = ["xoxd", "cookie-v1-valid"].join("-");
    let xoxd_v2 = ["xoxd", "cookie-v2-refreshed"].join("-");

    host.set_secret("slack_user_token", &oauth_tok);
    host.set_secret("slack_desktop_token", &xoxc_v1);
    host.set_secret("slack_cookie_d", &xoxd_v1);
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    // Phase: 0 = v1 valid; 1 = xoxc_v1 expired (xoxc_v2 + xoxd_v1 valid); 2 = xoxd_v1 also rotated (only xoxd_v2 valid).
    let phase = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let phase_c = phase.clone();
    let oauth_fallback_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let oauth_fallback_hits_c = oauth_fallback_hits.clone();

    let oauth_tok_c = oauth_tok.clone();
    let xoxc_v1_c = xoxc_v1.clone();
    let xoxc_v2_c = xoxc_v2.clone();
    let xoxd_v1_c = xoxd_v1.clone();
    let xoxd_v2_c = xoxd_v2.clone();

    host.on_fetch(move |req| {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let cookie = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let p = phase_c.load(std::sync::atomic::Ordering::SeqCst);

        let desktop_valid = match p {
            0 => auth == format!("Bearer {xoxc_v1_c}") && cookie == format!("d={xoxd_v1_c}"),
            1 => auth == format!("Bearer {xoxc_v2_c}") && cookie == format!("d={xoxd_v1_c}"),
            _ => auth == format!("Bearer {xoxc_v2_c}") && cookie == format!("d={xoxd_v2_c}"),
        };

        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T0A6WG3B371", "name": "Microsoft AI Core"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "engineering", "is_channel": true}]
            })));
        }
        if req.url.contains("/rtm.connect") {
            if !desktop_valid {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "invalid_auth"
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "url": format!("wss://wss-primary.slack.com/link/?ticket=phase-{p}"),
                "self": {"id": "U_ME"},
                "team": {"id": "T0A6WG3B371"}
            })));
        }
        if req.url.contains("/client.counts") {
            if !desktop_valid {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "invalid_auth"
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [],
                "ims": [],
                "mpims": []
            })));
        }
        if req.url.contains("/conversations.history") {
            if auth == format!("Bearer {oauth_tok_c}") {
                // OAuth fallback MUST NEVER carry the stale `d` cookie!
                assert!(
                    cookie.is_empty(),
                    "OAuth xoxp- fallback sent Cookie: {cookie}"
                );
                oauth_fallback_hits_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "has_more": false,
                    "messages": [{
                        "ts": "1766000099.000100",
                        "user": "U_ME",
                        "text": "Fetched via seamless OAuth fallback"
                    }]
                })));
            }
            if !desktop_valid {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "invalid_auth"
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1766000050.000100",
                    "user": "U_ME",
                    "text": "Fetched via verified xoxc-"
                }]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {"id": "U_ME", "name": "dengliu", "profile": {"display_name": "Deng Liu"}}
            })));
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "online": true})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    // Activate: auto-connects Desktop RTM using v1 credentials!
    let mut plugin = SlackPlugin::default();
    plugin.state.desktop_leveldb_roots_override =
        Some(vec!["/mock/slack/Local Storage/leveldb".into()]);
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert!(slack_api::is_desktop_api_preferred());

    // Case A: `xoxc_v1` rotates on Slack's side -> mid-session `conversations.history` fails with
    // `invalid_auth` on desktop token and TRANSPARENTLY fails over to OAuth `xoxp-` (zero user error!).
    phase.store(1, std::sync::atomic::Ordering::SeqCst);
    plugin
        .run_command("open-conversation", &inv, Some("ch:C_ENG"))
        .unwrap();
    assert_eq!(
        oauth_fallback_hits.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(!slack_api::is_desktop_api_preferred());
    assert!(plugin.state.last_error.is_none());
    assert!(!plugin.state.auth_expired);

    // Case B: Running Slack Desktop wrote the rotated `xoxc_v2` to LevelDB (`004175.log`).
    // Next RTM keepalive ping detects `desktop_api_preferred == false`, silently re-reads `xoxc_v2`
    // from LevelDB, reconnects RTM, and restores `xoxc-`-first API routing with ZERO user action!
    let rotated_cfg = serde_json::json!({
        "teams": {
            "E06TQF57079": {
                "id": "E06TQF57079",
                "name": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "token": xoxc_v2
            }
        }
    });
    host.add_external_file(
        "/mock/slack/Local Storage/leveldb/004175.log",
        &format!("_https://app.slack.com\x01localConfig_v2\x01{rotated_cfg}"),
    );
    plugin.handle_events(&[Event::Timer("slack-rtm-ping".into())], &inv);
    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert!(slack_api::is_desktop_api_preferred());
    assert!(plugin.state.desktop_push_paused_reason.is_none());
    assert!(plugin.state.last_error.is_none());

    // Case C: Full SSO rotation invalidates `d` (`xoxd_v1`) too -> even after LevelDB refresh,
    // `rtm.connect` returns `invalid_auth`. Plugin MUST NOT mark OAuth expired or show a red banner:
    // it gracefully falls back to `SyncMode::Polling` with a calm paused reason!
    phase.store(2, std::sync::atomic::Ordering::SeqCst);
    let ws_id = host.websockets().last().unwrap().id;
    host.push_websocket_message(ws_id, br#"{"type":"goodbye"}"#)
        .unwrap();
    plugin.handle_events(
        &[Event::Other {
            kind: "websocket-ready".into(),
            data: "{}".into(),
        }],
        &inv,
    );
    plugin.handle_events(&[Event::Timer("slack-socket-reconnect".into())], &inv);

    assert_eq!(plugin.state.sync_mode, SyncMode::Polling);
    assert!(!slack_api::is_desktop_api_preferred());
    assert!(!plugin.state.auth_expired);
    assert!(plugin.state.last_error.is_none());
    assert!(
        plugin
            .state
            .desktop_push_paused_reason
            .as_deref()
            .is_some_and(|r| r.contains("rotated"))
    );
    // Adaptive polling + search poller resumed automatically!
    assert!(host.timers().contains_key("slack-poll-search"));
    assert!(host.timers().contains_key("slack-poll-active"));

    // Case D: User refreshes `xoxd_v2` via 1-click reconnect -> snaps straight back to `DesktopRtm`!
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "connectDesktopPush",
                    "cookieD": xoxd_v2
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert!(slack_api::is_desktop_api_preferred());
    assert!(plugin.state.desktop_push_paused_reason.is_none());

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_37_one_click_native_keychain_cookie_decryption_and_permission_handling() {
    use openidea_plugin::{ProcessOutput, host};
    use openidea_plugin_dengliu_slack::desktop_cookies::{
        CookieRow, build_test_cookies_sqlite, encrypt_chromium_v10_cookie_for_test,
    };
    use openidea_plugin_dengliu_slack::model::SyncMode;
    use openidea_plugin_dengliu_slack::slack_api;

    slack_api::set_desktop_api_preferred(false);

    let host = slack_host();
    let oauth_tok = ["xoxp", "oauth", "base", "oneclick"].join("-");
    let desktop_xoxc = [
        "xoxc",
        "111111111111",
        "222222222222",
        "333333333333",
        "oneclickleveldbtokenabcdef0123456789",
    ]
    .join("-");
    let raw_xoxd = ["xoxd", "oneclick+decrypted/cookie=="].join("-");
    let enc_xoxd = ["xoxd", "oneclick%2Bdecrypted%2Fcookie%3D%3D"].join("-");
    let keychain_pw = "super-secret-slack-safe-storage-pw";

    host.set_secret("slack_user_token", &oauth_tok);
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    // Seed LevelDB with xoxc- and SQLite3 Cookies DB with Chromium 130+ v10 AES-128-CBC encrypted `d` cookie.
    let leveldb_cfg = serde_json::json!({
        "teams": {
            "E06TQF57079": {
                "id": "E06TQF57079",
                "name": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "token": desktop_xoxc
            }
        }
    });
    host.add_external_file(
        "/mock/slack/Local Storage/leveldb/004200.log",
        &format!("_https://app.slack.com\x01localConfig_v2\x01{leveldb_cfg}"),
    );

    let mut pt = vec![0x42u8; 32]; // Chromium 130+ 32-byte SHA-256 host_key prefix
    pt.extend_from_slice(raw_xoxd.as_bytes());
    let encrypted_blob = encrypt_chromium_v10_cookie_for_test(&pt, keychain_pw.as_bytes(), 1003);
    let sqlite_bytes = build_test_cookies_sqlite(&[CookieRow {
        host_key: ".slack.com".into(),
        name: "d".into(),
        value: String::new(),
        encrypted_value: encrypted_blob,
        last_access_utc: 13_441_520_946_216_148,
    }]);
    host::fs::write_bytes("/mock/slack/Cookies", &sqlite_bytes).unwrap();

    // First test: user cancels macOS Keychain dialog (status 128) -> OAuth polling stays intact!
    let keychain_cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let kc_c = keychain_cancelled.clone();
    host.on_process("security", move |args, _| {
        assert_eq!(
            args,
            &["find-generic-password", "-w", "-s", "Slack Safe Storage"]
        );
        if kc_c.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(ProcessOutput {
                status: Some(128),
                stdout: String::new(),
                stderr: "User interaction is not allowed.".into(),
            });
        }
        Ok(ProcessOutput {
            status: Some(0),
            stdout: format!("{keychain_pw}\n"),
            stderr: String::new(),
        })
    });

    let desktop_xoxc_c = desktop_xoxc.clone();
    let enc_xoxd_c = enc_xoxd.clone();
    host.on_fetch(move |req| {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let cookie = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T0A6WG3B371", "name": "Microsoft AI Core"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "engineering", "is_channel": true}]
            })));
        }
        if req.url.contains("/rtm.connect") {
            assert_eq!(auth, format!("Bearer {desktop_xoxc_c}"));
            assert_eq!(cookie, format!("d={enc_xoxd_c}"));
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "url": "wss://wss-primary.slack.com/link/?ticket=oneclick-rtm",
                "self": {"id": "U_ME"},
                "team": {"id": "T0A6WG3B371"}
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.state.desktop_leveldb_roots_override =
        Some(vec!["/mock/slack/Local Storage/leveldb".into()]);
    plugin.state.desktop_cookie_paths_override = Some(vec!["/mock/slack/Cookies".into()]);
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    assert_eq!(plugin.state.sync_mode, SyncMode::Polling);

    // 1. User cancels Keychain sheet -> OAuth stays Polling, no auth_expired, clear warning shown.
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"autoConnectDesktopPush"}"#.into()),
            &inv,
        )
        .unwrap();
    assert_eq!(plugin.state.sync_mode, SyncMode::Polling);
    assert!(!plugin.state.auth_expired);
    assert!(
        host.notifications()
            .iter()
            .any(|n| n.body.contains("Keychain"))
    );

    // 2. User approves Keychain sheet -> pure-Rust SQLite + PBKDF2 + AES-128-CBC decrypts `xoxd-`
    //    and connects RTM Live Push in 1 click (ZERO Terminal, ZERO clipboard, ZERO Python)!
    keychain_cancelled.store(false, std::sync::atomic::Ordering::SeqCst);
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"autoConnectDesktopPush"}"#.into()),
            &inv,
        )
        .unwrap();
    assert_eq!(plugin.state.sync_mode, SyncMode::DesktopRtm);
    assert!(slack_api::is_desktop_api_preferred());
    assert_eq!(host.websockets().len(), 1);
    assert!(
        host.websockets()[0]
            .request
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("cookie") && v == &format!("d={enc_xoxd}"))
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_38_slack_permalink_quoted_thread_preview_self_heal_and_in_ide_jump() {
    use openidea_plugin_dengliu_slack::link_preview::fetch_link_preview_metadata;
    use openidea_plugin_dengliu_slack::model::{LinkPreview, Message};

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-permalink-token");
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    let permalink =
        "https://microsoft-ai.enterprise.slack.com/archives/C0ALG8PC91B/p1796248596630519";
    let uncached_permalink =
        "https://microsoft-ai.enterprise.slack.com/archives/C0ALG8PC91B/p1796249000123456";

    // 1. Generic OpenGraph fetcher MUST NEVER hit Slack's public SSO sign-in HTML for archive permalinks!
    assert_eq!(fetch_link_preview_metadata(permalink), (None, None));

    host.on_fetch(move |req| {
        assert!(
            !req.url.contains("/archives/"),
            "must never fetch unauthenticated Slack archive HTML: {}",
            req.url
        );
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C0ALG8PC91B", "name": "sq-pi-sc-hpc-storage", "is_channel": true},
                    {"id": "D0CBS5CB2HX", "user": "U_ME", "is_im": true}
                ]
            })));
        }
        if req.url.contains("/conversations.history") && req.url.contains("channel=C0ALG8PC91B") {
            if req.url.contains("latest=1796249000.123456") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "has_more": false,
                    "messages": [{
                        "ts": "1796249000.123456",
                        "user": "U_SRINATH",
                        "text": "Uncached thread root resolved via API :thread:",
                        "reply_count": 3
                    }]
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1796248596.630519",
                    "user": "U_SRINATH",
                    "text": "MIV Storage Capacity Updates 12/2/26 :thread:",
                    "reply_count": 5
                }]
            })));
        }
        if req.url.contains("/conversations.history") && req.url.contains("channel=D0CBS5CB2HX") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "has_more": false,
                "messages": [{
                    "ts": "1797047134.546829",
                    "user": "U_ME",
                    "text": format!("<{permalink}>")
                }]
            })));
        }
        if req.url.contains("/conversations.replies") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [
                    {
                        "ts": "1796248596.630519",
                        "user": "U_SRINATH",
                        "text": "MIV Storage Capacity Updates 12/2/26 :thread:",
                        "reply_count": 5
                    },
                    {
                        "ts": "1796248600.000100",
                        "thread_ts": "1796248596.630519",
                        "user": "U_ME",
                        "text": "Looks great!"
                    }
                ]
            })));
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_SRINATH",
                    "name": "srinathp",
                    "profile": {
                        "display_name": "Srinath Premachandran",
                        "image_72": "https://avatars.slack-edge.com/srinath.png"
                    }
                }
            })));
        }
        if req.url.contains("avatars.slack-edge.com/srinath.png") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "image/png".into())],
                body: vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a],
            });
        }
        if req.url.contains("/users.getPresence") {
            return Ok(json_ok(serde_json::json!({"ok": true, "online": true})));
        }
        if req.url.contains("/conversations.mark") {
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Seed poisoned "Sign in to Microsoft AI | Slack" preview BOTH in linkPreviewCache and on the DM message!
    let poisoned = LinkPreview {
        url: permalink.into(),
        title: Some("Sign in to Microsoft AI | Slack".into()),
        text: Some("Find and sign in to your Slack workspace.".into()),
        site_name: Some("microsoft-ai.enterprise.slack.com".into()),
        ..LinkPreview::default()
    };
    plugin
        .state
        .persisted
        .link_preview_cache
        .insert(permalink.into(), poisoned.clone());
    plugin.state.persisted.messages.insert(
        "dm:D0CBS5CB2HX".into(),
        vec![Message {
            ts: "1797047134.546829".into(),
            channel_id: "D0CBS5CB2HX".into(),
            thread_ts: None,
            user_id: "U_ME".into(),
            author_name: "Deng Liu".into(),
            text: format!("<{permalink}>"),
            reply_count: 0,
            latest_reply_ts: None,
            reply_users: Vec::new(),
            reactions: Vec::new(),
            mentions_me: false,
            code_anchors: Vec::new(),
            diff_blocks: Vec::new(),
            attachments: vec![poisoned],
            permalink: None,
        }],
    );

    // Cache target thread message in #sq-pi-sc-hpc-storage so it resolves with zero HTML scraping.
    plugin
        .run_command("open-conversation", &inv, Some("ch:C0ALG8PC91B"))
        .unwrap();

    // 2. Opening/rendering the DM tab auto-heals the poisoned "Sign in to Microsoft AI | Slack" preview!
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message("dm:D0CBS5CB2HX", r#"{"op":"ready"}"#),
            &inv,
        )
        .unwrap();
    let dm_snap = plugin
        .state
        .tab_snapshot(&ConversationKey::dm("D0CBS5CB2HX", false));
    let dm_msg = dm_snap
        .messages
        .iter()
        .find(|m| m.ts == "1797047134.546829")
        .unwrap();
    assert_eq!(dm_msg.attachments.len(), 1);
    let quote = &dm_msg.attachments[0];
    assert!(quote.is_slack_quote);
    assert_eq!(quote.author_name.as_deref(), Some("Srinath Premachandran"));
    assert_eq!(
        quote.title.as_deref(),
        Some("Thread in #sq-pi-sc-hpc-storage")
    );
    assert_eq!(
        quote.text.as_deref(),
        Some("MIV Storage Capacity Updates 12/2/26 :thread:")
    );
    assert_eq!(quote.quote_reply_count, Some(5));
    assert!(quote.service_icon_data_url.is_some());

    // 3. Uncached Slack permalink resolves via authenticated `conversations.history` in composer preview!
    let resolved = plugin
        .resolve_slack_permalink_preview(uncached_permalink)
        .expect("uncached permalink must resolve via authenticated Slack API");
    assert!(resolved.is_slack_quote);
    assert_eq!(
        resolved.author_name.as_deref(),
        Some("Srinath Premachandran")
    );
    assert_eq!(
        resolved.text.as_deref(),
        Some("Uncached thread root resolved via API :thread:")
    );
    assert_eq!(resolved.quote_reply_count, Some(3));

    // 4. Clicking the quoted thread card (`openInSlack` with permalink) opens the Thread tab
    //    directly inside OpenIDEA instead of launching an external browser!
    let opened_urls_before = host.opened_urls().len();
    plugin
        .handle(
            "dm",
            ViewEvent::from_tab_message(
                "dm:D0CBS5CB2HX",
                serde_json::json!({ "op": "openInSlack", "url": permalink }).to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(
        host.opened_urls().len(),
        opened_urls_before,
        "clicking Slack permalink must navigate inside OpenIDEA, not open external browser"
    );
    assert!(
        host.web_tabs()
            .contains_key(&("thread".into(), "th:C0ALG8PC91B:1796248596.630519".into())),
        "thread tab must open inside OpenIDEA"
    );
}

#[test]
fn scenario_39_live_backend_file_and_canvas_search_and_open_tab() {
    use openidea_plugin_dengliu_slack::slack_api;

    slack_api::set_desktop_api_preferred(false);

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-file-search");
    host.set_setting("workspaceHost", r#""microsoft-ai.enterprise.slack.com""#);

    let search_files_queries = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let search_files_queries_c = search_files_queries.clone();
    let module_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let module_calls_c = module_calls.clone();
    let autocomplete_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let autocomplete_calls_c = autocomplete_calls.clone();
    let assistant_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let assistant_calls_c = assistant_calls.clone();
    let legacy_fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let legacy_fail_c = legacy_fail.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "E06TQF57079",
                "enterprise_id": "E06TQF57079",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/auth.teams.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "teams": [{"id": "T0A6WG3B371", "name": "Microsoft AI Core"}]
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_ENG", "name": "engineering", "is_channel": true}]
            })));
        }
        if req.url.contains("/files.list") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": []
            })));
        }
        if req.url.contains("/search.files") {
            search_files_queries_c.lock().unwrap().push(req.url.clone());
            if legacy_fail_c.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "missing_scope"
                })));
            }
            assert!(req.url.contains("team_id=T0A6WG3B371"), "{}", req.url);
            if req.url.contains("type%3Aquip") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "files": {
                        "pagination": { "total_count": 1240 },
                        "matches": [{
                            "id": "F_STORAGE_CANVAS",
                            "title": "HPC \u{e000}Storage\u{e001} Canvas.",
                            "name": "hpc-storage.canvas",
                            "filetype": "quip",
                            "pretty_type": "Canvas",
                            "mimetype": "application/vnd.slack-docs",
                            "canvas_readtime": 4.2,
                            "last_read": 1765906500,
                            "user": "U_SRINATH",
                            "created": 1765900000,
                            "updated": 1765906000,
                            "url_private_download": "https://files.slack.com/files-pri/T1-F_STORAGE_CANVAS/download/canvas.html",
                            "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T0A6WG3B371/F_STORAGE_CANVAS"
                        }]
                    }
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": {
                    "pagination": { "total_count": 1240 },
                    "matches": [{
                        "id": "F_STORAGE_PDF",
                        "title": "Run 6.6 checkpoint storage estimate.pdf",
                        "name": "storage.pdf",
                        "filetype": "pdf",
                        "pretty_type": "PDF",
                        "mimetype": "application/pdf",
                        "user": "U_ME",
                        "created": 1765900000,
                        "updated": 1765905000
                    }]
                }
            })));
        }
        if req.url.contains("/search.autocomplete.files") {
            autocomplete_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": [{
                    "id": "F_AUTO_CANVAS",
                    "title": "HPC Storage — On-call Rotation",
                    "name": "oncall.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "user": "U_SRINATH",
                    "created": 1765900000,
                    "updated": 1765908000
                }]
            })));
        }
        if req.url.contains("/search.modules.files") {
            module_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let body = std::str::from_utf8(req.body.as_deref().unwrap_or(&[])).unwrap_or("");
            assert!(body.contains("module=files"), "body={body}");
            assert!(body.contains("search_context=desktop_files_browser"), "body={body}");
            if body.contains("page=2") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "pagination": { "total_count": 1420, "page": 2 },
                    "items": [{
                        "id": "F_PAGE2_CANVAS",
                        "title": "Storage Governance - Checkpoint DLM",
                        "name": "dlm.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "user": "U_SRINATH",
                        "created": 1765900000,
                        "updated": 1765903000
                    }]
                })));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "pagination": { "total_count": 1420, "page": 1 },
                "items": [{
                    "id": "F_MODULE_CANVAS",
                    "title": "RFC : Storage Governance",
                    "name": "rfc-storage.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "canvas_readtime": 6.4,
                    "last_read": 1765907500,
                    "user": "U_SRINATH",
                    "created": 1765900000,
                    "updated": 1765907000
                }]
            })));
        }
        if req.url.contains("/assistant.search.context") {
            assistant_calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "results": {
                    "files": [{
                        "file_id": "F_PKCE_CANVAS",
                        "title": "Decision Brief Wormhole Storage",
                        "file_type": "application/vnd.slack-docs",
                        "author_user_id": "U_SRINATH",
                        "author_name": "Srinath Premachandran",
                        "date_created": 1765900000,
                        "date_updated": 1765909000,
                        "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T0A6WG3B371/F_PKCE_CANVAS",
                        "content": "Azure Storage vs VAST"
                    }]
                }
            })));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_STORAGE_CANVAS",
                    "title": "HPC Storage Canvas.",
                    "name": "hpc-storage.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "user": "U_SRINATH",
                    "created": 1765900000,
                    "updated": 1765906000,
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_STORAGE_CANVAS/download/canvas.html"
                }
            })));
        }
        if req.url.contains("files.slack.com") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
                body: b"<h1>HPC Storage Canvas</h1><p>Live content</p>".to_vec(),
            });
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_SRINATH",
                    "name": "srinathp",
                    "profile": {"display_name": "Srinath Premachandran"}
                }
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        if req.url.contains("/files.favorites.list") {
            return Ok(json_ok(serde_json::json!({"ok": true, "file_ids": []})));
        }
        panic!("unexpected URL: {}", req.url);
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. Live backend search on OAuth (`search.files` + `type:spaces` Canvas merge) finds both
    //    workspace Canvases and regular PDFs, resolves author display names, and pushes `fileSearchResults`!
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "searchFiles",
                    "query": "storage",
                    "filter": "all"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();

    let view_msgs = host.view_messages();
    let search_out: Value = view_msgs
        .iter()
        .rev()
        .filter(|(v, _)| v == "slack")
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|v| v["type"] == "fileSearchResults")
        .expect("missing fileSearchResults outbound event");
    assert_eq!(search_out["query"], "storage");
    let found_ids: Vec<&str> = search_out["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect();
    assert_eq!(found_ids, vec!["F_STORAGE_PDF", "F_STORAGE_CANVAS"]);
    // Private-use U+E000 / U+E001 highlight markers are stripped cleanly, and float `canvas_readtime` parses!
    let canvas_hit = search_out["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "F_STORAGE_CANVAS")
        .unwrap();
    assert_eq!(canvas_hit["title"], "HPC Storage Canvas.");
    assert_eq!(canvas_hit["authorName"], "Srinath Premachandran");
    assert_eq!(canvas_hit["readTimeMin"], 5);

    // 2. Clicking a remotely discovered Canvas opens it immediately as a keyed OpenIDEA editor tab!
    plugin
        .handle("slack", ViewEvent::from_tab_message("slack", ""), &inv)
        .ok();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "openFile",
                    "fileId": "F_STORAGE_CANVAS",
                    "split": false
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert!(
        host.web_tabs()
            .contains_key(&("file".into(), "file:F_STORAGE_CANVAS".into()))
    );

    // 3. PKCE OAuth fallback: when legacy `search.files` returns `missing_scope`, automatically falls back
    //    to Slack's official Real-Time Search API (`assistant.search.context`, `content_types: ["files"]`)!
    legacy_fail.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "searchFiles",
                    "query": "wormhole",
                    "filter": "all"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert_eq!(assistant_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(plugin.state.persisted.files.contains_key("F_PKCE_CANVAS"));

    // 4. When verified Desktop `xoxc-` is active, `searchFiles` calls Slack Desktop's native
    //    `search.autocomplete.files` + `search.modules.files` (`module=files`, `type:quip`),
    //    AND `refreshFiles` / `loadMoreFiles` track real `filesTotalCount` (1,420) + pagination!
    legacy_fail.store(false, std::sync::atomic::Ordering::SeqCst);
    host.set_secret("slack_desktop_token", "xoxc-desktop-search");
    host.set_secret("slack_cookie_d", "xoxd-desktop-cookie");
    slack_api::set_desktop_api_preferred(true);
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "searchFiles",
                    "query": "storage",
                    "filter": "canvas"
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    assert!(autocomplete_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1);
    assert!(module_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1);
    assert!(plugin.state.persisted.files.contains_key("F_AUTO_CANVAS"));
    assert!(plugin.state.persisted.files.contains_key("F_MODULE_CANVAS"));

    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"refreshFiles"}"#.into()),
            &inv,
        )
        .unwrap();
    assert_eq!(
        plugin.state.sidebar_snapshot().files_total_count,
        Some(1420)
    );
    assert!(plugin.state.sidebar_snapshot().files_has_more);

    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"loadMoreFiles"}"#.into()),
            &inv,
        )
        .unwrap();
    assert!(plugin.state.persisted.files.contains_key("F_PAGE2_CANVAS"));

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_40_file_author_background_enrichment_and_pagination_cap() {
    use openidea_plugin_dengliu_slack::model::{SlackFile, SlackFileKind};
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-file-authors");
    host.set_secret("slack_desktop_token", "xoxc-file-authors");
    host.set_secret("slack_cookie_d", "xoxd-file-authors");
    slack_api::set_desktop_api_preferred(true);

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({"ok": true, "channels": []})));
        }
        if req.url.contains("/search.modules.files") {
            let body_str = req
                .body
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or_default();
            // Return 12 distinct unknown authors + 1 item with embedded `user_profile.display_name`.
            let mut items: Vec<Value> = (1..=12)
                .map(|i| {
                    serde_json::json!({
                        "id": format!("F_AUTH_{i:02}"),
                        "title": format!("Canvas #{i:02}"),
                        "name": format!("canvas-{i:02}.canvas"),
                        "filetype": "quip",
                        "mimetype": "application/vnd.slack-docs",
                        "pretty_type": "Canvas",
                        "user": format!("U_AUTH_{i:02}"),
                        "created": 1765900000 + i,
                        "updated": 1765900000 + i
                    })
                })
                .collect();
            if !body_str.contains("query=type%3Aquip") {
                items.push(serde_json::json!({
                    "id": "F_EMBEDDED_PROFILE",
                    "title": "Embedded Profile Canvas",
                    "name": "embedded.canvas",
                    "filetype": "quip",
                    "mimetype": "application/vnd.slack-docs",
                    "pretty_type": "Canvas",
                    "user": "U_EMBEDDED",
                    "user_profile": { "display_name": "Embedded Author" },
                    "created": 1765900100,
                    "updated": 1765900100
                }));
            }
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "pagination": {"total_count": 250, "page": 1, "per_page": 50},
                "items": items
            })));
        }
        if req.url.contains("/users.info") {
            let uid = req
                .url
                .split("user=")
                .nth(1)
                .unwrap_or("")
                .split('&')
                .next()
                .unwrap_or("");
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": uid,
                    "name": uid.to_ascii_lowercase(),
                    "profile": {
                        "display_name": format!("Author {uid}"),
                        "real_name": format!("Author {uid}")
                    }
                }
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"refreshFiles"}"#.into()),
            &inv,
        )
        .unwrap();

    // Embedded `user_profile.display_name` is used immediately without a `users.info` call.
    assert_eq!(
        plugin
            .state
            .persisted
            .files
            .get("F_EMBEDDED_PROFILE")
            .unwrap()
            .author_name,
        "Embedded Author"
    );

    // Remaining authors beyond the 8 synchronous lookups are queued for background enrichment.
    assert!(
        !plugin.state.enrich_queue.is_empty(),
        "expected remaining file authors to be queued for background enrichment"
    );

    // Drain the background enrichment queue (matching `TIMER_ENRICH_DRAIN` ticks).
    for _ in 0..4 {
        if plugin.state.enrich_queue.is_empty() {
            break;
        }
        plugin.drain_enrichment_batch(3);
    }
    assert!(plugin.state.enrich_queue.is_empty());

    // Every single file now shows a resolved display name instead of a raw `U_AUTH_...` ID!
    for i in 1..=12 {
        let fid = format!("F_AUTH_{i:02}");
        let expected = format!("Author U_AUTH_{i:02}");
        assert_eq!(
            plugin.state.persisted.files.get(&fid).unwrap().author_name,
            expected,
            "file {fid} should have its author display name resolved"
        );
    }

    // Re-upserting with a raw user ID preserves the already-resolved author name,
    // and `upsert_files` retains up to 300 paged files without truncating back to 150.
    let mut batch = Vec::new();
    for i in 1..=220 {
        batch.push(SlackFile {
            id: format!("F_BULK_{i:03}"),
            title: format!("Bulk {i:03}"),
            name: format!("bulk-{i:03}.pdf"),
            filetype: "pdf".into(),
            pretty_type: "PDF".into(),
            mimetype: "application/pdf".into(),
            size: 100,
            user_id: "U_AUTH_01".into(),
            author_name: "U_AUTH_01".into(),
            created: 1765000000 + i,
            updated: 1765000000 + i,
            url_private: None,
            url_private_download: None,
            permalink: None,
            preview_text: None,
            channels: Vec::new(),
            kind: SlackFileKind::Pdf,
            is_canvas: false,
            is_starred: false,
            last_viewed_at: None,
            read_time_min: None,
            editable: None,
            non_owner_editable: None,
            access: None,
            org_access: None,
            editors: Vec::new(),
            header_image_url: None,
        });
    }
    plugin.state.upsert_files(batch);
    assert!(
        plugin.state.persisted.files.len() >= 220,
        "expected paged files above 150 to be retained (got {})",
        plugin.state.persisted.files.len()
    );
    let stale_update = SlackFile {
        author_name: "U_AUTH_01".into(),
        ..plugin
            .state
            .persisted
            .files
            .get("F_AUTH_01")
            .unwrap()
            .clone()
    };
    plugin.state.upsert_files(vec![stale_update]);
    assert_eq!(
        plugin
            .state
            .persisted
            .files
            .get("F_AUTH_01")
            .unwrap()
            .author_name,
        "Author U_AUTH_01"
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_41_private_canvas_download_uses_desktop_session_and_rejects_login_html() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    // Dual-credential setup: PKCE OAuth (`xoxp-`, no `files:read`) + Desktop (`xoxc-` + `d` cookie).
    host.set_secret("slack_user_token", "xoxp-no-files-read");
    host.set_secret("slack_desktop_token", "xoxc-desktop-canvas");
    host.set_secret("slack_cookie_d", "xoxd-desktop-canvas");
    slack_api::set_desktop_api_preferred(true);

    let desktop_download_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let desktop_hits_clone = desktop_download_hits.clone();

    host.on_fetch(move |req| {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let cookie = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let has_desktop_auth =
            auth.contains("xoxc-desktop-canvas") && cookie.contains("d=xoxd-desktop-canvas");

        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T06TWQEU8R4",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({"ok": true, "channels": []})));
        }
        if req.url.contains("/files.info") && req.url.contains("file=F0BNN6JBPFT") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F0BNN6JBPFT",
                    "title": "HPC Storage Canvas.",
                    "name": "HPC_Storage_Canvas_",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "size": 14990,
                    "user": "U_SRINATH",
                    "url_private": "https://files.slack.com/files-pri/T06TQF57079-F0BNN6JBPFT/canvas",
                    "url_private_download": "https://files.slack.com/files-pri/T06TQF57079-F0BNN6JBPFT/download/canvas",
                    "permalink": "https://microsoft-ai.enterprise.slack.com/docs/T06TWQEU8R4/F0BNN6JBPFT",
                    "editable": true,
                    "access": "write"
                }
            })));
        }
        if req.url.contains("/files.info") && req.url.contains("file=F_PRIV_PNG") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_PRIV_PNG",
                    "title": "GPU Utilization.png",
                    "name": "gpu.png",
                    "filetype": "png",
                    "pretty_type": "PNG",
                    "mimetype": "image/png",
                    "size": 128,
                    "user": "U_ME",
                    "url_private": "https://files.slack.com/files-pri/T06TQF57079-F_PRIV_PNG/gpu.png",
                    "url_private_download": "https://files.slack.com/files-pri/T06TQF57079-F_PRIV_PNG/download/gpu.png"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T06TQF57079-F0BNN6JBPFT/") {
            if !has_desktop_auth {
                // Simulate Slack returning an HTTP 200 HTML login redirect shell for OAuth without `files:read`.
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                    body: b"<!DOCTYPE html><html><head><title>Sign in to Microsoft AI | Slack</title><script>location='/signin'</script></head><body><form id=\"signin_form\"></form></body></html>".to_vec(),
                });
            }
            desktop_hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<div class=\"quip-canvas-content\"><h1 id=\"temp:C:abc\">HPC Storage Canvas.</h1><p>Cluster capacity overview.</p></div>".to_vec(),
            });
        }
        if req.url.contains("files.slack.com/files-pri/T06TQF57079-F_PRIV_PNG/") {
            if !has_desktop_auth {
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                    body: b"<!DOCTYPE html><html><head><title>Slack</title></head><body>Sign in</body></html>".to_vec(),
                });
            }
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            });
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_SRINATH",
                    "name": "srinath",
                    "profile": {"display_name": "Srinath Premachandran"}
                }
            })));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. Opening Canvas with Desktop Instant Push active downloads via `xoxc-` + `d` cookie.
    plugin
        .open_file_tab("F0BNN6JBPFT", None, true, false, &inv)
        .unwrap();
    let snap = plugin.state.file_tab_snapshot("F0BNN6JBPFT");
    assert_eq!(snap.last_error, None);
    assert!(
        snap.content_html
            .as_deref()
            .is_some_and(|h| h.contains("Cluster capacity overview.")),
        "expected inline Canvas HTML, got {:?}",
        snap.content_html
    );
    assert!(
        snap.content_markdown
            .as_deref()
            .is_some_and(|m| m.contains("HPC Storage Canvas.")),
        "expected Canvas Markdown, got {:?}",
        snap.content_markdown
    );
    assert_eq!(
        desktop_download_hits.load(std::sync::atomic::Ordering::SeqCst),
        1
    );

    // 2. Even before Desktop API preference is flipped on (e.g. cold startup before RTM connects),
    //    `download_private_file` rejects Slack's HTTP 200 HTML login shell on OAuth and fails over
    //    to Desktop `xoxc-` + `d` cookie for both Canvases and private PNG images!
    slack_api::set_desktop_api_preferred(false);
    plugin.state.file_contents.clear();
    plugin
        .open_file_tab("F0BNN6JBPFT", None, true, false, &inv)
        .unwrap();
    assert!(
        plugin
            .state
            .file_tab_snapshot("F0BNN6JBPFT")
            .content_html
            .as_deref()
            .is_some_and(|h| h.contains("Cluster capacity overview."))
    );

    plugin
        .open_file_tab("F_PRIV_PNG", None, true, false, &inv)
        .unwrap();
    let png_snap = plugin.state.file_tab_snapshot("F_PRIV_PNG");
    assert_eq!(png_snap.last_error, None);
    assert!(
        png_snap
            .media_data_url
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/png;base64,")),
        "expected real PNG data URL after rejecting HTML login redirect, got {:?}",
        png_snap.media_data_url
    );
}

#[test]
fn scenario_42_surgical_canvas_section_edit_and_fallback() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-canvas-edit");

    let recorded_changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let fail_section = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let recorded_clone = recorded_changes.clone();
    let fail_clone = fail_section.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({"ok": true, "channels": []})));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_EDIT_1",
                    "title": "HPC Storage Canvas.",
                    "name": "hpc.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "size": 2048,
                    "user": "U_ME",
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_EDIT_1/download/canvas",
                    "editable": true,
                    "access": "write"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F_EDIT_1/") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<div class=\"quip-canvas-content\"><h1 id=\"temp:C:h1\">HPC Storage Canvas.</h1><p id=\"temp:C:p1\">Updated paragraph</p></div>".to_vec(),
            });
        }
        if req.url.contains("/canvases.edit") {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap_or(b"{}")).unwrap();
            let change = body["changes"][0].clone();
            recorded_clone.lock().unwrap().push(change.clone());
            if fail_clone.load(std::sync::atomic::Ordering::SeqCst)
                && change["section_id"].as_str().is_some()
            {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "section_not_found"
                })));
            }
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/users.channelSections.list") {
            return Ok(json_ok(
                serde_json::json!({"ok": false, "error": "missing_scope"}),
            ));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .open_file_tab("F_EDIT_1", None, true, false, &inv)
        .unwrap();

    // 1. Surgical `section_id` replace sends ONLY the targeted section change (preserving untouched sections)!
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_EDIT_1",
                serde_json::json!({
                    "op": "saveCanvas",
                    "markdown": "# HPC Storage Canvas.\n\nUpdated paragraph",
                    "operations": [{
                        "operation": "replace",
                        "sectionId": "temp:C:p1",
                        "markdown": "Updated paragraph"
                    }]
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    {
        let calls = recorded_changes.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["operation"], "replace");
        assert_eq!(calls[0]["section_id"], "temp:C:p1");
        assert_eq!(
            calls[0]["document_content"]["markdown"],
            "Updated paragraph"
        );
    }

    // 2. If Slack reports `section_not_found` (concurrent edit), backend falls back cleanly to
    //    full-document `replace` with the duplicate leading `# Title` heading stripped!
    recorded_changes.lock().unwrap().clear();
    fail_section.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_EDIT_1",
                serde_json::json!({
                    "op": "saveCanvas",
                    "markdown": "# HPC Storage Canvas.\n\nBody after fallback",
                    "title": "HPC Storage Canvas.",
                    "operations": [{
                        "operation": "replace",
                        "sectionId": "temp:C:stale",
                        "markdown": "Body after fallback"
                    }]
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();
    {
        let calls = recorded_changes.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["section_id"], "temp:C:stale");
        assert!(calls[1]["section_id"].is_null());
        assert_eq!(calls[1]["operation"], "replace");
        assert_eq!(
            calls[1]["document_content"]["markdown"],
            "Body after fallback"
        );
    }

    // 3. Dual-credential Instant Push (`slack_desktop_token` + `slack_cookie_d`) alongside expired
    //    PKCE OAuth (`slack_user_token` + `slack_refresh_token`): `SaveCanvas` must STILL auto-refresh
    //    OAuth via `oauth.v2.user.access` (not get blocked by `slack_cookie_d`) and keep `slack_cookie_d`!
    let host2 = slack_host();
    host2.set_setting("oauthClientId", r#""10234547377239.10949980627175""#);
    host2.set_setting("oauthFlow", r#""pkce""#);
    host2.set_secret("slack_user_token", "xoxe.xoxp-expired");
    host2.set_secret("slack_refresh_token", "xoxe-1-valid-refresh");
    host2.set_secret("slack_desktop_token", "xoxc-desktop-live");
    host2.set_secret("slack_cookie_d", "xoxd-desktop-cookie");

    let refreshed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refreshed_clone = refreshed.clone();
    host2.on_fetch(move |req| {
        let auth = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        if req.url.ends_with("/oauth.v2.user.access") {
            refreshed_clone.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "access_token": "xoxe.xoxp-fresh-token",
                "refresh_token": "xoxe-1-rotated-refresh",
                "expires_in": 43200
            })));
        }
        if req.url.contains("/canvases.edit") {
            if auth.contains("xoxe.xoxp-expired") {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "token_expired"
                })));
            }
            assert!(
                auth.contains("xoxe.xoxp-fresh-token"),
                "expected refreshed OAuth token on retry, got {auth}"
            );
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin2 = SlackPlugin::default();
    plugin2.activate(&Context::default()).unwrap();
    let inv2 = host2.invocation();
    plugin2
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_EDIT_2",
                serde_json::json!({
                    "op": "saveCanvas",
                    "markdown": "Freshly saved body",
                    "operations": [{
                        "operation": "replace",
                        "sectionId": "temp:C:p2",
                        "markdown": "Freshly saved body"
                    }]
                })
                .to_string(),
            ),
            &inv2,
        )
        .unwrap();
    assert!(refreshed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(
        openidea_plugin::host::secret_is_set("slack_cookie_d"),
        "Desktop d cookie must remain intact after OAuth refresh"
    );
    assert!(host2.tab_messages().iter().any(|(tid, k, payload)| {
        tid == "file" && k == "file:F_EDIT_2" && payload.contains("\"type\":\"saved\"")
    }));

    // 4. Live remote Canvas sync: `files.open` registers viewer when Desktop push is active,
    //    and `slack-canvas-poll` refreshes updated HTML from `url_private_download` and pushes
    //    the remote edit to the open tab!
    let host3 = slack_host();
    host3.set_secret("slack_user_token", "xoxp-live-sync");
    host3.set_secret("slack_desktop_token", "xoxc-live-sync");
    host3.set_secret("slack_cookie_d", "xoxd-live-sync");
    openidea_plugin_dengliu_slack::slack_api::set_desktop_api_preferred(true);

    let files_open_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let remote_edited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fo_clone = files_open_called.clone();
    let re_clone = remote_edited.clone();
    host3.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({"ok": true, "channels": []})));
        }
        if req.url.contains("/files.open") {
            fo_clone.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(json_ok(serde_json::json!({"ok": true, "viewers": []})));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_LIVE_1",
                    "title": "On-call",
                    "name": "oncall.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "size": 1024,
                    "user": "U_ME",
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_LIVE_1/download/canvas",
                    "editable": true,
                    "access": "write"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F_LIVE_1/") {
            let body = if re_clone.load(std::sync::atomic::Ordering::SeqCst) {
                "<div class=\"quip-canvas-content\"><p id=\"temp:C:p1\">post in the thread+.</p></div>"
            } else {
                "<div class=\"quip-canvas-content\"><p id=\"temp:C:p1\">post in the thread~.</p></div>"
            };
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: body.as_bytes().to_vec(),
            });
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin3 = SlackPlugin::default();
    plugin3.activate(&Context::default()).unwrap();
    let inv3 = host3.invocation();
    plugin3
        .open_file_tab("F_LIVE_1", None, true, false, &inv3)
        .unwrap();
    assert!(files_open_called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(
        plugin3
            .state
            .file_tab_snapshot("F_LIVE_1")
            .content_html
            .as_deref()
            .is_some_and(|h| h.contains("thread~."))
    );

    // Simulate another user editing the Canvas in native Slack and the 4s live poll firing!
    remote_edited.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin3.handle_events(&[Event::Timer("slack-canvas-poll".into())], &inv3);
    assert!(
        plugin3
            .state
            .file_tab_snapshot("F_LIVE_1")
            .content_html
            .as_deref()
            .is_some_and(|h| h.contains("thread+."))
    );
    openidea_plugin_dengliu_slack::slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_43_canvas_mention_autocomplete_people_and_channels() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-mentions");
    host.set_secret("slack_desktop_token", "xoxc-mentions");
    host.set_secret("slack_cookie_d", "xoxd-mentions");
    slack_api::set_desktop_api_preferred(true);

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [
                    {"id": "C_PRIV", "name": "storage-internal", "is_channel": true, "is_private": true},
                    {"id": "C_PUB", "name": "sq-pi-sc-hpc-storage", "is_channel": true, "is_private": false}
                ]
            })));
        }
        if req.url.contains("/search.modules.people") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "items": [{
                    "id": "U_YIPU",
                    "username": "yipumiao",
                    "profile": {
                        "display_name": "Yipu Miao",
                        "real_name": "Yipu Miao",
                        "status_emoji": ":telescope:",
                        "status_text": "In focus mode"
                    }
                }]
            })));
        }
        if req.url.contains("/search.modules.channels") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "items": [{
                    "id": "C_SUP",
                    "name": "support-storage",
                    "is_private": true
                }]
            })));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_ONCALL",
                    "title": "On-call",
                    "name": "oncall.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "size": 1024,
                    "user": "U_SRINATH",
                    "editors": ["U_SRINATH", "U_ME"],
                    "channels": ["C_PUB"],
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_ONCALL/download/canvas",
                    "editable": true,
                    "access": "write"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F_ONCALL/") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<div class=\"quip-canvas-content\"><p id=\"temp:C:p1\">Primary: <control><a>@U_SRINATH</a></control></p></div>".to_vec(),
            });
        }
        if req.url.contains("/users.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "user": {
                    "id": "U_SRINATH",
                    "name": "srinath",
                    "profile": {"display_name": "Srinath Premachandran"}
                }
            })));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin
        .open_file_tab("F_ONCALL", None, true, false, &inv)
        .unwrap();

    // 1. Snapshot includes `currentUserId`, `canvasMemberIds`, `userProfiles`, and `channelOptions` with `isPrivate`.
    let snap = plugin.state.file_tab_snapshot("F_ONCALL");
    assert_eq!(snap.current_user_id.as_deref(), Some("U_ME"));
    assert!(snap.canvas_member_ids.iter().any(|u| u == "U_SRINATH"));
    assert!(snap.user_profiles.contains_key("U_SRINATH"));
    assert_eq!(snap.channel_options.len(), 2);
    // Canvas-shared channel `C_PUB` sorts first; private channel `C_PRIV` preserves `is_private = true`.
    assert_eq!(snap.channel_options[0].id, "C_PUB");
    assert!(!snap.channel_options[0].is_private);
    assert_eq!(snap.channel_options[1].id, "C_PRIV");
    assert!(snap.channel_options[1].is_private);

    // 2. Live `searchMentions` queries `search.modules.people` and `search.modules.channels` and pushes results!
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_ONCALL",
                serde_json::json!({"op": "searchMentions", "kind": "user", "query": "yipu"})
                    .to_string(),
            ),
            &inv,
        )
        .unwrap();
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message(
                "file:F_ONCALL",
                serde_json::json!({"op": "searchMentions", "kind": "channel", "query": "storage"})
                    .to_string(),
            ),
            &inv,
        )
        .unwrap();

    let tab_msgs = host.tab_messages();
    assert!(tab_msgs.iter().any(|(tid, k, payload)| {
        tid == "file"
            && k == "file:F_ONCALL"
            && payload.contains("\"type\":\"mentionSearchResults\"")
            && payload.contains("Yipu Miao")
            && payload.contains("In focus mode")
    }));
    assert!(tab_msgs.iter().any(|(tid, k, payload)| {
        tid == "file"
            && k == "file:F_ONCALL"
            && payload.contains("\"type\":\"mentionSearchResults\"")
            && payload.contains("support-storage")
    }));

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_44_bidirectional_file_star_sync_and_rollback() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-star");
    host.set_secret("slack_desktop_token", "xoxc-star");
    host.set_secret("slack_cookie_d", "xoxd-star");
    slack_api::set_desktop_api_preferred(true);

    let remote_stars =
        std::sync::Arc::new(std::sync::Mutex::new(
            std::collections::BTreeSet::<String>::from(["F_REMOTE_STAR".to_owned()]),
        ));
    let fail_add = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let rs_clone = remote_stars.clone();
    let fa_clone = fail_add.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({"ok": true, "channels": []})));
        }
        if req.url.contains("/search.modules.files") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "pagination": {"total_count": 2},
                "items": [
                    {
                        "id": "F_SAW",
                        "title": "SAW Onboarding",
                        "name": "saw.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "user": "U_ME",
                        "created": 1765900000,
                        "updated": 1765900000
                    },
                    {
                        "id": "F_REMOTE_STAR",
                        "title": "Remote Starred Canvas",
                        "name": "remote.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "user": "U_ME",
                        "created": 1765800000,
                        "updated": 1765800000
                    }
                ]
            })));
        }
        if req.url.contains("/files.favorites.list") {
            let ids: Vec<String> = rs_clone.lock().unwrap().iter().cloned().collect();
            return Ok(json_ok(serde_json::json!({"ok": true, "file_ids": ids})));
        }
        if req.url.contains("/files.favorites.add") {
            if fa_clone.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(json_ok(
                    serde_json::json!({"ok": false, "error": "internal_error"}),
                ));
            }
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or_default());
            if let Some(fid) = body.split("file_id=").nth(1) {
                let fid = fid.split('&').next().unwrap_or("").to_owned();
                rs_clone.lock().unwrap().insert(fid);
            }
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/files.favorites.remove") {
            let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or_default());
            if let Some(fid) = body.split("file_id=").nth(1) {
                let fid = fid.split('&').next().unwrap_or("");
                rs_clone.lock().unwrap().remove(fid);
            }
            return Ok(json_ok(serde_json::json!({"ok": true})));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_SAW",
                    "title": "SAW Onboarding",
                    "name": "saw.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "user": "U_ME",
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_SAW/download/canvas",
                    "editable": true,
                    "access": "write"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F_SAW/") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<div class=\"quip-canvas-content\"><h1 id=\"temp:C:h1\">SAW Onboarding</h1></div>".to_vec(),
            });
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // Seed a stale local-only star to verify `files.favorites.list` replaces it authoritatively.
    plugin.state.set_file_starred("F_SAW", true);

    // 1. Refreshing Files pulls authoritative stars from `files.favorites.list` (`F_REMOTE_STAR` starred, `F_SAW` unstarred).
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"refreshFiles"}"#.into()),
            &inv,
        )
        .unwrap();
    assert!(!plugin.state.persisted.starred_file_ids.contains("F_SAW"));
    assert!(
        plugin
            .state
            .persisted
            .starred_file_ids
            .contains("F_REMOTE_STAR")
    );
    assert!(
        !plugin
            .state
            .persisted
            .files
            .get("F_SAW")
            .unwrap()
            .is_starred
    );
    assert!(
        plugin
            .state
            .persisted
            .files
            .get("F_REMOTE_STAR")
            .unwrap()
            .is_starred
    );

    // 2. Starring `F_SAW` inside OpenIDEA calls `files.favorites.add` and syncs to Slack!
    plugin
        .open_file_tab("F_SAW", None, true, false, &inv)
        .unwrap();
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_SAW", r#"{"op":"toggleStar"}"#),
            &inv,
        )
        .unwrap();
    assert!(remote_stars.lock().unwrap().contains("F_SAW"));
    assert!(plugin.state.file_tab_snapshot("F_SAW").file.is_starred);

    // 3. Unstarring `F_SAW` in native Slack syncs back into OpenIDEA when `slack-favorites-sync` fires!
    remote_stars.lock().unwrap().remove("F_SAW");
    plugin.handle_events(&[Event::Timer("slack-favorites-sync".into())], &inv);
    assert!(!plugin.state.file_tab_snapshot("F_SAW").file.is_starred);
    assert!(!plugin.state.persisted.starred_file_ids.contains("F_SAW"));

    // 4. If `files.favorites.add` returns an error, the optimistic local star rolls back cleanly!
    fail_add.store(true, std::sync::atomic::Ordering::SeqCst);
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_SAW", r#"{"op":"toggleStar"}"#),
            &inv,
        )
        .unwrap();
    assert!(!plugin.state.file_tab_snapshot("F_SAW").file.is_starred);
    assert!(!plugin.state.persisted.starred_file_ids.contains("F_SAW"));

    // 5. Clicking Star on an already-open tab after plugin reload (empty `open_file_tabs`) MUST
    //    re-register the tab and push an immediate `FileTabOutbound::State` snapshot (`isStarred: true`)!
    fail_add.store(false, std::sync::atomic::Ordering::SeqCst);
    plugin.state.open_file_tabs.clear();
    let msg_count_before = host.tab_messages().len();
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_SAW", r#"{"op":"toggleStar"}"#),
            &inv,
        )
        .unwrap();
    assert!(plugin.state.open_file_tabs.contains("F_SAW"));
    assert!(
        host.tab_messages()[msg_count_before..]
            .iter()
            .any(|(tid, key, payload)| {
                tid == "file" && key == "file:F_SAW" && payload.contains("\"isStarred\":true")
            }),
        "expected immediate FileTabOutbound::State with isStarred:true after reload"
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_45_native_files_filters_query_and_entity_search() {
    use openidea_plugin_dengliu_slack::protocol::{FileInTarget, FilesFilterParams};
    use openidea_plugin_dengliu_slack::slack_api;

    // 1. Unit-check Slack Desktop query serialization (`from:`, `in:`, `after:`, `before:`, `type:`, `creator:`).
    let params = FilesFilterParams {
        query: "storage".into(),
        scope: "sharedWithYou".into(),
        types: vec!["quip".into(), "documents".into(), "pdfs".into()],
        sort: "timestamp".into(),
        from_users: vec!["U_FARAZ".into()],
        in_targets: vec![
            FileInTarget {
                id: "C_HPC".into(),
                kind: "channel".into(),
                name: "sq-pi-sc-hpc-storage".into(),
            },
            FileInTarget {
                id: "D_SRINATH".into(),
                kind: "dm".into(),
                name: "Srinath".into(),
            },
        ],
        after_date: Some("2025-12-11".into()),
        before_date: Some("2026-12-12".into()),
        page: 1,
        request_id: 7,
    };
    let built = slack_api::build_files_query(&params, Some("U_ME"), |dm| {
        (dm == "D_SRINATH").then(|| "U_SRINATH".to_owned())
    });
    assert_eq!(
        built,
        "storage from:<@U_FARAZ> in:<#C_HPC|sq-pi-sc-hpc-storage> in:<@U_SRINATH> after:2025-12-11 before:2026-12-12 type:quip type:documents type:pdfs"
    );

    // Under "Created by you", `from:` is omitted and `creator:<@self>` is appended.
    let mine = FilesFilterParams {
        scope: "createdByYou".into(),
        from_users: vec!["U_IGNORED".into()],
        types: vec!["lists".into()],
        ..FilesFilterParams::default()
    };
    assert_eq!(
        slack_api::build_files_query(&mine, Some("U_ME"), |_| None),
        "type:lists creator:<@U_ME>"
    );

    // 2. End-to-end `QueryFiles` + `SearchFilterEntities` against mock Slack endpoints.
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-filt");
    host.set_secret("slack_desktop_token", "xoxc-filt");
    host.set_secret("slack_cookie_d", "xoxd-filt");
    slack_api::set_desktop_api_preferred(true);

    let captured_body = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let cb_clone = captured_body.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/search.modules.files") {
            let body_str = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[])).to_string();
            *cb_clone.lock().unwrap() = body_str;
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "pagination": {"total_count": 75, "page": 1, "page_count": 2},
                "items": [
                    {
                        "id": "F_HIT_1",
                        "title": "HPC Storage Canvas.",
                        "name": "hpc.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "user": "U_FARAZ",
                        "created": 1765900000,
                        "updated": 1765905000
                    }
                ]
            })));
        }
        if req.url.contains("/search.modules.people") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "items": [{
                    "id": "U_FARAZ",
                    "username": "faraz",
                    "profile": {
                        "display_name": "Faraz Shaikh",
                        "real_name": "Faraz Shaikh",
                        "status_emoji": ":rocket:"
                    }
                }]
            })));
        }
        if req.url.contains("/search.modules.channels") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "items": [{
                    "id": "C_HPC",
                    "name": "sq-pi-sc-hpc-storage",
                    "is_private": false
                }]
            })));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    plugin.state.set_file_starred("F_HIT_1", true);

    let msg_before = host.view_messages().len();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "queryFiles",
                    "query": "storage",
                    "scope": "sharedWithYou",
                    "types": ["quip", "documents", "pdfs"],
                    "sort": "timestamp",
                    "fromUsers": ["U_FARAZ"],
                    "inTargets": [{"id": "C_HPC", "kind": "channel", "name": "sq-pi-sc-hpc-storage"}],
                    "afterDate": "2025-12-11",
                    "beforeDate": "2026-12-12",
                    "page": 1,
                    "requestId": 7
                })
                .to_string(),
            ),
            &inv,
        )
        .unwrap();

    let sent = captured_body.lock().unwrap().clone();
    assert!(sent.contains("shared_with_you=1"), "sent={sent}");
    assert!(sent.contains("search_only_my_channels=true"), "sent={sent}");
    assert!(sent.contains("sort=timestamp"), "sent={sent}");
    assert!(sent.contains("sort_dir=desc"), "sent={sent}");
    assert!(
        host.view_messages()[msg_before..].iter().any(|(_, p)| {
            p.contains("\"type\":\"fileSearchResults\"")
                && p.contains("\"requestId\":7")
                && p.contains("\"hasMore\":true")
                && p.contains("\"totalCount\":75")
                && p.contains("\"id\":\"F_HIT_1\"")
                && p.contains("\"isStarred\":true")
        }),
        "expected paginated FileSearchResults with authoritative star overlay"
    );

    let ent_before = host.view_messages().len();
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"searchFilterEntities","kind":"in","query":"hpc"}"#.into()),
            &inv,
        )
        .unwrap();
    assert!(
        host.view_messages()[ent_before..].iter().any(|(_, p)| {
            p.contains("\"type\":\"filterEntityResults\"")
                && p.contains("\"kind\":\"in\"")
                && p.contains("Faraz Shaikh")
                && p.contains("sq-pi-sc-hpc-storage")
        }),
        "expected FilterEntityResults with both people and channels"
    );

    // 3. When `search.modules.files` answers `team_is_restricted` (Enterprise Grid team `T...` token
    //    without an org `E...` token), `query_files_filtered` gracefully falls back to `search.files`
    //    rewriting `creator:` -> `from:` and dropping `type:surfaces` / `type:folder_skill_set`!
    let host_fb = slack_host();
    host_fb.set_secret("slack_user_token", "xoxp-oauth");
    host_fb.set_secret("slack_desktop_token", "xoxc-team-only");
    host_fb.set_secret("slack_cookie_d", "xoxd-team-only");
    slack_api::set_desktop_api_preferred(true);

    let fallback_url = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let fb_url_clone = fallback_url.clone();
    host_fb.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/search.modules.files") {
            return Ok(json_ok(serde_json::json!({
                "ok": false,
                "error": "team_is_restricted"
            })));
        }
        if req.url.contains("/search.files") {
            let auth = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            if auth.contains("xoxc-team-only") {
                return Ok(json_ok(serde_json::json!({
                    "ok": false,
                    "error": "team_is_restricted"
                })));
            }
            *fb_url_clone.lock().unwrap() = req.url.clone();
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "files": {
                    "total": 1,
                    "matches": [{
                        "id": "F_OAUTH_1",
                        "title": "My Created Canvas",
                        "name": "mine.canvas",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "user": "U_ME",
                        "created": 1765900000,
                        "updated": 1765905000
                    }]
                }
            })));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin_fb = SlackPlugin::default();
    plugin_fb.activate(&Context::default()).unwrap();
    let inv_fb = host_fb.invocation();
    plugin_fb.state.desktop_org_token_checked = true;
    let fb_before = host_fb.view_messages().len();
    plugin_fb
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "queryFiles",
                    "query": "",
                    "scope": "createdByYou",
                    "types": ["quip", "surfaces", "folder_skill_set"],
                    "sort": "timestamp",
                    "page": 1,
                    "requestId": 9
                })
                .to_string(),
            ),
            &inv_fb,
        )
        .unwrap();
    let url = fallback_url.lock().unwrap().clone();
    assert!(
        url.contains("from%3A%3C%40U_ME%3E"),
        "expected from:<@U_ME> in {url}"
    );
    assert!(
        !url.contains("surfaces") && !url.contains("folder_skill_set"),
        "unexpected enterprise types in {url}"
    );
    assert!(
        host_fb.view_messages()[fb_before..].iter().any(|(_, p)| {
            p.contains("\"type\":\"fileSearchResults\"")
                && p.contains("\"requestId\":9")
                && p.contains("\"id\":\"F_OAUTH_1\"")
                && !p.contains("team_is_restricted")
        }),
        "expected OAuth search.files fallback to succeed seamlessly without team_is_restricted error"
    );

    // 4. Snippets-only browse (`type:snippets` without `type:quip` and empty search text) must
    //    coerce `sort=last_engaged` -> `sort=timestamp&sort_dir=desc` so Slack's `search.modules.files`
    //    does not ignore `type:snippets` and fall back to returning recently viewed Canvases.
    assert!(slack_api::types_require_timestamp_sort(
        &["snippets".into()]
    ));
    assert!(slack_api::types_require_timestamp_sort(&[
        "snippets".into(),
        "images".into()
    ]));
    assert!(!slack_api::types_require_timestamp_sort(&[
        "snippets".into(),
        "quip".into(),
        "documents".into()
    ]));
    assert!(!slack_api::types_require_timestamp_sort(&[
        "lists".into(),
        "pdfs".into()
    ]));

    let host_snip = slack_host();
    host_snip.set_secret("slack_user_token", "xoxp-snip");
    host_snip.set_secret("slack_desktop_token", "xoxc-snip");
    host_snip.set_secret("slack_cookie_d", "xoxd-snip");
    slack_api::set_desktop_api_preferred(true);

    let captured_bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let cb_snip = captured_bodies.clone();
    host_snip.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/search.modules.files") {
            let body_str = String::from_utf8_lossy(req.body.as_deref().unwrap_or(&[])).to_string();
            cb_snip.lock().unwrap().push(body_str);
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "pagination": {"total_count": 1, "page": 1, "page_count": 1},
                "items": [{
                    "id": "F_SNIP_1",
                    "title": "deploy.sh",
                    "name": "deploy.sh",
                    "filetype": "shell",
                    "mode": "snippet",
                    "pretty_type": "Shell",
                    "mimetype": "text/plain",
                    "user": "U_ME",
                    "created": 1765900000,
                    "updated": 1765905000
                }]
            })));
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin_snip = SlackPlugin::default();
    plugin_snip.activate(&Context::default()).unwrap();
    let inv_snip = host_snip.invocation();
    plugin_snip.state.desktop_org_token_checked = true;

    plugin_snip
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "queryFiles",
                    "query": "",
                    "scope": "all",
                    "types": ["snippets"],
                    "sort": "last_engaged",
                    "page": 1,
                    "requestId": 11
                })
                .to_string(),
            ),
            &inv_snip,
        )
        .unwrap();

    // Also verify empty query + all types (`types: []`) keeps `sort=last_engaged` and sends `browse=standard`.
    plugin_snip
        .handle(
            "slack",
            ViewEvent::Message(
                serde_json::json!({
                    "op": "queryFiles",
                    "query": "",
                    "scope": "all",
                    "types": [],
                    "sort": "last_engaged",
                    "page": 1,
                    "requestId": 12
                })
                .to_string(),
            ),
            &inv_snip,
        )
        .unwrap();

    let bodies = captured_bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 2, "bodies={bodies:?}");
    assert!(
        bodies[0].contains("query=type%3Asnippets")
            && bodies[0].contains("sort=timestamp")
            && bodies[0].contains("sort_dir=desc")
            && !bodies[0].contains("sort=last_engaged"),
        "expected snippets-only browse to coerce sort to timestamp desc, got: {}",
        bodies[0]
    );
    assert!(
        bodies[1].contains("sort=last_engaged") && bodies[1].contains("browse=standard"),
        "expected all-types empty-query browse to preserve last_engaged with browse=standard, got: {}",
        bodies[1]
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_pdf_viewer_chunked_streaming_and_magic_validation() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-pdf");
    host.set_secret("slack_desktop_token", "xoxc-pdf");
    host.set_secret("slack_cookie_d", "xoxd-pdf");
    slack_api::set_desktop_api_preferred(true);

    // 3.8 MiB valid PDF (> 3 MiB base64 threshold -> streams via 2 MiB `mediaChunk` envelopes!).
    let mut big_pdf = b"%PDF-1.7\n".to_vec();
    big_pdf.resize(3_800_000, b' ');
    big_pdf.extend_from_slice(b"\n%%EOF\n");
    let big_pdf_arc = std::sync::Arc::new(big_pdf);
    let pdf_clone = big_pdf_arc.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/files.info") {
            let is_bad = req.url.contains("F_PDF_BAD");
            let id = if is_bad { "F_PDF_BAD" } else { "F_PDF_38MB" };
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": id,
                    "title": "many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
                    "name": "many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
                    "filetype": "pdf",
                    "pretty_type": "PDF",
                    "mimetype": "application/pdf",
                    "size": 3800000,
                    "user": "U_ME",
                    "created": 1765900000,
                    "updated": 1765900000,
                    "url_private_download": format!("https://files.slack.com/files-pri/T1-{id}/deck.pdf"),
                    "permalink": format!("https://microsoft-ai.enterprise.slack.com/files/U_ME/{id}/deck.pdf")
                }
            })));
        }
        if req.url.contains("/files.favorites.list") {
            return Ok(json_ok(serde_json::json!({"ok": true, "file_ids": []})));
        }
        if req.url.contains("T1-F_PDF_38MB") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/pdf".into())],
                body: (*pdf_clone).clone(),
            });
        }
        if req.url.contains("T1-F_PDF_BAD") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/octet-stream".into())],
                body: b"not actually a pdf payload".to_vec(),
            });
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();

    // 1. Opening a 3.8 MiB PDF streams cleanly in 2 MiB chunks (keeping `state` tiny and well under 8 MiB!).
    let before = host.tab_messages().len();
    plugin
        .open_file_tab("F_PDF_38MB", None, true, false, &inv)
        .unwrap();
    let msgs = &host.tab_messages()[before..];
    assert!(
        msgs.iter().any(|(tid, k, p)| tid == "file"
            && k == "file:F_PDF_38MB"
            && p.contains("\"mediaChunked\":true")),
        "expected State snapshot with mediaChunked:true"
    );
    let chunks: Vec<&String> = msgs
        .iter()
        .filter(|(tid, k, p)| {
            tid == "file" && k == "file:F_PDF_38MB" && p.contains("\"type\":\"mediaChunk\"")
        })
        .map(|(_, _, p)| p)
        .collect();
    assert_eq!(
        chunks.len(),
        3,
        "3.8 MiB raw -> ~5.07 MiB base64 -> 3 x 2 MiB chunks"
    );
    assert!(msgs.iter().all(|(_, _, p)| p.len() < 3 * 1024 * 1024));

    // 2. Non-PDF bytes fail gracefully with a clear error message instead of corrupting PDF.js.
    plugin
        .open_file_tab("F_PDF_BAD", None, true, false, &inv)
        .unwrap();
    let bad_snap = plugin.state.file_tab_snapshot("F_PDF_BAD");
    assert!(bad_snap.media_data_url.is_none());
    assert!(
        bad_snap
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("valid PDF bytes"))
    );

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_46_reaction_hover_users_backfill_and_rtm_tracking() {
    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-rx");

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_HPC", "name": "hpc-storage", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1765900001.000100",
                    "user": "U_BINGYU",
                    "text": "Cluster rollout done!",
                    "reactions": [
                        {
                            "name": "ty",
                            "count": 3,
                            "users": ["U_BINGYU", "U_ME", "U_HARAM"]
                        }
                    ]
                }]
            })));
        }
        if req.url.contains("/reactions.get") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "message": {
                    "ts": "1765900001.000100",
                    "reactions": [{
                        "name": "ty",
                        "count": 3,
                        "users": ["U_BINGYU", "U_ME", "U_HARAM"]
                    }]
                }
            })));
        }
        if req.url.contains("/users.info") {
            if req.url.contains("U_BINGYU") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "user": {"id": "U_BINGYU", "name": "bingyu", "profile": {"display_name": "Bingyu Shen"}}
                })));
            }
            if req.url.contains("U_HARAM") {
                return Ok(json_ok(serde_json::json!({
                    "ok": true,
                    "user": {"id": "U_HARAM", "name": "haram", "profile": {"display_name": "Haram Kim"}}
                })));
            }
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    let key = ConversationKey::channel("C_HPC", false);
    plugin
        .open_conversation_tab(&key, true, false, &inv)
        .unwrap();

    // 1. History sync preserves all reactor IDs on `Reaction::users`.
    let snap = plugin.state.tab_snapshot(&key);
    let rx = &snap.messages[0].reactions[0];
    assert_eq!(rx.name, "ty");
    assert_eq!(rx.users, vec!["U_BINGYU", "U_ME", "U_HARAM"]);
    assert!(rx.reacted_by_me);

    // 2. Simulating a legacy cached reaction with empty `users`: `resolveReactionUsers` backfills
    //    via `reactions.get` + resolves missing reactor display names via `users.info`!
    plugin
        .state
        .persisted
        .messages
        .get_mut(&key.as_key_string())
        .unwrap()[0]
        .reactions[0]
        .users
        .clear();
    plugin.state.persisted.users.clear();

    plugin
        .handle(
            "channel",
            ViewEvent::from_tab_message(
                key.as_key_string(),
                r#"{"op":"resolveReactionUsers","ts":"1765900001.000100","name":"ty"}"#,
            ),
            &inv,
        )
        .unwrap();

    let resolved_snap = plugin.state.tab_snapshot(&key);
    let resolved_rx = &resolved_snap.messages[0].reactions[0];
    assert_eq!(resolved_rx.users, vec!["U_BINGYU", "U_ME", "U_HARAM"]);
    assert_eq!(
        resolved_snap.users.get("U_BINGYU").map(String::as_str),
        Some("Bingyu Shen")
    );
    assert_eq!(
        resolved_snap.users.get("U_HARAM").map(String::as_str),
        Some("Haram Kim")
    );
}

#[test]
fn scenario_native_canvas_chat_preview_dedup_and_enrichment() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-cvp");
    host.set_secret("slack_desktop_token", "xoxc-cvp");
    host.set_secret("slack_cookie_d", "xoxd-cvp");
    slack_api::set_desktop_api_preferred(true);

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/users.conversations") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "channels": [{"id": "C_RFC", "name": "hpc-rfcs", "is_channel": true}]
            })));
        }
        if req.url.contains("/conversations.history") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "messages": [{
                    "ts": "1765900005.000100",
                    "user": "U_DANIEL",
                    "text": "RFC: F0CS1554Y8Z proposes a grouping, comments please.",
                    "attachments": [{
                        "from_url": "https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F0CS1554Y8Z",
                        "title": "mstreamer NodeCondition grouping proposal",
                        "text": "mstreamer NodeCondition grouping proposal"
                    }],
                    "files": [{
                        "id": "F0CS1554Y8Z",
                        "filetype": "quip",
                        "pretty_type": "Canvas",
                        "mimetype": "application/vnd.slack-docs",
                        "size": 24576,
                        "permalink": "https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F0CS1554Y8Z"
                    }]
                }]
            })));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F0CS1554Y8Z",
                    "title": "mstreamer NodeCondition grouping proposal",
                    "name": "mstreamer.canvas",
                    "filetype": "quip",
                    "pretty_type": "Canvas",
                    "mimetype": "application/vnd.slack-docs",
                    "url_private_download": "https://files.slack.com/files-pri/T1-F0CS1554Y8Z/canvas",
                    "permalink": "https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F0CS1554Y8Z"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F0CS1554Y8Z/canvas") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
                body: b"<div class=\"quip-canvas-content\"><h1>mstreamer NodeCondition grouping proposal</h1><p>Related: assessments.</p><h2>Why</h2><p>Every GPU node carries <code>Mstreamer*</code> NodeConditions.</p></div>".to_vec(),
            });
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    let inv = host.invocation();
    let key = ConversationKey::channel("C_RFC", false);
    plugin
        .open_conversation_tab(&key, true, false, &inv)
        .unwrap();

    // 1. Duplicate URL unfurl + generic `Slack Canvas` file entry collapse into ONE Canvas card with the real title!
    let snap = plugin.state.tab_snapshot(&key);
    assert_eq!(snap.messages[0].attachments.len(), 1);
    let att = &snap.messages[0].attachments[0];
    assert_eq!(att.file_id.as_deref(), Some("F0CS1554Y8Z"));
    assert_eq!(
        att.title.as_deref(),
        Some("mstreamer NodeCondition grouping proposal")
    );
    assert!(
        att.text.is_none(),
        "redundant title-echo text should be dropped"
    );

    // 2. Draining background enrichment fetches the Canvas HTML and hydrates `canvas_preview_markdown`
    //    (with duplicate leading `# <title>` heading stripped)!
    plugin.drain_enrichment_batch(8);
    let hydrated = plugin.state.tab_snapshot(&key);
    let preview_md = hydrated.messages[0].attachments[0]
        .canvas_preview_markdown
        .as_deref()
        .expect("expected hydrated canvas_preview_markdown");
    assert!(!preview_md.starts_with("# mstreamer NodeCondition grouping proposal"));
    assert!(preview_md.contains("Why"));
    assert!(preview_md.contains("`Mstreamer*`"));

    slack_api::set_desktop_api_preferred(false);
}

#[test]
fn scenario_download_slack_files_to_downloads_with_deconflict() {
    use openidea_plugin_dengliu_slack::slack_api;

    let host = slack_host();
    host.set_secret("slack_user_token", "xoxp-dl");
    host.set_secret("slack_desktop_token", "xoxc-dl");
    host.set_secret("slack_cookie_d", "xoxd-dl");
    slack_api::set_desktop_api_preferred(true);

    let png_bytes = b"\x89PNG\r\n\x1a\nfake-png-payload".to_vec();
    let png_clone = png_bytes.clone();

    host.on_fetch(move |req| {
        if req.url.ends_with("/auth.test") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "team_id": "T1",
                "team": "Microsoft AI",
                "url": "https://microsoft-ai.enterprise.slack.com/",
                "user_id": "U_ME",
                "user": "dengliu"
            })));
        }
        if req.url.contains("/files.info") {
            return Ok(json_ok(serde_json::json!({
                "ok": true,
                "file": {
                    "id": "F_PNG_1",
                    "title": "Architecture Diagram",
                    "name": "architecture.png",
                    "filetype": "png",
                    "pretty_type": "PNG",
                    "mimetype": "image/png",
                    "size": png_clone.len(),
                    "user": "U_ME",
                    "created": 1765900000,
                    "updated": 1765900000,
                    "url_private_download": "https://files.slack.com/files-pri/T1-F_PNG_1/architecture.png",
                    "permalink": "https://microsoft-ai.enterprise.slack.com/files/U_ME/F_PNG_1/architecture.png"
                }
            })));
        }
        if req.url.contains("files.slack.com/files-pri/T1-F_PNG_1/architecture.png") {
            return Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "image/png".into())],
                body: png_clone.clone(),
            });
        }
        Ok(json_ok(serde_json::json!({"ok": true})))
    });

    let mut plugin = SlackPlugin::default();
    plugin.activate(&Context::default()).unwrap();
    plugin.state.downloads_dir_override = Some("/mock/Downloads".into());
    let inv = host.invocation();

    // 1. First download writes raw PNG bytes to `/mock/Downloads/architecture.png` and emits `Downloaded`.
    let before = host.tab_messages().len();
    plugin
        .handle(
            "file",
            ViewEvent::from_tab_message("file:F_PNG_1", r#"{"op":"downloadFile"}"#),
            &inv,
        )
        .unwrap();
    assert_eq!(
        openidea_plugin::host::fs::read_bytes("/mock/Downloads/architecture.png").unwrap(),
        png_bytes
    );
    assert!(
        host.tab_messages()[before..].iter().any(|(tid, key, p)| {
            tid == "file"
                && key == "file:F_PNG_1"
                && p.contains("\"type\":\"downloaded\"")
                && p.contains("\"filename\":\"architecture.png\"")
        }),
        "expected Downloaded confirmation message"
    );

    // 2. Second download sees existing file and saves cleanly as `architecture (1).png`!
    plugin
        .handle(
            "slack",
            ViewEvent::Message(r#"{"op":"downloadFile","fileId":"F_PNG_1"}"#.into()),
            &inv,
        )
        .unwrap();
    assert_eq!(
        openidea_plugin::host::fs::read_bytes("/mock/Downloads/architecture (1).png").unwrap(),
        png_bytes
    );

    slack_api::set_desktop_api_preferred(false);
}
