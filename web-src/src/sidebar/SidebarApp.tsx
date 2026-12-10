import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import {
  BellIcon,
  BellOffIcon,
  BoltIcon,
  ChevronIcon,
  HashIcon,
  LockIcon,
  PinIcon,
  RefreshIcon,
  SearchIcon,
  SettingsIcon,
  SplitRightIcon,
  ThreadIcon,
  UserIcon,
} from "../shared/icons";
import {
  conversationKeyOf,
  threadKeyOf,
  type Conversation,
  type SidebarSnapshot,
  type ThreadSummary,
} from "../shared/types";

interface RowItem {
  key: string;
  title: string;
  subtitle?: string;
  kind: "channel" | "privateChannel" | "thread" | "dm" | "groupDm";
  unread: number;
  mentions: number;
  isPinned: boolean;
  isMuted: boolean;
  isRepoChannel?: boolean;
  online?: boolean;
  isOpen: boolean;
  replyCount?: number;
}

function send(op: Record<string, unknown>) {
  window.openidea?.postMessage(JSON.stringify(op));
}

function convToRow(c: Conversation, openSet: ReadonlySet<string>): RowItem {
  const key = conversationKeyOf(c);
  return {
    key,
    title: c.name,
    subtitle: c.latestPreview ?? c.topic ?? undefined,
    kind: c.kind,
    unread: c.unreadCount,
    mentions: c.mentionCount,
    isPinned: c.isPinned,
    isMuted: c.isMuted,
    isRepoChannel: c.isRepoChannel,
    online: c.kind === "dm" ? c.online : undefined,
    isOpen: openSet.has(key),
  };
}

function threadToRow(th: ThreadSummary, openSet: ReadonlySet<string>): RowItem {
  const key = threadKeyOf(th);
  return {
    key,
    title: `${th.channelName}: ${th.rootPreview || "Thread"}`,
    subtitle: `${th.rootAuthor} · ${th.replyCount} ${th.replyCount === 1 ? "reply" : "replies"}`,
    kind: "thread",
    unread: th.unreadCount,
    mentions: th.mentionCount,
    isPinned: th.isPinned,
    isMuted: th.isMuted,
    isOpen: openSet.has(key),
    replyCount: th.replyCount,
  };
}

