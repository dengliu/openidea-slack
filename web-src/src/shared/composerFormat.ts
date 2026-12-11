/**
 * Slack-style composer formatting helpers (Bold, Italic, Underline, Strikethrough,
 * Headings, Links, Ordered/Bullet Lists, Blockquote, Inline Code, Code Block, Divider)
 * plus mention/emoji token detection and conversion to Slack `<@U...>` syntax on send.
 */
import type { UserView } from "./types";

export interface TextEditResult {
  value: string;
  selectionStart: number;
  selectionEnd: number;
}

const COMBINING_LOW_LINE = "\u0332";

/** Wraps/unwraps selected text with symmetrical markers (e.g. `*bold*`, `_italic_`, `~strike~`, `` `code` ``). */
export function toggleInlineWrap(
  value: string,
  start: number,
  end: number,
  marker: string,
  placeholder = "text",
): TextEditResult {
  const selected = value.slice(start, end);
  const mLen = marker.length;

  // Already wrapped outside selection? Unwrap.
  if (
    start >= mLen &&
    value.slice(start - mLen, start) === marker &&
    value.slice(end, end + mLen) === marker
  ) {
    const next = value.slice(0, start - mLen) + selected + value.slice(end + mLen);
    return { value: next, selectionStart: start - mLen, selectionEnd: end - mLen };
  }

  // Selected text itself starts and ends with marker? Unwrap.
  if (selected.length >= mLen * 2 && selected.startsWith(marker) && selected.endsWith(marker)) {
    const inner = selected.slice(mLen, -mLen);
    const next = value.slice(0, start) + inner + value.slice(end);
    return { value: next, selectionStart: start, selectionEnd: start + inner.length };
  }

  const content = selected || placeholder;
  const wrapped = `${marker}${content}${marker}`;
  const next = value.slice(0, start) + wrapped + value.slice(end);
  return {
    value: next,
    selectionStart: start + mLen,
    selectionEnd: start + mLen + content.length,
  };
}

/** Toggles Unicode combining underline (`\u0332`) so underlined text renders cleanly in OpenIDEA and Slack. */
export function toggleUnderline(value: string, start: number, end: number): TextEditResult {
  const selected = value.slice(start, end) || "text";
  const hasUnderline = selected.includes(COMBINING_LOW_LINE);
  const replacement = hasUnderline
    ? selected.replaceAll(COMBINING_LOW_LINE, "")
    : [...selected].map((ch) => (ch === "\n" ? ch : `${ch}${COMBINING_LOW_LINE}`)).join("");
  const next = value.slice(0, start) + replacement + value.slice(end);
  return {
    value: next,
    selectionStart: start,
    selectionEnd: start + replacement.length,
  };
}

