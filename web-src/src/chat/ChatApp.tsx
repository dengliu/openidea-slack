import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Avatar } from "../shared/Avatar";
import { formatReactionEmoji, resolveSlackEmoji } from "../shared/emoji";
import {
  expandSlackMrkdwn,
  formatSlackTimestamp,
  parseMessageBlocks,
} from "../shared/format";
import {
  BellOffIcon,
  CloseIcon,
  CodeIcon,
  DiffIcon,
  ExternalLinkIcon,
  HashIcon,
  LockIcon,
  PinIcon,
  RefreshIcon,
  SearchIcon,
  SendIcon,
  SparkIcon,
  ThreadIcon,
  UserIcon,
} from "../shared/icons";
import type { Message, TabSnapshot, UserView } from "../shared/types";

function send(op: Record<string, unknown>) {
  window.openidea?.postMessage(JSON.stringify(op));
}

export function ChatApp({ initialSnapshot = null }: { initialSnapshot?: TabSnapshot | null }) {
  const [snapshot, setSnapshot] = useState<TabSnapshot | null>(initialSnapshot);
  const [draft, setDraft] = useState(initialSnapshot?.draft.text ?? "");
  const [replyBroadcast, setReplyBroadcast] = useState(initialSnapshot?.draft.replyBroadcast ?? false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const streamEndRef = useRef<HTMLDivElement>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const findInputRef = useRef<HTMLInputElement>(null);
  const lastSyncedDraftRef = useRef<string>(initialSnapshot?.draft.text ?? "");

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as {
          type?: string;
          snapshot?: TabSnapshot;
          snippet?: string;
          message?: string;
        };
        if (msg.type === "state" && msg.snapshot) {
          setSnapshot(msg.snapshot);
          // Hydrate composer when a new remote/agent draft arrives or when the composer matches last synced draft.
          if (msg.snapshot.draft.text !== lastSyncedDraftRef.current) {
            lastSyncedDraftRef.current = msg.snapshot.draft.text;
            setDraft(msg.snapshot.draft.text);
            setReplyBroadcast(msg.snapshot.draft.replyBroadcast);
          }
          setErrorBanner(msg.snapshot.lastError ?? null);
        } else if (msg.type === "selectionAttached" && typeof msg.snippet === "string") {
          setDraft((prev) => {
            const next = prev.trim() ? `${prev}\n\n${msg.snippet}` : msg.snippet!;
            lastSyncedDraftRef.current = next;
            send({ op: "saveDraft", text: next, replyBroadcast });
            return next;
          });
          composerRef.current?.focus();
        } else if (msg.type === "error" && typeof msg.message === "string") {
          setErrorBanner(msg.message);
        }
      } catch {
        // Ignore malformed envelopes.
      }
    });

    window.openidea?.tab?.onChange((tabState) => {
      if (tabState.visible) {
        send({ op: "ready" });
      }
    });
    send({ op: "ready" });
  }, []);

  // Cmd/Ctrl+F opens in-tab message filter (matching Agents' SessionEditor FindBar).
  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        setFindOpen(true);
        setTimeout(() => findInputRef.current?.focus(), 0);
      } else if (e.key === "Escape" && findOpen) {
        e.preventDefault();
        setFindOpen(false);
        setFindQuery("");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [findOpen]);

  useEffect(() => {
    streamEndRef.current?.scrollIntoView?.({ block: "end" });
  }, [snapshot?.messages.length]);

  const filteredMessages = useMemo(() => {
    const msgs = snapshot?.messages ?? [];
    const q = findQuery.trim().toLowerCase();
    if (!q) return msgs;
    return msgs.filter(
      (m) => m.text.toLowerCase().includes(q) || m.authorName.toLowerCase().includes(q),
    );
  }, [snapshot?.messages, findQuery]);

  const handleDraftChange = (next: string) => {
    setDraft(next);
    lastSyncedDraftRef.current = next;
    send({ op: "saveDraft", text: next, replyBroadcast });
  };

  const handleSend = () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    send({ op: "sendMessage", text: trimmed, replyBroadcast });
    setDraft("");
    lastSyncedDraftRef.current = "";
    setReplyBroadcast(false);
  };

  const handleComposerKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      handleSend();
    }
  };

  if (!snapshot) {
    return (
      <div className="chat-root">
        <div className="empty-state">Loading conversation…</div>
      </div>
    );
  }

  const isThread = snapshot.kind === "thread";
  const isDm = snapshot.kind === "dm";
  const peer = snapshot.peerProfile ?? null;
  const peerStatusGlyph = resolveSlackEmoji(peer?.statusEmoji);
  const headerIcon =
    isDm && peer ? (
      <Avatar
        name={peer.displayName}
        src={peer.avatarDataUrl}
        size="sm"
        online={peer.online}
        dndSnoozed={peer.dndSnoozed}
        showPresence
      />
    ) : snapshot.kind === "privateChannel" ? (
      <LockIcon />
    ) : isThread ? (
      <ThreadIcon />
    ) : snapshot.kind === "dm" || snapshot.kind === "groupDm" ? (
      <UserIcon />
    ) : (
      <HashIcon />
    );

  return (
    <div className="chat-root">
      <header className="chat-header">
        <div className="chat-header-meta">
          <div className="chat-header-title">
            {headerIcon}
            <span>{snapshot.title}</span>
            {snapshot.online !== null && snapshot.online !== undefined && (
              <span
                className={`dot ${snapshot.online ? "online" : "offline"}`}
                aria-label={snapshot.online ? "Online" : "Offline"}
              />
            )}
            {peerStatusGlyph && (
              <span
                className="status-emoji"
                title={[peerStatusGlyph, peer?.statusText].filter(Boolean).join(" ")}
              >
                {peerStatusGlyph}
              </span>
            )}
            {snapshot.demoMode && <span className="pill warning">Demo</span>}
          </div>
          {snapshot.subtitle && <div className="chat-header-sub">{snapshot.subtitle}</div>}
        </div>

        <div className="chat-header-actions">
          <button
            type="button"
            className="btn"
            title="Start a pre-filled Coding Agent task from this conversation"
            onClick={() => send({ op: "investigateInAgent" })}
          >
            <SparkIcon size={13} />
            <span>Investigate in Agent</span>
          </button>
          <button
            type="button"
            className={`icon-btn ${findOpen ? "active" : ""}`}
            aria-label="Find in conversation"
            title="Find in conversation (Cmd/Ctrl+F)"
            onClick={() => {
              setFindOpen((o) => !o);
              setTimeout(() => findInputRef.current?.focus(), 0);
            }}
          >
            <SearchIcon />
          </button>
          <button
            type="button"
            className={`icon-btn ${snapshot.isPinned ? "active" : ""}`}
            aria-label={snapshot.isPinned ? "Unpin conversation" : "Pin conversation"}
            title={snapshot.isPinned ? "Unpin" : "Pin"}
            onClick={() => send({ op: "togglePin" })}
          >
            <PinIcon />
          </button>
          <button
            type="button"
            className={`icon-btn ${snapshot.isMuted ? "active" : ""}`}
            aria-label={snapshot.isMuted ? "Unmute conversation" : "Mute conversation"}
            title={snapshot.isMuted ? "Unmute" : "Mute"}
            onClick={() => send({ op: "toggleMute" })}
          >
            <BellOffIcon />
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Refresh messages"
            title="Refresh messages"
            onClick={() => send({ op: "refresh" })}
          >
            <RefreshIcon />
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Open in Slack"
            title="Open in Slack"
            onClick={() => send({ op: "openInSlack", url: null })}
          >
            <ExternalLinkIcon />
          </button>
        </div>
      </header>

      {findOpen && (
        <div className="find-bar">
          <SearchIcon />
          <input
            ref={findInputRef}
            type="search"
            value={findQuery}
            placeholder="Filter messages in this conversation…"
            aria-label="Filter messages"
            onChange={(e) => setFindQuery(e.target.value)}
          />
          <span className="pill">{filteredMessages.length} matches</span>
          <button
            type="button"
            className="icon-btn"
            aria-label="Close find bar"
            onClick={() => {
              setFindOpen(false);
              setFindQuery("");
            }}
          >
            <CloseIcon />
          </button>
        </div>
      )}

      {errorBanner && (
        <div className="banner error" role="alert">
          <span>{errorBanner}</span>
          <button type="button" className="icon-btn" aria-label="Dismiss error" onClick={() => setErrorBanner(null)}>
            <CloseIcon size={12} />
          </button>
        </div>
      )}

      <div className="chat-stream" role="log" aria-label={snapshot.title}>
        {filteredMessages.length === 0 ? (
          <div className="empty-state">
            {findQuery ? "No messages match your filter." : "No messages in this conversation yet."}
          </div>
        ) : (
          filteredMessages.map((msg) => (
            <MessageRow
              key={msg.ts}
              msg={msg}
              users={snapshot.users}
              userProfiles={snapshot.userProfiles ?? {}}
              isThreadTab={isThread}
              onOpenThread={(split) =>
                send({ op: "openThread", channelId: msg.channelId, threadTs: msg.ts, split })
              }
            />
          ))
        )}
        <div ref={streamEndRef} />
      </div>

      <div className="composer-wrap">
        {snapshot.draft.fromAgent && draft.trim().length > 0 && (
          <div className="agent-draft-banner" role="status">
            <span>Drafted by AI Agent — review carefully before sending to Slack.</span>
            <button
              type="button"
              className="btn"
              onClick={() => send({ op: "clearAgentDraftFlag" })}
            >
              Acknowledge
            </button>
          </div>
        )}

        <div className="composer-box">
          <textarea
            ref={composerRef}
            className="composer-input"
            value={draft}
            placeholder={
              isThread
                ? `Reply in thread (${snapshot.channelName})…`
                : `Message ${snapshot.title}…`
            }
            aria-label="Message composer"
            onChange={(e) => handleDraftChange(e.target.value)}
            onKeyDown={handleComposerKeyDown}
          />
          <div className="composer-bar">
            <div className="composer-left">
              <button
                type="button"
                className="btn"
                title="Insert active editor @file:line reference or selection"
                onClick={() => send({ op: "attachActiveSelection" })}
              >
                <CodeIcon size={13} />
                <span>Attach @file:line</span>
              </button>
              {isThread && (
                <label className="broadcast-toggle">
                  <input
                    type="checkbox"
                    checked={replyBroadcast}
                    onChange={(e) => {
                      const next = e.target.checked;
                      setReplyBroadcast(next);
                      send({ op: "saveDraft", text: draft, replyBroadcast: next });
                    }}
                  />
                  <span>Also send to {snapshot.channelName}</span>
                </label>
              )}
            </div>
            <button
              type="button"
              className="btn primary"
              disabled={draft.trim().length === 0}
              onClick={handleSend}
            >
              <SendIcon size={13} />
              <span>Send</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function MessageRow({
  msg,
  users,
  userProfiles,
  isThreadTab,
  onOpenThread,
}: {
  msg: Message;
  users: Record<string, string>;
  userProfiles: Record<string, UserView>;
  isThreadTab: boolean;
  onOpenThread: (split: boolean) => void;
}) {
  const blocks = useMemo(() => parseMessageBlocks(msg.text), [msg.text]);
  const profile = userProfiles[msg.userId];
  const statusGlyph = resolveSlackEmoji(profile?.statusEmoji);
  const statusTooltip = [statusGlyph, profile?.statusText].filter(Boolean).join(" ");
  const replyUserIds = (msg.replyUsers ?? []).slice(0, 4);

  return (
    <article className={`msg ${msg.mentionsMe ? "mention" : ""}`}>
      <div className="msg-avatar-slot">
        <Avatar
          name={profile?.displayName ?? msg.authorName}
          src={profile?.avatarDataUrl}
          size="md"
          online={!!profile?.online}
          dndSnoozed={!!profile?.dndSnoozed}
          showPresence={!!profile}
        />
      </div>
      <div className="msg-body">
        <div className="msg-meta">
          <span className="msg-author">{profile?.displayName ?? msg.authorName}</span>
          {statusGlyph && (
            <span
              className="status-emoji"
              title={statusTooltip || undefined}
              aria-label={profile?.statusText ? `Status: ${profile.statusText}` : "Custom status"}
            >
              {statusGlyph}
            </span>
          )}
          <time className="msg-time">{formatSlackTimestamp(msg.ts)}</time>
        </div>

        {blocks.map((block, idx) =>
          block.kind === "code" ? (
            <div className="code-block" key={idx}>
              <div className="code-block-bar">
                <span>{block.language || "code"}</span>
                <button
                  type="button"
                  className="btn"
                  onClick={() => void navigator.clipboard?.writeText(block.code)}
                >
                  Copy
                </button>
              </div>
              <pre>
                <code>{block.code}</code>
              </pre>
            </div>
          ) : (
            <p className="msg-prose" key={idx}>
              {expandSlackMrkdwn(block.text, users)}
            </p>
          ),
        )}

        {(msg.codeAnchors.length > 0 || msg.diffBlocks.length > 0) && (
          <div className="anchor-row">
            {msg.codeAnchors.map((a) => (
              <button
                type="button"
                key={a.label}
                className="anchor-chip"
                title={`Jump to ${a.path}:${a.line} in OpenIDEA`}
                onClick={() => send({ op: "openLocation", path: a.path, line: a.line, column: a.column ?? null })}
              >
                <CodeIcon size={12} />
                <span>{a.label}</span>
              </button>
            ))}
            {msg.diffBlocks.map((d, i) => (
              <button
                type="button"
                key={`${d.title}:${i}`}
                className="anchor-chip"
                title="Open proposed patch in OpenIDEA Diff Viewer"
                onClick={() =>
                  send({
                    op: "openDiff",
                    title: d.title,
                    fileName: d.fileName ?? null,
                    left: d.left,
                    right: d.right,
                  })
                }
              >
                <DiffIcon size={12} />
                <span>Open in Diff Viewer</span>
              </button>
            ))}
          </div>
        )}

        <div className="msg-footer">
          {msg.reactions.map((r) => (
            <button
              type="button"
              key={r.name}
              className={`reaction-pill ${r.reactedByMe ? "mine" : ""}`}
              aria-label={`:${r.name}: ${r.count}`}
              title={`:${r.name}:`}
              onClick={() =>
                send({ op: "toggleReaction", ts: msg.ts, name: r.name, add: !r.reactedByMe })
              }
            >
              <span>{formatReactionEmoji(r.name)}</span>
              <span>{r.count}</span>
            </button>
          ))}
          {!isThreadTab && (
            <button
              type="button"
              className="thread-link"
              onClick={(e) => onOpenThread(!e.altKey)}
              title="Open thread as a split editor tab (Alt+Click for active group)"
            >
              {replyUserIds.length > 0 ? (
                <span className="reply-avatars" aria-hidden="true">
                  {replyUserIds.map((uid) => {
                    const rp = userProfiles[uid];
                    return (
                      <Avatar
                        key={uid}
                        name={rp?.displayName ?? users[uid] ?? uid}
                        src={rp?.avatarDataUrl}
                        size="xs"
                      />
                    );
                  })}
                </span>
              ) : (
                <ThreadIcon size={13} />
              )}
              <span>
                {msg.replyCount > 0
                  ? `${msg.replyCount} ${msg.replyCount === 1 ? "reply" : "replies"} · Open Thread Tab`
                  : "Reply in Thread"}
              </span>
            </button>
          )}
        </div>
      </div>
    </article>
  );
}