export function SidebarApp({ initialSnapshot = null }: { initialSnapshot?: SidebarSnapshot | null }) {
  const [snapshot, setSnapshot] = useState<SidebarSnapshot | null>(initialSnapshot);
  const [workspaceInput, setWorkspaceInput] = useState(initialSnapshot?.workspaceHost ?? "");
  const [query, setQuery] = useState("");
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as { type?: string; snapshot?: SidebarSnapshot };
        if (msg.type === "state" && msg.snapshot) {
          setSnapshot(msg.snapshot);
          if (msg.snapshot.workspaceHost) {
            setWorkspaceInput((prev) => (prev ? prev : msg.snapshot!.workspaceHost ?? ""));
          }
        }
      } catch {
        // Ignore malformed envelopes.
      }
    });
    send({ op: "ready" });
  }, []);

  const openSet = useMemo(() => new Set(snapshot?.openTabKeys ?? []), [snapshot?.openTabKeys]);

  const sections = useMemo(() => {
    if (!snapshot) return [];
    const q = query.trim().toLowerCase();
    const matches = (row: RowItem) =>
      !q || row.title.toLowerCase().includes(q) || (row.subtitle?.toLowerCase().includes(q) ?? false);

    const channels = snapshot.channels.map((c) => convToRow(c, openSet)).filter(matches);
    const threads = snapshot.threads.map((t) => threadToRow(t, openSet)).filter(matches);
    const dms = snapshot.dms.map((d) => convToRow(d, openSet)).filter(matches);

    const all = [...channels, ...threads, ...dms];
    const pinned = all.filter((r) => r.isPinned);
    const mentions = all.filter((r) => !r.isMuted && (r.mentions > 0 || (r.kind === "dm" && r.unread > 0)));

    const result: { id: string; label: string; rows: RowItem[] }[] = [];
    if (pinned.length > 0) result.push({ id: "pinned", label: "Pinned", rows: pinned });
    if (mentions.length > 0) result.push({ id: "mentions", label: "Mentions & Unread", rows: mentions });
    result.push({ id: "channels", label: "Channels", rows: channels });
    result.push({ id: "threads", label: "Active Threads", rows: threads });
    result.push({ id: "dms", label: "Direct Messages", rows: dms });
    return result;
  }, [snapshot, openSet, query]);

  const flatRows = useMemo(() => {
    const out: RowItem[] = [];
    const seen = new Set<string>();
    for (const sec of sections) {
      if (collapsed[sec.id]) continue;
      for (const row of sec.rows) {
        if (!seen.has(row.key)) {
          seen.add(row.key);
          out.push(row);
        }
      }
    }
    return out;
  }, [sections, collapsed]);

  const handleSearchKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (flatRows.length === 0) return;
      const curIdx = flatRows.findIndex((r) => r.key === (selectedKey ?? snapshot?.activeTabKey));
      const delta = e.key === "ArrowDown" ? 1 : -1;
      const nextIdx = curIdx < 0 ? 0 : (curIdx + delta + flatRows.length) % flatRows.length;
      const target = flatRows[nextIdx]!;
      setSelectedKey(target.key);
      // Mirror AgentsView: arrowing previews the tab while keeping focus in the sidebar list.
      send({ op: "openConversation", key: target.key, focus: false, split: false });
    } else if (e.key === "Enter") {
      const targetKey = selectedKey ?? flatRows[0]?.key;
      if (targetKey) {
        e.preventDefault();
        send({ op: "openConversation", key: targetKey, focus: true, split: false });
      }
    } else if (e.key === "Escape" && query) {
      e.preventDefault();
      setQuery("");
    }
  };

  if (!snapshot) {
    return (
      <div className="sidebar">
        <div className="empty-state">Loading Slack workspace…</div>
      </div>
    );
  }

  const syncPill =
    snapshot.syncMode === "socketMode"
      ? { label: "Live", cls: "pill success" }
      : snapshot.syncMode === "demo"
        ? { label: "Demo", cls: "pill warning" }
        : snapshot.syncMode === "polling"
          ? { label: "Sync", cls: "pill" }
          : null;

  return (
    <div className="sidebar">
      <header className="sidebar-header">
        <span className="sidebar-title">{snapshot.workspace?.teamName ?? "Slack"}</span>
        {syncPill && <span className={syncPill.cls}>{syncPill.label}</span>}
        <div className="sidebar-actions">
          {snapshot.hasAppToken && !snapshot.demoMode && (
            <button
              type="button"
              className={`icon-btn ${snapshot.syncMode === "socketMode" ? "active" : ""}`}
              aria-label={snapshot.syncMode === "socketMode" ? "Disconnect Socket Mode" : "Connect Socket Mode"}
              title={snapshot.syncMode === "socketMode" ? "Disconnect Socket Mode" : "Connect Realtime Socket Mode"}
              onClick={() => send({ op: snapshot.syncMode === "socketMode" ? "disconnectSocket" : "connectSocket" })}
            >
              <BoltIcon />
            </button>
          )}
          <button
            type="button"
            className={`icon-btn ${snapshot.dndEnabled ? "active" : ""}`}
            aria-label={snapshot.dndEnabled ? "Disable Focus Mode" : "Enable Focus Mode"}
            title={snapshot.dndEnabled ? "Focus Mode active (click to resume badges)" : "Focus Mode (mute badges)"}
            onClick={() => send({ op: "toggleDnd" })}
          >
            {snapshot.dndEnabled ? <BellOffIcon /> : <BellIcon />}
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Sync Slack"
            title="Sync Now"
            onClick={() => send({ op: "refresh" })}
          >
            <RefreshIcon />
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Slack Settings"
            title="Slack Settings"
            onClick={() => send({ op: "openSettings" })}
          >
            <SettingsIcon />
          </button>
        </div>
      </header>

      {snapshot.lastError && (
        <div className="banner error" role="alert">
          <span>{snapshot.lastError}</span>
        </div>
      )}

      {snapshot.demoMode && (
        <div className="banner info">
          <span>Demo workspace active</span>
          <button type="button" className="btn" onClick={() => send({ op: "exitDemo" })}>
            Sign In
          </button>
        </div>
      )}

      {!snapshot.authenticated ? (
        <div className="onboarding">
          <h2>Connect Slack to OpenIDEA</h2>
          <p>
            Opens your default browser to sign in to Slack, then automatically returns here with your channels, active
            threads, and 1:1 DMs ready as splittable editor tabs.
          </p>
          <label className="onboarding-field">
            <span>Workspace host (optional, for Enterprise Grid)</span>
            <input
              type="text"
              className="onboarding-input"
              value={workspaceInput}
              placeholder="slack.com or org.enterprise.slack.com"
              aria-label="Slack workspace host"
              disabled={!!snapshot.signingIn}
              onChange={(e) => setWorkspaceInput(e.target.value)}
            />
          </label>
          <div className="onboarding-actions">
            <button
              type="button"
              className="btn primary"
              disabled={!!snapshot.signingIn}
              onClick={() =>
                send({
                  op: "startOAuth",
                  workspaceHost: workspaceInput.trim() || null,
                })
              }
            >
              {snapshot.signingIn ? "Waiting for Browser Sign-In…" : "Sign In with Slack"}
            </button>
            {snapshot.signingIn && (
              <div className="banner info" role="status">
                <span>Complete sign-in in your browser — OpenIDEA will connect automatically.</span>
              </div>
            )}
          </div>
          <div className="onboarding-secondary">
            <button type="button" className="btn" onClick={() => send({ op: "startSessionSignIn" })}>
              Paste Browser Session (xoxc / Cookie)
            </button>
            <button type="button" className="btn" onClick={() => send({ op: "openSettings" })}>
              Slack Settings & Secrets
            </button>
            <button type="button" className="btn" onClick={() => send({ op: "loadDemo" })}>
              Explore Demo Workspace
            </button>
          </div>
        </div>
      ) : (
        <>
          <div className="search-wrap">
            <SearchIcon />
            <input
              ref={searchRef}
              type="search"
              className="search-input"
              value={query}
              placeholder="Filter channels, threads, DMs…"
              aria-label="Filter Slack conversations"
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={handleSearchKeyDown}
            />
          </div>

          <div className="sidebar-list" role="tree" aria-label="Slack conversations">
            {sections.map((section) => {
              const isCollapsed = !!collapsed[section.id];
              return (
                <div className="section" key={section.id}>
                  <button
                    type="button"
                    className="section-header"
                    aria-expanded={!isCollapsed}
                    onClick={() => setCollapsed((c) => ({ ...c, [section.id]: !c[section.id] }))}
                  >
                    <ChevronIcon expanded={!isCollapsed} size={11} />
                    <span>{section.label}</span>
                    <span className="section-count">{section.rows.length}</span>
                  </button>
                  {!isCollapsed &&
                    section.rows.map((row) => {
                      const active = (selectedKey ?? snapshot.activeTabKey) === row.key;
                      const hasMention = !row.isMuted && (row.mentions > 0 || (row.kind === "dm" && row.unread > 0));
                      const hasUnread = !row.isMuted && row.unread > 0;
                      return (
                        <div
                          key={`${section.id}:${row.key}`}
                          role="treeitem"
                          aria-selected={active}
                          className={`conv-row ${active ? "selected" : ""} ${hasUnread ? "unread" : ""} ${
                            row.isMuted ? "muted" : ""
                          }`}
                          onClick={() => {
                            setSelectedKey(row.key);
                            send({ op: "openConversation", key: row.key, focus: false, split: false });
                          }}
                          onDoubleClick={() => {
                            setSelectedKey(row.key);
                            send({ op: "openConversation", key: row.key, focus: true, split: false });
                          }}
                        >
                          <span className="conv-icon">
                            {row.kind === "privateChannel" ? (
                              <LockIcon />
                            ) : row.kind === "thread" ? (
                              <ThreadIcon />
                            ) : row.kind === "dm" || row.kind === "groupDm" ? (
                              row.online !== undefined ? (
                                <span className={`dot ${row.online ? "online" : "offline"}`} />
                              ) : (
                                <UserIcon />
                              )
                            ) : (
                              <HashIcon />
                            )}
                          </span>

                          <div className="conv-main">
                            <div className="conv-top">
                              <span className="conv-name">{row.title}</span>
                              {row.isRepoChannel && <span className="pill">repo</span>}
                            </div>
                            {row.subtitle && <span className="conv-sub">{row.subtitle}</span>}
                          </div>

                          {!snapshot.dndEnabled && hasMention ? (
                            <span className="pill accent" aria-label={`${row.mentions || row.unread} mentions`}>
                              {row.mentions || row.unread}
                            </span>
                          ) : !snapshot.dndEnabled && hasUnread ? (
                            <span className="dot unread" aria-label={`${row.unread} unread`} />
                          ) : null}

                          <div className="conv-row-actions">
                            <button
                              type="button"
                              className="icon-btn"
                              aria-label={`Open ${row.title} in Split Right`}
                              title="Open in Split Right"
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "openConversation", key: row.key, focus: true, split: true });
                              }}
                            >
                              <SplitRightIcon size={13} />
                            </button>
                            <button
                              type="button"
                              className={`icon-btn ${row.isPinned ? "active" : ""}`}
                              aria-label={row.isPinned ? `Unpin ${row.title}` : `Pin ${row.title}`}
                              title={row.isPinned ? "Unpin" : "Pin"}
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "togglePin", key: row.key });
                              }}
                            >
                              <PinIcon size={13} />
                            </button>
                            <button
                              type="button"
                              className={`icon-btn ${row.isMuted ? "active" : ""}`}
                              aria-label={row.isMuted ? `Unmute ${row.title}` : `Mute ${row.title}`}
                              title={row.isMuted ? "Unmute" : "Mute"}
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "toggleMute", key: row.key });
                              }}
                            >
                              <BellOffIcon size={13} />
                            </button>
                          </div>
                        </div>
                      );
                    })}
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
