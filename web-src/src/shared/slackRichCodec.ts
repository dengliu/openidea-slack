/**
 * TipTap / ProseMirror rich-text extensions and bidirectional Slack mrkdwn <-> WYSIWYG codec.
 *
 * Gives the OpenIDEA Slack composer the exact native Slack Desktop editing experience:
 * live bold/italic/underline/strikethrough, headings, links, ordered & bulleted lists,
 * blockquotes, red inline code chips, bordered code blocks, horizontal rules, and
 * atomic blue `@mention` pills — while cleanly serializing to Slack's `mrkdwn` wire format.
 */
import {
  Extension,
  Mark,
  Node,
  markInputRule,
  mergeAttributes,
  type Editor,
  type JSONContent,
} from "@tiptap/react";
import { serializeMentionsForSlack } from "./composerFormat";
import { resolveSlackEmoji } from "./emoji";
import { parseMarkdownBlocks } from "./markdown";
import type { UserView } from "./types";

const COMBINING_LOW_LINE = "\u0332";

/**
 * Atomic inline `@mention` chip rendered inside the WYSIWYG send box
 * (matches Slack Desktop's blue `@Faraz Shaikh` pill).
 */
export const SlackMentionNode = Node.create({
  name: "slackMention",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      id: { default: "" },
      label: { default: "" },
      slackToken: { default: "" },
      isBroadcast: { default: false },
    };
  },

  parseHTML() {
    return [{ tag: "span[data-slack-mention]" }];
  },

  renderHTML({ node, HTMLAttributes }) {
    const isBroadcast = Boolean(node.attrs.isBroadcast);
    const label = String(node.attrs.label ?? "");
    return [
      "span",
      mergeAttributes(HTMLAttributes, {
        "data-slack-mention": String(node.attrs.slackToken ?? ""),
        class: isBroadcast ? "md-mention broadcast" : "md-mention",
      }),
      `@${label}`,
    ];
  },

  renderText({ node }) {
    return `@${String(node.attrs.label ?? "")}`;
  },
});

/**
 * Slack-compatible Italic mark: uses `_italic_` input rule + `Mod-i` shortcut so
 * single `*bold*` stays free for Slack's native bold input rule.
 */
