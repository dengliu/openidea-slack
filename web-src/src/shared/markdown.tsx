/**
 * Full Markdown + Slack `mrkdwn` renderer (100% React elements, zero `dangerouslySetInnerHTML`).
 * Supports fenced code blocks, headings, tables, blockquotes, ordered/bullet/task lists,
 * horizontal rules, inline code pills, Slack `<@U...>` / `<#C...>` mention pills,
 * Markdown & Slack links, bold/italic/strikethrough/underline, and `:emoji:` shortcodes.
 */
import type { ReactNode } from "react";
import { resolveEmojiToken } from "./emoji";

export interface InlineFileRef {
  title: string;
  url?: string;
  isCanvas?: boolean;
}

export interface MarkdownProps {
  text: string;
  users: Record<string, string>;
  customEmojis?: Record<string, string>;
  fileLinks?: Record<string, InlineFileRef>;
  onOpenUrl?: (url: string) => void;
  onOpenFile?: (fileId: string, url?: string) => void;
}

function parseSlackCanvasUrlId(url: string): string | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (!(host === "slack.com" || host.endsWith(".slack.com"))) return null;
    const segs = u.pathname.split("/").filter(Boolean);
    if (segs[0] === "docs" || segs[0] === "canvas") {
      const id = segs.slice(1).find((s) => /^F[A-Z0-9]{6,20}$/.test(s));
      return id ?? null;
    }
    return null;
  } catch {
    return null;
  }
}

function renderPlainWithFileRefs(
  raw: string,
  fileLinks: Record<string, InlineFileRef> | undefined,
  onOpenFile: ((fileId: string, url?: string) => void) | undefined,
  onOpenUrl: ((url: string) => void) | undefined,
  keyPrefix: string,
): ReactNode[] {
  const decoded = decodeHtmlEntities(raw);
  if (!fileLinks || Object.keys(fileLinks).length === 0) {
    return [decoded];
  }
  const re = /\b(F[A-Z0-9]{6,20})\b/g;
  const out: ReactNode[] = [];
  let last = 0;
  let idx = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(decoded)) !== null) {
    const fid = m[1]!;
    const ref = fileLinks[fid];
    if (!ref) continue;
    if (m.index > last) out.push(decoded.slice(last, m.index));
    out.push(
      <button
        key={`${keyPrefix}-fref-${idx++}`}
        type="button"
        className="md-canvas-pill"
        title={ref.title}
        onClick={(e) => {
          e.stopPropagation();
          if (onOpenFile) {
            onOpenFile(fid, ref.url);
          } else if (ref.url) {
            onOpenUrl?.(ref.url);
          }
        }}
      >
        {ref.title}
      </button>,
    );
    last = m.index + fid.length;
  }
  if (last === 0) return [decoded];
  if (last < decoded.length) out.push(decoded.slice(last));
  return out;
}

type BlockNode =
  | { kind: "code"; language: string; code: string }
  | { kind: "heading"; level: 1 | 2 | 3 | 4; text: string }
  | { kind: "hr" }
  | { kind: "quote"; lines: string[] }
  | { kind: "ul"; items: { text: string; checked?: boolean }[] }
  | { kind: "ol"; items: string[] }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "paragraph"; lines: string[] };

function decodeHtmlEntities(text: string): string {
  return text
    .replaceAll("&amp;", "&")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">");
}

function isTableSeparator(line: string): boolean {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  if (!trimmed.includes("-")) return false;
  return trimmed.split("|").every((cell) => /^\s*:?-{3,}:?\s*$/.test(cell));
}

function splitTableRow(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((c) => c.trim());
}

