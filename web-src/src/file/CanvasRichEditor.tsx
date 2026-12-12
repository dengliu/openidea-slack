/**
 * Native-Slack-style always-editable rich WYSIWYG Canvas editor powered by TipTap v3.
 *
 * Users click directly anywhere in an editable Canvas to edit headings, paragraphs,
 * tables, checklists, lists, blockquotes, links, and code blocks in place — with a
 * floating dark selection formatting toolbar, inline link popover, emoji picker,
 * live Document Outline syncing, and surgical `section_id` auto-save.
 */
import { EditorContent, useEditor, type Editor, type JSONContent } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { EmojiPicker } from "../chat/EmojiPicker";
import { Avatar } from "../shared/Avatar";
import { resolveSlackEmoji } from "../shared/emoji";
import {
  AddReactionIcon,
  BulletListIcon,
  CheckIcon,
  ChecklistIcon,
  CloseIcon,
  CodeIcon,
  ExternalLinkIcon,
  HashIcon,
  LinkIcon,
  LockIcon,
  OrderedListIcon,
  QuoteIcon,
} from "../shared/icons";
import type { CanvasChannelOption, LinkedFileRef, UserView } from "../shared/types";
import {
  CanvasCallout,
  CanvasDatePillNode,
  CanvasEmojiNode,
  CanvasFileChipNode,
  CanvasFlexbox,
  CanvasFlexboxColumn,
  CanvasImageNode,
  CanvasMentionNode,
  CanvasSectionIdExtension,
  CanvasTable,
  CanvasTableCell,
  CanvasTableHeader,
  CanvasTableRow,
  CanvasTaskItem,
  CanvasTaskList,
  canvasHtmlToTipTapDoc,
  canvasMarkdownToTipTapDoc,
  computeCanvasEditPlan,
  detectCanvasMentionTrigger,
  extractCanvasSections,
  extractTipTapOutline,
  tiptapDocToCanvasMarkdown,
  type CanvasCodecContext,
  type CanvasEditPlan,
  type CanvasMentionTrigger,
  type CanvasSectionSnapshot,
  type LiveOutlineItem,
} from "./canvasCodec";

export interface RemoteMentionResults {
  kind: "user" | "channel";
  query: string;
  users: UserView[];
  channels: CanvasChannelOption[];
}

export interface CanvasRichEditorProps {
  fileId: string;
  contentHtml?: string | null;
  contentMarkdown?: string | null;
  /** Incremented only when the user explicitly clicks Refresh or reloads from Slack. */
  reloadNonce: number;
  editable: boolean;
  users: Record<string, string>;
  userProfiles?: Record<string, UserView>;
  channels?: Record<string, string>;
  channelOptions?: CanvasChannelOption[];
  currentUserId?: string | null;
  canvasMemberIds?: string[];
  remoteMentionResults?: RemoteMentionResults | null;
  linkedFiles?: Record<string, LinkedFileRef>;
  inlineImages?: Record<string, string>;
  customEmojis?: Record<string, string>;
  workspaceHost?: string | null;
  onOpenUrl: (url: string) => void;
  onOpenFile: (fileId: string, url?: string) => void;
  onJumpToHeading?: (outlineIndex: number) => void;
  onOutlineChange?: (outline: LiveOutlineItem[]) => void;
  onSearchMentions?: (kind: "user" | "channel", query: string) => void;
  onDirtyChange: (plan: CanvasEditPlan) => void;
  onRequestImmediateSave: (plan: CanvasEditPlan) => void;
  /** Updated by parent whenever a save completes so baseline section snapshots stay synced. */
  savedNonce: number;
}

interface FloatingPos {
  top: number;
  left: number;
}

function toggleCanvasChecklist(editor: Editor): void {
  const { $from } = editor.state.selection;
  for (let d = $from.depth; d > 0; d--) {
    const ancestor = $from.node(d);
    if (ancestor.type.name === "canvasTaskList") {
      // Unwrap checklist back into paragraphs.
      const items: JSONContent[] = [];
      ancestor.forEach((child) => {
        child.forEach((block) => {
          items.push(block.toJSON() as JSONContent);
        });
      });
      const start = $from.before(d);
      const end = $from.after(d);
      editor
        .chain()
        .focus()
        .deleteRange({ from: start, to: end })
        .insertContentAt(start, items.length > 0 ? items : [{ type: "paragraph" }])
        .run();
      return;
    }
  }
  // Wrap current block or selected list into a `canvasTaskList`.
  const blockDepth = Math.min($from.depth, 1);
  const block = $from.node(blockDepth);
  const start = $from.before(blockDepth);
  const end = $from.after(blockDepth);
  const taskItems: JSONContent[] = [];
  if (block.type.name === "bulletList" || block.type.name === "orderedList") {
    block.forEach((li) => {
      const inner: JSONContent[] = [];
      li.forEach((b) => inner.push(b.toJSON() as JSONContent));
      taskItems.push({
        type: "canvasTaskItem",
        attrs: { checked: false, sectionId: li.attrs?.sectionId ?? null },
        content: inner.length > 0 ? inner : [{ type: "paragraph" }],
      });
    });
  } else {
    taskItems.push({
      type: "canvasTaskItem",
      attrs: { checked: false, sectionId: block.attrs?.sectionId ?? null },
      content: [
        {
          type: "paragraph",
          content: (block.toJSON() as JSONContent).content,
        },
      ],
    });
  }
  editor
    .chain()
    .focus()
    .deleteRange({ from: start, to: end })
    .insertContentAt(start, { type: "canvasTaskList", content: taskItems })
    .run();
}

