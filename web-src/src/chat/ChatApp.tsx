import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Avatar } from "../shared/Avatar";
import {
  detectEmojiTrigger,
  detectMentionTrigger,
  insertCodeBlock,
  insertDivider,
  insertFormattedLink,
  serializeMentionsForSlack,
  toggleInlineWrap,
  toggleLinePrefix,
  toggleUnderline,
  type TextEditResult,
} from "../shared/composerFormat";
import { formatReactionEmoji, resolveSlackEmoji, searchEmojis, type EmojiEntry } from "../shared/emoji";
import { formatSlackTimestamp } from "../shared/format";
import {
  AtIcon,
  BellOffIcon,
  BulletListIcon,
  ChevronIcon,
  CloseIcon,
  CodeBlockIcon,
  CodeIcon,
  DiffIcon,
  DividerIcon,
  ExternalLinkIcon,
  HashIcon,
  LinkIcon,
  LockIcon,
  OrderedListIcon,
  ParagraphIcon,
  PinIcon,
  PlusIcon,
  QuoteIcon,
  RefreshIcon,
  SearchIcon,
  SendIcon,
  SmileIcon,
  SparkIcon,
  ThreadIcon,
  UserIcon,
} from "../shared/icons";
import { SlackMarkdown } from "../shared/markdown";
import type { Message, TabSnapshot, UserView } from "../shared/types";
import { EmojiPicker } from "./EmojiPicker";
import { buildMentionOptions, MentionPopover, type MentionOption } from "./MentionPopover";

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

  // Slack composer UI state
  const [formattingOpen, setFormattingOpen] = useState(true);
  const [headingMenuOpen, setHeadingMenuOpen] = useState(false);
  const [attachMenuOpen, setAttachMenuOpen] = useState(false);
  const [emojiPickerOpen, setEmojiPickerOpen] = useState(false);
  const [linkPopoverOpen, setLinkPopoverOpen] = useState(false);
  const [linkText, setLinkText] = useState("");
  const [linkUrl, setLinkUrl] = useState("");
  const [reactionPickerTs, setReactionPickerTs] = useState<string | null>(null);

  // Inline `@` mention and `:emoji` autocomplete triggers
  const [mentionTrigger, setMentionTrigger] = useState<{ start: number; end: number; query: string } | null>(null);
  const [mentionActiveIdx, setMentionActiveIdx] = useState(0);
  const [emojiTrigger, setEmojiTrigger] = useState<{ start: number; end: number; query: string } | null>(null);
  const [emojiActiveIdx, setEmojiActiveIdx] = useState(0);

  const selectedMentionsRef = useRef<Map<string, string>>(new Map());
  const requestedMentionsForRef = useRef<string | null>(null);
  const pendingSelectionRef = useRef<{ start: number; end: number } | null>(null);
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

  // Close floating popovers when clicking outside.
  useEffect(() => {
    if (!headingMenuOpen && !attachMenuOpen && !emojiPickerOpen && !linkPopoverOpen && !reactionPickerTs) {
      return;
    }
    const onDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target?.closest(
          ".emoji-picker, .composer-popover, .heading-menu, .attach-menu, .link-popover, .toolbar-btn, .composer-action-btn, .add-reaction-btn",
        )
      ) {
        return;
      }
      setHeadingMenuOpen(false);
      setAttachMenuOpen(false);
      setEmojiPickerOpen(false);
      setLinkPopoverOpen(false);
      setReactionPickerTs(null);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [headingMenuOpen, attachMenuOpen, emojiPickerOpen, linkPopoverOpen, reactionPickerTs]);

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

  // Build fallback mention candidate pool from mentionCandidates or userProfiles + users map.
  const mentionPool = useMemo<UserView[]>(() => {
    if (!snapshot) return [];
    if (snapshot.mentionCandidates && snapshot.mentionCandidates.length > 0) {
      return snapshot.mentionCandidates;
    }
    const out: UserView[] = [];
    const seen = new Set<string>();
    for (const profile of Object.values(snapshot.userProfiles ?? {})) {
      seen.add(profile.id);
      out.push(profile);
    }
    for (const [id, displayName] of Object.entries(snapshot.users)) {
      if (!seen.has(id)) {
        out.push({
          id,
          username: displayName.toLowerCase().replace(/\s+/g, ""),
          displayName,
          online: false,
          dndSnoozed: false,
          isBot: false,
        });
      }
    }
    return out;
  }, [snapshot]);

  const mentionOptions = useMemo<MentionOption[]>(() => {
    if (!mentionTrigger || !snapshot) return [];
    const includeBroadcasts = snapshot.kind !== "dm";
    return buildMentionOptions(
      mentionPool,
      snapshot.currentUserId,
      mentionTrigger.query,
      includeBroadcasts,
    );
  }, [mentionTrigger, mentionPool, snapshot]);

  const inlineEmojiOptions = useMemo<EmojiEntry[]>(() => {
    if (!emojiTrigger) return [];
    return searchEmojis(emojiTrigger.query, 8);
  }, [emojiTrigger]);

  // Lazily hydrate channel members when the user triggers `@` mentions.
  useEffect(() => {
    if (!mentionTrigger || !snapshot || snapshot.demoMode) return;
    if (requestedMentionsForRef.current === snapshot.channelId) return;
    requestedMentionsForRef.current = snapshot.channelId;
    send({ op: "loadMentions" });
  }, [mentionTrigger, snapshot]);

  const filteredMessages = useMemo(() => {
    const msgs = snapshot?.messages ?? [];
    const q = findQuery.trim().toLowerCase();
    if (!q) return msgs;
    return msgs.filter(
      (m) => m.text.toLowerCase().includes(q) || m.authorName.toLowerCase().includes(q),
    );
  }, [snapshot?.messages, findQuery]);

  const syncInlineTriggers = (value: string, caret: number) => {
    const mt = detectMentionTrigger(value, caret);
    if (mt) {
      setMentionTrigger(mt);
      setMentionActiveIdx(0);
      setEmojiTrigger(null);
      return;
    }
    setMentionTrigger(null);
    const et = detectEmojiTrigger(value, caret);
    if (et) {
      setEmojiTrigger(et);
      setEmojiActiveIdx(0);
    } else {
      setEmojiTrigger(null);
    }
  };

  useLayoutEffect(() => {
    const sel = pendingSelectionRef.current;
    if (!sel) return;
    pendingSelectionRef.current = null;
    const el = composerRef.current;
    if (el) {
      el.focus();
      el.setSelectionRange(sel.start, sel.end);
    }
  }, [draft]);

  const applyEdit = (edit: TextEditResult) => {
    pendingSelectionRef.current = { start: edit.selectionStart, end: edit.selectionEnd };
    setDraft(edit.value);
    lastSyncedDraftRef.current = edit.value;
    send({ op: "saveDraft", text: edit.value, replyBroadcast });
    syncInlineTriggers(edit.value, edit.selectionEnd);
  };

  const getSelection = (): [number, number] => {
    const el = composerRef.current;
    if (!el) return [draft.length, draft.length];
    return [el.selectionStart ?? draft.length, el.selectionEnd ?? draft.length];
  };

  const handleDraftChange = (next: string, caret: number) => {
    setDraft(next);
    lastSyncedDraftRef.current = next;
    send({ op: "saveDraft", text: next, replyBroadcast });
    syncInlineTriggers(next, caret);
  };

  const handleSelectMention = (opt: MentionOption) => {
    if (!mentionTrigger) return;
    const cleanLabel = opt.isBroadcast ? opt.label : (opt.user?.displayName ?? opt.label.replace(/\s+\(you\)$/, ""));
    selectedMentionsRef.current.set(cleanLabel, opt.slackToken);
    const insertion = `@${cleanLabel} `;
    const next = draft.slice(0, mentionTrigger.start) + insertion + draft.slice(mentionTrigger.end);
    const cursor = mentionTrigger.start + insertion.length;
    setMentionTrigger(null);
    applyEdit({ value: next, selectionStart: cursor, selectionEnd: cursor });
  };

  const handleSelectInlineEmoji = (entry: EmojiEntry) => {
    if (!emojiTrigger) return;
    const insertion = `${entry.emoji} `;
    const next = draft.slice(0, emojiTrigger.start) + insertion + draft.slice(emojiTrigger.end);
    const cursor = emojiTrigger.start + insertion.length;
    setEmojiTrigger(null);
    applyEdit({ value: next, selectionStart: cursor, selectionEnd: cursor });
  };

  const handleInsertEmojiAtCursor = (entry: EmojiEntry) => {
    const [start, end] = getSelection();
    const insertion = entry.emoji;
    const next = draft.slice(0, start) + insertion + draft.slice(end);
    const cursor = start + insertion.length;
    setEmojiPickerOpen(false);
    applyEdit({ value: next, selectionStart: cursor, selectionEnd: cursor });
  };

  const handleTriggerMentionButton = () => {
    const [start, end] = getSelection();
    const before = draft.slice(0, start);
    const needsSpace = before.length > 0 && !/[\s([{-]$/.test(before);
    const insertion = needsSpace ? " @" : "@";
    const next = draft.slice(0, start) + insertion + draft.slice(end);
    const cursor = start + insertion.length;
    setEmojiPickerOpen(false);
    setAttachMenuOpen(false);
    setLinkPopoverOpen(false);
    applyEdit({ value: next, selectionStart: cursor, selectionEnd: cursor });
  };

  const handleOpenLinkPopover = () => {
    const [start, end] = getSelection();
    const sel = draft.slice(start, end);
    setLinkText(sel);
    setLinkUrl("");
    setLinkPopoverOpen((o) => !o);
    setHeadingMenuOpen(false);
  };

  const handleSubmitLink = () => {
    if (!linkUrl.trim()) return;
    const [start, end] = getSelection();
    const edit = insertFormattedLink(draft, start, end, linkUrl, linkText);
    setLinkPopoverOpen(false);
    setLinkText("");
    setLinkUrl("");
    applyEdit(edit);
  };

  const handleSend = () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    const wireText = serializeMentionsForSlack(trimmed, selectedMentionsRef.current, mentionPool);
    send({ op: "sendMessage", text: wireText, replyBroadcast });
    setDraft("");
    lastSyncedDraftRef.current = "";
    selectedMentionsRef.current.clear();
    setMentionTrigger(null);
    setEmojiTrigger(null);
    setReplyBroadcast(false);
  };

  const handleComposerKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    // 1. Mention autocomplete navigation
    if (mentionTrigger && mentionOptions.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setMentionActiveIdx((i) => (i + 1) % mentionOptions.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setMentionActiveIdx((i) => (i - 1 + mentionOptions.length) % mentionOptions.length);
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const chosen = mentionOptions[mentionActiveIdx] ?? mentionOptions[0];
        if (chosen) handleSelectMention(chosen);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setMentionTrigger(null);
        return;
      }
    }

    // 2. Inline `:emoji` autocomplete navigation
    if (emojiTrigger && inlineEmojiOptions.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setEmojiActiveIdx((i) => (i + 1) % inlineEmojiOptions.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setEmojiActiveIdx((i) => (i - 1 + inlineEmojiOptions.length) % inlineEmojiOptions.length);
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const chosen = inlineEmojiOptions[emojiActiveIdx] ?? inlineEmojiOptions[0];
        if (chosen) handleSelectInlineEmoji(chosen);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setEmojiTrigger(null);
        return;
      }
    }

    // 3. Rich formatting shortcuts (matching Slack Desktop)
    if (e.metaKey || e.ctrlKey) {
      const k = e.key.toLowerCase();
      if (k === "b" && !e.shiftKey) {
        e.preventDefault();
        const [s, en] = getSelection();
        applyEdit(toggleInlineWrap(draft, s, en, "*"));
        return;
      }
      if (k === "i" && !e.shiftKey) {
        e.preventDefault();
        const [s, en] = getSelection();
        applyEdit(toggleInlineWrap(draft, s, en, "_"));
        return;
      }
      if (k === "x" && e.shiftKey) {
        e.preventDefault();
        const [s, en] = getSelection();
        applyEdit(toggleInlineWrap(draft, s, en, "~"));
        return;
      }
      if (k === "c" && e.shiftKey && !e.altKey) {
        e.preventDefault();
        const [s, en] = getSelection();
        applyEdit(toggleInlineWrap(draft, s, en, "`", "code"));
        return;
      }
      if (k === "u" && e.shiftKey) {
        e.preventDefault();
        handleOpenLinkPopover();
        return;
      }
    }

    // 4. Enter to send (Shift+Enter inserts newline)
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
              reactionPickerOpen={reactionPickerTs === msg.ts}
              onToggleReactionPicker={() =>
                setReactionPickerTs((cur) => (cur === msg.ts ? null : msg.ts))
              }
              onAddReaction={(emojiName) => {
                send({ op: "toggleReaction", ts: msg.ts, name: emojiName, add: true });
                setReactionPickerTs(null);
              }}
              onOpenUrl={(url) => send({ op: "openInSlack", url })}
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

        <div className="composer-anchor">
          {mentionTrigger && mentionOptions.length > 0 && (
            <MentionPopover
              options={mentionOptions}
              activeIndex={mentionActiveIdx}
              onHover={setMentionActiveIdx}
              onSelect={handleSelectMention}
            />
          )}

          {emojiTrigger && inlineEmojiOptions.length > 0 && (
            <div className="mention-popover emoji-autocomplete" role="listbox" aria-label="Emoji suggestions">
              {inlineEmojiOptions.map((entry, idx) => (
                <button
                  key={entry.name}
                  type="button"
                  role="option"
                  aria-selected={idx === emojiActiveIdx}
                  className={`mention-row ${idx === emojiActiveIdx ? "active" : ""}`}
                  onMouseEnter={() => setEmojiActiveIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    handleSelectInlineEmoji(entry);
                  }}
                >
                  <span className="emoji-auto-glyph">{entry.emoji}</span>
                  <span className="mention-primary">:{entry.name}:</span>
                  {idx === emojiActiveIdx && <kbd className="mention-enter-hint">Enter</kbd>}
                </button>
              ))}
            </div>
          )}

          {emojiPickerOpen && (
            <div className="composer-popover emoji-popover-anchor">
              <EmojiPicker title="Insert emoji" onSelect={handleInsertEmojiAtCursor} />
            </div>
          )}

          {linkPopoverOpen && (
            <form
              className="composer-popover link-popover"
              onSubmit={(e) => {
                e.preventDefault();
                handleSubmitLink();
              }}
            >
              <div className="menu-heading">Add link</div>
              <input
                type="text"
                className="section-inline-input"
                placeholder="Link text (optional)"
                aria-label="Link text"
                value={linkText}
                onChange={(e) => setLinkText(e.target.value)}
              />
              <input
                type="url"
                className="section-inline-input"
                placeholder="https://…"
                aria-label="Link URL"
                autoFocus
                value={linkUrl}
                onChange={(e) => setLinkUrl(e.target.value)}
              />
              <div className="link-popover-actions">
                <button type="button" className="btn" onClick={() => setLinkPopoverOpen(false)}>
                  Cancel
                </button>
                <button type="submit" className="btn primary" disabled={!linkUrl.trim()}>
                  Save link
                </button>
              </div>
            </form>
          )}

          {attachMenuOpen && (
            <div className="composer-popover attach-menu" role="menu" aria-label="Insert attachment">
              <button
                type="button"
                className="menu-item"
                role="menuitem"
                onClick={() => {
                  setAttachMenuOpen(false);
                  send({ op: "attachActiveSelection" });
                }}
              >
                <span>Attach @file:line</span>
              </button>
              <button
                type="button"
                className="menu-item"
                role="menuitem"
                onClick={() => {
                  setAttachMenuOpen(false);
                  const [s, en] = getSelection();
                  applyEdit(insertCodeBlock(draft, s, en));
                }}
              >
                <span>Insert code block</span>
              </button>
              <button
                type="button"
                className="menu-item"
                role="menuitem"
                onClick={() => {
                  setAttachMenuOpen(false);
                  const [s, en] = getSelection();
                  const tbl = "| Column 1 | Column 2 |\n| --- | --- |\n| Value 1 | Value 2 |\n";
                  const next = draft.slice(0, s) + tbl + draft.slice(en);
                  applyEdit({ value: next, selectionStart: s + 2, selectionEnd: s + 10 });
                }}
              >
                <span>Insert Markdown table</span>
              </button>
            </div>
          )}

          <div className="composer-box">
            {formattingOpen && (
              <div className="composer-format-bar" role="toolbar" aria-label="Text formatting">
                <button
                  type="button"
                  className="toolbar-btn format-glyph"
                  aria-label="Bold"
                  title="Bold (Cmd/Ctrl+B)"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleInlineWrap(draft, s, en, "*"));
                  }}
                >
                  <strong>B</strong>
                </button>
                <button
                  type="button"
                  className="toolbar-btn format-glyph"
                  aria-label="Italic"
                  title="Italic (Cmd/Ctrl+I)"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleInlineWrap(draft, s, en, "_"));
                  }}
                >
                  <em>I</em>
                </button>
                <button
                  type="button"
                  className="toolbar-btn format-glyph"
                  aria-label="Underline"
                  title="Underline"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleUnderline(draft, s, en));
                  }}
                >
                  <span style={{ textDecoration: "underline" }}>U</span>
                </button>
                <button
                  type="button"
                  className="toolbar-btn format-glyph"
                  aria-label="Strikethrough"
                  title="Strikethrough (Cmd/Ctrl+Shift+X)"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleInlineWrap(draft, s, en, "~"));
                  }}
                >
                  <span style={{ textDecoration: "line-through" }}>S</span>
                </button>

                <div className="toolbar-dropdown-wrap">
                  <button
                    type="button"
                    className={`toolbar-btn toolbar-para-btn ${headingMenuOpen ? "active" : ""}`}
                    aria-label="Text style"
                    aria-expanded={headingMenuOpen}
                    title="Text style (Normal / Headings)"
                    onClick={() => setHeadingMenuOpen((o) => !o)}
                  >
                    <ParagraphIcon size={13} />
                    <ChevronIcon expanded={headingMenuOpen} size={9} />
                  </button>
                  {headingMenuOpen && (
                    <div className="heading-menu" role="menu" aria-label="Paragraph style">
                      {(
                        [
                          ["normal", "Normal text"],
                          ["h1", "Heading 1"],
                          ["h2", "Heading 2"],
                          ["h3", "Heading 3"],
                        ] as const
                      ).map(([mode, label]) => (
                        <button
                          key={mode}
                          type="button"
                          className="menu-item"
                          role="menuitem"
                          onClick={() => {
                            const [s, en] = getSelection();
                            applyEdit(toggleLinePrefix(draft, s, en, mode));
                            setHeadingMenuOpen(false);
                          }}
                        >
                          <span>{label}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <span className="toolbar-sep" aria-hidden="true" />

                <button
                  type="button"
                  className={`toolbar-btn ${linkPopoverOpen ? "active" : ""}`}
                  aria-label="Link"
                  title="Insert link (Cmd/Ctrl+Shift+U)"
                  onClick={handleOpenLinkPopover}
                >
                  <LinkIcon size={13} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Ordered list"
                  title="Ordered list"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleLinePrefix(draft, s, en, "ordered"));
                  }}
                >
                  <OrderedListIcon size={14} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Bulleted list"
                  title="Bulleted list"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleLinePrefix(draft, s, en, "bullet"));
                  }}
                >
                  <BulletListIcon size={14} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Blockquote"
                  title="Blockquote"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleLinePrefix(draft, s, en, "quote"));
                  }}
                >
                  <QuoteIcon size={13} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Inline code"
                  title="Inline code (Cmd/Ctrl+Shift+C)"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(toggleInlineWrap(draft, s, en, "`", "code"));
                  }}
                >
                  <CodeIcon size={14} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Code block"
                  title="Code block"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(insertCodeBlock(draft, s, en));
                  }}
                >
                  <CodeBlockIcon size={14} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Divider"
                  title="Insert horizontal divider"
                  onClick={() => {
                    const [s, en] = getSelection();
                    applyEdit(insertDivider(draft, s, en));
                  }}
                >
                  <DividerIcon size={14} />
                </button>
              </div>
            )}

            <textarea
              ref={composerRef}
              className="composer-input"
              value={draft}
              placeholder={
                isThread
                  ? "Reply…"
                  : `Message ${snapshot.title}…`
              }
              aria-label="Message composer"
              onChange={(e) => handleDraftChange(e.target.value, e.target.selectionStart ?? e.target.value.length)}
              onClick={(e) => {
                const target = e.currentTarget;
                syncInlineTriggers(target.value, target.selectionStart ?? target.value.length);
              }}
              onKeyDown={handleComposerKeyDown}
            />

            {isThread && (
              <div className="composer-broadcast-row">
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
              </div>
            )}

            <div className="composer-bar">
              <div className="composer-left">
                <button
                  type="button"
                  className={`composer-plus-btn composer-action-btn ${attachMenuOpen ? "active" : ""}`}
                  aria-label="Attach or insert"
                  title="Attach @file:line, code block, or table"
                  onClick={() => {
                    setAttachMenuOpen((o) => !o);
                    setEmojiPickerOpen(false);
                    setLinkPopoverOpen(false);
                  }}
                >
                  <PlusIcon size={13} />
                </button>
                <button
                  type="button"
                  className={`composer-action-btn format-toggle-btn ${formattingOpen ? "active" : ""}`}
                  aria-label="Toggle formatting toolbar"
                  aria-pressed={formattingOpen}
                  title={formattingOpen ? "Hide formatting" : "Show formatting"}
                  onClick={() => setFormattingOpen((o) => !o)}
                >
                  <span>Aa</span>
                </button>
                <button
                  type="button"
                  className={`composer-action-btn ${emojiPickerOpen ? "active" : ""}`}
                  aria-label="Emoji"
                  title="Insert emoji"
                  onClick={() => {
                    setEmojiPickerOpen((o) => !o);
                    setAttachMenuOpen(false);
                    setLinkPopoverOpen(false);
                  }}
                >
                  <SmileIcon size={15} />
                </button>
                <button
                  type="button"
                  className={`composer-action-btn ${mentionTrigger ? "active" : ""}`}
                  aria-label="Mention someone"
                  title="Mention someone (@)"
                  onClick={handleTriggerMentionButton}
                >
                  <AtIcon size={15} />
                </button>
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
    </div>
  );
}

function MessageRow({
  msg,
  users,
  userProfiles,
  isThreadTab,
  reactionPickerOpen,
  onToggleReactionPicker,
  onAddReaction,
  onOpenUrl,
  onOpenThread,
}: {
  msg: Message;
  users: Record<string, string>;
  userProfiles: Record<string, UserView>;
  isThreadTab: boolean;
  reactionPickerOpen: boolean;
  onToggleReactionPicker: () => void;
  onAddReaction: (emojiName: string) => void;
  onOpenUrl: (url: string) => void;
  onOpenThread: (split: boolean) => void;
}) {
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

        <SlackMarkdown text={msg.text} users={users} onOpenUrl={onOpenUrl} />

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

          <div className="msg-reaction-wrap">
            <button
              type="button"
              className={`add-reaction-btn ${reactionPickerOpen ? "active" : ""}`}
              aria-label="Add reaction"
              title="Add reaction"
              onClick={onToggleReactionPicker}
            >
              <SmileIcon size={13} />
            </button>
            {reactionPickerOpen && (
              <div className="msg-reaction-popover">
                <EmojiPicker
                  title="Add reaction"
                  onSelect={(entry) => onAddReaction(entry.name)}
                />
              </div>
            )}
          </div>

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