export function parseMarkdownBlocks(rawText: string): BlockNode[] {
  const lines = rawText.replace(/\r\n?/g, "\n").split("\n");
  const blocks: BlockNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i]!;
    const trimmed = line.trim();

    if (!trimmed) {
      i++;
      continue;
    }

    // 1. Fenced code block
    if (trimmed.startsWith("```")) {
      const language = trimmed.slice(3).trim();
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i]!.trim().startsWith("```")) {
        codeLines.push(lines[i]!);
        i++;
      }
      if (i < lines.length) i++;
      blocks.push({ kind: "code", language, code: codeLines.join("\n") });
      continue;
    }

    // 2. Horizontal rule
    if (/^(?:-{3,}|\*{3,}|_{3,}|─{3,})$/.test(trimmed)) {
      blocks.push({ kind: "hr" });
      i++;
      continue;
    }

    // 3. Heading (# .. ####)
    const headingMatch = /^(#{1,4})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      const level = headingMatch[1]!.length as 1 | 2 | 3 | 4;
      blocks.push({ kind: "heading", level, text: headingMatch[2]!.trim() });
      i++;
      continue;
    }

    // 4. Markdown table
    if (trimmed.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1]!)) {
      const headers = splitTableRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i]!.trim().includes("|")) {
        rows.push(splitTableRow(lines[i]!));
        i++;
      }
      blocks.push({ kind: "table", headers, rows });
      continue;
    }

    // 5. Blockquote (`> ` or Slack `&gt; `)
    if (/^(?:>|&gt;)\s?/.test(trimmed)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^(?:>|&gt;)\s?/.test(lines[i]!.trim())) {
        quoteLines.push(lines[i]!.trim().replace(/^(?:>|&gt;)\s?/, ""));
        i++;
      }
      blocks.push({ kind: "quote", lines: quoteLines });
      continue;
    }

    // 6. Unordered / bullet / task list
    if (/^(?:[-*•])\s+/.test(trimmed)) {
      const items: { text: string; checked?: boolean }[] = [];
      while (i < lines.length && /^(?:[-*•])\s+/.test(lines[i]!.trim())) {
        const body = lines[i]!.trim().replace(/^(?:[-*•])\s+/, "");
        const task = /^\[([ xX])\]\s+(.*)$/.exec(body);
        if (task) {
          items.push({ text: task[2]!, checked: task[1]!.toLowerCase() === "x" });
        } else {
          items.push({ text: body });
        }
        i++;
      }
      blocks.push({ kind: "ul", items });
      continue;
    }

    // 7. Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i]!.trim())) {
        items.push(lines[i]!.trim().replace(/^\d+\.\s+/, ""));
        i++;
      }
      blocks.push({ kind: "ol", items });
      continue;
    }

    // 8. Paragraph (collect until next block construct or blank line)
    const paraLines: string[] = [];
    while (i < lines.length) {
      const cur = lines[i]!;
      const ct = cur.trim();
      if (
        !ct ||
        ct.startsWith("```") ||
        /^(?:-{3,}|\*{3,}|_{3,}|─{3,})$/.test(ct) ||
        /^#{1,4}\s+/.test(ct) ||
        /^(?:>|&gt;)\s?/.test(ct) ||
        /^(?:[-*•])\s+/.test(ct) ||
        /^\d+\.\s+/.test(ct) ||
        (ct.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1]!))
      ) {
        break;
      }
      paraLines.push(cur);
      i++;
    }
    if (paraLines.length > 0) {
      blocks.push({ kind: "paragraph", lines: paraLines });
    }
  }

  return blocks;
}

const INLINE_TOKEN_PATTERN =
  "(`[^`\\n]+`)|(<@[A-Z0-9_]+(?:\\|[^>]+)?>)|(<#[A-Z0-9_]+(?:\\|[^>]*)?>)|(<!(?:here|channel|everyone)(?:\\|[^>]+)?>)|(<!subteam\\^[A-Z0-9_]+\\|[^>]+>)|(<https?:\\/\\/[^|>\\s]+(?:\\|[^>]+)?>)|(\\[[^\\]]+\\]\\(https?:\\/\\/[^)\\s]+\\))|(https?:\\/\\/[^\\s<)]+)|(\\*\\*[^*\\n]+?\\*\\*)|(\\*[^*\\s][^*\\n]*?\\*|\\*[^*\\s]\\*)|((?<![\\w])_[^_\\s][^_\\n]*?_(?![\\w]))|(~~[^~\\n]+?~~)|(~[^~\\s][^~\\n]*?~)|(:[a-z0-9_+-]+(?:::skin-tone-\\d)?:)";

