/**
 * TipTap v3 / ProseMirror rich Canvas schema extensions, bidirectional Slack Canvas
 * HTML / Markdown <-> ProseMirror JSON codecs, and surgical `section_id` diff planner.
 *
 * Designed for real Slack Quip Canvas HTML (`<div class="quip-canvas-content">`,
 * `id="temp:C:..."`, `<lnk>`, `<control>`, `<table data-header="row">`, checklists,
 * mentions, custom emojis, inline images) so users can edit Canvases directly in place
 * while preserving untouched tables, layouts, and `?focus_section_id=` anchor links.
 */
import {
  Extension,
  Node as TiptapNode,
  mergeAttributes,
  type Editor,
  type JSONContent,
} from "@tiptap/react";
import { resolveEmojiToken, resolveSlackEmoji } from "../shared/emoji";
import type { LinkedFileRef } from "../shared/types";

export interface CanvasCodecContext {
  currentFileId?: string;
  currentUserId?: string | null;
  users: Record<string, string>;
  channels?: Record<string, string>;
  linkedFiles?: Record<string, LinkedFileRef>;
  inlineImages?: Record<string, string>;
  customEmojis?: Record<string, string>;
  workspaceHost?: string | null;
}

export interface CanvasMentionTrigger {
  kind: "user" | "channel";
  from: number;
  to: number;
  query: string;
}

/**
 * Inspects text before the ProseMirror caret for `@query` (user mention) or `#query`
 * (channel mention) autocomplete triggers inside a Canvas editor. Skips code blocks &
 * inline code marks, and rejects whitespace inside `#query` so `# ` still triggers H1.
 */
