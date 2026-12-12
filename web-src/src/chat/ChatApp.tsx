import { EditorContent, useEditor, type Editor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { Avatar } from "../shared/Avatar";
import { resolveEmojiToken, searchEmojis, type EmojiEntry } from "../shared/emoji";
import { formatSlackTimestamp } from "../shared/format";
import {
  AddReactionIcon,
  AtIcon,
  BellOffIcon,
  BulletListIcon,
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  CodeBlockIcon,
  CodeIcon,
  CopyTextIcon,
  DiffIcon,
  DividerIcon,
  ExternalLinkIcon,
  HashIcon,
  LinkIcon,
  LockIcon,
  MoreVerticalIcon,
  OrderedListIcon,
  ParagraphIcon,
  PencilIcon,
  PinIcon,
  PlusIcon,
  QuoteIcon,
  RefreshIcon,
  SearchIcon,
  SendIcon,
  SmileIcon,
  ThreadIcon,
  TrashIcon,
  UserIcon,
} from "../shared/icons";
import { SlackInlineText, SlackMarkdown } from "../shared/markdown";
import {
  detectEditorTriggers,
  serializeEditorToSlack,
  SlackInputRulesExtension,
  SlackItalicMark,
  SlackMentionNode,
  slackTextToEditorDoc,
  type EditorInlineTrigger,
} from "../shared/slackRichCodec";
import type { LinkPreview, Message, ProviderAuthState, TabSnapshot, UserView } from "../shared/types";
import { EmojiPicker } from "./EmojiPicker";
import { LinkPreviewCard } from "./LinkPreviewCard";
import { buildMentionOptions, MentionPopover, type MentionOption } from "./MentionPopover";

function isProviderHostUrl(url: string): boolean {
  return /^https?:\/\/(?:(?:www\.)?github\.com\/|[a-z0-9-]+\.(?:datadoghq\.(?:com|eu)|ddog-gov\.com)\/)/i.test(
    url,
  );
}

function upgradeProviderScheme(url: string): string {
  if (/^http:\/\//i.test(url) && isProviderHostUrl(url)) {
    return `https://${url.slice(7)}`;
  }
  return url;
}

function extractDraftUrls(text: string, max = 5): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const pushUrl = (raw: string) => {
    const clean = upgradeProviderScheme(raw.replace(/[.,;:!?]+$/, "").replaceAll("&amp;", "&"));
    if (clean.length <= 10 || !clean.startsWith("https://")) return;
    const key = normalizeUrlKey(clean);
    if (!seen.has(key) && out.length < max) {
      seen.add(key);
      out.push(clean);
    }
  };

  // 1. Explicit https:// (and http:// for GitHub/Datadog, e.g. from TipTap/Slack autolink).
  const schemeRe = /https?:\/\/[a-z0-9-]+(?:\.[a-z0-9-]+)+(?:\/[^\s<>|"'`)\]]*)?/gi;
  let m: RegExpExecArray | null;
  while ((m = schemeRe.exec(text)) !== null) {
    pushUrl(m[0]);
    if (out.length >= max) return out;
  }

  // 2. Bare scheme-less GitHub or Datadog URLs pasted directly from browser address bars.
  const bareRe =
    /(?:^|[\s(<|])((?:www\.)?github\.com\/[a-z0-9_.-]+\/[a-z0-9_.-]+(?:\/[^\s<>|"'`)\]]*)?|[a-z0-9-]+\.(?:datadoghq\.(?:com|eu)|ddog-gov\.com)\/[^\s<>|"'`)\]]+)/gi;
  while ((m = bareRe.exec(text)) !== null) {
    pushUrl(`https://${m[1]}`);
    if (out.length >= max) return out;
  }
  return out;
}

function normalizeUrlKey(url: string): string {
  return upgradeProviderScheme(url.trim().replaceAll("&amp;", "&")).replace(/\/+$/, "");
}

function send(op: Record<string, unknown>) {
  window.openidea?.postMessage(JSON.stringify(op));
}

const DEFAULT_CHAT_FONT_SIZE = 13;
const MIN_CHAT_FONT_SIZE = 10;
const MAX_CHAT_FONT_SIZE = 24;

function clampFontSize(px: number): number {
  return Math.max(MIN_CHAT_FONT_SIZE, Math.min(MAX_CHAT_FONT_SIZE, Math.round(px)));
}

interface ActiveFormats {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  code: boolean;
  codeBlock: boolean;
  blockquote: boolean;
  bulletList: boolean;
  orderedList: boolean;
  link: boolean;
  headingLevel: 0 | 1 | 2 | 3;
}

const DEFAULT_ACTIVE_FORMATS: ActiveFormats = {
  bold: false,
  italic: false,
  underline: false,
  strike: false,
  code: false,
  codeBlock: false,
  blockquote: false,
  bulletList: false,
  orderedList: false,
  link: false,
  headingLevel: 0,
};

function readActiveFormats(editor: Editor): ActiveFormats {
  const headingLevel: 0 | 1 | 2 | 3 = editor.isActive("heading", { level: 1 })
    ? 1
    : editor.isActive("heading", { level: 2 })
      ? 2
      : editor.isActive("heading", { level: 3 })
        ? 3
        : 0;
  return {
    bold: editor.isActive("bold"),
    italic: editor.isActive("italic"),
    underline: editor.isActive("underline"),
    strike: editor.isActive("strike"),
    code: editor.isActive("code"),
    codeBlock: editor.isActive("codeBlock"),
    blockquote: editor.isActive("blockquote"),
    bulletList: editor.isActive("bulletList"),
    orderedList: editor.isActive("orderedList"),
    link: editor.isActive("link"),
    headingLevel,
  };
}

function sameFormats(a: ActiveFormats, b: ActiveFormats): boolean {
  return (
    a.bold === b.bold &&
    a.italic === b.italic &&
    a.underline === b.underline &&
    a.strike === b.strike &&
    a.code === b.code &&
    a.codeBlock === b.codeBlock &&
    a.blockquote === b.blockquote &&
    a.bulletList === b.bulletList &&
    a.orderedList === b.orderedList &&
    a.link === b.link &&
    a.headingLevel === b.headingLevel
  );
}

const SLACK_FILE_OR_CANVAS_URL_RE =
  /^https?:\/\/[^/]*slack\.com\/(?:docs\/[^/]+\/F[A-Z0-9]+|canvas\/F[A-Z0-9]+|files\/[^/]+\/F[A-Z0-9]+)/i;

function openUrlOrSlackFile(url: string) {
  if (SLACK_FILE_OR_CANVAS_URL_RE.test(url.trim())) {
    send({ op: "openFile", url: url.trim(), split: true });
  } else {
    send({ op: "openInSlack", url });
  }
}

export function ChatApp({ initialSnapshot = null }: { initialSnapshot?: TabSnapshot | null }) {
  const [snapshot, setSnapshot] = useState<TabSnapshot | null>(initialSnapshot);
  const [draft, setDraft] = useState(initialSnapshot?.draft.text ?? "");
  const [replyBroadcast, setReplyBroadcast] = useState(initialSnapshot?.draft.replyBroadcast ?? false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [chatFontSize, setChatFontSize] = useState<number>(() =>
    clampFontSize(initialSnapshot?.chatFontSize ?? DEFAULT_CHAT_FONT_SIZE),
  );
  const [fontZoomBadgeVisible, setFontZoomBadgeVisible] = useState(false);
  const fontZoomTimerRef = useRef<number | null>(null);
  const tabVisibleRef = useRef(true);

  // Slack WYSIWYG composer UI state
  const [formattingOpen, setFormattingOpen] = useState(true);
  const [activeFormats, setActiveFormats] = useState<ActiveFormats>(DEFAULT_ACTIVE_FORMATS);
  const [headingMenuOpen, setHeadingMenuOpen] = useState(false);
  const [attachMenuOpen, setAttachMenuOpen] = useState(false);
  const [emojiPickerOpen, setEmojiPickerOpen] = useState(false);
  const [linkPopoverOpen, setLinkPopoverOpen] = useState(false);
  const [linkText, setLinkText] = useState("");
  const [linkUrl, setLinkUrl] = useState("");
  const [reactionPickerTs, setReactionPickerTs] = useState<string | null>(null);
  const [moreMenuTs, setMoreMenuTs] = useState<string | null>(null);
  const [editingMsgTs, setEditingMsgTs] = useState<string | null>(null);
  const [deletingMsgTs, setDeletingMsgTs] = useState<string | null>(null);
  const [copiedLinkTs, setCopiedLinkTs] = useState<string | null>(null);
  const resolvedReactionKeysRef = useRef<Set<string>>(new Set());
  const [scrollTarget, setScrollTarget] = useState<{ ts: string; seq: number } | null>(() =>
    initialSnapshot?.scrollToTs ? { ts: initialSnapshot.scrollToTs, seq: 1 } : null,
  );
  const [highlightedMsgTs, setHighlightedMsgTs] = useState<string | null>(null);
  const highlightTimerRef = useRef<number | null>(null);
  const scrollTargetRef = useRef(scrollTarget);
  scrollTargetRef.current = scrollTarget;
  const streamRef = useRef<HTMLDivElement>(null);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const loadingOlderRef = useRef(false);
  const prependAnchorRef = useRef<{ scrollHeight: number; scrollTop: number } | null>(null);
  const prevMessageBoundsRef = useRef<{
    tabKey: string;
    firstTs: string | null;
    lastTs: string | null;
  } | null>(null);
  const snapshotRef = useRef<TabSnapshot | null>(initialSnapshot ?? null);
  snapshotRef.current = snapshot;
  const [composerPreviews, setComposerPreviews] = useState<Record<string, LinkPreview>>({});
  const [loadingPreviewKeys, setLoadingPreviewKeys] = useState<Set<string>>(() => new Set());
  const [unavailablePreviewKeys, setUnavailablePreviewKeys] = useState<Set<string>>(() => new Set());
  const [dismissedPreviewKeys, setDismissedPreviewKeys] = useState<Set<string>>(() => new Set());
  const [providerAuths, setProviderAuths] = useState<Record<string, ProviderAuthState>>({});

  // Inline `@` mention and `:emoji` autocomplete triggers
  const [mentionTrigger, setMentionTrigger] = useState<EditorInlineTrigger | null>(null);
  const [mentionActiveIdx, setMentionActiveIdx] = useState(0);
  const [emojiTrigger, setEmojiTrigger] = useState<EditorInlineTrigger | null>(null);
  const [emojiActiveIdx, setEmojiActiveIdx] = useState(0);

  const requestedMentionsForRef = useRef<string | null>(null);
  const requestedPreviewKeysRef = useRef<Set<string>>(new Set());
  const streamEndRef = useRef<HTMLDivElement>(null);
  const findInputRef = useRef<HTMLInputElement>(null);
  const lastSyncedDraftRef = useRef<string>(initialSnapshot?.draft.text ?? "");
  const replyBroadcastRef = useRef(replyBroadcast);
  replyBroadcastRef.current = replyBroadcast;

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

  const mentionPoolRef = useRef(mentionPool);
  mentionPoolRef.current = mentionPool;

  const usersMapRef = useRef<Record<string, string>>(initialSnapshot?.users ?? {});
  usersMapRef.current = snapshot?.users ?? {};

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

  // Refs consumed by ProseMirror's `handleKeyDown` so it always sees current React state.
  const keyStateRef = useRef<{
    mentionTrigger: EditorInlineTrigger | null;
    mentionOptions: MentionOption[];
    mentionActiveIdx: number;
    emojiTrigger: EditorInlineTrigger | null;
    inlineEmojiOptions: EmojiEntry[];
    emojiActiveIdx: number;
    onSelectMention: (opt: MentionOption) => void;
    onSelectInlineEmoji: (entry: EmojiEntry) => void;
    onSend: () => void;
    onOpenLink: () => void;
  }>({
    mentionTrigger: null,
    mentionOptions: [],
    mentionActiveIdx: 0,
    emojiTrigger: null,
    inlineEmojiOptions: [],
    emojiActiveIdx: 0,
    onSelectMention: () => {},
    onSelectInlineEmoji: () => {},
    onSend: () => {},
    onOpenLink: () => {},
  });

  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        italic: false,
        heading: { levels: [1, 2, 3] },
        link: {
          openOnClick: false,
          autolink: true,
          defaultProtocol: "https",
          HTMLAttributes: { class: "md-link" },
        },
        code: {
          HTMLAttributes: { class: "md-inline-code" },
        },
        blockquote: {
          HTMLAttributes: { class: "md-quote" },
        },
        horizontalRule: {
          HTMLAttributes: { class: "md-hr" },
        },
      }),
      SlackItalicMark,
      SlackMentionNode,
      SlackInputRulesExtension,
    ],
    content: slackTextToEditorDoc(
      initialSnapshot?.draft.text ?? "",
      initialSnapshot?.users ?? {},
    ),
    editorProps: {
      attributes: {
        role: "textbox",
        "aria-multiline": "true",
        "aria-label": "Message composer",
        class: "rich-composer-prosemirror",
      },
      handleKeyDown(view, event) {
        const ks = keyStateRef.current;

        // 1. Mention autocomplete popover navigation
        if (ks.mentionTrigger && ks.mentionOptions.length > 0) {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setMentionActiveIdx((i) => (i + 1) % ks.mentionOptions.length);
            return true;
          }
          if (event.key === "ArrowUp") {
            event.preventDefault();
            setMentionActiveIdx((i) => (i - 1 + ks.mentionOptions.length) % ks.mentionOptions.length);
            return true;
          }
          if (event.key === "Enter" || event.key === "Tab") {
            event.preventDefault();
            const chosen = ks.mentionOptions[ks.mentionActiveIdx] ?? ks.mentionOptions[0];
            if (chosen) ks.onSelectMention(chosen);
            return true;
          }
          if (event.key === "Escape") {
            event.preventDefault();
            setMentionTrigger(null);
            return true;
          }
        }

        // 2. Inline `:emoji` autocomplete navigation
        if (ks.emojiTrigger && ks.inlineEmojiOptions.length > 0) {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setEmojiActiveIdx((i) => (i + 1) % ks.inlineEmojiOptions.length);
            return true;
          }
          if (event.key === "ArrowUp") {
            event.preventDefault();
            setEmojiActiveIdx((i) => (i - 1 + ks.inlineEmojiOptions.length) % ks.inlineEmojiOptions.length);
            return true;
          }
          if (event.key === "Enter" || event.key === "Tab") {
            event.preventDefault();
            const chosen = ks.inlineEmojiOptions[ks.emojiActiveIdx] ?? ks.inlineEmojiOptions[0];
            if (chosen) ks.onSelectInlineEmoji(chosen);
            return true;
          }
          if (event.key === "Escape") {
            event.preventDefault();
            setEmojiTrigger(null);
            return true;
          }
        }

        // 3. Slack formatting shortcuts
        if (event.metaKey || event.ctrlKey) {
          const k = event.key.toLowerCase();
          if (k === "u" && event.shiftKey) {
            event.preventDefault();
            ks.onOpenLink();
            return true;
          }
          if (k === "enter") {
            event.preventDefault();
            ks.onSend();
            return true;
          }
        }

        // 4. Enter sends message (except inside codeBlock or listItem, matching Slack Desktop)
        if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
          const { $from } = view.state.selection;
          let inCodeOrList = false;
          for (let d = $from.depth; d > 0; d--) {
            const name = $from.node(d).type.name;
            if (name === "codeBlock" || name === "listItem") {
              inCodeOrList = true;
              break;
            }
          }
          if (!inCodeOrList) {
            event.preventDefault();
            ks.onSend();
            return true;
          }
        }

        return false;
      },
    },
    onUpdate({ editor: ed }) {
      const serialized = serializeEditorToSlack(ed.getJSON(), mentionPoolRef.current);
      setDraft(serialized);
      lastSyncedDraftRef.current = serialized;
      send({ op: "saveDraft", text: serialized, replyBroadcast: replyBroadcastRef.current });

      const triggers = detectEditorTriggers(ed);
      setMentionTrigger(triggers.mention);
      if (triggers.mention) setMentionActiveIdx(0);
      setEmojiTrigger(triggers.emoji);
      if (triggers.emoji) setEmojiActiveIdx(0);

      const nextFmt = readActiveFormats(ed);
      setActiveFormats((prev) => (sameFormats(prev, nextFmt) ? prev : nextFmt));
    },
    onSelectionUpdate({ editor: ed }) {
      const triggers = detectEditorTriggers(ed);
      setMentionTrigger(triggers.mention);
      setEmojiTrigger(triggers.emoji);
      const nextFmt = readActiveFormats(ed);
      setActiveFormats((prev) => (sameFormats(prev, nextFmt) ? prev : nextFmt));
    },
    onTransaction({ editor: ed }) {
      const nextFmt = readActiveFormats(ed);
      setActiveFormats((prev) => (sameFormats(prev, nextFmt) ? prev : nextFmt));
    },
  });

  const editorRef = useRef<Editor | null>(editor);
  editorRef.current = editor;

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as {
          type?: string;
          snapshot?: TabSnapshot;
          ts?: string;
          snippet?: string;
          preview?: LinkPreview;
          state?: ProviderAuthState;
          url?: string;
          message?: string;
        };
        if (msg.type === "state" && msg.snapshot) {
          const prevSnap = snapshotRef.current;
          const prevFirst = prevSnap?.messages[0]?.ts ?? null;
          const nextFirst = msg.snapshot.messages[0]?.ts ?? null;
          const streamEl = streamRef.current;
          if (
            streamEl &&
            prevSnap &&
            prevSnap.tabKey === msg.snapshot.tabKey &&
            prevFirst &&
            nextFirst &&
            nextFirst < prevFirst
          ) {
            prependAnchorRef.current = {
              scrollHeight: streamEl.scrollHeight,
              scrollTop: streamEl.scrollTop,
            };
          }
          loadingOlderRef.current = false;
          setLoadingOlder(false);
          setSnapshot(msg.snapshot);
          if (msg.snapshot.chatFontSize !== undefined) {
            setChatFontSize(clampFontSize(msg.snapshot.chatFontSize ?? DEFAULT_CHAT_FONT_SIZE));
          }
          // Hydrate WYSIWYG composer when a new remote/agent draft arrives or differs from last synced draft.
          if (msg.snapshot.draft.text !== lastSyncedDraftRef.current) {
            lastSyncedDraftRef.current = msg.snapshot.draft.text;
            setDraft(msg.snapshot.draft.text);
            setReplyBroadcast(msg.snapshot.draft.replyBroadcast);
            const ed = editorRef.current;
            if (ed) {
              ed.commands.setContent(
                slackTextToEditorDoc(msg.snapshot.draft.text, msg.snapshot.users),
                { emitUpdate: false },
              );
            }
          }
          setErrorBanner(msg.snapshot.lastError ?? null);
          if (msg.snapshot.scrollToTs) {
            const targetTs = msg.snapshot.scrollToTs;
            setFindQuery("");
            setScrollTarget((prev) => ({ ts: targetTs, seq: (prev?.seq ?? 0) + 1 }));
          }
        } else if (msg.type === "scrollToMessage" && typeof msg.ts === "string") {
          const targetTs = msg.ts;
          setFindQuery("");
          setScrollTarget((prev) => ({ ts: targetTs, seq: (prev?.seq ?? 0) + 1 }));
        } else if (msg.type === "selectionAttached" && typeof msg.snippet === "string") {
          const ed = editorRef.current;
          if (ed) {
            const snippetDoc = slackTextToEditorDoc(msg.snippet, usersMapRef.current);
            if (ed.isEmpty) {
              ed.commands.setContent(snippetDoc, { emitUpdate: true });
            } else {
              ed.chain()
                .focus("end")
                .insertContent(snippetDoc.content ?? [])
                .run();
            }
            ed.commands.focus("end");
          }
        } else if (msg.type === "linkPreview" && msg.preview) {
          const preview = msg.preview;
          const k = normalizeUrlKey(preview.url);
          setComposerPreviews((prev) => ({ ...prev, [k]: preview }));
          setLoadingPreviewKeys((prev) => {
            if (!prev.has(k)) return prev;
            const next = new Set(prev);
            next.delete(k);
            return next;
          });
          setUnavailablePreviewKeys((prev) => {
            if (!prev.has(k)) return prev;
            const next = new Set(prev);
            next.delete(k);
            return next;
          });
        } else if (msg.type === "linkPreviewUnavailable" && typeof msg.url === "string") {
          const k = normalizeUrlKey(msg.url);
          setLoadingPreviewKeys((prev) => {
            if (!prev.has(k)) return prev;
            const next = new Set(prev);
            next.delete(k);
            return next;
          });
          setUnavailablePreviewKeys((prev) => {
            if (prev.has(k)) return prev;
            const next = new Set(prev);
            next.add(k);
            return next;
          });
        } else if (msg.type === "providerAuth" && msg.state) {
          const st = msg.state;
          setProviderAuths((prev) => ({ ...prev, [st.provider]: st }));
        } else if (msg.type === "error" && typeof msg.message === "string") {
          loadingOlderRef.current = false;
          setLoadingOlder(false);
          setErrorBanner(msg.message);
        }
      } catch {
        // Ignore malformed envelopes.
      }
    });

    window.openidea?.tab?.onChange((tabState) => {
      tabVisibleRef.current = tabState.visible;
      if (tabState.visible) {
        send({ op: "ready" });
      }
    });
    send({ op: "ready" });
  }, []);

  // Close floating popovers when clicking outside or pressing Escape.
  useEffect(() => {
    if (
      !headingMenuOpen &&
      !attachMenuOpen &&
      !emojiPickerOpen &&
      !linkPopoverOpen &&
      !reactionPickerTs &&
      !moreMenuTs
    ) {
      return;
    }
    const onDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target?.closest(
          ".emoji-picker, .composer-popover, .heading-menu, .attach-menu, .link-popover, .toolbar-btn, .composer-action-btn, .add-reaction-btn, .msg-hover-bar, .msg-more-menu, .msg-reaction-popover",
        )
      ) {
        return;
      }
      setHeadingMenuOpen(false);
      setAttachMenuOpen(false);
      setEmojiPickerOpen(false);
      setLinkPopoverOpen(false);
      setReactionPickerTs(null);
      setMoreMenuTs(null);
    };
    const onEsc = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        setHeadingMenuOpen(false);
        setAttachMenuOpen(false);
        setEmojiPickerOpen(false);
        setLinkPopoverOpen(false);
        setReactionPickerTs(null);
        setMoreMenuTs(null);
      }
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onEsc);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onEsc);
    };
  }, [headingMenuOpen, attachMenuOpen, emojiPickerOpen, linkPopoverOpen, reactionPickerTs, moreMenuTs]);

  const stepChatFontSize = useCallback((delta: -1 | 0 | 1) => {
    setChatFontSize((prev) => {
      const next = delta === 0 ? DEFAULT_CHAT_FONT_SIZE : clampFontSize(prev + delta);
      send({
        op: "setChatFontSize",
        fontSize: next === DEFAULT_CHAT_FONT_SIZE ? null : next,
      });
      return next;
    });
    setFontZoomBadgeVisible(true);
    if (fontZoomTimerRef.current !== null) {
      window.clearTimeout(fontZoomTimerRef.current);
    }
    fontZoomTimerRef.current = window.setTimeout(() => {
      setFontZoomBadgeVisible(false);
      fontZoomTimerRef.current = null;
    }, 1800);
  }, []);

  useEffect(() => {
    return () => {
      if (fontZoomTimerRef.current !== null) {
        window.clearTimeout(fontZoomTimerRef.current);
      }
    };
  }, []);

  // Cmd/Ctrl+F opens in-tab message filter; Cmd/Ctrl + =/-/0 scales chat text font size only
  // (preventing frame-bridge.js from scaling icons and profile avatars via root.style.zoom).
  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey) {
        const lower = e.key.toLowerCase();
        if (lower === "f") {
          e.preventDefault();
          setFindOpen(true);
          setTimeout(() => findInputRef.current?.focus(), 0);
          return;
        }
        if (e.key === "=" || e.key === "+" || e.code === "Equal" || e.code === "NumpadAdd") {
          e.preventDefault();
          e.stopPropagation();
          stepChatFontSize(1);
          return;
        }
        if (e.key === "-" || e.key === "_" || e.code === "Minus" || e.code === "NumpadSubtract") {
          e.preventDefault();
          e.stopPropagation();
          stepChatFontSize(-1);
          return;
        }
        if (e.key === "0" || e.code === "Digit0" || e.code === "Numpad0") {
          e.preventDefault();
          e.stopPropagation();
          stepChatFontSize(0);
          return;
        }
      } else if (e.key === "Escape" && findOpen) {
        e.preventDefault();
        setFindOpen(false);
        setFindQuery("");
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [findOpen, stepChatFontSize]);

  // Also intercept host-initiated View -> Zoom (`fontZoomDelta`) so icons/avatars never zoom.
  useEffect(() => {
    const onHostMessage = (e: MessageEvent) => {
      const m = e.data as { tag?: string; fontZoomDelta?: number } | null;
      if (!m || m.tag !== "openidea-view") return;
      if (m.fontZoomDelta === -1 || m.fontZoomDelta === 0 || m.fontZoomDelta === 1) {
        const clearZoom = () => {
          document.documentElement.style.zoom = "";
          document.documentElement.style.removeProperty("zoom");
        };
        clearZoom();
        queueMicrotask(clearZoom);
        if (tabVisibleRef.current) {
          stepChatFontSize(m.fontZoomDelta);
        }
      }
    };
    window.addEventListener("message", onHostMessage);
    return () => window.removeEventListener("message", onHostMessage);
  }, [stepChatFontSize]);

  const requestOlderMessages = useCallback(() => {
    const snap = snapshotRef.current;
    if (!snap || !snap.hasMoreOlder || loadingOlderRef.current || snap.messages.length === 0) {
      return;
    }
    const oldestTs = snap.messages[0]?.ts;
    if (!oldestTs) return;
    const el = streamRef.current;
    if (el) {
      prependAnchorRef.current = { scrollHeight: el.scrollHeight, scrollTop: el.scrollTop };
    }
    loadingOlderRef.current = true;
    setLoadingOlder(true);
    send({ op: "loadOlderMessages", beforeTs: oldestTs });
  }, []);

  const handleStreamScroll = useCallback(() => {
    const el = streamRef.current;
    const snap = snapshotRef.current;
    if (!el || !snap || !snap.hasMoreOlder || loadingOlderRef.current || findQuery.trim()) {
      return;
    }
    if (el.scrollHeight > el.clientHeight && el.scrollTop <= 120) {
      requestOlderMessages();
    }
  }, [findQuery, requestOlderMessages]);

  useLayoutEffect(() => {
    if (!snapshot) return;
    const msgs = snapshot.messages;
    const firstTs = msgs[0]?.ts ?? null;
    const lastTs = msgs[msgs.length - 1]?.ts ?? null;
    const prev = prevMessageBoundsRef.current;
    prevMessageBoundsRef.current = { tabKey: snapshot.tabKey, firstTs, lastTs };

    if (scrollTargetRef.current) {
      prependAnchorRef.current = null;
      return;
    }

    const el = streamRef.current;
    const isInitialOrSwitch = !prev || prev.tabKey !== snapshot.tabKey || prev.lastTs === null;
    const prependedOlder = Boolean(
      prev && prev.tabKey === snapshot.tabKey && prev.firstTs && firstTs && firstTs < prev.firstTs,
    );
    const appendedNewer = Boolean(
      prev && prev.tabKey === snapshot.tabKey && prev.lastTs && lastTs && lastTs > prev.lastTs,
    );

    if (prependedOlder) {
      const anchor = prependAnchorRef.current;
      if (anchor && el) {
        const delta = el.scrollHeight - anchor.scrollHeight;
        if (delta > 0) {
          el.scrollTop = anchor.scrollTop + delta;
        }
      }
      prependAnchorRef.current = null;
      return;
    }

    prependAnchorRef.current = null;

    if (isInitialOrSwitch) {
      if (el && el.scrollHeight > el.clientHeight) {
        el.scrollTop = el.scrollHeight;
      } else {
        streamEndRef.current?.scrollIntoView?.({ block: "end" });
      }
    } else if (appendedNewer) {
      const nearBottom =
        !el ||
        el.scrollHeight <= el.clientHeight ||
        el.scrollHeight - el.scrollTop - el.clientHeight <= 240;
      if (nearBottom) {
        if (el && el.scrollHeight > el.clientHeight) {
          el.scrollTop = el.scrollHeight;
        } else {
          streamEndRef.current?.scrollIntoView?.({ block: "end" });
        }
      }
    }
  }, [snapshot?.tabKey, snapshot?.messages]);

  // Jump to and briefly highlight a target message (e.g. clicking a thread header's parent channel).
  useEffect(() => {
    if (!scrollTarget || !snapshot) return;
    const container = streamRef.current;
    if (!container) return;
    const nodes = container.querySelectorAll<HTMLElement>("article[data-msg-ts]");
    let match: HTMLElement | null = null;
    for (const el of nodes) {
      if (el.getAttribute("data-msg-ts") === scrollTarget.ts) {
        match = el;
        break;
      }
    }
    if (!match) return;

    const targetEl = match;
    const scrollNow = () => {
      if (typeof container.scrollTo === "function" && container.scrollHeight > container.clientHeight) {
        const cRect = container.getBoundingClientRect();
        const mRect = targetEl.getBoundingClientRect();
        const targetTop = Math.max(
          0,
          container.scrollTop + (mRect.top - cRect.top) - Math.max(16, (cRect.height - mRect.height) / 3),
        );
        container.scrollTo({ top: targetTop, behavior: "smooth" });
      } else {
        targetEl.scrollIntoView?.({ behavior: "smooth", block: "center" });
      }
    };
    scrollNow();
    const raf = window.requestAnimationFrame?.(scrollNow);

    setHighlightedMsgTs(scrollTarget.ts);
    if (highlightTimerRef.current !== null) {
      window.clearTimeout(highlightTimerRef.current);
    }
    highlightTimerRef.current = window.setTimeout(() => {
      setHighlightedMsgTs((cur) => (cur === scrollTarget.ts ? null : cur));
      highlightTimerRef.current = null;
    }, 2400);
    setScrollTarget(null);

    return () => {
      if (raf !== undefined) window.cancelAnimationFrame?.(raf);
    };
  }, [scrollTarget, snapshot?.messages]);

  // Lazily hydrate channel members when the user triggers `@` mentions.
  useEffect(() => {
    if (!mentionTrigger || !snapshot || snapshot.demoMode) return;
    if (requestedMentionsForRef.current === snapshot.channelId) return;
    requestedMentionsForRef.current = snapshot.channelId;
    send({ op: "loadMentions" });
  }, [mentionTrigger, snapshot]);

  // Auto-fetch live previews for unique URLs in the composer draft (including bare github.com / datadog links).
  const activeDraftUrls = useMemo(() => extractDraftUrls(draft, 5), [draft]);
  const activeDraftUrlSig = useMemo(
    () => activeDraftUrls.map(normalizeUrlKey).join("\n"),
    [activeDraftUrls],
  );
  useEffect(() => {
    const activeKeys = new Set(activeDraftUrls.map(normalizeUrlKey));
    for (const prevKey of [...requestedPreviewKeysRef.current]) {
      if (!activeKeys.has(prevKey)) {
        requestedPreviewKeysRef.current.delete(prevKey);
      }
    }
    if (activeDraftUrls.length === 0) {
      setLoadingPreviewKeys(new Set());
      return;
    }
    const toFetch = activeDraftUrls.filter((u) => {
      const k = normalizeUrlKey(u);
      return (
        !dismissedPreviewKeys.has(k) &&
        !unavailablePreviewKeys.has(k) &&
        !requestedPreviewKeysRef.current.has(k) &&
        !composerPreviews[k]
      );
    });
    if (toFetch.length === 0) return;

    const timer = window.setTimeout(() => {
      const newLoading = new Set<string>();
      for (const u of toFetch) {
        const k = normalizeUrlKey(u);
        requestedPreviewKeysRef.current.add(k);
        newLoading.add(k);
        send({ op: "fetchLinkPreview", url: u });
      }
      setLoadingPreviewKeys((prev) => {
        const next = new Set(prev);
        for (const k of newLoading) next.add(k);
        return next;
      });
    }, 180);
    return () => window.clearTimeout(timer);
  }, [activeDraftUrlSig, dismissedPreviewKeys, unavailablePreviewKeys, composerPreviews]);

  const filteredMessages = useMemo(() => {
    const msgs = snapshot?.messages ?? [];
    const q = findQuery.trim().toLowerCase();
    if (!q) return msgs;
    return msgs.filter(
      (m) => m.text.toLowerCase().includes(q) || m.authorName.toLowerCase().includes(q),
    );
  }, [snapshot?.messages, findQuery]);

  const handleSelectMention = (opt: MentionOption) => {
    if (!mentionTrigger || !editor) return;
    const cleanLabel = opt.isBroadcast
      ? opt.label
      : (opt.user?.displayName ?? opt.label.replace(/\s+\(you\)$/, ""));
    editor
      .chain()
      .focus()
      .insertContentAt(
        { from: mentionTrigger.from, to: mentionTrigger.to },
        [
          {
            type: "slackMention",
            attrs: {
              id: opt.id,
              label: cleanLabel,
              slackToken: opt.slackToken,
              isBroadcast: Boolean(opt.isBroadcast),
            },
          },
          { type: "text", text: " " },
        ],
      )
      .run();
    setMentionTrigger(null);
  };

  const handleSelectInlineEmoji = (entry: EmojiEntry) => {
    if (!emojiTrigger || !editor) return;
    editor
      .chain()
      .focus()
      .insertContentAt({ from: emojiTrigger.from, to: emojiTrigger.to }, `${entry.emoji} `)
      .run();
    setEmojiTrigger(null);
  };

  const handleInsertEmojiAtCursor = (entry: EmojiEntry) => {
    if (!editor) return;
    setEmojiPickerOpen(false);
    editor.chain().focus().insertContent(entry.emoji).run();
  };

  const handleTriggerMentionButton = () => {
    if (!editor) return;
    const { $from } = editor.state.selection;
    const before = $from.nodeBefore?.isText ? ($from.nodeBefore.text ?? "") : "";
    const needsSpace = before.length > 0 && !/[\s([{-]$/.test(before);
    setEmojiPickerOpen(false);
    setAttachMenuOpen(false);
    setLinkPopoverOpen(false);
    editor.chain().focus().insertContent(needsSpace ? " @" : "@").run();
  };

  const handleOpenLinkPopover = () => {
    if (!editor) return;
    const { from, to } = editor.state.selection;
    const sel = from < to ? editor.state.doc.textBetween(from, to, " ") : "";
    const existingHref = String(editor.getAttributes("link").href ?? "");
    setLinkText(sel);
    setLinkUrl(existingHref);
    setLinkPopoverOpen((o) => !o);
    setHeadingMenuOpen(false);
  };

  const handleSubmitLink = () => {
    if (!editor || !linkUrl.trim()) return;
    const href = linkUrl.trim();
    const label = linkText.trim() || href;
    const { from, to } = editor.state.selection;
    const sel = from < to ? editor.state.doc.textBetween(from, to, " ") : "";
    setLinkPopoverOpen(false);
    setLinkText("");
    setLinkUrl("");

    if (from < to && sel === label) {
      editor.chain().focus().extendMarkRange("link").setLink({ href }).unsetMark("link").run();
    } else {
      editor
        .chain()
        .focus()
        .insertContent([
          {
            type: "text",
            text: label,
            marks: [{ type: "link", attrs: { href } }],
          },
          { type: "text", text: " " },
        ])
        .unsetMark("link")
        .run();
    }
  };

  const handleSend = () => {
    if (!editor) return;
    const wireText = serializeEditorToSlack(editor.getJSON(), mentionPoolRef.current);
    if (!wireText.trim()) return;
    const urlsInMsg = extractDraftUrls(wireText, 5);
    const dismissedUrls = urlsInMsg.filter((u) => dismissedPreviewKeys.has(normalizeUrlKey(u)));
    const unfurlLinks = urlsInMsg.length === 0 || dismissedUrls.length < urlsInMsg.length;
    send({
      op: "sendMessage",
      text: wireText,
      replyBroadcast: replyBroadcastRef.current,
      unfurlLinks,
      dismissedUrls,
    });
    editor.commands.clearContent(false);
    setDraft("");
    lastSyncedDraftRef.current = "";
    setComposerPreviews({});
    setLoadingPreviewKeys(new Set());
    setUnavailablePreviewKeys(new Set());
    requestedPreviewKeysRef.current.clear();
    setDismissedPreviewKeys(new Set());
    setMentionTrigger(null);
    setEmojiTrigger(null);
    setReplyBroadcast(false);
  };

  keyStateRef.current = {
    mentionTrigger,
    mentionOptions,
    mentionActiveIdx,
    emojiTrigger,
    inlineEmojiOptions,
    emojiActiveIdx,
    onSelectMention: handleSelectMention,
    onSelectInlineEmoji: handleSelectInlineEmoji,
    onSend: handleSend,
    onOpenLink: handleOpenLinkPopover,
  };

  const visibleComposerCards = useMemo(() => {
    const cards: { url: string; key: string; preview: LinkPreview | null; loading: boolean }[] = [];
    for (const url of activeDraftUrls) {
      const k = normalizeUrlKey(url);
      if (dismissedPreviewKeys.has(k) || unavailablePreviewKeys.has(k)) continue;
      const preview = composerPreviews[k] ?? null;
      const loading = loadingPreviewKeys.has(k);
      if (preview || loading) {
        cards.push({ url, key: k, preview, loading });
      }
    }
    return cards;
  }, [
    activeDraftUrls,
    dismissedPreviewKeys,
    unavailablePreviewKeys,
    composerPreviews,
    loadingPreviewKeys,
  ]);

  const dismissComposerPreview = (urlKey: string) => {
    setDismissedPreviewKeys((prev) => {
      const next = new Set(prev);
      next.add(urlKey);
      return next;
    });
    setLoadingPreviewKeys((prev) => {
      if (!prev.has(urlKey)) return prev;
      const next = new Set(prev);
      next.delete(urlKey);
      return next;
    });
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
  const customEmojis = snapshot.customEmojis ?? {};
  const peerStatus = resolveEmojiToken(peer?.statusEmoji, customEmojis);
  const peerStatusTitle = [
    peerStatus?.kind === "unicode" ? peerStatus.glyph : peer?.statusEmoji,
    peer?.statusText,
  ]
    .filter(Boolean)
    .join(" ");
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

  const composerPlaceholder = isThread ? "Reply…" : `Message ${snapshot.title}…`;
  const isComposerEmpty = draft.trim().length === 0 && (editor?.isEmpty ?? true);

  return (
    <div
      className="chat-root"
      style={{ "--chat-font-size": `${chatFontSize}px` } as CSSProperties}
    >
      {fontZoomBadgeVisible && (
        <div className="font-zoom-pill" role="status" aria-live="polite">
          <span>{chatFontSize}px</span>
          {chatFontSize !== DEFAULT_CHAT_FONT_SIZE && (
            <button
              type="button"
              className="font-zoom-reset"
              onClick={() => stepChatFontSize(0)}
            >
              Reset
            </button>
          )}
        </div>
      )}
      <header className="chat-header">
        <div className="chat-header-meta">
          <div className="chat-header-title">
            {headerIcon}
            {isThread ? (
              <button
                type="button"
                className="chat-header-jump-btn"
                title={`Jump to thread in ${snapshot.channelName}`}
                onClick={() =>
                  send({
                    op: "openParentChannel",
                    channelId: snapshot.channelId,
                    messageTs: snapshot.threadTs ?? null,
                  })
                }
              >
                {snapshot.channelName && snapshot.title.startsWith(snapshot.channelName) ? (
                  <>
                    <span className="chat-header-channel-prefix">{snapshot.channelName}</span>
                    <span>{snapshot.title.slice(snapshot.channelName.length)}</span>
                  </>
                ) : (
                  <span>{snapshot.title}</span>
                )}
              </button>
            ) : (
              <span>{snapshot.title}</span>
            )}
            {snapshot.online !== null && snapshot.online !== undefined && (
              <span
                className={`dot ${snapshot.online ? "online" : "offline"}`}
                aria-label={snapshot.online ? "Online" : "Offline"}
              />
            )}
            {peerStatus && (
              <span className="status-emoji" title={peerStatusTitle}>
                {peerStatus.kind === "image" ? (
                  <img
                    className="status-custom-emoji"
                    src={peerStatus.src}
                    alt={peer?.statusEmoji ?? ""}
                  />
                ) : (
                  peerStatus.glyph
                )}
              </span>
            )}
            {snapshot.demoMode && <span className="pill warning">Demo</span>}
          </div>
          {snapshot.subtitle &&
            (isThread ? (
              <button
                type="button"
                className="chat-header-sub chat-header-sub-btn"
                title={`Jump to thread in ${snapshot.channelName}`}
                onClick={() =>
                  send({
                    op: "openParentChannel",
                    channelId: snapshot.channelId,
                    messageTs: snapshot.threadTs ?? null,
                  })
                }
              >
                {snapshot.subtitle}
              </button>
            ) : (
              <div className="chat-header-sub chat-header-topic">
                <SlackInlineText
                  text={snapshot.subtitle}
                  users={snapshot.users}
                  customEmojis={customEmojis}
                  onOpenUrl={openUrlOrSlackFile}
                />
              </div>
            ))}
        </div>

        <div className="chat-header-actions">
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
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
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
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            {snapshot.authExpired && (
              <button
                type="button"
                className="btn primary"
                onClick={() => send({ op: "reauthorizeSlack" })}
              >
                Re-sign In
              </button>
            )}
            <button type="button" className="icon-btn" aria-label="Dismiss error" onClick={() => setErrorBanner(null)}>
              <CloseIcon size={12} />
            </button>
          </div>
        </div>
      )}

      <div
        className="chat-stream"
        ref={streamRef}
        role="log"
        aria-label={snapshot.title}
        onScroll={handleStreamScroll}
      >
        {!findQuery && snapshot.hasMoreOlder && filteredMessages.length > 0 && (
          <div className="history-load-banner">
            <button
              type="button"
              className="btn history-load-btn"
              disabled={loadingOlder}
              onClick={requestOlderMessages}
            >
              {loadingOlder ? "Loading earlier messages…" : "Load older messages"}
            </button>
          </div>
        )}
        {!findQuery &&
          !snapshot.hasMoreOlder &&
          !snapshot.demoMode &&
          !isThread &&
          filteredMessages.length > 0 && (
            <div className="history-beginning-banner">
              Beginning of {snapshot.title}
            </div>
          )}
        {filteredMessages.length === 0 ? (
          <div className="empty-state">
            {findQuery ? "No messages match your filter." : "No messages in this conversation yet."}
          </div>
        ) : (
          filteredMessages.map((msg) => (
            <MessageRow
              key={msg.ts}
              msg={msg}
              currentUserId={snapshot.currentUserId}
              workspaceUrl={snapshot.workspaceUrl}
              users={snapshot.users}
              userProfiles={snapshot.userProfiles ?? {}}
              customEmojis={customEmojis}
              providerAuths={providerAuths}
              isThreadTab={isThread}
              isHighlighted={highlightedMsgTs === msg.ts}
              reactionPickerOpen={reactionPickerTs === msg.ts}
              moreMenuOpen={moreMenuTs === msg.ts}
              isEditing={editingMsgTs === msg.ts}
              isConfirmingDelete={deletingMsgTs === msg.ts}
              linkCopied={copiedLinkTs === msg.ts}
              onToggleReactionPicker={() => {
                setMoreMenuTs(null);
                setReactionPickerTs((cur) => (cur === msg.ts ? null : msg.ts));
              }}
              onToggleMoreMenu={() => {
                setReactionPickerTs(null);
                setMoreMenuTs((cur) => (cur === msg.ts ? null : msg.ts));
              }}
              onCloseMoreMenu={() => setMoreMenuTs(null)}
              onToggleReaction={(emojiName, add) => {
                send({ op: "toggleReaction", ts: msg.ts, name: emojiName, add });
                setReactionPickerTs(null);
              }}
              onResolveReactionUsers={(emojiName) => {
                const cacheKey = `${msg.ts}:${emojiName}`;
                if (resolvedReactionKeysRef.current.has(cacheKey)) return;
                resolvedReactionKeysRef.current.add(cacheKey);
                send({ op: "resolveReactionUsers", ts: msg.ts, name: emojiName });
              }}
              onStartEdit={() => {
                setMoreMenuTs(null);
                setDeletingMsgTs(null);
                setEditingMsgTs(msg.ts);
              }}
              onCancelEdit={() => setEditingMsgTs(null)}
              onSaveEdit={(nextText) => {
                send({ op: "editMessage", ts: msg.ts, text: nextText });
                setEditingMsgTs(null);
              }}
              onRequestDelete={() => {
                setMoreMenuTs(null);
                setEditingMsgTs(null);
                setDeletingMsgTs(msg.ts);
              }}
              onCancelDelete={() => setDeletingMsgTs(null)}
              onConfirmDelete={() => {
                send({ op: "deleteMessage", ts: msg.ts });
                setDeletingMsgTs(null);
              }}
              onCopyText={(text, isLink) => {
                send({ op: "copyText", text });
                setMoreMenuTs(null);
                if (isLink) {
                  setCopiedLinkTs(msg.ts);
                  window.setTimeout(() => {
                    setCopiedLinkTs((cur) => (cur === msg.ts ? null : cur));
                  }, 1800);
                }
              }}
              onOpenUrl={openUrlOrSlackFile}
              onOpenThread={(split) => {
                setMoreMenuTs(null);
                send({ op: "openThread", channelId: msg.channelId, threadTs: msg.ts, split });
              }}
            />
          ))
        )}
        <div ref={streamEndRef} />
      </div>

      <div className="composer-wrap">
        {snapshot.draft.fromAgent && !isComposerEmpty && (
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
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                spellCheck={false}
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
                  editor?.chain().focus().toggleCodeBlock().run();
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
                  editor
                    ?.chain()
                    .focus()
                    .insertContent([
                      { type: "paragraph", content: [{ type: "text", text: "| Column 1 | Column 2 |" }] },
                      { type: "paragraph", content: [{ type: "text", text: "| --- | --- |" }] },
                      { type: "paragraph", content: [{ type: "text", text: "| Value 1 | Value 2 |" }] },
                    ])
                    .run();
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
                  className={`toolbar-btn format-glyph ${activeFormats.bold ? "active" : ""}`}
                  aria-label="Bold"
                  aria-pressed={activeFormats.bold}
                  title="Bold (Cmd/Ctrl+B)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleBold().run()}
                >
                  <strong>B</strong>
                </button>
                <button
                  type="button"
                  className={`toolbar-btn format-glyph ${activeFormats.italic ? "active" : ""}`}
                  aria-label="Italic"
                  aria-pressed={activeFormats.italic}
                  title="Italic (Cmd/Ctrl+I)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleItalic().run()}
                >
                  <em>I</em>
                </button>
                <button
                  type="button"
                  className={`toolbar-btn format-glyph ${activeFormats.underline ? "active" : ""}`}
                  aria-label="Underline"
                  aria-pressed={activeFormats.underline}
                  title="Underline (Cmd/Ctrl+U)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleUnderline().run()}
                >
                  <span style={{ textDecoration: "underline" }}>U</span>
                </button>
                <button
                  type="button"
                  className={`toolbar-btn format-glyph ${activeFormats.strike ? "active" : ""}`}
                  aria-label="Strikethrough"
                  aria-pressed={activeFormats.strike}
                  title="Strikethrough (Cmd/Ctrl+Shift+X)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleStrike().run()}
                >
                  <span style={{ textDecoration: "line-through" }}>S</span>
                </button>

                <div className="toolbar-dropdown-wrap">
                  <button
                    type="button"
                    className={`toolbar-btn toolbar-para-btn ${
                      headingMenuOpen || activeFormats.headingLevel > 0 ? "active" : ""
                    }`}
                    aria-label="Text style"
                    aria-expanded={headingMenuOpen}
                    title="Text style (Normal / Headings)"
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => setHeadingMenuOpen((o) => !o)}
                  >
                    <ParagraphIcon size={13} />
                    <ChevronIcon expanded={headingMenuOpen} size={9} />
                  </button>
                  {headingMenuOpen && (
                    <div className="heading-menu" role="menu" aria-label="Paragraph style">
                      <button
                        type="button"
                        className="menu-item"
                        role="menuitem"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => {
                          editor?.chain().focus().setParagraph().run();
                          setHeadingMenuOpen(false);
                        }}
                      >
                        <span>Normal text</span>
                      </button>
                      {([1, 2, 3] as const).map((lvl) => (
                        <button
                          key={lvl}
                          type="button"
                          className="menu-item"
                          role="menuitem"
                          onMouseDown={(e) => e.preventDefault()}
                          onClick={() => {
                            editor?.chain().focus().toggleHeading({ level: lvl }).run();
                            setHeadingMenuOpen(false);
                          }}
                        >
                          <span>Heading {lvl}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <span className="toolbar-sep" aria-hidden="true" />

                <button
                  type="button"
                  className={`toolbar-btn ${linkPopoverOpen || activeFormats.link ? "active" : ""}`}
                  aria-label="Link"
                  title="Insert link (Cmd/Ctrl+Shift+U)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={handleOpenLinkPopover}
                >
                  <LinkIcon size={13} />
                </button>
                <button
                  type="button"
                  className={`toolbar-btn ${activeFormats.orderedList ? "active" : ""}`}
                  aria-label="Ordered list"
                  aria-pressed={activeFormats.orderedList}
                  title="Ordered list"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleOrderedList().run()}
                >
                  <OrderedListIcon size={14} />
                </button>
                <button
                  type="button"
                  className={`toolbar-btn ${activeFormats.bulletList ? "active" : ""}`}
                  aria-label="Bulleted list"
                  aria-pressed={activeFormats.bulletList}
                  title="Bulleted list"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleBulletList().run()}
                >
                  <BulletListIcon size={14} />
                </button>
                <button
                  type="button"
                  className={`toolbar-btn ${activeFormats.blockquote ? "active" : ""}`}
                  aria-label="Blockquote"
                  aria-pressed={activeFormats.blockquote}
                  title="Blockquote"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleBlockquote().run()}
                >
                  <QuoteIcon size={13} />
                </button>
                <button
                  type="button"
                  className={`toolbar-btn ${activeFormats.code ? "active" : ""}`}
                  aria-label="Inline code"
                  aria-pressed={activeFormats.code}
                  title="Inline code (Cmd/Ctrl+E)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleCode().run()}
                >
                  <CodeIcon size={14} />
                </button>
                <button
                  type="button"
                  className={`toolbar-btn ${activeFormats.codeBlock ? "active" : ""}`}
                  aria-label="Code block"
                  aria-pressed={activeFormats.codeBlock}
                  title="Code block"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().toggleCodeBlock().run()}
                >
                  <CodeBlockIcon size={14} />
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  aria-label="Divider"
                  title="Insert horizontal divider"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => editor?.chain().focus().setHorizontalRule().run()}
                >
                  <DividerIcon size={14} />
                </button>
              </div>
            )}

            <div className="rich-composer-wrap" onClick={() => editor?.commands.focus()}>
              {isComposerEmpty && (
                <div className="rich-composer-placeholder" aria-hidden="true">
                  {composerPlaceholder}
                </div>
              )}
              <EditorContent editor={editor} />
            </div>

            {visibleComposerCards.length > 0 && (
              <div
                className={`composer-preview-wrap ${visibleComposerCards.length === 1 ? "single" : "multi"}`}
                aria-label="Link previews"
              >
                {visibleComposerCards.map(({ url, key, preview }) =>
                  preview ? (
                    <LinkPreviewCard
                      key={key}
                      preview={preview}
                      compact
                      authState={preview.authProvider ? providerAuths[preview.authProvider] ?? null : null}
                      users={snapshot.users}
                      userProfiles={snapshot.userProfiles}
                      customEmojis={customEmojis}
                      onOpenUrl={openUrlOrSlackFile}
                      onOpenFile={(fileId, u) =>
                        send({ op: "openFile", fileId, url: u ?? null, split: true })
                      }
                      onConnectProvider={(provider, u) =>
                        send({ op: "connectProvider", provider, url: u })
                      }
                      onCancelAuth={(provider) => send({ op: "cancelProviderAuth", provider })}
                      onCopyText={(text) => send({ op: "copyText", text })}
                      onLoadThumbnail={() => {
                        setLoadingPreviewKeys((prev) => {
                          const next = new Set(prev);
                          next.add(key);
                          return next;
                        });
                        send({ op: "fetchLinkPreview", url });
                      }}
                      onDismiss={() => dismissComposerPreview(key)}
                    />
                  ) : (
                    <div key={key} className="composer-unfurl-card loading" role="status">
                      <button
                        type="button"
                        className="composer-unfurl-dismiss"
                        aria-label="Remove link preview"
                        title="Remove link preview (send without preview)"
                        onClick={() => dismissComposerPreview(key)}
                      >
                        <CloseIcon size={10} />
                      </button>
                      <span className="composer-unfurl-loading-text">Loading link preview…</span>
                    </div>
                  ),
                )}
              </div>
            )}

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
                  onMouseDown={(e) => e.preventDefault()}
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
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => setFormattingOpen((o) => !o)}
                >
                  <span>Aa</span>
                </button>
                <button
                  type="button"
                  className={`composer-action-btn ${emojiPickerOpen ? "active" : ""}`}
                  aria-label="Emoji"
                  title="Insert emoji"
                  onMouseDown={(e) => e.preventDefault()}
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
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={handleTriggerMentionButton}
                >
                  <AtIcon size={15} />
                </button>
              </div>
              <button
                type="button"
                className="btn primary"
                disabled={isComposerEmpty}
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