function renderInline(
  text: string,
  users: Record<string, string>,
  onOpenUrl?: (url: string) => void,
  keyPrefix = "in",
  depth = 0,
  customEmojis?: Record<string, string>,
  fileLinks?: Record<string, InlineFileRef>,
  onOpenFile?: (fileId: string, url?: string) => void,
): ReactNode[] {
  if (depth > 4) return [decodeHtmlEntities(text)];
  const nodes: ReactNode[] = [];
  let lastIndex = 0;
  let tokenIdx = 0;
  const re = new RegExp(INLINE_TOKEN_PATTERN, "gi");

  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > lastIndex) {
      nodes.push(
        ...renderPlainWithFileRefs(
          text.slice(lastIndex, m.index),
          fileLinks,
          onOpenFile,
          onOpenUrl,
          `${keyPrefix}-p${tokenIdx}`,
        ),
      );
    }
    const key = `${keyPrefix}-${tokenIdx++}`;
    const full = m[0];

    if (m[1]) {
      // Inline code pill (`PR418`)
      nodes.push(
        <code className="md-inline-code" key={key}>
          {decodeHtmlEntities(full.slice(1, -1))}
        </code>,
      );
    } else if (m[2]) {
      // Slack user mention (<@U123> or <@U123|name>)
      const inner = full.slice(2, -1);
      const [uid, explicit] = inner.split("|");
      const label = explicit || (uid ? users[uid] : undefined) || uid || "user";
      nodes.push(
        <span className="md-mention" key={key}>
          @{label}
        </span>,
      );
    } else if (m[3]) {
      // Slack channel mention (<#C123|name> or <#C123|> or <#C123>)
      const [cid, name] = full.slice(2, -1).split("|");
      nodes.push(
        <span className="md-channel-mention" key={key}>
          #{name || cid || "channel"}
        </span>,
      );
    } else if (m[4]) {
      // Slack broadcast mention (<!here>, <!channel>, <!everyone>)
      const tag = full.slice(2, -1).split("|")[0];
      nodes.push(
        <span className="md-mention broadcast" key={key}>
          @{tag}
        </span>,
      );
    } else if (m[5]) {
      // Slack user group mention (<!subteam^S123|@team-name>)
      const [, handle] = full.slice(2, -1).split("|");
      const label = handle?.startsWith("@") ? handle : `@${handle || "group"}`;
      nodes.push(
        <span className="md-mention" key={key}>
          {label}
        </span>,
      );
    } else if (m[6]) {
      // Slack link (<https://...|label> or <https://...>)
      const inner = full.slice(1, -1);
      const pipe = inner.indexOf("|");
      const url = pipe >= 0 ? inner.slice(0, pipe) : inner;
      const rawLabel = pipe >= 0 ? decodeHtmlEntities(inner.slice(pipe + 1)) : url;
      const canvasId = parseSlackCanvasUrlId(url);
      if (canvasId && (fileLinks?.[canvasId] || onOpenFile)) {
        const ref = fileLinks?.[canvasId];
        const useTitle =
          rawLabel === url ||
          rawLabel === canvasId ||
          /^F[A-Z0-9]{6,20}$/.test(rawLabel.trim());
        const displayLabel = useTitle && ref?.title ? ref.title : rawLabel;
        nodes.push(
          <button
            key={key}
            type="button"
            className="md-canvas-pill"
            title={displayLabel}
            onClick={(e) => {
              e.stopPropagation();
              if (onOpenFile) {
                onOpenFile(canvasId, url);
              } else {
                onOpenUrl?.(url);
              }
            }}
          >
            {displayLabel}
          </button>,
        );
      } else {
        nodes.push(
          <a
            key={key}
            className="md-link"
            href={url}
            title={url}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onOpenUrl?.(url);
            }}
          >
            {rawLabel}
          </a>,
        );
      }
    } else if (m[7]) {
      // Standard Markdown link ([label](https://...))
      const lm = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(full);
      if (lm) {
        const [, label, url] = lm;
        const canvasId = parseSlackCanvasUrlId(url!);
        if (canvasId && onOpenFile) {
          const decoded = decodeHtmlEntities(label!);
          const ref = fileLinks?.[canvasId];
          const displayLabel =
            (decoded === canvasId || decoded === url) && ref?.title ? ref.title : decoded;
          nodes.push(
            <button
              key={key}
              type="button"
              className="md-canvas-pill"
              title={displayLabel}
              onClick={(e) => {
                e.stopPropagation();
                onOpenFile(canvasId, url!);
              }}
            >
              {displayLabel}
            </button>,
          );
        } else {
          nodes.push(
            <a
              key={key}
              className="md-link"
              href={url}
              title={url}
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                onOpenUrl?.(url!);
              }}
            >
              {decodeHtmlEntities(label!)}
            </a>,
          );
        }
      } else {
        nodes.push(decodeHtmlEntities(full));
      }
    } else if (m[8]) {
      // Bare URL
      const url = full.replace(/[.,!?;:]+$/, "");
      const trailing = full.slice(url.length);
      const canvasId = parseSlackCanvasUrlId(url);
      if (canvasId && (fileLinks?.[canvasId] || onOpenFile)) {
        const displayLabel = fileLinks?.[canvasId]?.title || url;
        nodes.push(
          <button
            key={key}
            type="button"
            className="md-canvas-pill"
            title={displayLabel}
            onClick={(e) => {
              e.stopPropagation();
              if (onOpenFile) {
                onOpenFile(canvasId, url);
              } else {
                onOpenUrl?.(url);
              }
            }}
          >
            {displayLabel}
          </button>,
        );
      } else {
        nodes.push(
          <a
            key={key}
            className="md-link"
            href={url}
            title={url}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onOpenUrl?.(url);
            }}
          >
            {url}
          </a>,
        );
      }
      if (trailing) nodes.push(trailing);
    } else if (m[9]) {
      // Markdown **bold**
      nodes.push(
        <strong key={key}>
          {renderInline(full.slice(2, -2), users, onOpenUrl, key, depth + 1, customEmojis, fileLinks, onOpenFile)}
        </strong>,
      );
    } else if (m[10]) {
      // Slack *bold*
      nodes.push(
        <strong key={key}>
          {renderInline(full.slice(1, -1), users, onOpenUrl, key, depth + 1, customEmojis, fileLinks, onOpenFile)}
        </strong>,
      );
    } else if (m[11]) {
      // Italic _text_
      nodes.push(
        <em key={key}>
          {renderInline(full.slice(1, -1), users, onOpenUrl, key, depth + 1, customEmojis, fileLinks, onOpenFile)}
        </em>,
      );
    } else if (m[12]) {
      // Markdown ~~strike~~
      nodes.push(
        <del key={key}>
          {renderInline(full.slice(2, -2), users, onOpenUrl, key, depth + 1, customEmojis, fileLinks, onOpenFile)}
        </del>,
      );
    } else if (m[13]) {
      // Slack ~strike~
      nodes.push(
        <del key={key}>
          {renderInline(full.slice(1, -1), users, onOpenUrl, key, depth + 1, customEmojis, fileLinks, onOpenFile)}
        </del>,
      );
    } else if (m[14]) {
      // Slack :emoji: (workspace custom image, custom alias, or standard Unicode)
      const resolved = resolveEmojiToken(full, customEmojis);
      if (resolved?.kind === "image") {
        nodes.push(
          <img
            className="md-custom-emoji"
            src={resolved.src}
            alt={full}
            title={full}
            key={key}
          />,
        );
      } else if (resolved?.kind === "unicode") {
        nodes.push(
          <span className="md-emoji" title={full} key={key}>
            {resolved.glyph}
          </span>,
        );
      } else {
        nodes.push(full);
      }
    }

    lastIndex = re.lastIndex;
  }

  if (lastIndex < text.length) {
    nodes.push(
      ...renderPlainWithFileRefs(
        text.slice(lastIndex),
        fileLinks,
        onOpenFile,
        onOpenUrl,
        `${keyPrefix}-tail`,
      ),
    );
  }
  return nodes;
}

