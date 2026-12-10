# OpenIDEA Slack Plugin (`dengliu.slack`)

Code-centric Slack inside OpenIDEA — designed with the same **sidebar + keyed editor tabs** UX as OpenIDEA's built-in **Agents** tool:

- **Right-hand Slack Sidebar (`[[contributes.views]]`):** Manages **Pinned**, **Mentions & Unread**, **Channels** (with repo-channel tagging), **Active Threads**, and **Direct Messages (1:1 & group DMs)** with instant search, keyboard navigation, Focus/DND mode, and stripe unread badges.
- **Individual Editor Tabs (`[[contributes.webTabs]]`, API 1.23):** Open any **Channel** (`#backend-alerts`), **Thread** (`#backend-alerts: NPE in…`), or **1:1 DM** (`@Alex Rivera`) as its own keyed, splittable editor tab (`keepAlive`, `restorable`, trailing unread/mention status dots) right beside your code.
- **Code ↔ Slack Workflows:**
  - **Share Selection to Slack** (`Ctrl+Alt+Shift+S` / `Cmd+Alt+Shift+S` or Editor Context Menu) with built-in local **secret scanning & redaction** (AWS, GitHub, Slack, Bearer, PEM, credentials).
  - **Clickable Code Anchors & Diffs:** Stack traces (`OrderService.java:142`, `src/retry.rs:58`, Python tracebacks) jump straight to code (`views.open-location`), and fenced `diff` blocks open in OpenIDEA's native Diff Viewer (`views.open-diff`).
  - **Investigate in Agent:** One-click handoff (`agents.start-task`) pre-fills an unsent coding-agent task with the thread transcript and referenced code locations.
  - **Scoped MCP Tools:** `slack_list_conversations`, `slack_read_messages` (supports Slack permalinks), `slack_search_messages`, `slack_open_conversation`, and `slack_draft_reply` (populates an unsent local composer draft for human review — never sends automatically).
  - **Search Everywhere:** Find channels, threads, DMs, and cached messages directly in Search Everywhere.
- **Two-Tier Sync:**
  - **Tier 1 (Default, zero workspace admin setup):** Adaptive REST polling (`events.schedule`) — fast cadence for the currently visible tab only, slower background sync, automatic HTTP 429 `Retry-After` backoff.
  - **Tier 2 (Optional Socket Mode):** Real-time WebSocket push (`net.websocket-connect` + `websocket-ready`) using an App-Level token (`xapp-`).
- **Built-in Demo Workspace:** Try the complete sidebar + Channel/Thread/DM split-tab experience immediately without configuring credentials.

## Requirements

Requires OpenIDEA with plugin API `1.23` (`[[contributes.webTabs]]`, merged in [l0ng-ai/openidea#9450](https://github.com/l0ng-ai/openidea/pull/9450)).

## Setup & Testing Locally

```sh
# 1. Run frontend + Rust tests
pnpm --dir web-src install
pnpm --dir web-src test
cargo test

# 2. Build web bundle + Wasm component and verify with openidea-plugin
pnpm --dir web-src run build
openidea-plugin build .
openidea-plugin check .

# 3. Link into your local OpenIDEA instance
openidea-plugin link .
```

## Authentication

Choose any of four ways from the Slack sidebar:
1. **Browser / Enterprise Grid Session (`xoxc-` + `d` cookie, zero admin approval):**
   - Optional: set **Workspace Host** in **Settings › Plugins › Slack** (e.g. `your-org.enterprise.slack.com`) and approve the host prompt.
   - Sign in to your workspace in Chrome/Edge/Arc, open DevTools (`⌥⌘I`):
     - **Token (`xoxc-...`):** In the **Console** tab, run:
       ```js
       JSON.parse(localStorage.localConfig_v2).teams[Object.keys(JSON.parse(localStorage.localConfig_v2).teams)[0]].token
       ```
     - **Cookie (`xoxd-...`):** In **Application → Cookies → `https://app.slack.com`**, copy the value of cookie **`d`**.
   - Click **Sign In (Browser / Enterprise Grid Session)** in OpenIDEA's Slack sidebar (or paste both into **Settings › Plugins › Slack › Secrets** under `slack_user_token` and `slack_cookie_d`). Both values are stored exclusively in your OS Keychain and injected by OpenIDEA on egress.
2. **Direct OAuth Token (`xoxp-` / `xoxb-`):** Paste into **Settings › Plugins › Slack › Secrets** (`slack_user_token`). Optionally add `slack_app_token` (`xapp-`) for Tier 2 Socket Mode.
3. **BYO Slack App OAuth:** Configure `oauthClientId` (and optional HTTPS redirect bounce URL `oauthRedirectProxyUrl`) in **Settings › Plugins › Slack**, then run **Slack: Sign In with OAuth…**.
4. **Explore Demo Workspace:** Instant offline demo with `#backend-alerts`, threads, 1:1 DMs, stack traces, and diff blocks.