export const SlackItalicMark = Mark.create({
  name: "italic",

  parseHTML() {
    return [{ tag: "em" }, { tag: "i" }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["em", mergeAttributes(HTMLAttributes), 0];
  },

  addCommands() {
    return {
      setItalic:
        () =>
        ({ commands }) =>
          commands.setMark(this.name),
      toggleItalic:
        () =>
        ({ commands }) =>
          commands.toggleMark(this.name),
      unsetItalic:
        () =>
        ({ commands }) =>
          commands.unsetMark(this.name),
    };
  },

  addKeyboardShortcuts() {
    return {
      "Mod-i": () => this.editor.commands.toggleItalic(),
      "Mod-I": () => this.editor.commands.toggleItalic(),
    };
  },

  addInputRules() {
    return [
      markInputRule({
        find: /(?:^|\s)(_([^_\s][^_]*?[^_\s]|[^_\s])_)$/,
        type: this.type,
      }),
    ];
  },
});

/**
 * Adds Slack-native single-character input rules (`*bold*` and `~strike~`) alongside
 * StarterKit's standard Markdown rules (`**bold**`, `~~strike~~`, `` `code` ``, `# `, `> `, `- `, `1. `, ```` ``` ````, `---`).
 */
export const SlackInputRulesExtension = Extension.create({
  name: "slackInputRules",

  addInputRules() {
    const rules = [];
    const boldType = this.editor.schema.marks.bold;
    if (boldType) {
      rules.push(
        markInputRule({
          find: /(?:^|\s)(\*([^*\s][^*]*?[^*\s]|[^*\s])\*)$/,
          type: boldType,
        }),
      );
    }
    const strikeType = this.editor.schema.marks.strike;
    if (strikeType) {
      rules.push(
        markInputRule({
          find: /(?:^|\s)(~([^~\s][^~]*?[^~\s]|[^~\s])~)$/,
          type: strikeType,
        }),
      );
    }
    return rules;
  },
});

export interface EditorInlineTrigger {
  from: number;
  to: number;
  query: string;
}

/**
 * Inspects text before the ProseMirror caret inside the active textblock for
 * `@query` (mention) or `:shortcode` (emoji) triggers. Skips code blocks & inline code.
 */
export function detectEditorTriggers(editor: Editor): {
  mention: EditorInlineTrigger | null;
  emoji: EditorInlineTrigger | null;
} {
  const { state } = editor;
  const { selection } = state;
  if (!selection.empty) return { mention: null, emoji: null };

  const { $from } = selection;
  if ($from.parent.type.name === "codeBlock") {
    return { mention: null, emoji: null };
  }
  const activeMarks = state.storedMarks ?? $from.marks();
  if (activeMarks.some((m) => m.type.name === "code")) {
    return { mention: null, emoji: null };
  }

  // Only examine the contiguous text node directly before the caret so atom offsets stay exact.
  const nodeBefore = $from.nodeBefore;
  if (!nodeBefore || !nodeBefore.isText || !nodeBefore.text) {
    return { mention: null, emoji: null };
  }

  const textBefore = nodeBefore.text;
  const caretPos = $from.pos;

  const mentionMatch = /(?:^|[\s([{-])@([^\s@]{0,32})$/.exec(textBefore);
  if (mentionMatch) {
    const query = mentionMatch[1] ?? "";
    return {
      mention: {
        from: caretPos - query.length - 1,
        to: caretPos,
        query,
      },
      emoji: null,
    };
  }

  const emojiMatch = /(?:^|[\s([{-]):([a-z0-9_+-]{2,28})$/i.exec(textBefore);
  if (emojiMatch) {
    const query = emojiMatch[1] ?? "";
    return {
      mention: null,
      emoji: {
        from: caretPos - query.length - 1,
        to: caretPos,
        query,
      },
    };
  }

  return { mention: null, emoji: null };
}

/**
 * Serializes a TipTap/ProseMirror JSON document into Slack's `mrkdwn` wire format.
 */
export function serializeEditorToSlack(
  doc: JSONContent,
  mentionPool: readonly UserView[] = [],
): string {
  const blocks = (doc.content ?? []).map((node) => serializeBlock(node, mentionPool));
  // Trim trailing empty paragraphs created by ProseMirror's trailingNode / Enter handling.
  while (blocks.length > 0 && blocks[blocks.length - 1] === "") {
    blocks.pop();
  }
  return blocks.join("\n").trim();
}

function serializeBlock(node: JSONContent, mentionPool: readonly UserView[]): string {
  switch (node.type) {
    case "paragraph":
      return serializeInlineNodes(node.content ?? [], mentionPool);
    case "heading": {
      const level = Math.min(4, Math.max(1, Number(node.attrs?.level ?? 1)));
      const inner = serializeInlineNodes(node.content ?? [], mentionPool);
      return inner ? `${"#".repeat(level)} ${inner}` : "";
    }
    case "blockquote": {
      const inner = (node.content ?? [])
        .map((child) => serializeBlock(child, mentionPool))
        .join("\n");
      return inner
        .split("\n")
        .map((line) => (line ? `> ${line}` : ">"))
        .join("\n");
    }
    case "bulletList": {
      return (node.content ?? [])
        .map((item) => {
          const text = serializeListItem(item, mentionPool);
          return text ? `• ${text}` : "";
        })
        .filter(Boolean)
        .join("\n");
    }
    case "orderedList": {
      const start = Number(node.attrs?.start ?? 1);
      return (node.content ?? [])
        .map((item, idx) => {
          const text = serializeListItem(item, mentionPool);
          return text ? `${start + idx}. ${text}` : "";
        })
        .filter(Boolean)
        .join("\n");
    }
    case "codeBlock": {
      const lang = String(node.attrs?.language ?? "").trim();
      const raw = (node.content ?? []).map((n) => n.text ?? "").join("");
      return `\`\`\`${lang}\n${raw}\n\`\`\``;
    }
    case "horizontalRule":
      return "---";
    default:
      return serializeInlineNodes(node.content ?? [], mentionPool);
  }
}

function serializeListItem(item: JSONContent, mentionPool: readonly UserView[]): string {
  return (item.content ?? [])
    .map((child) => serializeBlock(child, mentionPool))
    .filter((s) => s.length > 0)
    .join("\n  ");
}

function serializeInlineNodes(
  nodes: JSONContent[],
  mentionPool: readonly UserView[],
): string {
  const emptyMentions = new Map<string, string>();
  return nodes
    .map((node) => {
      if (node.type === "hardBreak") return "\n";
      if (node.type === "slackMention") {
        const token = String(node.attrs?.slackToken ?? "");
        return token || `@${String(node.attrs?.label ?? "")}`;
      }
      if (node.type !== "text") return "";

      let text = node.text ?? "";
      if (!text) return "";
      const marks = node.marks ?? [];
      const markTypes = new Set(marks.map((m) => m.type));

      if (markTypes.has("code")) {
        return `\`${text}\``;
      }

      const linkMark = marks.find((m) => m.type === "link");
      if (linkMark && typeof linkMark.attrs?.href === "string") {
        const href = linkMark.attrs.href.trim();
        text = text.trim() && text.trim() !== href ? `<${href}|${text}>` : href;
      } else {
        // Resolve any manually typed `@here` / `@channel` / `@username` in plain text.
        text = serializeMentionsForSlack(text, emptyMentions, mentionPool);
      }

      if (markTypes.has("underline")) {
        text = [...text].map((ch) => (ch === "\n" ? ch : `${ch}${COMBINING_LOW_LINE}`)).join("");
      }

      // Preserve leading/trailing spaces outside Slack emphasis markers so Slack parses them cleanly.
      const wrap = (src: string, marker: string): string => {
        const lead = /^\s*/.exec(src)?.[0] ?? "";
        const trail = /\s*$/.exec(src)?.[0] ?? "";
        const core = src.slice(lead.length, src.length - trail.length);
        if (!core) return src;
        return `${lead}${marker}${core}${marker}${trail}`;
      };

      if (markTypes.has("strike")) text = wrap(text, "~");
      if (markTypes.has("italic")) text = wrap(text, "_");
      if (markTypes.has("bold")) text = wrap(text, "*");
      return text;
    })
    .join("");
}

/**
 * Hydrates a Slack `mrkdwn` / Markdown string (saved draft, AI agent draft, or attached
 * `@file:line` snippet) into a rich TipTap JSON document so it displays formatted immediately.
 */
export function slackTextToEditorDoc(
  rawText: string,
  users: Record<string, string> = {},
): JSONContent {
  if (!rawText || !rawText.trim()) {
    return { type: "doc", content: [{ type: "paragraph" }] };
  }

  const blocks = parseMarkdownBlocks(rawText);
  const content: JSONContent[] = [];

  for (const block of blocks) {
    switch (block.kind) {
      case "code":
        content.push({
          type: "codeBlock",
          attrs: block.language ? { language: block.language } : undefined,
          content: block.code ? [{ type: "text", text: block.code }] : undefined,
        });
        break;
      case "heading":
        content.push({
          type: "heading",
          attrs: { level: Math.min(3, block.level) },
          content: parseInlineToTipTap(block.text, users),
        });
        break;
      case "hr":
        content.push({ type: "horizontalRule" });
        break;
      case "quote":
        content.push({
          type: "blockquote",
          content: block.lines.map((line) => ({
            type: "paragraph",
            content: parseInlineToTipTap(line, users),
          })),
        });
        break;
      case "ul":
        content.push({
          type: "bulletList",
          content: block.items.map((item) => ({
            type: "listItem",
            content: [
              {
                type: "paragraph",
                content: parseInlineToTipTap(item.text, users),
              },
            ],
          })),
        });
        break;
      case "ol":
        content.push({
          type: "orderedList",
          content: block.items.map((item) => ({
            type: "paragraph",
            content: parseInlineToTipTap(item, users),
          })).map((p) => ({ type: "listItem", content: [p] })),
        });
        break;
      case "table": {
        const lines = [
          `| ${block.headers.join(" | ")} |`,
          `| ${block.headers.map(() => "---").join(" | ")} |`,
          ...block.rows.map((r) => `| ${r.join(" | ")} |`),
        ];
        for (const line of lines) {
          content.push({
            type: "paragraph",
            content: [{ type: "text", text: line }],
          });
        }
        break;
      }
      case "paragraph": {
        for (const line of block.lines) {
          const inline = parseInlineToTipTap(line, users);
          content.push(inline.length > 0 ? { type: "paragraph", content: inline } : { type: "paragraph" });
        }
        break;
      }
    }
  }

  return {
    type: "doc",
    content: content.length > 0 ? content : [{ type: "paragraph" }],
  };
}

const HYDRATE_INLINE_PATTERN =
  "(`[^`\\n]+`)|(<@[A-Z0-9_]+(?:\\|[^>]+)?>)|(<!(?:here|channel|everyone)(?:\\|[^>]+)?>)|(<https?:\\/\\/[^|>\\s]+(?:\\|[^>]+)?>)|(\\[[^\\]]+\\]\\(https?:\\/\\/[^)\\s]+\\))|(\\*\\*[^*\\n]+?\\*\\*)|(\\*[^*\\s][^*\\n]*?\\*|\\*[^*\\s]\\*)|((?<![\\w])_[^_\\s][^_\\n]*?_(?![\\w]))|(~~[^~\\n]+?~~)|(~[^~\\s][^~\\n]*?~)|(:[a-z0-9_+-]+(?:::skin-tone-\\d)?:)";

function parseInlineToTipTap(
  text: string,
  users: Record<string, string>,
  inheritedMarks: { type: string; attrs?: Record<string, unknown> }[] = [],
  depth = 0,
): JSONContent[] {
  if (!text) return [];
  if (depth > 3) {
    return [makeTextNode(text, inheritedMarks)];
  }

  const out: JSONContent[] = [];
  const re = new RegExp(HYDRATE_INLINE_PATTERN, "gi");
  let lastIndex = 0;
  let m: RegExpExecArray | null;

  while ((m = re.exec(text)) !== null) {
    if (m.index > lastIndex) {
      out.push(...splitUnderlineText(text.slice(lastIndex, m.index), inheritedMarks));
    }
    const full = m[0];

    if (m[1]) {
      out.push(makeTextNode(full.slice(1, -1), [...inheritedMarks, { type: "code" }]));
    } else if (m[2]) {
      const inner = full.slice(2, -1);
      const [uid, explicit] = inner.split("|");
      const label = explicit || (uid ? users[uid] : undefined) || uid || "user";
      out.push({
        type: "slackMention",
        attrs: { id: uid ?? "", label, slackToken: `<@${uid ?? ""}>`, isBroadcast: false },
      });
    } else if (m[3]) {
      const tag = full.slice(2, -1).split("|")[0] ?? "here";
      out.push({
        type: "slackMention",
        attrs: {
          id: `broadcast:${tag}`,
          label: tag,
          slackToken: `<!${tag}>`,
          isBroadcast: true,
        },
      });
    } else if (m[4]) {
      const inner = full.slice(1, -1);
      const pipe = inner.indexOf("|");
      const href = pipe >= 0 ? inner.slice(0, pipe) : inner;
      const label = pipe >= 0 ? inner.slice(pipe + 1) : href;
      out.push(makeTextNode(label, [...inheritedMarks, { type: "link", attrs: { href } }]));
    } else if (m[5]) {
      const lm = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(full);
      if (lm) {
        out.push(
          makeTextNode(lm[1]!, [...inheritedMarks, { type: "link", attrs: { href: lm[2]! } }]),
        );
      } else {
        out.push(makeTextNode(full, inheritedMarks));
      }
    } else if (m[6]) {
      out.push(
        ...parseInlineToTipTap(
          full.slice(2, -2),
          users,
          [...inheritedMarks, { type: "bold" }],
          depth + 1,
        ),
      );
    } else if (m[7]) {
      out.push(
        ...parseInlineToTipTap(
          full.slice(1, -1),
          users,
          [...inheritedMarks, { type: "bold" }],
          depth + 1,
        ),
      );
    } else if (m[8]) {
      out.push(
        ...parseInlineToTipTap(
          full.slice(1, -1),
          users,
          [...inheritedMarks, { type: "italic" }],
          depth + 1,
        ),
      );
    } else if (m[9]) {
      out.push(
        ...parseInlineToTipTap(
          full.slice(2, -2),
          users,
          [...inheritedMarks, { type: "strike" }],
          depth + 1,
        ),
      );
    } else if (m[10]) {
      out.push(
        ...parseInlineToTipTap(
          full.slice(1, -1),
          users,
          [...inheritedMarks, { type: "strike" }],
          depth + 1,
        ),
      );
    } else if (m[11]) {
      const glyph = resolveSlackEmoji(full);
      out.push(makeTextNode(glyph ?? full, inheritedMarks));
    }

    lastIndex = re.lastIndex;
  }

  if (lastIndex < text.length) {
    out.push(...splitUnderlineText(text.slice(lastIndex), inheritedMarks));
  }

  return out;
}

function splitUnderlineText(
  text: string,
  inheritedMarks: { type: string; attrs?: Record<string, unknown> }[],
): JSONContent[] {
  if (!text.includes(COMBINING_LOW_LINE)) {
    return [makeTextNode(text, inheritedMarks)];
  }
  const clean = text.replaceAll(COMBINING_LOW_LINE, "");
  if (!clean) return [];
  return [makeTextNode(clean, [...inheritedMarks, { type: "underline" }])];
}

function makeTextNode(
  text: string,
  marks: { type: string; attrs?: Record<string, unknown> }[],
): JSONContent {
  return marks.length > 0 ? { type: "text", text, marks } : { type: "text", text };
}