/** Prefixes or unprefixes each line covered by the selection (lists, quotes, headings). */
export function toggleLinePrefix(
  value: string,
  start: number,
  end: number,
  mode: "bullet" | "ordered" | "quote" | "h1" | "h2" | "h3" | "normal",
): TextEditResult {
  const lineStart = value.lastIndexOf("\n", Math.max(0, start - 1)) + 1;
  const lineEndIdx = value.indexOf("\n", end);
  const lineEnd = lineEndIdx === -1 ? value.length : lineEndIdx;
  const block = value.slice(lineStart, lineEnd);
  const lines = block.split("\n");

  const stripHeading = (l: string) => l.replace(/^#{1,6}\s+/, "");
  const stripListOrQuote = (l: string) => l.replace(/^(?:>\s+|•\s+|-\s+|\d+\.\s+)/, "");

  let nextLines: string[];
  if (mode === "normal") {
    nextLines = lines.map((l) => stripHeading(stripListOrQuote(l)));
  } else if (mode === "h1" || mode === "h2" || mode === "h3") {
    const prefix = mode === "h1" ? "# " : mode === "h2" ? "## " : "### ";
    const allHave = lines.every((l) => l.startsWith(prefix));
    nextLines = lines.map((l) => (allHave ? l.slice(prefix.length) : `${prefix}${stripHeading(l)}`));
  } else if (mode === "bullet") {
    const allHave = lines.every((l) => l.startsWith("• ") || l.startsWith("- "));
    nextLines = lines.map((l) => (allHave ? l.replace(/^(?:• |-\s)/, "") : `• ${stripListOrQuote(l)}`));
  } else if (mode === "ordered") {
    const allHave = lines.every((l) => /^\d+\.\s/.test(l));
    nextLines = lines.map((l, idx) =>
      allHave ? l.replace(/^\d+\.\s/, "") : `${idx + 1}. ${stripListOrQuote(l)}`,
    );
  } else {
    const allHave = lines.every((l) => l.startsWith("> "));
    nextLines = lines.map((l) => (allHave ? l.slice(2) : `> ${l}`));
  }

  const joined = nextLines.join("\n");
  const next = value.slice(0, lineStart) + joined + value.slice(lineEnd);
  return {
    value: next,
    selectionStart: lineStart,
    selectionEnd: lineStart + joined.length,
  };
}

/** Inserts a fenced code block around selection or at cursor. */
export function insertCodeBlock(value: string, start: number, end: number): TextEditResult {
  const selected = value.slice(start, end);
  const prefix = start > 0 && value[start - 1] !== "\n" ? "\n" : "";
  const suffix = end < value.length && value[end] !== "\n" ? "\n" : "";
  const body = selected || "";
  const block = `${prefix}\`\`\`\n${body}\n\`\`\`${suffix}`;
  const next = value.slice(0, start) + block + value.slice(end);
  const cursor = start + prefix.length + 4;
  return {
    value: next,
    selectionStart: cursor,
    selectionEnd: cursor + body.length,
  };
}

/** Inserts a Markdown / Slack horizontal divider line at cursor. */
export function insertDivider(value: string, start: number, end: number): TextEditResult {
  const prefix = start > 0 && value[start - 1] !== "\n" ? "\n" : "";
  const snippet = `${prefix}---\n`;
  const next = value.slice(0, start) + snippet + value.slice(end);
  const cursor = start + snippet.length;
  return { value: next, selectionStart: cursor, selectionEnd: cursor };
}

/** Inserts a Slack/Markdown link (`<url|label>` when URL is valid). */
export function insertFormattedLink(
  value: string,
  start: number,
  end: number,
  url: string,
  label: string,
): TextEditResult {
  const cleanUrl = url.trim();
  const cleanLabel = label.trim();
  const snippet = cleanLabel && cleanLabel !== cleanUrl ? `<${cleanUrl}|${cleanLabel}>` : cleanUrl;
  const next = value.slice(0, start) + snippet + value.slice(end);
  const cursor = start + snippet.length;
  return { value: next, selectionStart: cursor, selectionEnd: cursor };
}

/** Detects an active `@query` mention trigger immediately before the caret. */
export function detectMentionTrigger(
  value: string,
  caret: number,
): { start: number; end: number; query: string } | null {
  const before = value.slice(0, caret);
  const match = /(?:^|[\s([{-])@([^\s@]{0,32})$/.exec(before);
  if (!match) return null;
  const query = match[1] ?? "";
  const start = caret - query.length - 1;
  return { start, end: caret, query };
}

/** Detects an active `:shortcode` emoji trigger immediately before the caret (min 2 chars). */
export function detectEmojiTrigger(
  value: string,
  caret: number,
): { start: number; end: number; query: string } | null {
  const before = value.slice(0, caret);
  const match = /(?:^|[\s([{-]):([a-z0-9_+-]{2,28})$/i.exec(before);
  if (!match) return null;
  const query = match[1] ?? "";
  const start = caret - query.length - 1;
  return { start, end: caret, query };
}

/**
 * Converts readable `@Display Name` mentions (from the mention picker or `@username`)
 * and `@here`/`@channel` into Slack's native `<@U...>` / `<!here>` / `<!channel>` wire format
 * before posting to `chat.postMessage`.
 */
export function serializeMentionsForSlack(
  text: string,
  selectedMentions: ReadonlyMap<string, string>,
  candidates: readonly UserView[],
): string {
  let out = text;

  // 1. Replace explicit `@Display Name` tokens selected from the mention popover (longest first).
  const entries = [...selectedMentions.entries()].sort((a, b) => b[0].length - a[0].length);
  for (const [label, slackToken] of entries) {
    const escaped = label.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const re = new RegExp(`(^|[\\s([{-])@${escaped}(?=$|[\\s.,!?:;)\\]}])`, "g");
    out = out.replace(re, `$1${slackToken}`);
  }

  // 2. Replace `@here` / `@channel` / `@everyone`.
  out = out.replace(/(^|[\s([{-])@(here|channel|everyone)(?=$|[\s.,!?:;)\]}])/g, "$1<!$2>");

  // 3. Replace typed `@username` tokens matching known candidates.
  for (const user of candidates) {
    if (!user.username) continue;
    const escaped = user.username.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const re = new RegExp(`(^|[\\s([{-])@${escaped}(?=$|[\\s.,!?:;)\\]}])`, "gi");
    out = out.replace(re, `$1<@${user.id}>`);
  }

  return out;
}