const QUICK_REACTIONS: { name: string; emoji: string; label: string }[] = [
  { name: "white_check_mark", emoji: "✅", label: "Completed" },
  { name: "eyes", emoji: "👀", label: "Taking a look" },
  { name: "raised_hands", emoji: "🙌", label: "Nicely done" },
];

/**
 * Formats reaction reactor names matching native Slack Desktop's hover popover
 * (e.g. "Bingyu Shen, Srinath Premachandran, you, and Haram Kim").
 */
export function formatReactionActorsText(
  reaction: Pick<Message["reactions"][number], "count" | "reactedByMe" | "users">,
  currentUserId: string,
  users: Record<string, string>,
  userProfiles: Record<string, UserView>,
): string {
  const names: string[] = [];
  let sawSelf = false;
  let unresolvedCount = 0;

  for (const uid of reaction.users ?? []) {
    if (!uid) continue;
    if (currentUserId && uid === currentUserId) {
      if (!sawSelf) {
        sawSelf = true;
        names.push("you");
      }
      continue;
    }
    const resolved = userProfiles[uid]?.displayName || users[uid];
    if (resolved && resolved !== uid) {
      names.push(resolved);
    } else {
      unresolvedCount += 1;
    }
  }

  if (reaction.reactedByMe && !sawSelf) {
    names.push("you");
  }

  const totalCount = Math.max(reaction.count, names.length + unresolvedCount);
  const missingOthers = Math.max(0, totalCount - names.length);

  let displayItems: string[];
  let trailingOthers = missingOthers;

  if (names.length > 6) {
    displayItems = names.slice(0, 5);
    trailingOthers += names.length - 5;
  } else {
    displayItems = [...names];
  }

  if (displayItems.length === 0) {
    return totalCount === 1 ? "1 person" : `${totalCount} people`;
  }

  if (displayItems[0] === "you") {
    displayItems[0] = "You";
  }

  if (trailingOthers > 0) {
    const othersLabel = trailingOthers === 1 ? "1 other" : `${trailingOthers} others`;
    if (displayItems.length === 1) {
      return `${displayItems[0]} and ${othersLabel}`;
    }
    return `${displayItems.join(", ")}, and ${othersLabel}`;
  }

  if (displayItems.length === 1) {
    return displayItems[0]!;
  }
  if (displayItems.length === 2) {
    return `${displayItems[0]} and ${displayItems[1]}`;
  }
  return `${displayItems.slice(0, -1).join(", ")}, and ${displayItems[displayItems.length - 1]}`;
}