export function detectCanvasMentionTrigger(editor: Editor): CanvasMentionTrigger | null {
  if (!editor.isEditable) return null;
  const { selection } = editor.state;
  if (!selection.empty) return null;
  const { $from } = selection;
  if ($from.parent.type.name === "codeBlock") return null;
  if (editor.isActive("code")) return null;
  const before = $from.parent.textBetween(0, $from.parentOffset, "\n", "\uFFFC");
  const atMatch = /(?:^|[\s(\[])@([^\s@\uFFFC]{0,32})$/.exec(before);
  if (atMatch) {
    const query = atMatch[1] ?? "";
    return {
      kind: "user",
      from: selection.from - (query.length + 1),
      to: selection.from,
      query,
    };
  }
  const hashMatch = /(?:^|[\s(\[])#([a-zA-Z0-9._-]{0,48})$/.exec(before);
  if (hashMatch) {
    const query = hashMatch[1] ?? "";
    return {
      kind: "channel",
      from: selection.from - (query.length + 1),
      to: selection.from,
      query,
    };
  }
  return null;
}

export interface CanvasEditOperation {
  operation:
    | "replace"
    | "insert_after"
    | "insert_before"
    | "delete"
    | "insert_at_start"
    | "insert_at_end"
    | "rename";
  sectionId?: string;
  markdown?: string;
}

export interface CanvasSectionSnapshot {
  sectionId: string;
  kind: "title" | "block" | "listItem" | "cell";
  markdown: string;
  /** Preceding sectionId in document order (for `insert_after` anchoring). */
  prevSectionId: string | null;
}

export interface CanvasEditPlan {
  markdown: string;
  title?: string;
  operations: CanvasEditOperation[];
}

export interface LiveOutlineItem {
  level: 1 | 2 | 3 | 4;
  text: string;
  index: number;
  sectionId?: string | null;
}

// ---------------------------------------------------------------------------
// Global `sectionId` attribute extension (preserves Slack `id="temp:C:..."`)
// ---------------------------------------------------------------------------

export const CanvasSectionIdExtension = Extension.create({
  name: "canvasSectionId",

  addGlobalAttributes() {
    return [
      {
        types: [
          "heading",
          "paragraph",
          "blockquote",
          "codeBlock",
          "listItem",
          "canvasTaskItem",
          "canvasTable",
          "horizontalRule",
        ],
        attributes: {
          sectionId: {
            default: null,
            keepOnSplit: false,
            parseHTML: (el: HTMLElement) =>
              el.getAttribute("data-section-id") ||
              (el.id && el.id.startsWith("temp:") ? el.id : null),
            renderHTML: (attrs: Record<string, unknown>) =>
              attrs.sectionId
                ? { "data-section-id": String(attrs.sectionId) }
                : {},
          },
        },
      },
    ];
  },
});

// ---------------------------------------------------------------------------
// Slack Canvas Callout container (`canvasCallout`)
// ---------------------------------------------------------------------------

export const CanvasCallout = TiptapNode.create({
  name: "canvasCallout",
  group: "block",
  content: "block+",
  defining: true,

  parseHTML() {
    return [{ tag: "div.canvas-callout" }, { tag: "div[data-canvas-callout]" }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, {
        class: "canvas-callout",
        "data-canvas-callout": "true",
      }),
      0,
    ];
  },
});

// ---------------------------------------------------------------------------
// Side-by-side Flexbox column layout nodes (`canvasFlexbox` / `canvasFlexboxColumn`)
// ---------------------------------------------------------------------------

export const CanvasFlexbox = TiptapNode.create({
  name: "canvasFlexbox",
  group: "block",
  content: "canvasFlexboxColumn+",

  parseHTML() {
    return [{ tag: "div.flexbox" }, { tag: "div.canvas-flexbox" }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, { class: "canvas-flexbox" }),
      0,
    ];
  },
});

export const CanvasFlexboxColumn = TiptapNode.create({
  name: "canvasFlexboxColumn",
  content: "block+",
  isolating: true,

  parseHTML() {
    return [{ tag: "div.flexbox-column" }, { tag: "div.canvas-flexbox-column" }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, { class: "canvas-flexbox-column" }),
      0,
    ];
  },
});

// ---------------------------------------------------------------------------
// Editable Table nodes (`canvasTable` / `canvasTableRow` / Header / Cell)
// ---------------------------------------------------------------------------

export const CanvasTable = TiptapNode.create({
  name: "canvasTable",
  group: "block",
  content: "canvasTableRow+",
  isolating: true,

  addAttributes() {
    return {
      isLayout: { default: false },
      hasHeaderRow: { default: true },
    };
  },

  parseHTML() {
    return [{ tag: "table" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const cls = node.attrs.isLayout
      ? "canvas-table canvas-layout-table"
      : "canvas-table";
    return [
      "div",
      { class: "canvas-table-wrap" },
      ["table", mergeAttributes(HTMLAttributes, { class: cls }), ["tbody", 0]],
    ];
  },
});

export const CanvasTableRow = TiptapNode.create({
  name: "canvasTableRow",
  content: "(canvasTableHeader | canvasTableCell)+",

  parseHTML() {
    return [{ tag: "tr" }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["tr", mergeAttributes(HTMLAttributes), 0];
  },
});

export const CanvasTableHeader = TiptapNode.create({
  name: "canvasTableHeader",
  content: "block+",
  isolating: true,

  parseHTML() {
    return [{ tag: "th" }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["th", mergeAttributes(HTMLAttributes), 0];
  },
});

export const CanvasTableCell = TiptapNode.create({
  name: "canvasTableCell",
  content: "block+",
  isolating: true,

  parseHTML() {
    return [{ tag: "td" }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["td", mergeAttributes(HTMLAttributes), 0];
  },
});

// ---------------------------------------------------------------------------
// Interactive Checklist nodes (`canvasTaskList` / `canvasTaskItem`)
// ---------------------------------------------------------------------------

export const CanvasTaskList = TiptapNode.create({
  name: "canvasTaskList",
  group: "block",
  content: "canvasTaskItem+",

  parseHTML() {
    return [{ tag: "ul[data-canvas-checklist]" }, { tag: "ul.canvas-checklist" }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      "ul",
      mergeAttributes(HTMLAttributes, {
        "data-canvas-checklist": "true",
        class: "canvas-checklist",
      }),
      0,
    ];
  },
});

export const CanvasTaskItem = TiptapNode.create({
  name: "canvasTaskItem",
  content: "block+",
  defining: true,

  addAttributes() {
    return {
      checked: {
        default: false,
        parseHTML: (el: HTMLElement) =>
          el.getAttribute("data-checked") === "true" ||
          el.classList.contains("checked"),
        renderHTML: (attrs: Record<string, unknown>) => ({
          "data-checked": attrs.checked ? "true" : "false",
        }),
      },
    };
  },

  parseHTML() {
    return [{ tag: "li[data-canvas-task-item]" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const checked = Boolean(node.attrs.checked);
    return [
      "li",
      mergeAttributes(HTMLAttributes, {
        "data-canvas-task-item": "true",
        class: `canvas-checklist-item${checked ? " checked" : ""}`,
      }),
      0,
    ];
  },

  addNodeView() {
    return ({ node, editor, getPos }) => {
      const li = document.createElement("li");
      li.setAttribute("data-canvas-task-item", "true");
      if (node.attrs.sectionId) {
        li.setAttribute("data-section-id", String(node.attrs.sectionId));
      }

      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.className = "canvas-checkbox-input";
      checkbox.setAttribute("aria-label", "Toggle checklist item");

      const content = document.createElement("div");
      content.className = "canvas-checklist-body";

      const sync = (checked: boolean) => {
        li.className = `canvas-checklist-item${checked ? " checked" : ""}`;
        li.setAttribute("data-checked", checked ? "true" : "false");
        checkbox.checked = checked;
      };
      sync(Boolean(node.attrs.checked));

      checkbox.addEventListener("mousedown", (e) => {
        e.stopPropagation();
      });
      checkbox.addEventListener("change", () => {
        if (!editor.isEditable) {
          checkbox.checked = Boolean(node.attrs.checked);
          return;
        }
        const pos = typeof getPos === "function" ? getPos() : undefined;
        if (typeof pos !== "number") return;
        const current = editor.state.doc.nodeAt(pos);
        if (!current) return;
        const tr = editor.state.tr.setNodeMarkup(pos, undefined, {
          ...current.attrs,
          checked: checkbox.checked,
        });
        editor.view.dispatch(tr);
      });

      li.appendChild(checkbox);
      li.appendChild(content);

      return {
        dom: li,
        contentDOM: content,
        update(updated) {
          if (updated.type !== node.type) return false;
          sync(Boolean(updated.attrs.checked));
          if (updated.attrs.sectionId) {
            li.setAttribute("data-section-id", String(updated.attrs.sectionId));
          } else {
            li.removeAttribute("data-section-id");
          }
          return true;
        },
        ignoreMutation(mutation) {
          return mutation.target === checkbox || mutation.target === li;
        },
      };
    };
  },
});

// ---------------------------------------------------------------------------
// Atomic Inline Slack Nodes (File/Canvas Chip, Custom Emoji, Mention, Image, Date)
// ---------------------------------------------------------------------------

export const CanvasFileChipNode = TiptapNode.create({
  name: "canvasFileChip",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      fileId: { default: "" },
      label: { default: "" },
      url: { default: null },
      outlineIndex: { default: null },
    };
  },

  parseHTML() {
    return [{ tag: "span[data-canvas-file-chip]" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const rawLabel = String(node.attrs.label || node.attrs.fileId || "Canvas");
    const label = rawLabel.replace(/:([a-z0-9_+-]+):/gi, (full) => resolveSlackEmoji(full) ?? full);
    const isSection = typeof node.attrs.outlineIndex === "number";
    return [
      "span",
      mergeAttributes(HTMLAttributes, {
        role: "button",
        tabindex: "0",
        "data-canvas-file-chip": String(node.attrs.fileId ?? ""),
        "data-canvas-file-url": node.attrs.url ? String(node.attrs.url) : undefined,
        "data-outline-jump": isSection ? String(node.attrs.outlineIndex) : undefined,
        class: isSection
          ? "canvas-file-chip canvas-section-chip"
          : "canvas-file-chip",
        contenteditable: "false",
        title: isSection ? `Jump to ${label}` : `Open ${label} in OpenIDEA tab`,
      }),
      label,
    ];
  },

  renderText({ node }) {
    return String(node.attrs.label || node.attrs.fileId || "");
  },
});

export const CanvasEmojiNode = TiptapNode.create({
  name: "canvasEmoji",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      shortcode: { default: "" },
      glyph: { default: null },
      src: { default: null },
    };
  },

  parseHTML() {
    return [{ tag: "span[data-canvas-emoji]" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const sc = String(node.attrs.shortcode ?? "");
    const src = node.attrs.src ? String(node.attrs.src) : null;
    const glyph = node.attrs.glyph ? String(node.attrs.glyph) : null;
    if (src) {
      return [
        "img",
        mergeAttributes(HTMLAttributes, {
          "data-canvas-emoji": sc,
          class: "canvas-custom-emoji",
          src,
          alt: sc,
          title: sc,
        }),
      ];
    }
    return [
      "span",
      mergeAttributes(HTMLAttributes, {
        "data-canvas-emoji": sc,
        class: "canvas-unicode-emoji",
        title: sc,
        contenteditable: "false",
      }),
      glyph || sc,
    ];
  },

  renderText({ node }) {
    return String(node.attrs.glyph || node.attrs.shortcode || "");
  },
});

export const CanvasMentionNode = TiptapNode.create({
  name: "canvasMention",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      kind: { default: "user" }, // "user" | "channel"
      id: { default: "" },
      label: { default: "" },
      isSelf: { default: false },
    };
  },

  parseHTML() {
    return [{ tag: "span[data-canvas-mention]" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const isChannel = node.attrs.kind === "channel";
    const isSelf = !isChannel && Boolean(node.attrs.isSelf);
    const prefix = isChannel ? "#" : "@";
    const label = String(node.attrs.label || node.attrs.id || "").replace(/^[#@]/, "");
    return [
      "span",
      mergeAttributes(HTMLAttributes, {
        "data-canvas-mention": String(node.attrs.id ?? ""),
        "data-mention-kind": String(node.attrs.kind ?? "user"),
        class: isChannel
          ? "md-channel-mention"
          : isSelf
            ? "md-mention self"
            : "md-mention",
        contenteditable: "false",
      }),
      `${prefix}${label}`,
    ];
  },

  renderText({ node }) {
    const prefix = node.attrs.kind === "channel" ? "#" : "@";
    return `${prefix}${String(node.attrs.label || node.attrs.id || "")}`;
  },
});

export const CanvasDatePillNode = TiptapNode.create({
  name: "canvasDatePill",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return { text: { default: "" } };
  },

  parseHTML() {
    return [{ tag: "time.canvas-date-pill" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    return [
      "time",
      mergeAttributes(HTMLAttributes, {
        class: "canvas-date-pill",
        contenteditable: "false",
      }),
      String(node.attrs.text ?? ""),
    ];
  },

  renderText({ node }) {
    return String(node.attrs.text ?? "");
  },
});

export const CanvasImageNode = TiptapNode.create({
  name: "canvasImage",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      src: { default: "" },
      origSrc: { default: "" },
      alt: { default: "" },
    };
  },

  parseHTML() {
    return [{ tag: "img.canvas-inline-img" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    return [
      "img",
      mergeAttributes(HTMLAttributes, {
        class: "canvas-inline-img",
        src: String(node.attrs.src ?? ""),
        alt: String(node.attrs.alt ?? ""),
      }),
    ];
  },
});

// ---------------------------------------------------------------------------
// Slack Canvas HTML -> TipTap JSONContent parser
// ---------------------------------------------------------------------------

const SLACK_FILE_URL_RE =
  /^https?:\/\/[^/]*slack\.com\/(?:docs\/[^/]+\/(F[A-Z0-9]{8,13})|canvas\/(F[A-Z0-9]{8,13})|files\/[^/]+\/(F[A-Z0-9]{8,13}))/i;

const RELATIVE_SLACK_FILE_RE =
  /^\/(?:docs\/[^/]+\/(F[A-Z0-9]{8,13})|canvas\/(F[A-Z0-9]{8,13})|files\/[^/]+\/(F[A-Z0-9]{8,13}))/i;

const BARE_FILE_ID_RE = /^F[A-Z0-9]{8,12}$/;

function extractFileIdFromHref(href: string): string | null {
  if (href.includes("focus_section_id=")) return null;
  const m = SLACK_FILE_URL_RE.exec(href) ?? RELATIVE_SLACK_FILE_RE.exec(href);
  if (m) return m[1] || m[2] || m[3] || null;
  if (BARE_FILE_ID_RE.test(href.trim()) && (href.match(/\d/g)?.length ?? 0) >= 2) {
    return href.trim();
  }
  return null;
}

function resolveHref(raw: string | null | undefined, workspaceHost?: string | null): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  if (trimmed.startsWith("/") && workspaceHost) {
    return `https://${workspaceHost}${trimmed}`;
  }
  return null;
}

function decodeEntities(text: string): string {
  return text
    .replaceAll("&amp;", "&")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&apos;", "'");
}

function sectionIdOf(el: Element | null): string | null {
  if (!el) return null;
  const id = el.getAttribute("id") || el.getAttribute("data-section-id");
  if (id && id.startsWith("temp:")) return id;
  return null;
}

function isLayoutSectionTable(tableEl: Element): boolean {
  const rows = Array.from(tableEl.querySelectorAll(":scope > tbody > tr, :scope > tr"));
  if (rows.length === 0) return false;
  let twoColRows = 0;
  let hasRichBlockCell = false;
  for (const row of rows) {
    const cells = Array.from(row.children).filter(
      (c) => c.tagName.toLowerCase() === "td" || c.tagName.toLowerCase() === "th",
    );
    if (cells.length === 2) twoColRows++;
    for (const cell of cells) {
      if (cell.querySelector("h1, h2, h3, h4, ul, ol")) {
        hasRichBlockCell = true;
      }
    }
  }
  return hasRichBlockCell && twoColRows >= Math.ceil(rows.length * 0.6);
}

function isChecklistElement(el: Element): boolean {
  const cls = (el.getAttribute("class") ?? "").toLowerCase();
  const style = el.getAttribute("data-section-style") ?? "";
  if (style === "7" || cls.includes("checklist") || cls.includes("task-list")) {
    return true;
  }
  for (const child of Array.from(el.children)) {
    if (child.tagName.toLowerCase() === "li") {
      const liCls = (child.getAttribute("class") ?? "").toLowerCase();
      if (
        child.hasAttribute("data-checked") ||
        liCls.includes("checked") ||
        liCls.includes("checkbox") ||
        child.querySelector('input[type="checkbox"]')
      ) {
        return true;
      }
    }
  }
  return false;
}

function detectLiChecked(liEl: Element): boolean {
  const dc = liEl.getAttribute("data-checked");
  if (dc === "true") return true;
  if (dc === "false") return false;
  const cls = (liEl.getAttribute("class") ?? "").toLowerCase();
  if (cls.includes("unchecked")) return false;
  if (cls.includes("checked")) return true;
  const cb = liEl.querySelector('input[type="checkbox"]');
  return cb ? cb.hasAttribute("checked") : false;
}

function extractEmojiShortcodeFromEl(el: Element): string | null {
  const tag = el.tagName.toLowerCase();
  if (tag === "img") {
    const alt = (el.getAttribute("alt") ?? "").trim().replace(/^:+|:+$/g, "");
    if (
      alt &&
      /^[a-z0-9_+-]+$/i.test(alt) &&
      (el.hasAttribute("data-is-slack") ||
        (el.getAttribute("src") ?? "").includes("emoji"))
    ) {
      return `:${alt.toLowerCase()}:`;
    }
    const src = el.getAttribute("src") ?? "";
    const m = /emoji\.slack-edge\.com\/[^/]+\/([^/]+)\//i.exec(src);
    if (m) return `:${m[1]!.toLowerCase()}:`;
    return null;
  }
  if (tag === "control" || tag === "span") {
    const img = el.querySelector("img");
    if (img) return extractEmojiShortcodeFromEl(img);
    const raw = (el.textContent ?? "").trim();
    if (/^:[a-z0-9_+-]+:$/i.test(raw)) return raw.toLowerCase();
  }
  return null;
}

type MarkEntry = { type: string; attrs?: Record<string, unknown> };

function makeEmojiNode(
  shortcode: string,
  customEmojis: Record<string, string>,
): JSONContent {
  const norm = shortcode.toLowerCase();
  const resolved = resolveEmojiToken(norm, customEmojis);
  if (resolved?.kind === "image") {
    return {
      type: "canvasEmoji",
      attrs: { shortcode: norm, src: resolved.src, glyph: null },
    };
  }
  if (resolved?.kind === "unicode") {
    return {
      type: "canvasEmoji",
      attrs: { shortcode: norm, src: null, glyph: resolved.glyph },
    };
  }
  return { type: "text", text: shortcode };
}

export function canvasHtmlToTipTapDoc(
  html: string,
  ctx: CanvasCodecContext,
): JSONContent {
  if (typeof DOMParser === "undefined") {
    return { type: "doc", content: [{ type: "paragraph" }] };
  }
  const doc = new DOMParser().parseFromString(html, "text/html");
  const customEmojis = ctx.customEmojis ?? {};
  const linkedFiles = ctx.linkedFiles ?? {};
  const inlineImages = ctx.inlineImages ?? {};
  const channels = ctx.channels ?? {};

  // Pre-collect top-level sections for intra-Canvas TOC self-links (`<control><a>{currentFileId}</a></control>`).
  const topLevelSections: { outlineIndex: number; text: string }[] = [];
  {
    let scanIdx = 0;
    const scan = (n: Node, inTable: boolean, inFlexbox: boolean) => {
      if (n.nodeType !== Node.ELEMENT_NODE) return;
      const el = n as Element;
      const tag = el.tagName.toLowerCase();
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      if (tag === "h1" || tag === "h2" || tag === "h3" || tag === "h4") {
        const txt = (el.textContent ?? "").replace(/\s+/g, " ").trim();
        if (txt) {
          const cur = scanIdx++;
          if (cur > 0 && !inTable && !inFlexbox && !/^table of contents:?$/i.test(txt)) {
            topLevelSections.push({ outlineIndex: cur, text: txt });
          }
        }
        return;
      }
      for (const ch of Array.from(el.childNodes)) {
        scan(ch, inTable || tag === "table", inFlexbox || cls.includes("flexbox"));
      }
    };
    scan(doc.body, false, false);
  }
  let selfLinkCursor = 0;

  const parseRichText = (text: string, marks: MarkEntry[]): JSONContent[] => {
    if (!text) return [];
    const tokenRe =
      /(<@[A-Z0-9_]+(?:\|[^>]+)?>)|(<#[A-Z0-9_]+\|[^>]+>)|(@U[A-Z0-9]{8,12}\b)|(#[CG][A-Z0-9]{8,12}\b)|\b(F[A-Z0-9]{8,12})\b|(:[a-z0-9_+-]+(?:::skin-tone-\d)?:)/gi;
    const out: JSONContent[] = [];
    let last = 0;
    let m: RegExpExecArray | null;
    while ((m = tokenRe.exec(text)) !== null) {
      if (m.index > last) {
        const chunk = text.slice(last, m.index);
        out.push(
          marks.length > 0
            ? { type: "text", text: chunk, marks: marks.map((x) => ({ ...x })) }
            : { type: "text", text: chunk },
        );
      }
      const full = m[0];
      if (m[1]) {
        const [uid, explicit] = full.slice(2, -1).split("|");
        out.push({
          type: "canvasMention",
          attrs: {
            kind: "user",
            id: uid ?? "",
            label: explicit || (uid ? ctx.users[uid] : undefined) || uid || "user",
            isSelf: Boolean(ctx.currentUserId && uid === ctx.currentUserId),
          },
        });
      } else if (m[2]) {
        const [cid, name] = full.slice(2, -1).split("|");
        out.push({
          type: "canvasMention",
          attrs: {
            kind: "channel",
            id: cid ?? "",
            label: name || (cid ? channels[cid] : undefined) || cid || "channel",
          },
        });
      } else if (m[3]) {
        const uid = m[3].slice(1);
        out.push({
          type: "canvasMention",
          attrs: {
            kind: "user",
            id: uid,
            label: ctx.users[uid] || uid,
            isSelf: Boolean(ctx.currentUserId && uid === ctx.currentUserId),
          },
        });
      } else if (m[4]) {
        const cid = m[4].slice(1);
        out.push({
          type: "canvasMention",
          attrs: { kind: "channel", id: cid, label: channels[cid] || cid },
        });
      } else if (m[5]) {
        const fid = m[5];
        if (ctx.currentFileId && fid === ctx.currentFileId) {
          const target = topLevelSections[selfLinkCursor++];
          if (target) {
            out.push({
              type: "canvasFileChip",
              attrs: {
                fileId: fid,
                label: decodeEntities(target.text),
                url: null,
                outlineIndex: target.outlineIndex,
              },
            });
          } else {
            out.push({ type: "text", text: fid });
          }
        } else if (linkedFiles[fid]) {
          const ref = linkedFiles[fid]!;
          out.push({
            type: "canvasFileChip",
            attrs: {
              fileId: fid,
              label: decodeEntities(ref.title),
              url: ref.permalink ?? null,
              outlineIndex: null,
            },
          });
        } else {
          out.push({ type: "text", text: fid });
        }
      } else if (m[6]) {
        const node = makeEmojiNode(full, customEmojis);
        if (node.type === "text" && marks.length > 0) {
          node.marks = marks.map((x) => ({ ...x }));
        }
        out.push(node);
      }
      last = m.index + full.length;
    }
    if (last < text.length) {
      const rest = text.slice(last);
      out.push(
        marks.length > 0
          ? { type: "text", text: rest, marks: marks.map((x) => ({ ...x })) }
          : { type: "text", text: rest },
      );
    }
    return out;
  };

  const parseInlineNodes = (parent: Node, marks: MarkEntry[]): JSONContent[] => {
    const out: JSONContent[] = [];
    let lastEmoji: string | null = null;
    for (const child of Array.from(parent.childNodes)) {
      if (child.nodeType === Node.TEXT_NODE) {
        let text = child.textContent ?? "";
        if (!text) continue;
        if (lastEmoji) {
          const ts = text.trimStart();
          if (ts.toLowerCase().startsWith(lastEmoji)) {
            text = ts.slice(lastEmoji.length);
            lastEmoji = null;
            if (!text) continue;
          }
        }
        out.push(...parseRichText(text, marks));
        const tailMatch = /(:[a-z0-9_+-]+:)$/i.exec(text.trimEnd());
        lastEmoji = tailMatch ? tailMatch[1]!.toLowerCase() : null;
        continue;
      }
      if (child.nodeType !== Node.ELEMENT_NODE) continue;
      const el = child as Element;
      const tag = el.tagName.toLowerCase();
      if (
        tag === "script" ||
        tag === "style" ||
        tag === "iframe" ||
        tag === "head" ||
        tag === "meta" ||
        tag === "link" ||
        tag === "noscript" ||
        tag === "input"
      ) {
        continue;
      }
      if (tag === "br") {
        // Ignore trailing `<br/>` Slack Quip adds inside every `<li>`.
        const nextSig = child.nextSibling;
        if (
          nextSig &&
          (nextSig.nodeType === Node.ELEMENT_NODE ||
            (nextSig.nodeType === Node.TEXT_NODE && (nextSig.textContent ?? "").trim().length > 0))
        ) {
          out.push({ type: "hardBreak" });
        }
        lastEmoji = null;
        continue;
      }

      // Slack `<control>` wrapper: emoji image OR linked Canvas / file chip!
      if (tag === "control") {
        const emojiSc = extractEmojiShortcodeFromEl(el);
        if (emojiSc) {
          if (lastEmoji !== emojiSc) {
            out.push(makeEmojiNode(emojiSc, customEmojis));
            lastEmoji = emojiSc;
          }
          continue;
        }
        const innerA = el.querySelector("a, lnk");
        const rawHref =
          innerA?.getAttribute("href") ??
          innerA?.textContent?.trim() ??
          el.textContent?.trim() ??
          "";
        if (/^#[CG][A-Z0-9]{8,12}$/i.test(rawHref)) {
          const cid = rawHref.slice(1);
          out.push({
            type: "canvasMention",
            attrs: { kind: "channel", id: cid, label: channels[cid] || cid },
          });
          lastEmoji = null;
          continue;
        }
        if (/^@U[A-Z0-9]{8,12}$/i.test(rawHref)) {
          const uid = rawHref.slice(1);
          out.push({
            type: "canvasMention",
            attrs: {
              kind: "user",
              id: uid,
              label: ctx.users[uid] || uid,
              isSelf: Boolean(ctx.currentUserId && uid === ctx.currentUserId),
            },
          });
          lastEmoji = null;
          continue;
        }
        const fid = extractFileIdFromHref(rawHref);
        if (fid) {
          if (ctx.currentFileId && fid === ctx.currentFileId && !rawHref.startsWith("http")) {
            const target = topLevelSections[selfLinkCursor++];
            if (target) {
              out.push({
                type: "canvasFileChip",
                attrs: {
                  fileId: fid,
                  label: decodeEntities(target.text),
                  url: null,
                  outlineIndex: target.outlineIndex,
                },
              });
              lastEmoji = null;
              continue;
            }
          }
          const ref = linkedFiles[fid];
          const url = ref?.permalink ?? resolveHref(rawHref, ctx.workspaceHost);
          out.push({
            type: "canvasFileChip",
            attrs: {
              fileId: fid,
              label: decodeEntities(ref?.title || innerA?.textContent?.trim() || fid),
              url,
              outlineIndex: null,
            },
          });
          lastEmoji = null;
          continue;
        }
        out.push(...parseInlineNodes(el, marks));
        lastEmoji = null;
        continue;
      }

      if (tag === "img") {
        const emojiSc = extractEmojiShortcodeFromEl(el);
        if (emojiSc) {
          if (lastEmoji !== emojiSc) {
            out.push(makeEmojiNode(emojiSc, customEmojis));
            lastEmoji = emojiSc;
          }
          continue;
        }
        const origSrc = (el.getAttribute("src") ?? "").trim();
        const hydrated = inlineImages[origSrc];
        if (hydrated || origSrc.startsWith("data:image/")) {
          out.push({
            type: "canvasImage",
            attrs: {
              src: hydrated ?? origSrc,
              origSrc: origSrc || hydrated || "",
              alt: el.getAttribute("alt") ?? "",
            },
          });
        }
        lastEmoji = null;
        continue;
      }

      if (tag === "time") {
        const txt = (el.textContent ?? "").trim();
        if (txt) {
          out.push({ type: "canvasDatePill", attrs: { text: txt } });
        }
        lastEmoji = null;
        continue;
      }

      if (tag === "b" || tag === "strong") {
        out.push(...parseInlineNodes(el, [...marks, { type: "bold" }]));
        continue;
      }
      if (tag === "i" || tag === "em") {
        out.push(...parseInlineNodes(el, [...marks, { type: "italic" }]));
        continue;
      }
      if (tag === "u") {
        out.push(...parseInlineNodes(el, [...marks, { type: "underline" }]));
        continue;
      }
      if (tag === "s" || tag === "del" || tag === "strike") {
        out.push(...parseInlineNodes(el, [...marks, { type: "strike" }]));
        continue;
      }
      if (tag === "code") {
        const txt = el.textContent ?? "";
        if (txt) {
          out.push({
            type: "text",
            text: txt,
            marks: [...marks.map((x) => ({ ...x })), { type: "code" }],
          });
        }
        lastEmoji = null;
        continue;
      }
      if (tag === "a" || tag === "lnk") {
        const rawHref = el.getAttribute("href") ?? "";
        const txt = (el.textContent ?? "").trim();
        // Check if `<a href="...slack.com/team/U...">` or `<a>F0...</a>`
        const userHrefMatch = /\/team\/(U[A-Z0-9]{8,12})\b/i.exec(rawHref);
        if (userHrefMatch) {
          const uid = userHrefMatch[1]!;
          out.push({
            type: "canvasMention",
            attrs: {
              kind: "user",
              id: uid,
              label: ctx.users[uid] || txt.replace(/^@/, "") || uid,
              isSelf: Boolean(ctx.currentUserId && uid === ctx.currentUserId),
            },
          });
          lastEmoji = null;
          continue;
        }
        const chHrefMatch = /\/archives\/([CG][A-Z0-9]{8,12})(?:\/|$|\?)/i.exec(rawHref);
        if (chHrefMatch && !rawHref.includes("/p")) {
          const cid = chHrefMatch[1]!;
          out.push({
            type: "canvasMention",
            attrs: {
              kind: "channel",
              id: cid,
              label: channels[cid] || txt.replace(/^#/, "") || cid,
            },
          });
          lastEmoji = null;
          continue;
        }
        const fid = extractFileIdFromHref(rawHref || txt);
        if (fid && (!txt || txt === fid || txt === rawHref)) {
          const ref = linkedFiles[fid];
          out.push({
            type: "canvasFileChip",
            attrs: {
              fileId: fid,
              label: decodeEntities(ref?.title || fid),
              url: ref?.permalink ?? resolveHref(rawHref, ctx.workspaceHost),
              outlineIndex: null,
            },
          });
          lastEmoji = null;
          continue;
        }
        const href = resolveHref(rawHref, ctx.workspaceHost);
        if (href) {
          out.push(
            ...parseInlineNodes(el, [
              ...marks,
              { type: "link", attrs: { href, target: "_blank" } },
            ]),
          );
        } else {
          out.push(...parseInlineNodes(el, marks));
        }
        lastEmoji = null;
        continue;
      }

      // Generic inline wrapper (`<span>`, `<mark>`, etc.)
      out.push(...parseInlineNodes(el, marks));
    }
    return out;
  };

  const makeParagraph = (
    inline: JSONContent[],
    sectionId: string | null,
  ): JSONContent => ({
    type: "paragraph",
    attrs: sectionId ? { sectionId } : undefined,
    content: inline.length > 0 ? inline : undefined,
  });

  const parseListItems = (
    listEl: Element,
    isChecklist: boolean,
  ): JSONContent[] => {
    const items: JSONContent[] = [];
    for (const child of Array.from(listEl.children)) {
      if (child.tagName.toLowerCase() !== "li") continue;
      const sid =
        sectionIdOf(child) ??
        sectionIdOf(child.querySelector(":scope > span[id^='temp:'], :scope > p[id^='temp:']"));
      const blocks: JSONContent[] = [];
      let inlineBuf: JSONContent[] = [];
      const flushInline = () => {
        if (inlineBuf.length > 0) {
          blocks.push(makeParagraph(inlineBuf, null));
          inlineBuf = [];
        }
      };
      for (const liChild of Array.from(child.childNodes)) {
        if (liChild.nodeType === Node.ELEMENT_NODE) {
          const cel = liChild as Element;
          const ctag = cel.tagName.toLowerCase();
          if (ctag === "ul" || ctag === "ol") {
            flushInline();
            blocks.push(...parseBlockNode(cel));
            continue;
          }
          if (ctag === "p") {
            flushInline();
            const pInline = parseInlineNodes(cel, []);
            blocks.push(makeParagraph(pInline, sectionIdOf(cel)));
            continue;
          }
          if (ctag === "div" && cel.querySelector(":scope > ul, :scope > ol")) {
            flushInline();
            blocks.push(...parseBlockNode(cel));
            continue;
          }
        }
        // Treat child as inline inside the list item's paragraph
        const wrapper = doc.createElement("span");
        wrapper.appendChild(liChild.cloneNode(true));
        inlineBuf.push(...parseInlineNodes(wrapper, []));
      }
      flushInline();
      if (blocks.length === 0) {
        blocks.push({ type: "paragraph" });
      }
      if (isChecklist) {
        items.push({
          type: "canvasTaskItem",
          attrs: { checked: detectLiChecked(child), sectionId: sid },
          content: blocks,
        });
      } else {
        items.push({
          type: "listItem",
          attrs: sid ? { sectionId: sid } : undefined,
          content: blocks,
        });
      }
    }
    return items;
  };

  const parseBlockNode = (node: Node): JSONContent[] => {
    if (node.nodeType === Node.TEXT_NODE) {
      const txt = (node.textContent ?? "").trim();
      if (!txt) return [];
      return [makeParagraph(parseRichText(txt, []), null)];
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return [];
    const el = node as Element;
    const tag = el.tagName.toLowerCase();

    if (
      tag === "script" ||
      tag === "style" ||
      tag === "iframe" ||
      tag === "head" ||
      tag === "meta" ||
      tag === "link" ||
      tag === "noscript"
    ) {
      return [];
    }

    if (tag === "h1" || tag === "h2" || tag === "h3" || tag === "h4") {
      const level = Math.min(3, Number(tag[1])) as 1 | 2 | 3;
      const inline = parseInlineNodes(el, []);
      return [
        {
          type: "heading",
          attrs: { level, sectionId: sectionIdOf(el) },
          content: inline.length > 0 ? inline : undefined,
        },
      ];
    }

    if (tag === "p") {
      const inline = parseInlineNodes(el, []);
      const sid = sectionIdOf(el);
      // Skip completely empty spacer paragraphs that have no text and no children unless they carry a sectionId
      if (inline.length === 0 && !sid) return [];
      return [makeParagraph(inline, sid)];
    }

    if (tag === "hr") {
      return [
        {
          type: "horizontalRule",
          attrs: sectionIdOf(el) ? { sectionId: sectionIdOf(el) } : undefined,
        },
      ];
    }

    if (tag === "pre") {
      const codeEl = el.querySelector("code");
      const text = (codeEl ?? el).textContent ?? "";
      const sid = sectionIdOf(el) ?? sectionIdOf(codeEl);
      return [
        {
          type: "codeBlock",
          attrs: sid ? { sectionId: sid } : undefined,
          content: text ? [{ type: "text", text }] : undefined,
        },
      ];
    }

    if (tag === "blockquote") {
      const inner: JSONContent[] = [];
      for (const ch of Array.from(el.childNodes)) {
        inner.push(...parseBlockNode(ch));
      }
      if (inner.length === 0) {
        inner.push({ type: "paragraph" });
      }
      const sid =
        sectionIdOf(el) ??
        (inner[0]?.attrs?.sectionId ? String(inner[0].attrs.sectionId) : null);
      return [
        {
          type: "blockquote",
          attrs: sid ? { sectionId: sid } : undefined,
          content: inner,
        },
      ];
    }

    if (tag === "ul" || tag === "ol") {
      const isChecklist =
        isChecklistElement(el) ||
        (el.parentElement !== null && isChecklistElement(el.parentElement));
      const items = parseListItems(el, isChecklist);
      if (items.length === 0) return [];
      if (isChecklist) {
        return [{ type: "canvasTaskList", content: items }];
      }
      return [
        {
          type: tag === "ol" ? "orderedList" : "bulletList",
          content: items,
        },
      ];
    }

    if (tag === "table") {
      const isLayout = isLayoutSectionTable(el);
      const hasHeaderRow = el.getAttribute("data-header") === "row";
      const rowEls = Array.from(
        el.querySelectorAll(":scope > thead > tr, :scope > tbody > tr, :scope > tr"),
      );
      const rows: JSONContent[] = [];
      for (const rowEl of rowEls) {
        const cellEls = Array.from(rowEl.children).filter(
          (c) => c.tagName.toLowerCase() === "th" || c.tagName.toLowerCase() === "td",
        );
        if (cellEls.length === 0) continue;
        const cells: JSONContent[] = [];
        for (const cellEl of cellEls) {
          const isTh = cellEl.tagName.toLowerCase() === "th";
          const cellBlocks: JSONContent[] = [];
          let inlineBuf: JSONContent[] = [];
          const flushCellInline = () => {
            if (inlineBuf.length > 0) {
              cellBlocks.push(makeParagraph(inlineBuf, null));
              inlineBuf = [];
            }
          };
          for (const cn of Array.from(cellEl.childNodes)) {
            if (
              cn.nodeType === Node.ELEMENT_NODE &&
              [
                "p",
                "h1",
                "h2",
                "h3",
                "h4",
                "ul",
                "ol",
                "blockquote",
                "pre",
                "div",
                "hr",
              ].includes((cn as Element).tagName.toLowerCase())
            ) {
              flushCellInline();
              cellBlocks.push(...parseBlockNode(cn));
            } else {
              const tmp = doc.createElement("span");
              tmp.appendChild(cn.cloneNode(true));
              inlineBuf.push(...parseInlineNodes(tmp, []));
            }
          }
          flushCellInline();
          if (cellBlocks.length === 0) {
            cellBlocks.push({ type: "paragraph" });
          }
          cells.push({
            type: isTh ? "canvasTableHeader" : "canvasTableCell",
            content: cellBlocks,
          });
        }
        rows.push({ type: "canvasTableRow", content: cells });
      }
      if (rows.length === 0) return [];
      return [
        {
          type: "canvasTable",
          attrs: {
            isLayout,
            hasHeaderRow,
            sectionId: sectionIdOf(el),
          },
          content: rows,
        },
      ];
    }

    if (tag === "div" || tag === "section" || tag === "article" || tag === "main") {
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      if (cls.split(/\s+/).includes("flexbox")) {
        const cols: JSONContent[] = [];
        for (const ch of Array.from(el.children)) {
          const colBlocks: JSONContent[] = [];
          for (const cn of Array.from(ch.childNodes)) {
            colBlocks.push(...parseBlockNode(cn));
          }
          cols.push({
            type: "canvasFlexboxColumn",
            content: colBlocks.length > 0 ? colBlocks : [{ type: "paragraph" }],
          });
        }
        if (cols.length > 0) {
          return [{ type: "canvasFlexbox", content: cols }];
        }
      }
      // Slack's Quip HTML export emits callout boxes as bare `<div>` containers (no class or
      // `data-section-style`) directly inside `.quip-canvas-content` / `<body>` whose first child
      // is body content (`<p>`, `<ul>`, etc.) rather than a collapsible heading (`<h1>`/`<h2>`).
      const parentCls = (el.parentElement?.getAttribute("class") ?? "").toLowerCase();
      const parentTag = el.parentElement?.tagName.toLowerCase() ?? "";
      const isTopLevelBareDiv =
        tag === "div" &&
        !cls.trim() &&
        !el.hasAttribute("data-section-style") &&
        (parentCls.includes("quip-canvas-content") || parentTag === "body");
      const firstChildTag = el.firstElementChild?.tagName.toLowerCase() ?? "";
      const isCalloutBox =
        isTopLevelBareDiv &&
        firstChildTag !== "" &&
        !["h1", "h2", "h3", "h4"].includes(firstChildTag);

      // Quip checklist wrapper `<div data-section-style="7"><ul>...`
      const out: JSONContent[] = [];
      let inlineBuf: JSONContent[] = [];
      const flushDivInline = () => {
        if (inlineBuf.length > 0) {
          out.push(makeParagraph(inlineBuf, null));
          inlineBuf = [];
        }
      };
      for (const ch of Array.from(el.childNodes)) {
        if (
          ch.nodeType === Node.ELEMENT_NODE &&
          [
            "div",
            "section",
            "article",
            "p",
            "h1",
            "h2",
            "h3",
            "h4",
            "ul",
            "ol",
            "table",
            "blockquote",
            "pre",
            "hr",
          ].includes((ch as Element).tagName.toLowerCase())
        ) {
          flushDivInline();
          out.push(...parseBlockNode(ch));
        } else if (
          ch.nodeType === Node.TEXT_NODE &&
          !(ch.textContent ?? "").trim()
        ) {
          continue;
        } else {
          const tmp = doc.createElement("span");
          tmp.appendChild(ch.cloneNode(true));
          inlineBuf.push(...parseInlineNodes(tmp, []));
        }
      }
      flushDivInline();
      if (isCalloutBox && out.length > 0) {
        return [{ type: "canvasCallout", content: out }];
      }
      return out;
    }

    // Fallback: wrap stray inline elements in a paragraph
    const inline = parseInlineNodes(el, []);
    return inline.length > 0 ? [makeParagraph(inline, sectionIdOf(el))] : [];
  };

  const blocks: JSONContent[] = [];
  for (const child of Array.from(doc.body.childNodes)) {
    blocks.push(...parseBlockNode(child));
  }
  return {
    type: "doc",
    content: blocks.length > 0 ? blocks : [{ type: "paragraph" }],
  };
}

// ---------------------------------------------------------------------------
// Markdown -> TipTap JSONContent parser (fallback when contentHtml is absent)
// ---------------------------------------------------------------------------

function parseMarkdownInline(
  text: string,
  ctx: CanvasCodecContext,
): JSONContent[] {
  const customEmojis = ctx.customEmojis ?? {};
  const channels = ctx.channels ?? {};
  const out: JSONContent[] = [];
  const tokenRe =
    /(\*\*[^*]+\*\*)|(\*[^*\n]+\*)|(~~[^~]+~~)|(`[^`\n]+`)|(\[([^\]]+)\]\((https?:\/\/[^)\s]+)\))|(<@([A-Z0-9_]+)(?:\|([^>]+))?>)|(<#([A-Z0-9_]+)(?:\|([^>]+))?>)|(:[a-z0-9_+-]+(?:::skin-tone-\d)?:)/gi;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = tokenRe.exec(text)) !== null) {
    if (m.index > last) {
      out.push({ type: "text", text: text.slice(last, m.index) });
    }
    if (m[1]) {
      out.push({ type: "text", text: m[1].slice(2, -2), marks: [{ type: "bold" }] });
    } else if (m[2]) {
      out.push({ type: "text", text: m[2].slice(1, -1), marks: [{ type: "italic" }] });
    } else if (m[3]) {
      out.push({ type: "text", text: m[3].slice(2, -2), marks: [{ type: "strike" }] });
    } else if (m[4]) {
      out.push({ type: "text", text: m[4].slice(1, -1), marks: [{ type: "code" }] });
    } else if (m[5]) {
      out.push({
        type: "text",
        text: m[6]!,
        marks: [{ type: "link", attrs: { href: m[7]!, target: "_blank" } }],
      });
    } else if (m[8]) {
      const uid = m[9]!;
      out.push({
        type: "canvasMention",
        attrs: {
          kind: "user",
          id: uid,
          label: m[10] || ctx.users[uid] || uid,
          isSelf: Boolean(ctx.currentUserId && uid === ctx.currentUserId),
        },
      });
    } else if (m[11]) {
      const cid = m[12]!;
      out.push({
        type: "canvasMention",
        attrs: { kind: "channel", id: cid, label: m[13] || channels[cid] || cid },
      });
    } else if (m[14]) {
      out.push(makeEmojiNode(m[14], customEmojis));
    }
    last = m.index + m[0].length;
  }
  if (last < text.length) {
    out.push({ type: "text", text: text.slice(last) });
  }
  return out;
}

export function canvasMarkdownToTipTapDoc(
  markdown: string,
  ctx: CanvasCodecContext,
): JSONContent {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: JSONContent[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i]!;
    const trimmed = line.trim();
    if (!trimmed) {
      i++;
      continue;
    }

    // Fenced code block
    if (trimmed.startsWith("```")) {
      const lang = trimmed.slice(3).trim();
      i++;
      const codeLines: string[] = [];
      while (i < lines.length && !lines[i]!.trim().startsWith("```")) {
        codeLines.push(lines[i]!);
        i++;
      }
      if (i < lines.length) i++;
      const text = codeLines.join("\n");
      blocks.push({
        type: "codeBlock",
        attrs: lang ? { language: lang } : undefined,
        content: text ? [{ type: "text", text }] : undefined,
      });
      continue;
    }

    // Horizontal rule
    if (/^(?:---|\*\*\*|___)\s*$/.test(trimmed)) {
      blocks.push({ type: "horizontalRule" });
      i++;
      continue;
    }

    // Heading
    const hMatch = /^(#{1,3})\s+(.+)$/.exec(trimmed);
    if (hMatch) {
      const level = hMatch[1]!.length as 1 | 2 | 3;
      const content = parseMarkdownInline(hMatch[2]!.trim(), ctx);
      blocks.push({
        type: "heading",
        attrs: { level },
        content: content.length > 0 ? content : undefined,
      });
      i++;
      continue;
    }

    // Pipe Table
    if (
      trimmed.startsWith("|") &&
      i + 1 < lines.length &&
      /^\|[\s:|-]+\|?$/.test(lines[i + 1]!.trim())
    ) {
      const splitRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim());
      const headerCells = splitRow(trimmed);
      i += 2; // skip header + separator
      const rows: JSONContent[] = [
        {
          type: "canvasTableRow",
          content: headerCells.map((c) => ({
            type: "canvasTableHeader",
            content: [{ type: "paragraph", content: parseMarkdownInline(c, ctx) }],
          })),
        },
      ];
      while (i < lines.length && lines[i]!.trim().startsWith("|")) {
        const bodyCells = splitRow(lines[i]!);
        rows.push({
          type: "canvasTableRow",
          content: bodyCells.map((c) => ({
            type: "canvasTableCell",
            content: c.split(/<br\s*\/?>/i).map((seg) => ({
              type: "paragraph",
              content: parseMarkdownInline(seg.trim(), ctx),
            })),
          })),
        });
        i++;
      }
      blocks.push({
        type: "canvasTable",
        attrs: { isLayout: false, hasHeaderRow: true },
        content: rows,
      });
      continue;
    }

    // Blockquote
    if (trimmed.startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i]!.trim().startsWith(">")) {
        qLines.push(lines[i]!.trim().replace(/^>\s?/, ""));
        i++;
      }
      blocks.push({
        type: "blockquote",
        content: [
          {
            type: "paragraph",
            content: parseMarkdownInline(qLines.join(" "), ctx),
          },
        ],
      });
      continue;
    }

    // Checklist (`- [ ]` / `- [x]`)
    if (/^[-*]\s+\[[ xX]\]\s+/.test(trimmed)) {
      const items: JSONContent[] = [];
      while (i < lines.length && /^[-*]\s+\[[ xX]\]\s+/.test(lines[i]!.trim())) {
        const t = lines[i]!.trim();
        const checked = /^[-*]\s+\[[xX]\]/.test(t);
        const body = t.replace(/^[-*]\s+\[[ xX]\]\s+/, "");
        items.push({
          type: "canvasTaskItem",
          attrs: { checked },
          content: [{ type: "paragraph", content: parseMarkdownInline(body, ctx) }],
        });
        i++;
      }
      blocks.push({ type: "canvasTaskList", content: items });
      continue;
    }

    // Bullet list
    if (/^[-*]\s+/.test(trimmed)) {
      const items: JSONContent[] = [];
      while (
        i < lines.length &&
        /^[-*]\s+/.test(lines[i]!.trim()) &&
        !/^[-*]\s+\[[ xX]\]\s+/.test(lines[i]!.trim())
      ) {
        const body = lines[i]!.trim().replace(/^[-*]\s+/, "");
        items.push({
          type: "listItem",
          content: [{ type: "paragraph", content: parseMarkdownInline(body, ctx) }],
        });
        i++;
      }
      blocks.push({ type: "bulletList", content: items });
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: JSONContent[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i]!.trim())) {
        const body = lines[i]!.trim().replace(/^\d+\.\s+/, "");
        items.push({
          type: "listItem",
          content: [{ type: "paragraph", content: parseMarkdownInline(body, ctx) }],
        });
        i++;
      }
      blocks.push({ type: "orderedList", content: items });
      continue;
    }

    // Paragraph (join contiguous plain lines)
    const pLines: string[] = [trimmed];
    i++;
    while (
      i < lines.length &&
      lines[i]!.trim() &&
      !/^(?:#{1,3}\s|```|---|\*\*\*|___|>|[-*]\s|\d+\.\s|\|)/.test(lines[i]!.trim())
    ) {
      pLines.push(lines[i]!.trim());
      i++;
    }
    const content = parseMarkdownInline(pLines.join(" "), ctx);
    blocks.push({
      type: "paragraph",
      content: content.length > 0 ? content : undefined,
    });
  }

  return {
    type: "doc",
    content: blocks.length > 0 ? blocks : [{ type: "paragraph" }],
  };
}

// ---------------------------------------------------------------------------
// TipTap JSONContent -> Slack Canvas Markdown serializer
// ---------------------------------------------------------------------------

function serializeInline(nodes: JSONContent[] | undefined): string {
  if (!nodes || nodes.length === 0) return "";
  const parts: string[] = [];
  for (const n of nodes) {
    if (n.type === "hardBreak") {
      parts.push("  \n");
      continue;
    }
    if (n.type === "canvasEmoji") {
      const sc = String(n.attrs?.shortcode ?? "");
      const glyph = n.attrs?.glyph ? String(n.attrs.glyph) : "";
      parts.push(sc || glyph);
      continue;
    }
    if (n.type === "canvasMention") {
      const id = String(n.attrs?.id ?? "");
      if (id) {
        parts.push(n.attrs?.kind === "channel" ? `<#${id}>` : `<@${id}>`);
      } else {
        const prefix = n.attrs?.kind === "channel" ? "#" : "@";
        parts.push(`${prefix}${String(n.attrs?.label ?? "")}`);
      }
      continue;
    }
    if (n.type === "canvasFileChip") {
      const url = n.attrs?.url ? String(n.attrs.url) : "";
      const label = String(n.attrs?.label || n.attrs?.fileId || "");
      if (url) {
        parts.push(`[${label}](${url})`);
      } else {
        parts.push(label);
      }
      continue;
    }
    if (n.type === "canvasDatePill") {
      parts.push(String(n.attrs?.text ?? ""));
      continue;
    }
    if (n.type === "canvasImage") {
      const orig = String(n.attrs?.origSrc || n.attrs?.src || "");
      const alt = String(n.attrs?.alt ?? "");
      if (orig && !orig.startsWith("data:")) {
        parts.push(`![${alt}](${orig})`);
      }
      continue;
    }
    if (n.type === "text") {
      let text = n.text ?? "";
      if (!text) continue;
      const marks = n.marks ?? [];
      const hasCode = marks.some((m) => m.type === "code");
      const linkMark = marks.find((m) => m.type === "link");
      if (hasCode) {
        text = `\`${text.replace(/`/g, "\\`")}\``;
      } else {
        const lead = /^\s*/.exec(text)?.[0] ?? "";
        const trail = /\s*$/.exec(text)?.[0] ?? "";
        let core = text.slice(lead.length, text.length - trail.length);
        if (core) {
          if (marks.some((m) => m.type === "bold")) core = `**${core}**`;
          if (marks.some((m) => m.type === "italic")) core = `*${core}*`;
          if (marks.some((m) => m.type === "strike")) core = `~~${core}~~`;
          if (linkMark?.attrs?.href) {
            core = `[${core}](${String(linkMark.attrs.href)})`;
          }
          text = `${lead}${core}${trail}`;
        }
      }
      parts.push(text);
    }
  }
  return parts.join("");
}

function serializeCellBlocks(blocks: JSONContent[] | undefined): string {
  if (!blocks || blocks.length === 0) return "";
  const segs: string[] = [];
  for (const b of blocks) {
    if (b.type === "paragraph") {
      const txt = serializeInline(b.content).trim();
      if (txt) segs.push(txt);
    } else if (b.type === "heading") {
      const txt = serializeInline(b.content).trim();
      if (txt) segs.push(`**${txt}**`);
    } else if (b.type === "codeBlock") {
      // Slack rejects block-level code blocks inside table cells; emit inline code spans instead.
      const code = (b.content ?? [])
        .map((c) => c.text ?? "")
        .join("")
        .split("\n")
        .map((l) => l.trim())
        .filter(Boolean)
        .map((l) => `\`${l.replace(/`/g, "\\`")}\``)
        .join("<br>");
      if (code) segs.push(code);
    } else if (
      b.type === "bulletList" ||
      b.type === "orderedList" ||
      b.type === "canvasTaskList"
    ) {
      const listMd = serializeCanvasBlock(b, 0).trim();
      if (listMd) segs.push(listMd.replace(/\n/g, "<br>"));
    } else {
      const other = serializeCanvasBlock(b, 0).trim();
      if (other) segs.push(other.replace(/\n/g, "<br>"));
    }
  }
  return segs
    .join("<br>")
    .replace(/\|/g, "\\|")
    .replace(/\n/g, "<br>");
}

export function serializeCanvasBlock(node: JSONContent, indent = 0): string {
  const pad = "  ".repeat(indent);
  switch (node.type) {
    case "heading": {
      const lvl = Math.max(1, Math.min(3, Number(node.attrs?.level ?? 1)));
      return `${"#".repeat(lvl)} ${serializeInline(node.content).trim()}`;
    }
    case "paragraph": {
      return serializeInline(node.content);
    }
    case "horizontalRule":
      return "---";
    case "codeBlock": {
      const lang = node.attrs?.language ? String(node.attrs.language) : "";
      const text = (node.content ?? []).map((c) => c.text ?? "").join("");
      return `\`\`\`${lang}\n${text}\n\`\`\``;
    }
    case "blockquote": {
      // Slack rejects headings and lists nested inside blockquotes (`canvas_editing_failed`);
      // normalize them to quoted text lines so saves never fail.
      const lines: string[] = [];
      for (const c of node.content ?? []) {
        if (c.type === "heading") {
          const txt = serializeInline(c.content).trim();
          if (txt) lines.push(`**${txt}**`);
        } else if (
          c.type === "bulletList" ||
          c.type === "orderedList" ||
          c.type === "canvasTaskList"
        ) {
          for (const item of c.content ?? []) {
            const flat = collectPlainText(item).trim();
            if (flat) lines.push(`• ${flat}`);
          }
        } else {
          const block = serializeCanvasBlock(c, 0);
          if (block) lines.push(...block.split("\n"));
        }
      }
      return lines.map((l) => `> ${l}`).join("\n");
    }
    case "bulletList": {
      return (node.content ?? [])
        .map((item) => serializeListItem(item, "- ", indent))
        .join("\n");
    }
    case "orderedList": {
      return (node.content ?? [])
        .map((item, idx) => serializeListItem(item, `${idx + 1}. `, indent))
        .join("\n");
    }
    case "canvasTaskList": {
      return (node.content ?? [])
        .map((item) => {
          const mark = item.attrs?.checked ? "- [x] " : "- [ ] ";
          return serializeListItem(item, mark, indent);
        })
        .join("\n");
    }
    case "listItem":
      return serializeListItem(node, "- ", indent);
    case "canvasTaskItem":
      return serializeListItem(node, node.attrs?.checked ? "- [x] " : "- [ ] ", indent);
    case "canvasCallout": {
      return (node.content ?? [])
        .map((b) => serializeCanvasBlock(b, 0).trimEnd())
        .filter((s) => s.trim().length > 0)
        .join("\n\n");
    }
    case "canvasFlexbox": {
      return (node.content ?? [])
        .map((col) =>
          (col.content ?? [])
            .map((b) => serializeCanvasBlock(b, 0).trimEnd())
            .filter((s) => s.trim().length > 0)
            .join("\n\n"),
        )
        .filter((s) => s.length > 0)
        .join("\n\n");
    }
    case "canvasTable": {
      const rows = node.content ?? [];
      if (rows.length === 0) return "";
      const matrix = rows.map((r) =>
        (r.content ?? []).map((cell) => serializeCellBlocks(cell.content)),
      );
      const cols = Math.max(1, ...matrix.map((r) => r.length));
      const padRow = (r: string[]) => {
        const copy = r.slice();
        while (copy.length < cols) copy.push("");
        return `| ${copy.join(" | ")} |`;
      };
      const lines = [
        padRow(matrix[0]!),
        `| ${Array(cols).fill("---").join(" | ")} |`,
        ...matrix.slice(1).map(padRow),
      ];
      return lines.join("\n");
    }
    default:
      return `${pad}${serializeInline(node.content)}`;
  }
}

function serializeListItem(
  item: JSONContent,
  prefix: string,
  indent: number,
): string {
  const pad = "  ".repeat(indent);
  const children = item.content ?? [];
  const lines: string[] = [];
  let first = true;
  for (const ch of children) {
    if (
      ch.type === "bulletList" ||
      ch.type === "orderedList" ||
      ch.type === "canvasTaskList"
    ) {
      lines.push(serializeCanvasBlock(ch, indent + 1));
    } else if (ch.type === "codeBlock") {
      // Slack rejects fenced code blocks nested inside list items (`canvas_editing_failed`);
      // normalize to inline code spans so list edits save reliably.
      const inlineCode = (ch.content ?? [])
        .map((c) => c.text ?? "")
        .join("")
        .split("\n")
        .map((l) => l.trim())
        .filter(Boolean)
        .map((l) => `\`${l.replace(/`/g, "\\`")}\``)
        .join(" ");
      if (first) {
        lines.push(`${pad}${prefix}${inlineCode}`);
        first = false;
      } else if (inlineCode) {
        lines.push(`${pad}  ${inlineCode}`);
      }
    } else {
      const txt = serializeCanvasBlock(ch, 0).trim();
      if (first) {
        lines.push(`${pad}${prefix}${txt}`);
        first = false;
      } else if (txt) {
        lines.push(`${pad}  ${txt}`);
      }
    }
  }
  if (first) {
    lines.push(`${pad}${prefix}`);
  }
  return lines.join("\n");
}

export function tiptapDocToCanvasMarkdown(doc: JSONContent): string {
  const blocks = doc.content ?? [];
  const out: string[] = [];
  for (const b of blocks) {
    const md = serializeCanvasBlock(b, 0).trimEnd();
    if (md.trim().length > 0) {
      out.push(md);
    }
  }
  return out.join("\n\n");
}

/** Extracts live heading outline items directly from a TipTap JSON document. */
export function extractTipTapOutline(doc: JSONContent): LiveOutlineItem[] {
  const out: LiveOutlineItem[] = [];
  let idx = 0;
  const walk = (node: JSONContent) => {
    if (node.type === "heading") {
      const text = collectPlainText(node).replace(/\s+/g, " ").trim();
      if (text) {
        out.push({
          level: Math.max(1, Math.min(4, Number(node.attrs?.level ?? 1))) as
            | 1
            | 2
            | 3
            | 4,
          text,
          index: idx++,
          sectionId: node.attrs?.sectionId ? String(node.attrs.sectionId) : null,
        });
      }
      return;
    }
    for (const ch of node.content ?? []) {
      walk(ch);
    }
  };
  walk(doc);
  return out;
}

function collectPlainText(node: JSONContent): string {
  if (node.type === "text") return node.text ?? "";
  if (node.type === "canvasEmoji") {
    return String(node.attrs?.glyph || node.attrs?.shortcode || "");
  }
  if (node.type === "canvasFileChip") {
    return String(node.attrs?.label || node.attrs?.fileId || "");
  }
  if (node.type === "canvasMention") {
    const prefix = node.attrs?.kind === "channel" ? "#" : "@";
    return `${prefix}${String(node.attrs?.label || node.attrs?.id || "")}`;
  }
  if (node.type === "canvasDatePill") return String(node.attrs?.text ?? "");
  return (node.content ?? []).map(collectPlainText).join("");
}

// ---------------------------------------------------------------------------
// Surgical `section_id` Snapshot & Diff Planner
// ---------------------------------------------------------------------------

/**
 * Extracts ordered Slack section snapshots (`temp:C:...`) from a TipTap JSON doc,
 * including top-level headings/paragraphs/blockquotes/codeBlocks, individual list/task items,
 * and table cell paragraphs.
 */
export function extractCanvasSections(doc: JSONContent): CanvasSectionSnapshot[] {
  const sections: CanvasSectionSnapshot[] = [];
  let lastSid: string | null = null;
  let sawFirstHeading = false;

  const push = (
    sectionId: string,
    kind: CanvasSectionSnapshot["kind"],
    markdown: string,
  ) => {
    sections.push({ sectionId, kind, markdown, prevSectionId: lastSid });
    lastSid = sectionId;
  };

  const walkList = (listNode: JSONContent) => {
    const isOrdered = listNode.type === "orderedList";
    const isTask = listNode.type === "canvasTaskList";
    for (let idx = 0; idx < (listNode.content ?? []).length; idx++) {
      const item = listNode.content![idx]!;
      const sid = item.attrs?.sectionId ? String(item.attrs.sectionId) : null;
      const prefix = isTask
        ? item.attrs?.checked
          ? "- [x] "
          : "- [ ] "
        : isOrdered
          ? `${idx + 1}. `
          : "- ";
      if (sid) {
        // Serialize only this item's direct text paragraphs (sublists carry their own section IDs).
        const directOnly: JSONContent = {
          ...item,
          content: (item.content ?? []).filter(
            (c) =>
              c.type !== "bulletList" &&
              c.type !== "orderedList" &&
              c.type !== "canvasTaskList",
          ),
        };
        push(sid, "listItem", serializeListItem(directOnly, prefix, 0).trim());
      }
      for (const ch of item.content ?? []) {
        if (
          ch.type === "bulletList" ||
          ch.type === "orderedList" ||
          ch.type === "canvasTaskList"
        ) {
          walkList(ch);
        }
      }
    }
  };

  for (const block of doc.content ?? []) {
    if (
      block.type === "heading" &&
      block.attrs?.level === 1 &&
      !sawFirstHeading
    ) {
      sawFirstHeading = true;
      const sid = block.attrs?.sectionId ? String(block.attrs.sectionId) : null;
      if (sid) {
        push(sid, "title", serializeInline(block.content).trim());
      }
      continue;
    }
    sawFirstHeading = true;

    if (
      block.type === "bulletList" ||
      block.type === "orderedList" ||
      block.type === "canvasTaskList"
    ) {
      walkList(block);
      continue;
    }

    if (block.type === "canvasCallout") {
      for (const cb of block.content ?? []) {
        if (
          cb.type === "bulletList" ||
          cb.type === "orderedList" ||
          cb.type === "canvasTaskList"
        ) {
          walkList(cb);
        } else {
          const csid = cb.attrs?.sectionId ? String(cb.attrs.sectionId) : null;
          if (csid) {
            push(csid, "block", serializeCanvasBlock(cb, 0).trim());
          }
        }
      }
      continue;
    }

    if (block.type === "canvasFlexbox") {
      for (const col of block.content ?? []) {
        for (const cb of col.content ?? []) {
          const csid = cb.attrs?.sectionId ? String(cb.attrs.sectionId) : null;
          if (csid) {
            push(csid, "block", serializeCanvasBlock(cb, 0).trim());
          }
        }
      }
      continue;
    }

    if (block.type === "canvasTable") {
      for (const row of block.content ?? []) {
        for (const cell of row.content ?? []) {
          for (const cb of cell.content ?? []) {
            const csid = cb.attrs?.sectionId ? String(cb.attrs.sectionId) : null;
            if (csid) {
              push(csid, "cell", serializeCanvasBlock(cb, 0).trim());
            }
          }
        }
      }
      continue;
    }

    const sid = block.attrs?.sectionId ? String(block.attrs.sectionId) : null;
    if (sid) {
      push(sid, "block", serializeCanvasBlock(block, 0).trim());
    }
  }

  return sections;
}

/**
 * Computes the safest, minimal `canvases.edit` save plan between the loaded document
 * baseline and the current edited TipTap document:
 * - Emits surgical `rename` / `replace` / `insert_after` / `delete` operations targeting
 *   `temp:C:...` section IDs whenever all changes map cleanly onto tracked sections (<= 6 ops),
 *   so untouched tables, flexbox layouts, and `?focus_section_id=` anchor links are preserved.
 * - Falls back cleanly to `operations: []` (full-document Markdown replace) when the document
 *   has no section IDs or underwent broad multi-section restructuring.
 */
export function computeCanvasEditPlan(
  initialSections: CanvasSectionSnapshot[],
  currentDoc: JSONContent,
): CanvasEditPlan {
  const fullMarkdown = tiptapDocToCanvasMarkdown(currentDoc);
  const firstBlock = currentDoc.content?.[0];
  const currentTitle =
    firstBlock?.type === "heading" && firstBlock.attrs?.level === 1
      ? serializeInline(firstBlock.content).trim()
      : undefined;

  if (initialSections.length === 0) {
    return {
      markdown: fullMarkdown,
      title: currentTitle,
      operations: [],
    };
  }

  const prevById = new Map(initialSections.map((s) => [s.sectionId, s]));
  const currentSections = extractCanvasSections(currentDoc);
  const curById = new Map<string, CanvasSectionSnapshot>();
  let hasDuplicateSectionId = false;
  for (const s of currentSections) {
    if (curById.has(s.sectionId)) {
      hasDuplicateSectionId = true;
    } else {
      curById.set(s.sectionId, s);
    }
  }
  if (hasDuplicateSectionId) {
    return {
      markdown: fullMarkdown,
      title: currentTitle,
      operations: [],
    };
  }

  // Check for newly inserted top-level blocks / list items without a `sectionId`
  // (e.g. pressing Enter after an existing section to create a new paragraph or bullet).
  const ops: CanvasEditOperation[] = [];
  let hasUnanchoredChange = false;
  let lastKnownSid: string | null = null;

  const walkForInserts = (block: JSONContent) => {
    if (
      block.type === "bulletList" ||
      block.type === "orderedList" ||
      block.type === "canvasTaskList"
    ) {
      const isOrdered = block.type === "orderedList";
      const isTask = block.type === "canvasTaskList";
      for (let idx = 0; idx < (block.content ?? []).length; idx++) {
        const item = block.content![idx]!;
        const sid = item.attrs?.sectionId ? String(item.attrs.sectionId) : null;
        if (sid && prevById.has(sid)) {
          lastKnownSid = sid;
        } else {
          const prefix = isTask
            ? item.attrs?.checked
              ? "- [x] "
              : "- [ ] "
            : isOrdered
              ? `${idx + 1}. `
              : "- ";
          const md = serializeListItem(item, prefix, 0).trim();
          if (md && md !== "-" && md !== "- [ ]" && md !== "- [x]") {
            if (lastKnownSid) {
              ops.push({
                operation: "insert_after",
                sectionId: lastKnownSid,
                markdown: md,
              });
            } else {
              hasUnanchoredChange = true;
            }
          }
        }
      }
      return;
    }

    if (block.type === "canvasCallout") {
      for (const cb of block.content ?? []) {
        walkForInserts(cb);
      }
      return;
    }

    if (block.type === "canvasFlexbox") {
      for (const col of block.content ?? []) {
        for (const cb of col.content ?? []) {
          walkForInserts(cb);
        }
      }
      return;
    }

    if (block.type === "canvasTable") {
      for (const row of block.content ?? []) {
        for (const cell of row.content ?? []) {
          for (const cb of cell.content ?? []) {
            const csid = cb.attrs?.sectionId ? String(cb.attrs.sectionId) : null;
            if (csid && prevById.has(csid)) {
              lastKnownSid = csid;
            } else if (serializeCanvasBlock(cb, 0).trim()) {
              hasUnanchoredChange = true;
            }
          }
        }
      }
      return;
    }

    const sid = block.attrs?.sectionId ? String(block.attrs.sectionId) : null;
    if (sid && prevById.has(sid)) {
      lastKnownSid = sid;
    } else {
      const md = serializeCanvasBlock(block, 0).trim();
      if (md) {
        if (lastKnownSid) {
          ops.push({
            operation: "insert_after",
            sectionId: lastKnownSid,
            markdown: md,
          });
        } else {
          ops.push({ operation: "insert_at_end", markdown: md });
        }
      }
    }
  };

  // 1. Detect modified existing sections (including title rename).
  for (const cur of currentSections) {
    const prev = prevById.get(cur.sectionId);
    if (!prev) continue;
    if (cur.markdown !== prev.markdown) {
      if (prev.kind === "title") {
        if (cur.markdown.trim()) {
          ops.push({ operation: "rename", markdown: cur.markdown.trim() });
        }
      } else if (cur.markdown.trim()) {
        ops.push({
          operation: "replace",
          sectionId: cur.sectionId,
          markdown: cur.markdown,
        });
      } else if (prev.kind !== "cell") {
        ops.push({ operation: "delete", sectionId: cur.sectionId });
      }
    }
  }

  // 2. Detect deleted sections (skipping cells and title).
  for (const prev of initialSections) {
    if (!curById.has(prev.sectionId)) {
      if (prev.kind === "title" || prev.kind === "cell") {
        hasUnanchoredChange = true;
      } else {
        ops.push({ operation: "delete", sectionId: prev.sectionId });
      }
    }
  }

  // 3. Detect newly inserted blocks / list items.
  for (const block of currentDoc.content ?? []) {
    walkForInserts(block);
  }

  // If changes are cleanly representable in <= 6 surgical ops, use them!
  if (!hasUnanchoredChange && ops.length > 0 && ops.length <= 6) {
    return {
      markdown: fullMarkdown,
      title: currentTitle,
      operations: ops,
    };
  }

  return {
    markdown: fullMarkdown,
    title: currentTitle,
    operations: [],
  };
}