/**
 * Renders inline Slack `mrkdwn` (mentions, channel refs, links, formatting, standard & custom
 * emojis, and HTML entities) while preserving explicit `\n` line breaks — ideal for channel
 * topics and header subtitles.
 */
export function SlackInlineText({
  text,
  users,
  customEmojis,
  fileLinks,
  onOpenUrl,
  onOpenFile,
}: MarkdownProps) {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  return (
    <>
      {lines.map((line, i) => (
        <span key={i}>
          {i > 0 && <br />}
          {renderInline(line, users, onOpenUrl, `inl-${i}`, 0, customEmojis, fileLinks, onOpenFile)}
        </span>
      ))}
    </>
  );
}

export function SlackMarkdown({
  text,
  users,
  customEmojis,
  fileLinks,
  onOpenUrl,
  onOpenFile,
}: MarkdownProps) {
  const blocks = parseMarkdownBlocks(text);

  return (
    <div className="md-root">
      {blocks.map((block, idx) => {
        const key = `b-${idx}`;
        switch (block.kind) {
          case "code":
            return (
              <div className="code-block" key={key}>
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
            );
          case "heading": {
            const content = renderInline(
              block.text,
              users,
              onOpenUrl,
              key,
              0,
              customEmojis,
              fileLinks,
              onOpenFile,
            );
            if (block.level === 1) return <h1 className="md-h1" key={key}>{content}</h1>;
            if (block.level === 2) return <h2 className="md-h2" key={key}>{content}</h2>;
            if (block.level === 3) return <h3 className="md-h3" key={key}>{content}</h3>;
            return <h4 className="md-h4" key={key}>{content}</h4>;
          }
          case "hr":
            return <hr className="md-hr" key={key} />;
          case "quote":
            return (
              <blockquote className="md-quote" key={key}>
                {block.lines.map((line, li) => (
                  <div key={li}>
                    {renderInline(
                      line,
                      users,
                      onOpenUrl,
                      `${key}-q-${li}`,
                      0,
                      customEmojis,
                      fileLinks,
                      onOpenFile,
                    )}
                  </div>
                ))}
              </blockquote>
            );
          case "ul":
            return (
              <ul className="md-list md-ul" key={key}>
                {block.items.map((item, ii) => (
                  <li key={ii} className={item.checked !== undefined ? "md-task-item" : undefined}>
                    {item.checked !== undefined && (
                      <input type="checkbox" checked={item.checked} readOnly tabIndex={-1} />
                    )}
                    <span>
                      {renderInline(
                        item.text,
                        users,
                        onOpenUrl,
                        `${key}-ul-${ii}`,
                        0,
                        customEmojis,
                        fileLinks,
                        onOpenFile,
                      )}
                    </span>
                  </li>
                ))}
              </ul>
            );
          case "ol":
            return (
              <ol className="md-list md-ol" key={key}>
                {block.items.map((item, ii) => (
                  <li key={ii}>
                    {renderInline(
                      item,
                      users,
                      onOpenUrl,
                      `${key}-ol-${ii}`,
                      0,
                      customEmojis,
                      fileLinks,
                      onOpenFile,
                    )}
                  </li>
                ))}
              </ol>
            );
          case "table":
            return (
              <div className="md-table-wrap" key={key}>
                <table className="md-table">
                  <thead>
                    <tr>
                      {block.headers.map((h, hi) => (
                        <th key={hi}>
                          {renderInline(
                            h,
                            users,
                            onOpenUrl,
                            `${key}-th-${hi}`,
                            0,
                            customEmojis,
                            fileLinks,
                            onOpenFile,
                          )}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {block.rows.map((row, ri) => (
                      <tr key={ri}>
                        {block.headers.map((_, ci) => (
                          <td key={ci}>
                            {renderInline(
                              row[ci] ?? "",
                              users,
                              onOpenUrl,
                              `${key}-td-${ri}-${ci}`,
                              0,
                              customEmojis,
                              fileLinks,
                              onOpenFile,
                            )}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "paragraph":
            return (
              <p className="msg-prose" key={key}>
                {block.lines.map((line, li) => (
                  <span key={li}>
                    {li > 0 && <br />}
                    {renderInline(
                      line,
                      users,
                      onOpenUrl,
                      `${key}-p-${li}`,
                      0,
                      customEmojis,
                      fileLinks,
                      onOpenFile,
                    )}
                  </span>
                ))}
              </p>
            );
        }
      })}
    </div>
  );
}