function buildMessagePermalink(msg: Message, workspaceUrl?: string | null): string | null {
  if (msg.permalink) return msg.permalink;
  if (!workspaceUrl || !msg.channelId || !msg.ts) return null;
  const base = workspaceUrl.replace(/\/+$/, "");
  const p = msg.ts.replace(".", "");
  const suffix =
    msg.threadTs && msg.threadTs !== msg.ts
      ? `?thread_ts=${encodeURIComponent(msg.threadTs)}&cid=${encodeURIComponent(msg.channelId)}`
      : "";
  return `${base}/archives/${msg.channelId}/p${p}${suffix}`;
}

function MessageRow({
  msg,
  currentUserId,
  workspaceUrl,
  users,
  userProfiles,
  customEmojis,
  providerAuths,
  isThreadTab,
  isHighlighted,
  reactionPickerOpen,
  moreMenuOpen,
  isEditing,
  isConfirmingDelete,
  linkCopied,
  onToggleReactionPicker,
  onToggleMoreMenu,
  onCloseMoreMenu,
  onToggleReaction,
  onResolveReactionUsers,
  onStartEdit,
  onCancelEdit,
  onSaveEdit,
  onRequestDelete,
  onCancelDelete,
  onConfirmDelete,
  onCopyText,
  onOpenUrl,
  onOpenThread,
}: {
  msg: Message;
  currentUserId: string;
  workspaceUrl?: string | null;
  users: Record<string, string>;
  userProfiles: Record<string, UserView>;
  customEmojis: Record<string, string>;
  providerAuths: Record<string, ProviderAuthState>;
  isThreadTab: boolean;
  isHighlighted?: boolean;
  reactionPickerOpen: boolean;
  moreMenuOpen: boolean;
  isEditing: boolean;
  isConfirmingDelete: boolean;
  linkCopied: boolean;
  onToggleReactionPicker: () => void;
  onToggleMoreMenu: () => void;
  onCloseMoreMenu: () => void;
  onToggleReaction: (emojiName: string, add: boolean) => void;
  onResolveReactionUsers: (emojiName: string) => void;
  onStartEdit: () => void;
  onCancelEdit: () => void;
  onSaveEdit: (nextText: string) => void;
  onRequestDelete: () => void;
  onCancelDelete: () => void;
  onConfirmDelete: () => void;
  onCopyText: (text: string, isLink?: boolean) => void;
  onOpenUrl: (url: string) => void;
  onOpenThread: (split: boolean) => void;
}) {
  const profile = userProfiles[msg.userId];
  const statusEmoji = resolveEmojiToken(profile?.statusEmoji, customEmojis);
  const statusTooltip = [
    statusEmoji?.kind === "unicode" ? statusEmoji.glyph : profile?.statusEmoji,
    profile?.statusText,
  ]
    .filter(Boolean)
    .join(" ");
  const replyUserIds = (msg.replyUsers ?? []).slice(0, 4);
  const isOwnMessage = Boolean(currentUserId) && msg.userId === currentUserId;
  const messageLink = buildMessagePermalink(msg, workspaceUrl);
  const actionsOpen = reactionPickerOpen || moreMenuOpen;

  const [editDraft, setEditDraft] = useState(msg.text);
  const editInputRef = useRef<HTMLTextAreaElement>(null);
  const [hoveredReaction, setHoveredReaction] = useState<{
    name: string;
    pillCenterX: number;
    cardLeft: number;
    top: number;
    below: boolean;
  } | null>(null);

  useEffect(() => {
    if (!hoveredReaction) return;
    const clear = () => setHoveredReaction(null);
    window.addEventListener("scroll", clear, true);
    return () => window.removeEventListener("scroll", clear, true);
  }, [hoveredReaction]);

  const showReactionHover = (
    reaction: Message["reactions"][number],
    targetEl: HTMLElement,
  ) => {
    const rect = targetEl.getBoundingClientRect();
    const pillCenterX = rect.left + rect.width / 2;
    const halfCard = 115;
    const vw = typeof window !== "undefined" ? window.innerWidth : 800;
    const cardLeft = Math.max(halfCard + 8, Math.min(vw - halfCard - 8, pillCenterX));
    const below = rect.top < 130;
    const top = below ? rect.bottom + 8 : rect.top - 8;
    setHoveredReaction({ name: reaction.name, pillCenterX, cardLeft, top, below });

    const uids = reaction.users ?? [];
    const hasMissingUsers =
      uids.length < Math.min(reaction.count, 12) ||
      uids.some((uid) => {
        if (uid === currentUserId) return false;
        const known = userProfiles[uid]?.displayName || users[uid];
        return !known || known === uid;
      });
    if (hasMissingUsers) {
      onResolveReactionUsers(reaction.name);
    }
  };

  useEffect(() => {
    if (isEditing) {
      setEditDraft(msg.text);
      window.setTimeout(() => {
        const el = editInputRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(el.value.length, el.value.length);
        }
      }, 0);
    }
  }, [isEditing, msg.text]);

  const submitEdit = () => {
    const trimmed = editDraft.trim();
    if (!trimmed) return;
    if (trimmed === msg.text.trim()) {
      onCancelEdit();
      return;
    }
    onSaveEdit(trimmed);
  };

  return (
    <article
      data-msg-ts={msg.ts}
      className={`msg ${msg.mentionsMe ? "mention" : ""} ${isHighlighted ? "jump-highlight" : ""} ${actionsOpen ? "actions-open" : ""} ${isEditing ? "editing" : ""}`}
    >
      {!isEditing && (
        <div className="msg-hover-bar" role="toolbar" aria-label="Message actions">
          {QUICK_REACTIONS.map((qr) => {
            const existing = msg.reactions.find((r) => r.name === qr.name);
            const active = Boolean(existing?.reactedByMe);
            return (
              <button
                key={qr.name}
                type="button"
                className={`msg-hover-btn quick-emoji ${active ? "active" : ""}`}
                aria-label={qr.label}
                title={qr.label}
                onClick={() => onToggleReaction(qr.name, !active)}
              >
                <span aria-hidden="true">{qr.emoji}</span>
              </button>
            );
          })}

          <div className="msg-hover-anchor">
            <button
              type="button"
              className={`msg-hover-btn ${reactionPickerOpen ? "active" : ""}`}
              aria-label="Add reaction"
              title="Add reaction"
              aria-expanded={reactionPickerOpen}
              onClick={onToggleReactionPicker}
            >
              <AddReactionIcon size={15} />
            </button>
            {reactionPickerOpen && (
              <div className="msg-reaction-popover from-hover">
                <EmojiPicker
                  title="Add reaction"
                  onSelect={(entry) => onToggleReaction(entry.name, true)}
                />
              </div>
            )}
          </div>

          {!isThreadTab && (
            <button
              type="button"
              className="msg-hover-btn"
              aria-label="Reply in thread"
              title="Reply in thread"
              onClick={(e) => onOpenThread(!e.altKey)}
            >
              <ThreadIcon size={15} />
            </button>
          )}

          <div className="msg-hover-anchor">
            <button
              type="button"
              className={`msg-hover-btn ${moreMenuOpen ? "active" : ""}`}
              aria-label="More actions"
              title="More actions"
              aria-haspopup="menu"
              aria-expanded={moreMenuOpen}
              onClick={onToggleMoreMenu}
            >
              <MoreVerticalIcon size={15} />
            </button>

            {moreMenuOpen && (
              <div className="msg-more-menu" role="menu" aria-label="Message options">
                {isOwnMessage && (
                  <>
                    <button
                      type="button"
                      role="menuitem"
                      className="msg-more-item"
                      onClick={onStartEdit}
                    >
                      <PencilIcon size={14} />
                      <span className="msg-more-label">Edit message</span>
                      <span className="msg-more-shortcut">E</span>
                    </button>
                    <div className="msg-more-sep" role="separator" />
                  </>
                )}

                {messageLink && (
                  <button
                    type="button"
                    role="menuitem"
                    className="msg-more-item"
                    onClick={() => onCopyText(messageLink, true)}
                  >
                    <LinkIcon size={14} />
                    <span className="msg-more-label">Copy link</span>
                    <span className="msg-more-shortcut">L</span>
                  </button>
                )}

                <button
                  type="button"
                  role="menuitem"
                  className="msg-more-item"
                  onClick={() => onCopyText(msg.text, false)}
                >
                  <CopyTextIcon size={14} />
                  <span className="msg-more-label">Copy message</span>
                  <span className="msg-more-shortcut">⌘C</span>
                </button>

                {!isThreadTab && (
                  <button
                    type="button"
                    role="menuitem"
                    className="msg-more-item"
                    onClick={() => onOpenThread(true)}
                  >
                    <ThreadIcon size={14} />
                    <span className="msg-more-label">Reply in thread</span>
                  </button>
                )}

                {messageLink && (
                  <button
                    type="button"
                    role="menuitem"
                    className="msg-more-item"
                    onClick={() => {
                      onCloseMoreMenu();
                      onOpenUrl(messageLink);
                    }}
                  >
                    <ExternalLinkIcon size={14} />
                    <span className="msg-more-label">Open in Slack</span>
                  </button>
                )}

                {isOwnMessage && (
                  <>
                    <div className="msg-more-sep" role="separator" />
                    <button
                      type="button"
                      role="menuitem"
                      className="msg-more-item danger"
                      onClick={onRequestDelete}
                    >
                      <TrashIcon size={14} />
                      <span className="msg-more-label">Delete message…</span>
                      <span className="msg-more-shortcut">delete</span>
                    </button>
                  </>
                )}
              </div>
            )}
          </div>
        </div>
      )}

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
          {statusEmoji && (
            <span
              className="status-emoji"
              title={statusTooltip || undefined}
              aria-label={profile?.statusText ? `Status: ${profile.statusText}` : "Custom status"}
            >
              {statusEmoji.kind === "image" ? (
                <img
                  className="status-custom-emoji"
                  src={statusEmoji.src}
                  alt={profile?.statusEmoji ?? ""}
                />
              ) : (
                statusEmoji.glyph
              )}
            </span>
          )}
          <time className="msg-time">{formatSlackTimestamp(msg.ts)}</time>
          {linkCopied && (
            <span className="msg-copied-pill" role="status">
              <CheckIcon size={11} />
              <span>Link copied</span>
            </span>
          )}
        </div>

        {isEditing ? (
          <div className="msg-edit-box">
            <textarea
              ref={editInputRef}
              className="msg-edit-textarea"
              aria-label="Edit message"
              rows={Math.min(8, Math.max(2, editDraft.split("\n").length))}
              value={editDraft}
              onChange={(e) => setEditDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  onCancelEdit();
                } else if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  submitEdit();
                }
              }}
            />
            <div className="msg-edit-actions">
              <button type="button" className="btn" onClick={onCancelEdit}>
                Cancel
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={!editDraft.trim()}
                onClick={submitEdit}
              >
                Save Changes
              </button>
            </div>
          </div>
        ) : (
          <SlackMarkdown
            text={msg.text}
            users={users}
            customEmojis={customEmojis}
            fileLinks={(() => {
              const map: Record<string, { title: string; url?: string; isCanvas?: boolean }> = {};
              for (const att of msg.attachments ?? []) {
                if (att.fileId && att.title) {
                  map[att.fileId] = {
                    title: att.title,
                    url: att.url || undefined,
                    isCanvas: att.badge === "Canvas" || att.siteName === "Canvas",
                  };
                }
              }
              return Object.keys(map).length > 0 ? map : undefined;
            })()}
            onOpenUrl={onOpenUrl}
            onOpenFile={(fileId, u) =>
              send({ op: "openFile", fileId, url: u ?? null, split: true })
            }
          />
        )}

        {isConfirmingDelete && (
          <div className="msg-delete-confirm" role="alertdialog" aria-label="Confirm delete message">
            <span>Delete this message? This cannot be undone.</span>
            <div className="msg-delete-confirm-actions">
              <button type="button" className="btn" onClick={onCancelDelete}>
                Cancel
              </button>
              <button type="button" className="btn danger" onClick={onConfirmDelete}>
                Delete
              </button>
            </div>
          </div>
        )}

        {msg.attachments && msg.attachments.length > 0 && (
          <div className="unfurl-list">
            {msg.attachments.map((att, idx) => (
              <LinkPreviewCard
                key={`${att.url || att.title || "att"}:${idx}`}
                preview={att}
                authState={att.authProvider ? providerAuths[att.authProvider] ?? null : null}
                users={users}
                userProfiles={userProfiles}
                customEmojis={customEmojis}
                onOpenUrl={onOpenUrl}
                onOpenFile={(fileId, u) =>
                  send({ op: "openFile", fileId, url: u ?? null, split: true })
                }
                onDownloadFile={(fileId, u) =>
                  send({ op: "downloadFile", fileId, url: u ?? null })
                }
                onConnectProvider={(provider, u) =>
                  send({ op: "connectProvider", provider, url: u, messageTs: msg.ts })
                }
                onCancelAuth={(provider) => send({ op: "cancelProviderAuth", provider })}
                onCopyText={(text) => send({ op: "copyText", text })}
                onLoadThumbnail={
                  att.url
                    ? () => send({ op: "loadMessagePreview", ts: msg.ts, url: att.url })
                    : undefined
                }
              />
            ))}
          </div>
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
          {msg.reactions.map((r) => {
            const resolved = resolveEmojiToken(r.name, customEmojis);
            return (
              <button
                type="button"
                key={r.name}
                className={`reaction-pill ${r.reactedByMe ? "mine" : ""}`}
                aria-label={`:${r.name}: ${r.count}`}
                onMouseEnter={(e) => showReactionHover(r, e.currentTarget)}
                onMouseLeave={() =>
                  setHoveredReaction((cur) => (cur?.name === r.name ? null : cur))
                }
                onFocus={(e) => showReactionHover(r, e.currentTarget)}
                onBlur={() =>
                  setHoveredReaction((cur) => (cur?.name === r.name ? null : cur))
                }
                onClick={() => onToggleReaction(r.name, !r.reactedByMe)}
              >
                {resolved?.kind === "image" ? (
                  <img
                    className="reaction-custom-emoji"
                    src={resolved.src}
                    alt={`:${r.name}:`}
                  />
                ) : (
                  <span>{resolved?.kind === "unicode" ? resolved.glyph : `:${r.name}:`}</span>
                )}
                <span>{r.count}</span>
              </button>
            );
          })}

          {hoveredReaction && (() => {
            const activeReaction = msg.reactions.find((r) => r.name === hoveredReaction.name);
            if (!activeReaction) return null;
            const resolved = resolveEmojiToken(activeReaction.name, customEmojis);
            const actorsText = formatReactionActorsText(
              activeReaction,
              currentUserId,
              users,
              userProfiles,
            );
            const caretOffset = Math.max(
              -92,
              Math.min(92, hoveredReaction.pillCenterX - hoveredReaction.cardLeft),
            );
            return (
              <div
                role="tooltip"
                className={`reaction-popover ${hoveredReaction.below ? "below" : "above"}`}
                style={{
                  left: hoveredReaction.cardLeft,
                  top: hoveredReaction.top,
                }}
              >
                <div className="reaction-popover-emoji" aria-hidden="true">
                  {resolved?.kind === "image" ? (
                    <img
                      className="reaction-popover-custom-img"
                      src={resolved.src}
                      alt={`:${activeReaction.name}:`}
                    />
                  ) : resolved?.kind === "unicode" ? (
                    <span className="reaction-popover-unicode">{resolved.glyph}</span>
                  ) : (
                    <span className="reaction-popover-code">:{activeReaction.name}:</span>
                  )}
                </div>
                <div className="reaction-popover-text">
                  <strong className="reaction-popover-actors">{actorsText}</strong>{" "}
                  <span className="reaction-popover-suffix">
                    reacted with :{activeReaction.name}:
                  </span>
                </div>
                <span
                  className="reaction-popover-caret"
                  aria-hidden="true"
                  style={{ left: `calc(50% + ${caretOffset}px)` }}
                />
              </div>
            );
          })()}

          {msg.reactions.length > 0 && (
            <div className="msg-reaction-wrap">
              <button
                type="button"
                className={`add-reaction-btn ${reactionPickerOpen ? "active" : ""}`}
                aria-label="Add another reaction"
                title="Add reaction"
                onClick={onToggleReactionPicker}
              >
                <SmileIcon size={13} />
              </button>
            </div>
          )}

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
