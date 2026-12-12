# Real-Time Sync & Performance Optimization Plan (`dengliu.slack`)

## 1. Problem Statement & Constraints

When `dengliu.slack` runs with a standard **OAuth user token (`xoxp-` / `xoxe.xoxp-`)** — without an `xoxc-` browser session token (Slack's internal RTM WebSocket + `client.counts`) and without a workspace-installed `xapp-` Socket Mode app token — all updates must flow through Slack's documented REST Web API.

Under Slack's 2025+ rate-limit rules for non-Marketplace OAuth apps:

| Endpoint | Slack Tier | Practical Budget | What It Returns |
| --- | --- | --- | --- |
| `conversations.history` / `conversations.replies` | Tier 1 (restricted) | **~1 req/min** (max 15 msgs) | Messages for **1** conversation |
| `search.messages` | **Tier 2** | **~20 req/min** (up to 100 msgs) | Messages across **all** channels, DMs, and threads in **1 call** |
| `users.conversations` / `conversations.info` / `users.info` | **Tier 3** | **~50 req/min** | Metadata, unread counts, user profiles |
| `chat.postMessage` / `reactions.*` / `conversations.mark` | **Tier 4** | **~60+ req/min** | Writes & read cursors |

### Current Bottlenecks in `openidea-slack`

1. **Multi-tab starvation & blind background notifications:** `TIMER_ACTIVE_POLL` polls at most **1 visible tab per 60s** via `conversations.history`. With 4–8 open split tabs, each tab waits **4–8 minutes** for new messages, and unopened channels/DMs/mentions emit **zero** live notifications between 5-minute `sync_workspace()` runs.
2. **Global rate-limit lockouts & static cadence:** A single global `rate_limited_until_sec` blocks every API method when `conversations.history` hits HTTP 429 — stalling `chat.postMessage`, `search.messages`, and metadata lookups. Quiet idle tabs poll at the exact same cadence as actively chatting tabs, and dormant threads compete with active threads.
3. **Synchronous enrichment waterfalls (5s Wasm timeouts):** Opening an uncached conversation runs up to **90+ sequential HTTP calls** (`users.info`, avatars, custom emojis, link previews, thumbnails) **before** returning or pushing the first `TabSnapshot` to the UI, causing slow tab opens and hitting OpenIDEA's 5-second Wasm turn timeout.
4. **Heavy background syncs & monolithic disk writes (Phase 4 roadmap):** `sync_workspace()` repeats low-volatility calls every 5 min, and `state.save()` rewrites the entire `slack.state.v1` JSON blob on every update.

---

## 2. Ideas Borrowed from Open-Source 3rd-Party Slack Clients

| Open-Source Reference | Pattern Borrowed | How It Applies to `openidea-slack` |
| --- | --- | --- |
| [`xy3/slick`](https://github.com/xy3/slick) | `search.messages` (`sort=timestamp`, `sort_dir=desc`) as a cross-channel feed + extracting `thread_ts` from permalinks when omitted | Powers our Tier-2 batched real-time inbox + multi-channel delta poller |
| [`victor-develop/advanced-tasker`](https://github.com/victor-develop/advanced-tasker) (`08-slack-poller`) | Two-level polling with explicit thread promotion & cursor watermarks | Promotes only open or recently active threads to reply polling, ignoring dormant threads |
| [`raunakdoesdev/slack-mirror`](https://github.com/raunakdoesdev/slack-mirror) & [`wee-slack/wee-slack`](https://github.com/wee-slack/wee-slack) | Contiguous history watermarks, dual-path auth (`xoxc-` RTM + `client.counts` vs `xoxp-` REST) | Informs watermark tracking and future optional `xoxc-` fast path |
| [`Ship-Systems/Jarvis`](https://github.com/Ship-Systems/Jarvis) | Outbound Socket Mode (`xapp-`) for zero-polling push behind NAT | Already supported as Tier 2; automatically cancels all polling timers including search polling |

---

## 3. Phased Optimization Plan

### Phase 1 — Batched Multi-Channel Real-Time Notifications via `search.messages` (Commit 1)

- Add `slack_api::search_messages_sorted` (`sort=timestamp`, `sort_dir=desc`, `count≤100`) with permalink fallback for `thread_ts` and channel metadata extraction.
- Introduce `TIMER_SEARCH_POLL` (`slack-poll-search`, default **15s**, configurable via `searchPollIntervalSec`; canceled automatically in Socket Mode or if `search:read` scope is missing).
- Each search poll cycle executes at most **2 Tier-2 calls** (≈ 8 req/min, well under Tier 2's 20 req/min cap):
  1. **Workspace Inbox (`<@MY_UID> OR is:dm`):** Discovers new `@mentions`, 1:1/group DMs, and thread replies mentioning you across **all** conversations in ~15s, updating badges and firing desktop notifications once per new `ts`.
  2. **Batched Open/Pinned Channels (`in:#c1 OR in:#c2 ...`, up to 8 channels in 1 call):** Delivers live message updates across all open split tabs without consuming a single Tier-1 `conversations.history` slot.
- Keep `conversations.history` for initial loads, scroll-back pagination, explicit Refresh, and slower reconciliation (covering edits, deletes, and reactions not indexed by Slack search).

### Phase 2 — Per-Method Token-Bucket Rate Limiter, Burst/Decay Cadence & Thread Promotion (Commit 2)

- Introduce `src/rate_limit.rs` with isolated per-tier `RateBucket` buckets:
  - `History` (Tier 1: `conversations.history`, `conversations.replies`)
  - `Search` (Tier 2: `search.messages`, `search.files`)
  - `Metadata` (Tier 3: `users.*`, `conversations.info/members`, `emoji.list`, `files.info`)
  - `Write` (Tier 4: `chat.*`, `reactions.*`, `conversations.mark`)
- A 429 on `History` backs off **only** `History` (`TIMER_ACTIVE_POLL`), leaving `Search`, `Write`, and `Metadata` unblocked.
- **Activity-adaptive burst → decay cadence:**
  - Sending or receiving a message in a visible tab activates **burst mode** (`min(base, 10s)` for 60s, then `min(base, 20s)` for 60–180s).
  - Quiet/idle conversations decay smoothly (`base → 2× base → 3× base`, capped at `180s`) to cut wasted background calls.
- **Two-level thread promotion:** Only threads that are open/visible or had user send/mention activity within 30 minutes are eligible for `conversations.replies` polling.

### Phase 3 — Two-Phase Non-Blocking Micro-Batch Enrichment (Commit 3)

- **Phase 1 (immediate render, 1 HTTP call):** `sync_conversation_mode` and `load_older_messages` immediately merge newly fetched messages with already-cached users/avatars/emojis/thumbnails and push `TabSnapshot` to the UI **before** any enrichment HTTP requests run.
- **Bounded inline hydration + deferred micro-batch queue:**
  - Cap inline synchronous enrichment to a small budget (≤ 6 HTTP calls per turn, down from up to 90+), guaranteeing every Wasm turn finishes well under OpenIDEA's 5-second timeout.
  - Enqueue all remaining uncached users, avatars, custom emojis, and thumbnails onto deduplicated `VecDeque` queues drained via `TIMER_ENRICH_DRAIN` (`slack-enrich-drain`, `250ms` tick — OpenIDEA's minimum `events.schedule` interval, ≤ 4 HTTP calls per tick), pushing incremental UI updates as items resolve.
- **1-hour negative cache:** Cache missing/failing `users.info`, custom emojis, and thumbnail URLs for 1 hour so broken or non-existent assets generate **0** repeat network calls.

### Future Phases (Phase 4 & 5 Roadmap)

- **Phase 4 — Volatility-split `sync_workspace()` & sharded disk persistence:** Move channel-list/section sync to 30–60 min intervals and split `slack.state.v1` into dirty-flagged per-channel files (`channels/<key>.json`) + `users_cache.json`.
- **Phase 5 — Optional `xoxc-` RTM + `client.counts` fast path:** When a user authenticates with an `xoxc-` + `d` cookie session, upgrade automatically to `rtm.connect` WebSocket + `client.counts` + `subscriptions.thread.getView`.

---

## 4. Measured Before / After Results

*(Populated automatically from automated benchmark scenarios `scenario_31`, `scenario_32`, and `scenario_33` in `tests/integration_scenarios.rs`.)*

| Optimization | Workload / Metric | Before (Baseline) | After | Improvement |
| --- | --- | --- | --- | --- |
| **#1 Batched `search.messages`** | HTTP calls per sweep across 8 open tabs + background inbox | 8 (`conversations.history`) | **2** (`search.messages`) | **4.0× fewer HTTP calls (-75%)** |
| **#1 Batched `search.messages`** | Tier-1 `conversations.history` calls per sweep | 8 | **0** | **100% Tier-1 savings** |
| **#1 Batched `search.messages`** | Worst-case freshness across 8 open split tabs | 480s (8 × 60s) | **15s** | **32× faster** |
| **#1 Batched `search.messages`** | Background `@mention` / DM notification latency | ≥ 300s (no channel text) | **15s** | **≥ 20× faster** |
| **#2 Per-method rate buckets** | Unrelated methods (`Write`, `Search`) blocked by `History` 429 | 100% blocked (global lockout) | **0% blocked** (`Search` 15s, `Write` immediate) | **100% cross-bucket isolation** |
| **#2 Burst / decay cadence** | Active-chat reply poll interval (first 60s after send/recv) | 60s (static) | **10s** (burst) | **6.0× faster** |
| **#2 Burst / decay cadence** | Idle polling calls over 1 hour (1 quiet tab) | 60 polls/hr | **22 polls/hr** | **-63.3% idle API calls** |
| **#2 Two-level thread promotion** | Polled threads out of 25 discovered (2 active) | 25 threads/cycle | **2 threads/cycle** | **-92.0% thread calls** |
| **#3 Two-phase micro-batch enrichment** | HTTP calls before first `TabSnapshot` render (busy channel) | 61 blocking calls | **1** (`conversations.history`) | **61× faster time-to-first-render** |
| **#3 Two-phase micro-batch enrichment** | Max blocking HTTP calls in single Wasm turn (59 uncached assets) | 61 calls (risks 5s timeout) | **7 calls** (+ 14 deferred 4-call ticks) | **-88.5% blocking calls/turn** |
| **#3 Negative caching** | Repeat HTTP calls for missing users/emojis on subsequent sync | 1 per sync (unbounded retries) | **0** (1-hour TTL) | **-100% repeat miss calls** |

---

## 5. Push-Notification & Socket Transport Options to Revisit

### Why Native Slack Desktop Gets Socket Push While OAuth (`xoxp-`) Cannot

The native Slack Desktop app is an Electron wrapper around Slack's web client and authenticates under the hood with an internal **`xoxc-` session token + `xoxd-` (`d`) cookie** stored in its local Chromium profile. That session pair unlocks Slack's private first-party WebSocket (`rtm.connect` → `wss-primary.slack.com`) and bulk read-state APIs (`client.counts`, `subscriptions.thread.getView`).

By contrast, Slack retired `rtm.connect` for standard OAuth user/bot apps (`not_allowed_token_type`), leaving three viable push-notification architectures to revisit:

| Option | Mechanism | Latency | Credentials / Admin Needs | Pros & Trade-Offs |
| --- | --- | --- | --- | --- |
| **Option 1 — Slack Desktop Session (`xoxc-` + `d` cookie) + `rtm.connect`** | Open outbound RTM WebSocket (`rtm.connect`) + reconcile with `client.counts` & `subscriptions.thread.getView` *(same pattern as `wee-slack`, `slackdump`, `slack-mirror`)* | **< 1s true push** (messages, edits, reactions, channel & thread read cursors) | User pastes (or extracts) `xoxc-` + `xoxd-` cookie; **zero admin approval** | Closest to native Slack Desktop parity; trade-off is reliance on undocumented internal endpoints and periodic session rotation on sign-out/expiry |
| **Option 2 — BYO Personal Slack App with Socket Mode (`xapp-`)** | Official `apps.connections.open` outbound WebSocket (`wss-primary.slack.com`) with Events API subscriptions *(already wired as Tier 2 in `openidea-slack`)* | **< 1s true push** (`message.*`, `reaction_*`, `app_mention`) | App-Level Token (`xapp-`, `connections:write`) + workspace-installed app | Official, documented, works behind NAT without a public URL; trade-off is workspace admin approval on locked-down Enterprise Grid orgs and no user read-cursor events |
| **Option 3 — Passive Local "Wake-Up Hint" from Slack Desktop Disk Cache** | Watch Slack Desktop's local Chromium IndexedDB / LevelDB writes (`~/Library/Application Support/Slack/IndexedDB`, read-only `fs.read:` already declared for section sync) as an event-driven trigger to immediately run a targeted OAuth delta fetch | **~2–5s event-driven** (limited by Electron LevelDB flush cadence) | **Zero extra tokens or admin approval** (reuses existing OAuth `xoxp-` token + local read-only watch) | No undocumented Slack network APIs and no `xoxc-` extraction; trade-off is lazy disk flush delay, dependence on having Slack Desktop running locally, and coarse change granularity (wake-up signal rather than raw event payloads) |

### Suggested Evaluation Order Later

1. **First check Option 2 (`xapp-` Socket Mode):** Zero additional code needed — if a workspace permits installing a personal Socket Mode app, pasting `slack_app_token` enables `< 1s` push immediately and cancels all polling timers.
2. **If admin app installs are restricted and `< 1s` push is required:** Implement **Option 1** as an automatic fast path when `slack_cookie_d` (`xoxd-`) is configured (`rtm.connect` + `client.counts`), keeping the OAuth `xoxp-` path (Phases #1–#3) as the clean default.
3. **If strict OAuth-only credentials are desired with Slack Desktop already running:** Prototype **Option 3** using OpenIDEA's `events.watch-paths` on Slack Desktop's IndexedDB directory to trigger immediate `poll_search_delta()` / visible-tab syncs on file writes while stretching idle polling even further.