function extractFocusSectionId(href: string): string | null {
  const m = /[?&]focus_section_id=([^&#]+)/i.exec(href);
  if (!m) return null;
  try {
    return decodeURIComponent(m[1]!);
  } catch {
    return m[1]!;
  }
}

export function CanvasRichEditor({
  fileId,
  contentHtml,
  contentMarkdown,
  reloadNonce,
  editable,
  users,
  userProfiles = {},
  channels = {},
  channelOptions = [],
  currentUserId = null,
  canvasMemberIds = [],
  remoteMentionResults = null,
  linkedFiles = {},
  inlineImages = {},
  customEmojis = {},
  workspaceHost = null,
  onOpenUrl,
  onOpenFile,
  onJumpToHeading,
  onOutlineChange,
  onSearchMentions,
  onDirtyChange,
  onRequestImmediateSave,
  savedNonce,
}: CanvasRichEditorProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const initialSectionsRef = useRef<CanvasSectionSnapshot[]>([]);
  const suppressingUpdateRef = useRef(false);
  const dirtyRef = useRef(false);
  const loadedKeyRef = useRef<string>("");

  const [toolbarPos, setToolbarPos] = useState<FloatingPos | null>(null);
  const [blockMenuOpen, setBlockMenuOpen] = useState(false);
  const [linkPopoverOpen, setLinkPopoverOpen] = useState(false);
  const [linkUrlDraft, setLinkUrlDraft] = useState("");
  const [emojiPopoverOpen, setEmojiPopoverOpen] = useState(false);
  const [activeLinkPill, setActiveLinkPill] = useState<{
    href: string;
    pos: FloatingPos;
  } | null>(null);
  const [mentionTrigger, setMentionTrigger] = useState<CanvasMentionTrigger | null>(null);
  const [mentionPos, setMentionPos] = useState<{ top: number; left: number; placeAbove: boolean } | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);
  const mentionSearchTimerRef = useRef<number | null>(null);
  const lastRemoteQueryRef = useRef<string>("");
  const [, setToolbarTick] = useState(0);

  const canvasMemberSet = useMemo(() => new Set(canvasMemberIds), [canvasMemberIds]);

  const mentionCandidates = useMemo(() => {
    if (!mentionTrigger) return [] as Array<
      | { kind: "user"; id: string; label: string; user: UserView; inCanvas: boolean }
      | { kind: "channel"; id: string; label: string; isPrivate: boolean }
    >;
    const q = mentionTrigger.query.trim().toLowerCase();

    if (mentionTrigger.kind === "user") {
      const byId = new Map<string, UserView>();
      for (const [uid, view] of Object.entries(userProfiles)) {
        byId.set(uid, view);
      }
      for (const [uid, name] of Object.entries(users)) {
        if (!byId.has(uid) && name && name !== uid) {
          byId.set(uid, {
            id: uid,
            username: name,
            displayName: name,
            online: false,
            dndSnoozed: false,
            isBot: false,
          });
        }
      }
      if (
        remoteMentionResults &&
        remoteMentionResults.kind === "user" &&
        remoteMentionResults.query.toLowerCase() === q
      ) {
        for (const u of remoteMentionResults.users) {
          const existing = byId.get(u.id);
          byId.set(u.id, existing ? { ...u, avatarDataUrl: u.avatarDataUrl ?? existing.avatarDataUrl, online: existing.online || u.online } : u);
        }
      }
      const list = Array.from(byId.values())
        .filter((u) => {
          if (!q) return true;
          return (
            u.displayName.toLowerCase().includes(q) ||
            (u.username ?? "").toLowerCase().includes(q) ||
            (u.title?.toLowerCase().includes(q) ?? false)
          );
        })
        .map((u) => ({
          kind: "user" as const,
          id: u.id,
          label: u.displayName,
          user: u,
          inCanvas: canvasMemberSet.size === 0 || canvasMemberSet.has(u.id),
        }));

      list.sort((a, b) => {
        if (a.inCanvas !== b.inCanvas) return a.inCanvas ? -1 : 1;
        if (q) {
          const aStarts = a.label.toLowerCase().startsWith(q);
          const bStarts = b.label.toLowerCase().startsWith(q);
          if (aStarts !== bStarts) return aStarts ? -1 : 1;
        }
        return a.label.localeCompare(b.label);
      });
      return list.slice(0, 10);
    }

    // Channel (`#`) candidates
    const byId = new Map<string, CanvasChannelOption>();
    for (const ch of channelOptions) {
      byId.set(ch.id, ch);
    }
    for (const [cid, name] of Object.entries(channels)) {
      if (!byId.has(cid) && name) {
        byId.set(cid, {
          id: cid,
          name: name.replace(/^#/, ""),
          isPrivate: cid.startsWith("G"),
        });
      }
    }
    if (
      remoteMentionResults &&
      remoteMentionResults.kind === "channel" &&
      remoteMentionResults.query.toLowerCase() === q
    ) {
      for (const ch of remoteMentionResults.channels) {
        if (!byId.has(ch.id)) {
          byId.set(ch.id, ch);
        }
      }
    }
    const list = Array.from(byId.values())
      .filter((ch) => !q || ch.name.toLowerCase().includes(q))
      .map((ch) => ({
        kind: "channel" as const,
        id: ch.id,
        label: ch.name,
        isPrivate: Boolean(ch.isPrivate),
      }));

    if (q) {
      list.sort((a, b) => {
        const aStarts = a.label.toLowerCase().startsWith(q);
        const bStarts = b.label.toLowerCase().startsWith(q);
        if (aStarts !== bStarts) return aStarts ? -1 : 1;
        return a.label.localeCompare(b.label);
      });
    }
    return list.slice(0, 10);
  }, [
    mentionTrigger,
    userProfiles,
    users,
    channelOptions,
    channels,
    canvasMemberSet,
    remoteMentionResults,
  ]);

  const mentionTriggerRef = useRef(mentionTrigger);
  mentionTriggerRef.current = mentionTrigger;
  const mentionCandidatesRef = useRef(mentionCandidates);
  mentionCandidatesRef.current = mentionCandidates;
  const mentionIndexRef = useRef(mentionIndex);
  mentionIndexRef.current = mentionIndex;

  const codecCtx = useMemo<CanvasCodecContext>(
    () => ({
      currentFileId: fileId,
      currentUserId,
      users,
      channels,
      linkedFiles,
      inlineImages,
      customEmojis,
      workspaceHost,
    }),
    [
      fileId,
      currentUserId,
      users,
      channels,
      linkedFiles,
      inlineImages,
      customEmojis,
      workspaceHost,
    ],
  );

  const initialDoc = useMemo<JSONContent>(() => {
    if (contentHtml) {
      return canvasHtmlToTipTapDoc(contentHtml, codecCtx);
    }
    if (contentMarkdown) {
      return canvasMarkdownToTipTapDoc(contentMarkdown, codecCtx);
    }
    return { type: "doc", content: [{ type: "paragraph" }] };
  }, [contentHtml, contentMarkdown, codecCtx]);

  const scrollToSectionId = useCallback((sectionId: string): boolean => {
    const root = wrapRef.current;
    if (!root) return false;
    const escaped =
      typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(sectionId)
        : sectionId.replace(/["\\]/g, "\\$&");
    const target = root.querySelector<HTMLElement>(
      `[data-section-id="${escaped}"]`,
    );
    if (!target) return false;
    target.scrollIntoView?.({ behavior: "smooth", block: "start" });
    return true;
  }, []);

  const navigateHref = useCallback(
    (href: string) => {
      const focusSid = extractFocusSectionId(href);
      if (focusSid && href.includes(fileId) && scrollToSectionId(focusSid)) {
        return;
      }
      const fileMatch =
        /^https?:\/\/[^/]*slack\.com\/(?:docs\/[^/]+\/(F[A-Z0-9]{8,13})|canvas\/(F[A-Z0-9]{8,13})|files\/[^/]+\/(F[A-Z0-9]{8,13}))/i.exec(
          href,
        );
      const targetFid = fileMatch?.[1] || fileMatch?.[2] || fileMatch?.[3];
      if (targetFid && targetFid !== fileId) {
        onOpenFile(targetFid, href);
        return;
      }
      onOpenUrl(href);
    },
    [fileId, onOpenFile, onOpenUrl, scrollToSectionId],
  );

  const buildEditPlan = useCallback((ed: Editor): CanvasEditPlan => {
    const json = ed.getJSON();
    return computeCanvasEditPlan(initialSectionsRef.current, json);
  }, []);

  const updateFloatingPosition = useCallback(
    (ed: Editor) => {
      setToolbarTick((t) => t + 1);
      const wrap = wrapRef.current;
      if (!wrap || !editable) {
        setToolbarPos(null);
        setActiveLinkPill(null);
        return;
      }
      const { from, to, empty } = ed.state.selection;

      // Collapsed caret inside a hyperlink -> show compact Link Quick-Action pill!
      if (empty) {
        if (!linkPopoverOpen && !emojiPopoverOpen) {
          setToolbarPos(null);
          setBlockMenuOpen(false);
        }
        const linkAttrs = ed.getAttributes("link") as { href?: string };
        if (linkAttrs?.href && typeof ed.view?.coordsAtPos === "function") {
          try {
            const coords = ed.view.coordsAtPos(from);
            const rect = wrap.getBoundingClientRect();
            const top = Math.max(8, coords.bottom - rect.top + 6);
            const left = Math.max(
              12,
              Math.min(Math.max(12, rect.width - 280), coords.left - rect.left),
            );
            setActiveLinkPill({ href: linkAttrs.href, pos: { top, left } });
          } catch {
            setActiveLinkPill(null);
          }
        } else {
          setActiveLinkPill(null);
        }
        return;
      }

      setActiveLinkPill(null);
      if (typeof ed.view?.coordsAtPos !== "function") {
        setToolbarPos({ top: 8, left: 16 });
        return;
      }
      try {
        const startCoords = ed.view.coordsAtPos(from);
        const endCoords = ed.view.coordsAtPos(to);
        const rect = wrap.getBoundingClientRect();
        const midX = (startCoords.left + endCoords.right) / 2 - rect.left;
        const barWidth = 410;
        const maxLeft = Math.max(8, rect.width - barWidth - 8);
        const left = Math.max(8, Math.min(maxLeft, midX - barWidth / 2));
        const aboveTop = startCoords.top - rect.top - 48;
        const top = aboveTop >= 4 ? aboveTop : endCoords.bottom - rect.top + 10;
        setToolbarPos({ top, left });
      } catch {
        setToolbarPos({ top: 8, left: 16 });
      }
    },
    [editable, linkPopoverOpen, emojiPopoverOpen],
  );

  const updateMentionTrigger = useCallback(
    (ed: Editor) => {
      if (!editable) {
        setMentionTrigger(null);
        setMentionPos(null);
        return;
      }
      const trigger = detectCanvasMentionTrigger(ed);
      setMentionTrigger(trigger);
      if (!trigger) {
        setMentionPos(null);
        return;
      }
      setMentionIndex(0);
      const wrap = wrapRef.current;
      if (wrap && typeof ed.view?.coordsAtPos === "function") {
        try {
          const coords = ed.view.coordsAtPos(trigger.from);
          const rect = wrap.getBoundingClientRect();
          const popoverWidth = Math.min(440, Math.max(260, rect.width - 24));
          const left = Math.max(
            8,
            Math.min(Math.max(8, rect.width - popoverWidth - 8), coords.left - rect.left),
          );
          const spaceAbove = coords.top - rect.top;
          const placeAbove = spaceAbove >= 220;
          const top = placeAbove
            ? Math.max(8, coords.top - rect.top - 8)
            : Math.max(8, coords.bottom - rect.top + 6);
          setMentionPos({ top, left, placeAbove });
        } catch {
          setMentionPos({ top: 32, left: 12, placeAbove: false });
        }
      } else {
        setMentionPos({ top: 32, left: 12, placeAbove: false });
      }
    },
    [editable],
  );

  // Debounced live workspace search when typing `@query` or `#query` (finds any org user/channel!).
  useEffect(() => {
    if (mentionSearchTimerRef.current !== null) {
      window.clearTimeout(mentionSearchTimerRef.current);
      mentionSearchTimerRef.current = null;
    }
    if (!mentionTrigger || !onSearchMentions) return;
    const q = mentionTrigger.query.trim();
    if (q.length < 1) return;
    const key = `${mentionTrigger.kind}:${q.toLowerCase()}`;
    if (lastRemoteQueryRef.current === key) return;
    mentionSearchTimerRef.current = window.setTimeout(() => {
      mentionSearchTimerRef.current = null;
      lastRemoteQueryRef.current = key;
      onSearchMentions(mentionTrigger.kind, q);
    }, 200);
    return () => {
      if (mentionSearchTimerRef.current !== null) {
        window.clearTimeout(mentionSearchTimerRef.current);
        mentionSearchTimerRef.current = null;
      }
    };
  }, [mentionTrigger, onSearchMentions]);

  const editorRef = useRef<Editor | null>(null);

  const selectMentionCandidate = useCallback(
    (
      item:
        | { kind: "user"; id: string; label: string; user: UserView; inCanvas: boolean }
        | { kind: "channel"; id: string; label: string; isPrivate: boolean },
    ) => {
      const ed = editorRef.current;
      const trigger = mentionTriggerRef.current;
      if (!ed || !trigger) return;
      ed.chain()
        .focus()
        .deleteRange({ from: trigger.from, to: trigger.to })
        .insertContent([
          {
            type: "canvasMention",
            attrs: {
              kind: item.kind,
              id: item.id,
              label: item.label,
              isSelf: Boolean(item.kind === "user" && currentUserId && item.id === currentUserId),
            },
          },
          { type: "text", text: " " },
        ])
        .run();
      setMentionTrigger(null);
      setMentionPos(null);
      setMentionIndex(0);
    },
    [currentUserId],
  );
  const selectMentionCandidateRef = useRef(selectMentionCandidate);
  selectMentionCandidateRef.current = selectMentionCandidate;

  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        heading: { levels: [1, 2, 3] },
        link: {
          openOnClick: false,
          autolink: true,
          HTMLAttributes: { class: "canvas-link" },
        },
      }),
      CanvasSectionIdExtension,
      CanvasCallout,
      CanvasFlexbox,
      CanvasFlexboxColumn,
      CanvasTable,
      CanvasTableRow,
      CanvasTableHeader,
      CanvasTableCell,
      CanvasTaskList,
      CanvasTaskItem,
      CanvasFileChipNode,
      CanvasEmojiNode,
      CanvasMentionNode,
      CanvasDatePillNode,
      CanvasImageNode,
    ],
    content: initialDoc,
    editable,
    editorProps: {
      attributes: {
        class: "canvas-rich-prosemirror",
        role: "textbox",
        "aria-multiline": "true",
        "aria-label": "Slack Canvas document editor",
      },
      handleClick: (_view, _pos, event) => {
        const target = event.target as HTMLElement | null;
        if (target?.closest("[data-canvas-file-chip]")) {
          event.preventDefault();
          return true;
        }
        return false;
      },
      handleKeyDown: (view, event) => {
        const activeTrigger = mentionTriggerRef.current;
        const candidates = mentionCandidatesRef.current;
        if (activeTrigger && candidates.length > 0) {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setMentionIndex((idx) => (idx + 1) % candidates.length);
            return true;
          }
          if (event.key === "ArrowUp") {
            event.preventDefault();
            setMentionIndex((idx) => (idx - 1 + candidates.length) % candidates.length);
            return true;
          }
          if (event.key === "Enter" || event.key === "Tab") {
            event.preventDefault();
            const picked = candidates[Math.min(mentionIndexRef.current, candidates.length - 1)];
            if (picked) {
              selectMentionCandidateRef.current(picked);
            }
            return true;
          }
          if (event.key === "Escape") {
            event.preventDefault();
            setMentionTrigger(null);
            setMentionPos(null);
            return true;
          }
        }
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
          event.preventDefault();
          if (editor) {
            onRequestImmediateSave(buildEditPlan(editor));
          }
          return true;
        }
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
          event.preventDefault();
          if (editor) {
            const curHref = (editor.getAttributes("link") as { href?: string })?.href ?? "";
            setLinkUrlDraft(curHref);
            setLinkPopoverOpen(true);
            setBlockMenuOpen(false);
            setEmojiPopoverOpen(false);
            if (!toolbarPos) {
              try {
                const coords = view.coordsAtPos(view.state.selection.from);
                const rect = wrapRef.current?.getBoundingClientRect();
                setToolbarPos({
                  top: rect ? Math.max(8, coords.top - rect.top - 48) : 8,
                  left: rect ? Math.max(8, coords.left - rect.left - 80) : 16,
                });
              } catch {
                setToolbarPos({ top: 8, left: 16 });
              }
            }
          }
          return true;
        }
        if (event.key === "Escape") {
          setBlockMenuOpen(false);
          setLinkPopoverOpen(false);
          setEmojiPopoverOpen(false);
          return false;
        }
        return false;
      },
    },
    onCreate: ({ editor: ed }) => {
      const json = ed.getJSON();
      initialSectionsRef.current = extractCanvasSections(json);
      loadedKeyRef.current = `${fileId}\0${reloadNonce}\0${contentHtml ?? ""}\0${contentMarkdown ?? ""}`;
      onOutlineChange?.(extractTipTapOutline(json));
    },
    onSelectionUpdate: ({ editor: ed }) => {
      updateFloatingPosition(ed);
      updateMentionTrigger(ed);
    },
    onUpdate: ({ editor: ed }) => {
      if (suppressingUpdateRef.current) return;
      dirtyRef.current = true;
      const json = ed.getJSON();
      onOutlineChange?.(extractTipTapOutline(json));
      onDirtyChange(computeCanvasEditPlan(initialSectionsRef.current, json));
      updateFloatingPosition(ed);
      updateMentionTrigger(ed);
    },
  });
  editorRef.current = editor;

  // Keep `editable` synced if permissions change.
  useEffect(() => {
    if (editor && editor.isEditable !== editable) {
      editor.setEditable(editable);
    }
  }, [editor, editable]);

  // Reload document when switching files, clicking Refresh, or receiving a live remote Canvas update while clean.
  useEffect(() => {
    if (!editor) return;
    const nextKey = `${fileId}\0${reloadNonce}\0${contentHtml ?? ""}\0${contentMarkdown ?? ""}`;
    if (loadedKeyRef.current === nextKey) return;
    const fileChanged = !loadedKeyRef.current.startsWith(`${fileId}\0`);
    const forcedReload = !loadedKeyRef.current.startsWith(`${fileId}\0${reloadNonce}\0`);
    // Never clobber in-progress user typing during background snapshot refreshes!
    if (dirtyRef.current && !fileChanged && !forcedReload) {
      return;
    }
    const prevPos = !fileChanged ? editor.state.selection.from : null;
    loadedKeyRef.current = nextKey;
    dirtyRef.current = false;
    suppressingUpdateRef.current = true;
    try {
      editor.commands.setContent(initialDoc, { emitUpdate: false });
      const json = editor.getJSON();
      initialSectionsRef.current = extractCanvasSections(json);
      onOutlineChange?.(extractTipTapOutline(json));
      if (prevPos !== null) {
        const clamped = Math.max(1, Math.min(prevPos, editor.state.doc.content.size - 1));
        editor.commands.setTextSelection(clamped);
      }
    } finally {
      suppressingUpdateRef.current = false;
    }
  }, [editor, fileId, reloadNonce, contentHtml, contentMarkdown, initialDoc, onOutlineChange]);

  // When a save succeeds, advance baseline snapshots (and refresh section IDs if fresh HTML arrived while clean).
  useEffect(() => {
    if (!editor || savedNonce === 0) return;
    dirtyRef.current = false;
    if (contentHtml) {
      const freshDoc = canvasHtmlToTipTapDoc(contentHtml, codecCtx);
      const freshSections = extractCanvasSections(freshDoc);
      // Only update baseline to fresh Slack section IDs when the serialized Markdown matches current doc.
      if (
        tiptapDocToCanvasMarkdown(freshDoc).trim() ===
        tiptapDocToCanvasMarkdown(editor.getJSON()).trim()
      ) {
        initialSectionsRef.current = freshSections;
        return;
      }
    }
    initialSectionsRef.current = extractCanvasSections(editor.getJSON());
  }, [editor, savedNonce, contentHtml, codecCtx]);

  // Hide floating toolbar when clicking outside the Canvas editor.
  useEffect(() => {
    const onDocMouseDown = (e: MouseEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) {
        setToolbarPos(null);
        setBlockMenuOpen(false);
        setLinkPopoverOpen(false);
        setEmojiPopoverOpen(false);
        setActiveLinkPill(null);
        setMentionTrigger(null);
        setMentionPos(null);
      }
    };
    document.addEventListener("mousedown", onDocMouseDown);
    return () => document.removeEventListener("mousedown", onDocMouseDown);
  }, []);

  const applyLink = () => {
    if (!editor) return;
    const raw = linkUrlDraft.trim();
    if (!raw) {
      editor.chain().focus().extendMarkRange("link").unsetLink().run();
    } else {
      const normalized = /^https?:\/\//i.test(raw) ? raw : `https://${raw}`;
      editor
        .chain()
        .focus()
        .extendMarkRange("link")
        .setLink({ href: normalized, target: "_blank" })
        .run();
    }
    setLinkPopoverOpen(false);
    setLinkUrlDraft("");
  };

  const handleLinkKeyDown = (e: ReactKeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      applyLink();
    } else if (e.key === "Escape") {
      e.preventDefault();
      setLinkPopoverOpen(false);
      editor?.commands.focus();
    }
  };

  const blockLabel = editor?.isActive("heading", { level: 1 })
    ? "H1"
    : editor?.isActive("heading", { level: 2 })
      ? "H2"
      : editor?.isActive("heading", { level: 3 })
        ? "H3"
        : editor?.isActive("bulletList")
          ? "List"
          : editor?.isActive("orderedList")
            ? "1."
            : editor?.isActive("canvasTaskList")
              ? "Task"
              : "Aa";

  const handleWrapClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement | null;
    if (!target || target.closest(".canvas-floating-toolbar, .canvas-link-pill, .canvas-mention-popover")) {
      return;
    }
    const chip = target.closest<HTMLElement>("[data-canvas-file-chip]");
    if (chip) {
      event.preventDefault();
      event.stopPropagation();
      const jumpAttr = chip.getAttribute("data-outline-jump");
      if (jumpAttr !== null && onJumpToHeading) {
        onJumpToHeading(Number(jumpAttr));
        return;
      }
      const fid = chip.getAttribute("data-canvas-file-chip");
      const url = chip.getAttribute("data-canvas-file-url") || undefined;
      if (fid) {
        onOpenFile(fid, url);
      }
      return;
    }
    const anchor = target.closest<HTMLAnchorElement>("a[href]");
    if (anchor) {
      const href = anchor.getAttribute("href");
      const selEmpty = editor ? editor.state.selection.empty : true;
      if (href && selEmpty && !event.altKey) {
        event.preventDefault();
        event.stopPropagation();
        navigateHref(href);
      } else {
        event.preventDefault();
      }
    }
  };

  return (
    <div ref={wrapRef} className="canvas-rich-wrap" onClick={handleWrapClick}>
      {editable && editor && toolbarPos && (
        <div
          className="canvas-floating-toolbar"
          role="toolbar"
          aria-label="Canvas text formatting"
          style={{ top: toolbarPos.top, left: toolbarPos.left }}
          onMouseDown={(e) => {
            // Keep ProseMirror selection intact when clicking toolbar buttons!
            if ((e.target as HTMLElement).tagName !== "INPUT") {
              e.preventDefault();
            }
          }}
        >
          <div className="canvas-ft-row">
            <button
              type="button"
              className={`canvas-ft-btn canvas-ft-style-btn ${blockMenuOpen ? "active" : ""}`}
              title="Block style"
              aria-label="Block style"
              aria-expanded={blockMenuOpen}
              onClick={() => {
                setBlockMenuOpen((o) => !o);
                setLinkPopoverOpen(false);
                setEmojiPopoverOpen(false);
              }}
            >
              <BulletListIcon size={13} />
              <span className="canvas-ft-style-label">{blockLabel}</span>
              <span className="canvas-ft-caret" aria-hidden="true">▾</span>
            </button>

            <span className="canvas-ft-sep" aria-hidden="true" />

            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("bold") ? "active" : ""}`}
              title="Bold (⌘B)"
              aria-label="Bold"
              aria-pressed={editor.isActive("bold")}
              onClick={() => editor.chain().focus().toggleBold().run()}
            >
              <strong>B</strong>
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("italic") ? "active" : ""}`}
              title="Italic (⌘I)"
              aria-label="Italic"
              aria-pressed={editor.isActive("italic")}
              onClick={() => editor.chain().focus().toggleItalic().run()}
            >
              <em>I</em>
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("underline") ? "active" : ""}`}
              title="Underline (⌘U)"
              aria-label="Underline"
              aria-pressed={editor.isActive("underline")}
              onClick={() => editor.chain().focus().toggleUnderline().run()}
            >
              <span style={{ textDecoration: "underline" }}>U</span>
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("strike") ? "active" : ""}`}
              title="Strikethrough (⌘⇧X)"
              aria-label="Strikethrough"
              aria-pressed={editor.isActive("strike")}
              onClick={() => editor.chain().focus().toggleStrike().run()}
            >
              <span style={{ textDecoration: "line-through" }}>S</span>
            </button>

            <span className="canvas-ft-sep" aria-hidden="true" />

            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("canvasTaskList") ? "active" : ""}`}
              title="Checklist"
              aria-label="Checklist"
              aria-pressed={editor.isActive("canvasTaskList")}
              onClick={() => toggleCanvasChecklist(editor)}
            >
              <ChecklistIcon size={13} />
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("code") ? "active" : ""}`}
              title="Inline code (⌘E)"
              aria-label="Inline code"
              aria-pressed={editor.isActive("code")}
              onClick={() => editor.chain().focus().toggleCode().run()}
            >
              <CodeIcon size={13} />
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("link") || linkPopoverOpen ? "active" : ""}`}
              title="Link (⌘K)"
              aria-label="Link"
              aria-pressed={editor.isActive("link")}
              onClick={() => {
                const cur = (editor.getAttributes("link") as { href?: string })?.href ?? "";
                setLinkUrlDraft(cur);
                setLinkPopoverOpen((o) => !o);
                setBlockMenuOpen(false);
                setEmojiPopoverOpen(false);
              }}
            >
              <LinkIcon size={13} />
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("codeBlock") ? "active" : ""}`}
              title="Code block"
              aria-label="Code block"
              aria-pressed={editor.isActive("codeBlock")}
              onClick={() => editor.chain().focus().toggleCodeBlock().run()}
            >
              <span className="canvas-ft-mono">{"{}"}</span>
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${editor.isActive("blockquote") ? "active" : ""}`}
              title="Blockquote"
              aria-label="Blockquote"
              aria-pressed={editor.isActive("blockquote")}
              onClick={() => editor.chain().focus().toggleBlockquote().run()}
            >
              <QuoteIcon size={13} />
            </button>
            <button
              type="button"
              className={`canvas-ft-btn ${emojiPopoverOpen ? "active" : ""}`}
              title="Insert emoji"
              aria-label="Insert emoji"
              aria-expanded={emojiPopoverOpen}
              onClick={() => {
                setEmojiPopoverOpen((o) => !o);
                setBlockMenuOpen(false);
                setLinkPopoverOpen(false);
              }}
            >
              <AddReactionIcon size={13} />
            </button>
          </div>

          {blockMenuOpen && (
            <div className="canvas-ft-dropdown" role="menu" aria-label="Text style options">
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("paragraph") ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().setParagraph().run();
                  setBlockMenuOpen(false);
                }}
              >
                <span>Body text</span>
              </button>
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("heading", { level: 1 }) ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().toggleHeading({ level: 1 }).run();
                  setBlockMenuOpen(false);
                }}
              >
                <strong>Heading 1</strong>
              </button>
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("heading", { level: 2 }) ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().toggleHeading({ level: 2 }).run();
                  setBlockMenuOpen(false);
                }}
              >
                <strong>Heading 2</strong>
              </button>
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("heading", { level: 3 }) ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().toggleHeading({ level: 3 }).run();
                  setBlockMenuOpen(false);
                }}
              >
                <strong>Heading 3</strong>
              </button>
              <div className="canvas-ft-menu-sep" />
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("bulletList") ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().toggleBulletList().run();
                  setBlockMenuOpen(false);
                }}
              >
                <BulletListIcon size={13} />
                <span>Bulleted list</span>
              </button>
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("orderedList") ? "active" : ""}`}
                onClick={() => {
                  editor.chain().focus().toggleOrderedList().run();
                  setBlockMenuOpen(false);
                }}
              >
                <OrderedListIcon size={13} />
                <span>Numbered list</span>
              </button>
              <button
                type="button"
                role="menuitem"
                className={`canvas-ft-menu-item ${editor.isActive("canvasTaskList") ? "active" : ""}`}
                onClick={() => {
                  toggleCanvasChecklist(editor);
                  setBlockMenuOpen(false);
                }}
              >
                <ChecklistIcon size={13} />
                <span>Checklist</span>
              </button>
            </div>
          )}

          {linkPopoverOpen && (
            <div className="canvas-ft-link-bar">
              <input
                type="url"
                className="canvas-ft-link-input"
                aria-label="Link URL"
                placeholder="https://…"
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                spellCheck={false}
                value={linkUrlDraft}
                autoFocus
                onChange={(e) => setLinkUrlDraft(e.target.value)}
                onKeyDown={handleLinkKeyDown}
              />
              <button
                type="button"
                className="canvas-ft-btn active"
                title="Apply link"
                aria-label="Apply link"
                onClick={applyLink}
              >
                <CheckIcon size={12} />
              </button>
              {editor.isActive("link") && (
                <button
                  type="button"
                  className="canvas-ft-btn"
                  title="Remove link"
                  aria-label="Remove link"
                  onClick={() => {
                    editor.chain().focus().extendMarkRange("link").unsetLink().run();
                    setLinkPopoverOpen(false);
                  }}
                >
                  <CloseIcon size={12} />
                </button>
              )}
            </div>
          )}

          {emojiPopoverOpen && (
            <div className="canvas-ft-emoji-popover">
              <EmojiPicker
                title="Insert Canvas emoji"
                onSelect={(entry) => {
                  editor
                    .chain()
                    .focus()
                    .insertContent({
                      type: "canvasEmoji",
                      attrs: {
                        shortcode: `:${entry.name}:`,
                        glyph: entry.emoji,
                        src: null,
                      },
                    })
                    .run();
                  setEmojiPopoverOpen(false);
                }}
              />
            </div>
          )}
        </div>
      )}

      {editable && editor && activeLinkPill && !toolbarPos && (
        <div
          className="canvas-link-pill"
          style={{ top: activeLinkPill.pos.top, left: activeLinkPill.pos.left }}
          onMouseDown={(e) => e.preventDefault()}
        >
          <button
            type="button"
            className="canvas-link-pill-open"
            title={activeLinkPill.href}
            onClick={() => navigateHref(activeLinkPill.href)}
          >
            <ExternalLinkIcon size={11} />
            <span>
              {extractFocusSectionId(activeLinkPill.href) &&
              activeLinkPill.href.includes(fileId)
                ? "Jump to section"
                : activeLinkPill.href.replace(/^https?:\/\//i, "").slice(0, 42)}
            </span>
          </button>
          <button
            type="button"
            className="canvas-link-pill-act"
            title="Edit link"
            onClick={() => {
              setLinkUrlDraft(activeLinkPill.href);
              setToolbarPos({
                top: Math.max(8, activeLinkPill.pos.top - 52),
                left: activeLinkPill.pos.left,
              });
              setLinkPopoverOpen(true);
              setActiveLinkPill(null);
            }}
          >
            Edit
          </button>
          <button
            type="button"
            className="canvas-link-pill-act"
            title="Remove link"
            onClick={() => {
              editor.chain().focus().extendMarkRange("link").unsetLink().run();
              setActiveLinkPill(null);
            }}
          >
            Unlink
          </button>
        </div>
      )}

      {editable && editor && mentionTrigger && mentionPos && mentionCandidates.length > 0 && (
        <div
          className={`canvas-mention-popover ${mentionPos.placeAbove ? "above" : "below"}`}
          role="listbox"
          aria-label={
            mentionTrigger.kind === "user"
              ? "Canvas user mention suggestions"
              : "Canvas channel mention suggestions"
          }
          style={{ top: mentionPos.top, left: mentionPos.left }}
          onMouseDown={(e) => e.preventDefault()}
        >
          <div className="canvas-mention-list">
            {mentionCandidates.map((item, idx) => {
              const active = idx === mentionIndex;
              if (item.kind === "user") {
                const statusGlyph = resolveSlackEmoji(item.user.statusEmoji);
                const secondary =
                  item.user.username && item.user.username !== item.label
                    ? item.user.username
                    : item.label;
                return (
                  <button
                    key={`u:${item.id}`}
                    type="button"
                    role="option"
                    aria-selected={active}
                    className={`canvas-mention-row ${active ? "active" : ""}`}
                    onMouseEnter={() => setMentionIndex(idx)}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      selectMentionCandidate(item);
                    }}
                  >
                    <Avatar
                      name={item.label}
                      src={item.user.avatarDataUrl}
                      size="sm"
                    />
                    <span className="canvas-mention-name">{item.label}</span>
                    <span
                      className={`canvas-mention-presence ${item.user.online ? "online" : ""}`}
                      aria-hidden="true"
                    />
                    <span className="canvas-mention-secondary">{secondary}</span>
                    {(statusGlyph || item.user.statusText) && (
                      <span className="canvas-mention-status">
                        {statusGlyph && <span>{statusGlyph}</span>}
                        {item.user.statusText && <span>{item.user.statusText}</span>}
                      </span>
                    )}
                    <span className="canvas-mention-right">
                      {!item.inCanvas && (
                        <span className="canvas-mention-not-in">Not in canvas</span>
                      )}
                      {active && <kbd className="canvas-mention-kbd">Enter</kbd>}
                    </span>
                  </button>
                );
              }
              return (
                <button
                  key={`c:${item.id}`}
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={`canvas-mention-row ${active ? "active" : ""}`}
                  onMouseEnter={() => setMentionIndex(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    selectMentionCandidate(item);
                  }}
                >
                  <span className="canvas-mention-ch-icon" aria-hidden="true">
                    {item.isPrivate ? <LockIcon size={14} /> : <HashIcon size={14} />}
                  </span>
                  <span className="canvas-mention-name">{item.label}</span>
                  <span className="canvas-mention-right">
                    {active && <kbd className="canvas-mention-kbd">Enter</kbd>}
                  </span>
                </button>
              );
            })}
          </div>
          {mentionTrigger.kind === "user" && (
            <div className="canvas-mention-footer">
              Only members of the canvas will be notified
            </div>
          )}
        </div>
      )}

      <EditorContent editor={editor} />
    </div>
  );
}
