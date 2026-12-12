/**
 * Native-fidelity Slack Canvas HTML renderer.
 *
 * Parses sanitized Slack Canvas semantic HTML with the browser's inert `DOMParser`
 * and recursively emits 100% pure React elements (zero `dangerouslySetInnerHTML`),
 * faithfully preserving Slack Canvas layout tables, checklists, date pills, linked
 * Canvas chips, hyperlinks, custom workspace emojis, and inline images.
 */
import { Fragment, type ReactNode } from "react";
import { resolveEmojiToken, resolveSlackEmoji } from "../shared/emoji";
import { CanvasIcon } from "../shared/icons";
import type { LinkedFileRef } from "../shared/types";

export interface CanvasOutlineItem {
  level: 1 | 2 | 3 | 4;
  text: string;
  index: number;
}

export interface CanvasHtmlViewProps {
  html: string;
  currentFileId?: string;
  users: Record<string, string>;
  channels?: Record<string, string>;
  linkedFiles?: Record<string, LinkedFileRef>;
  inlineImages?: Record<string, string>;
  customEmojis?: Record<string, string>;
  workspaceHost?: string | null;
  onOpenUrl: (url: string) => void;
  onOpenFile: (fileId: string, url?: string) => void;
  onJumpToHeading?: (outlineIndex: number) => void;
}

const SLACK_FILE_URL_RE =
  /^https?:\/\/[^/]*slack\.com\/(?:docs\/[^/]+\/(F[A-Z0-9]{8,13})|canvas\/(F[A-Z0-9]{8,13})|files\/[^/]+\/(F[A-Z0-9]{8,13}))/i;

const RELATIVE_SLACK_FILE_RE =
  /^\/(?:docs\/[^/]+\/(F[A-Z0-9]{8,13})|canvas\/(F[A-Z0-9]{8,13})|files\/[^/]+\/(F[A-Z0-9]{8,13}))/i;

const BARE_FILE_ID_RE = /^F[A-Z0-9]{8,12}$/;

function extractFileIdFromHref(href: string): string | null {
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

function decodeHtmlEntities(text: string): string {
  return text
    .replaceAll("&amp;", "&")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&apos;", "'");
}

/** Renders a plain text string with decoded HTML entities, standard Unicode emojis, and custom workspace emoji images. */
export function EmojiText({
  text,
  customEmojis = {},
}: {
  text: string;
  customEmojis?: Record<string, string>;
}) {
  return <>{renderEmojiTokens(decodeHtmlEntities(text), customEmojis, "et")}</>;
}

function renderEmojiTokens(
  text: string,
  customEmojis: Record<string, string>,
  keyPrefix: string,
): ReactNode[] {
  const re = /:([a-z0-9_+-]+(?:::skin-tone-\d)?):/gi;
  const nodes: ReactNode[] = [];
  let last = 0;
  let idx = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) {
      nodes.push(text.slice(last, m.index));
    }
    const rawName = m[1]!.split("::")[0]!.toLowerCase();
    const resolved = resolveEmojiToken(m[0], customEmojis);
    if (resolved?.kind === "image") {
      nodes.push(
        <img
          key={`${keyPrefix}-ce-${idx++}`}
          className="canvas-custom-emoji"
          src={resolved.src}
          alt={`:${rawName}:`}
          title={`:${rawName}:`}
        />,
      );
    } else if (resolved?.kind === "unicode") {
      nodes.push(resolved.glyph);
    } else {
      nodes.push(m[0]);
    }
    last = m.index + m[0].length;
  }
  if (last < text.length) {
    nodes.push(text.slice(last));
  }
  return nodes;
}

/** Extracts heading outline items directly from sanitized Slack Canvas HTML in document order. */
export function extractHtmlOutline(html: string): CanvasOutlineItem[] {
  if (typeof DOMParser === "undefined") return [];
  const doc = new DOMParser().parseFromString(html, "text/html");
  const out: CanvasOutlineItem[] = [];
  let idx = 0;
  const walk = (node: Node) => {
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (tag === "h1" || tag === "h2" || tag === "h3" || tag === "h4") {
      const text = (el.textContent ?? "").replace(/\s+/g, " ").trim();
      if (text) {
        out.push({
          level: Number(tag[1]) as 1 | 2 | 3 | 4,
          text,
          index: idx++,
        });
      }
      return;
    }
    for (const child of Array.from(el.childNodes)) {
      walk(child);
    }
  };
  walk(doc.body);
  return out;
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
      if (cell.querySelector("h1, h2, h3, h4, ul, ol, p")) {
        hasRichBlockCell = true;
      }
    }
  }
  return hasRichBlockCell && twoColRows >= Math.ceil(rows.length * 0.6);
}

function isChecklistContainer(el: Element): boolean {
  const cls = (el.getAttribute("class") ?? "").toLowerCase();
  const style = el.getAttribute("data-section-style") ?? "";
  if (style === "7" || cls.includes("checklist") || cls.includes("task-list")) {
    return true;
  }
  // Also detect if direct <li> children carry Quip checklist attributes or checkbox inputs.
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

function detectLiChecked(liEl: Element): boolean | null {
  const dataChecked = liEl.getAttribute("data-checked");
  if (dataChecked === "true") return true;
  if (dataChecked === "false") return false;
  const cls = (liEl.getAttribute("class") ?? "").toLowerCase();
  if (cls.includes("unchecked")) return false;
  if (cls.includes("checked")) return true;
  const checkbox = liEl.querySelector('input[type="checkbox"]');
  if (checkbox) {
    return checkbox.hasAttribute("checked");
  }
  return null;
}

function looksLikeDateText(text: string): boolean {
  const t = text.trim();
  if (t.length < 4 || t.length > 40) return false;
  return /^(?:(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]*,?\s+)?(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*\s+\d{1,2}(?:st|nd|rd|th)?(?:,?\s+\d{4})?$/i.test(
    t,
  );
}

export function CanvasHtmlView({
  html,
  currentFileId,
  users,
  channels = {},
  linkedFiles = {},
  inlineImages = {},
  customEmojis = {},
  workspaceHost = null,
  onOpenUrl,
  onOpenFile,
  onJumpToHeading,
}: CanvasHtmlViewProps) {
  if (typeof DOMParser === "undefined") {
    return null;
  }
  const doc = new DOMParser().parseFromString(html, "text/html");

  // Pre-collect top-level document section headings (outside `<table>` and `.flexbox`) so
  // intra-Canvas Table-of-Contents self-links (`<control><a>{currentFileId}</a></control>`,
  // whose `#section_id` Slack strips in `url_private_download`) resolve to clickable section chips!
  const topLevelSections: { outlineIndex: number; text: string }[] = [];
  {
    let scanOutlineIdx = 0;
    const scanHeadings = (node: Node, insideTable: boolean, insideFlexbox: boolean) => {
      if (node.nodeType !== Node.ELEMENT_NODE) return;
      const el = node as Element;
      const tag = el.tagName.toLowerCase();
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      if (tag === "h1" || tag === "h2" || tag === "h3" || tag === "h4") {
        const text = (el.textContent ?? "").replace(/\s+/g, " ").trim();
        if (text) {
          const curIdx = scanOutlineIdx++;
          const isTocHeading = /^table of contents:?$/i.test(text);
          if (curIdx > 0 && !insideTable && !insideFlexbox && !isTocHeading) {
            topLevelSections.push({ outlineIndex: curIdx, text });
          }
        }
        return;
      }
      const nextTable = insideTable || tag === "table";
      const nextFlex = insideFlexbox || cls.includes("flexbox");
      for (const child of Array.from(el.childNodes)) {
        scanHeadings(child, nextTable, nextFlex);
      }
    };
    scanHeadings(doc.body, false, false);
  }
  let selfLinkCursor = 0;
  let outlineIdx = 0;

  const renderSectionJumpChip = (outlineIndex: number, title: string, key: string) => (
    <button
      key={key}
      type="button"
      className="canvas-file-chip canvas-section-chip"
      title={`Jump to ${decodeHtmlEntities(title)}`}
      onClick={() => onJumpToHeading?.(outlineIndex)}
    >
      <CanvasIcon size={13} />
      <span className="canvas-file-chip-label">
        <EmojiText text={title} customEmojis={customEmojis} />
      </span>
    </button>
  );

  const renderSelfOrFileChip = (fileId: string, fallbackUrl: string | undefined, key: string) => {
    if (currentFileId && fileId === currentFileId && !fallbackUrl) {
      const target = topLevelSections[selfLinkCursor++];
      if (target) {
        return renderSectionJumpChip(target.outlineIndex, target.text, key);
      }
    }
    return renderFileChip(fileId, fallbackUrl, key);
  };

  const renderFileChip = (fileId: string, fallbackUrl: string | undefined, key: string) => {
    const ref = linkedFiles[fileId];
    const label = ref?.title || fileId;
    const url = ref?.permalink || fallbackUrl;
    return (
      <button
        key={key}
        type="button"
        className="canvas-file-chip"
        title={`Open ${label} in OpenIDEA tab`}
        onClick={() => onOpenFile(fileId, url)}
      >
        <CanvasIcon size={13} />
        <span className="canvas-file-chip-label">
          <EmojiText text={label} customEmojis={customEmojis} />
        </span>
      </button>
    );
  };

  const renderRichTextString = (text: string, keyPrefix: string): ReactNode[] => {
    // Match bare URLs, Slack `<@U...>` / bare `@U...`, `<#C...|name>` / bare `#C...`, bare Slack file IDs, and `:emoji:`.
    const tokenRe =
      /(https?:\/\/[^\s<)]+)|(<@[A-Z0-9_]+(?:\|[^>]+)?>)|(<#[A-Z0-9_]+\|[^>]+>)|(@U[A-Z0-9]{8,12}\b)|(#[CG][A-Z0-9]{8,12}\b)|\b(F[A-Z0-9]{8,12})\b|(:[a-z0-9_+-]+(?:::skin-tone-\d)?:)/gi;
    const nodes: ReactNode[] = [];
    let last = 0;
    let idx = 0;
    let m: RegExpExecArray | null;

    while ((m = tokenRe.exec(text)) !== null) {
      if (m.index > last) {
        nodes.push(text.slice(last, m.index));
      }
      const key = `${keyPrefix}-t-${idx++}`;
      const full = m[0];

      if (m[1]) {
        const cleanUrl = full.replace(/[.,!?;:]+$/, "");
        const trailing = full.slice(cleanUrl.length);
        const fileId = extractFileIdFromHref(cleanUrl);
        if (fileId && linkedFiles[fileId]) {
          nodes.push(renderFileChip(fileId, cleanUrl, key));
        } else {
          nodes.push(
            <a
              key={key}
              className="canvas-link"
              href={cleanUrl}
              title={cleanUrl}
              onClick={(e) => {
                e.preventDefault();
                if (fileId) onOpenFile(fileId, cleanUrl);
                else onOpenUrl(cleanUrl);
              }}
            >
              {cleanUrl}
            </a>,
          );
        }
        if (trailing) nodes.push(trailing);
      } else if (m[2]) {
        const inner = full.slice(2, -1);
        const [uid, explicit] = inner.split("|");
        const label = explicit || (uid ? users[uid] : undefined) || uid || "user";
        nodes.push(
          <span key={key} className="md-mention">
            @{label}
          </span>,
        );
      } else if (m[3]) {
        const [cid, name] = full.slice(2, -1).split("|");
        const label = name || (cid ? channels[cid] : undefined) || cid || "channel";
        nodes.push(
          <span key={key} className="md-channel-mention">
            #{label.replace(/^#/, "")}
          </span>,
        );
      } else if (m[4]) {
        const uid = m[4].slice(1);
        const label = users[uid] || uid;
        nodes.push(
          <span key={key} className="md-mention">
            @{label}
          </span>,
        );
      } else if (m[5]) {
        const cid = m[5].slice(1);
        const label = channels[cid] || cid;
        nodes.push(
          <span key={key} className="md-channel-mention">
            #{label.replace(/^#/, "")}
          </span>,
        );
      } else if (m[6]) {
        const fid = m[6];
        if (currentFileId && fid === currentFileId) {
          nodes.push(renderSelfOrFileChip(fid, undefined, key));
        } else if (linkedFiles[fid]) {
          nodes.push(renderFileChip(fid, linkedFiles[fid]!.permalink ?? undefined, key));
        } else {
          nodes.push(fid);
        }
      } else if (m[7]) {
        const rawName = full.slice(1, -1).split("::")[0]!.toLowerCase();
        const resolved = resolveEmojiToken(full, customEmojis);
        if (resolved?.kind === "image") {
          nodes.push(
            <img
              key={key}
              className="canvas-custom-emoji"
              src={resolved.src}
              alt={`:${rawName}:`}
              title={`:${rawName}:`}
            />,
          );
        } else if (resolved?.kind === "unicode") {
          nodes.push(resolved.glyph);
        } else {
          nodes.push(full);
        }
      }
      last = m.index + full.length;
    }

    if (last < text.length) {
      nodes.push(text.slice(last));
    }
    return nodes;
  };

  const extractEmojiAltFromElement = (node: Node): string | null => {
    if (node.nodeType !== Node.ELEMENT_NODE) return null;
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (tag === "img") {
      const alt = (el.getAttribute("alt") ?? "").trim().replace(/^:+|:+$/g, "");
      if (alt && /^[a-z0-9_+-]+$/i.test(alt)) return `:${alt.toLowerCase()}:`;
      const src = el.getAttribute("src") ?? "";
      const m = /emoji\.slack-edge\.com\/[^/]+\/([^/]+)\//i.exec(src);
      if (m) return `:${m[1]!.toLowerCase()}:`;
    }
    if (tag === "span" || tag === "control") {
      const img = el.querySelector("img");
      if (img) return extractEmojiAltFromElement(img);
      const raw = (el.textContent ?? "").trim();
      if (/^:[a-z0-9_+-]+:$/i.test(raw)) return raw.toLowerCase();
    }
    return null;
  };

  const renderChildren = (
    parent: Node,
    keyPrefix: string,
    inChecklist = false,
    stripWhitespaceText = false,
  ): ReactNode[] => {
    const out: ReactNode[] = [];
    let childIdx = 0;
    let lastEmojiToken: string | null = null;
    const children = Array.from(parent.childNodes);
    for (let idx = 0; idx < children.length; idx++) {
      const child = children[idx]!;
      if (stripWhitespaceText && child.nodeType === Node.TEXT_NODE && !(child.textContent ?? "").trim()) {
        continue;
      }
      // Deduplicate `[emoji element]` immediately followed by `:shortcode:` text node.
      if (child.nodeType === Node.TEXT_NODE && lastEmojiToken) {
        const text = child.textContent ?? "";
        const trimmedStart = text.trimStart();
        if (trimmedStart.toLowerCase().startsWith(lastEmojiToken)) {
          const remainder = trimmedStart.slice(lastEmojiToken.length);
          lastEmojiToken = null;
          if (remainder) {
            out.push(
              <Fragment key={`${keyPrefix}-${childIdx++}`}>
                {renderRichTextString(remainder, `${keyPrefix}-rem-${childIdx}`)}
              </Fragment>,
            );
          }
          continue;
        }
      }
      // Deduplicate `:shortcode:` text node immediately followed by `[emoji element]` for the same shortcode.
      const curEmoji = extractEmojiAltFromElement(child);
      if (curEmoji && lastEmojiToken === curEmoji) {
        lastEmojiToken = null;
        continue;
      }
      const rendered = renderNode(child, `${keyPrefix}-${childIdx++}`, inChecklist);
      if (rendered !== null && rendered !== undefined && rendered !== false) {
        out.push(rendered);
        if (curEmoji) {
          lastEmojiToken = curEmoji;
        } else if (child.nodeType === Node.TEXT_NODE) {
          const tail = (child.textContent ?? "").trimEnd();
          const m = /(:[a-z0-9_+-]+:)$/i.exec(tail);
          lastEmojiToken = m ? m[1]!.toLowerCase() : null;
        } else {
          lastEmojiToken = null;
        }
      }
    }
    return out;
  };

  const renderNode = (node: Node, key: string, inChecklist = false): ReactNode => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.textContent ?? "";
      if (!text) return null;
      return <Fragment key={key}>{renderRichTextString(text, key)}</Fragment>;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) {
      return null;
    }

    const el = node as Element;
    const tag = el.tagName.toLowerCase();

    // Never render active/unsafe tags.
    if (
      tag === "script" ||
      tag === "style" ||
      tag === "iframe" ||
      tag === "head" ||
      tag === "meta" ||
      tag === "link" ||
      tag === "noscript" ||
      tag === "form"
    ) {
      return null;
    }

    // Headings (assigned sequential data-outline-idx matching extractHtmlOutline)
    if (tag === "h1" || tag === "h2" || tag === "h3" || tag === "h4") {
      const text = (el.textContent ?? "").replace(/\s+/g, " ").trim();
      const idx = text ? outlineIdx++ : undefined;
      const children = renderChildren(el, key);
      if (tag === "h1") return <h1 key={key} data-outline-idx={idx}>{children}</h1>;
      if (tag === "h2") return <h2 key={key} data-outline-idx={idx}>{children}</h2>;
      if (tag === "h3") return <h3 key={key} data-outline-idx={idx}>{children}</h3>;
      return <h4 key={key} data-outline-idx={idx}>{children}</h4>;
    }
    if (tag === "h5" || tag === "h6") {
      return <h4 key={key}>{renderChildren(el, key)}</h4>;
    }

    if (tag === "hr") {
      return <hr key={key} />;
    }
    if (tag === "br") {
      return <br key={key} />;
    }

    if (tag === "p") {
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      if (cls.includes("prettyprint")) {
        return (
          <pre key={key} className="canvas-pre">
            <code>{el.textContent ?? ""}</code>
          </pre>
        );
      }
      const rawText = (el.textContent ?? "").trim();
      if (!rawText && !el.querySelector("img, a, lnk, control, object")) {
        return null;
      }
      // If a paragraph holds ONLY a bare linked/self Canvas ID (`F09QHHRL2M8`), render it cleanly as a chip!
      if (BARE_FILE_ID_RE.test(rawText) && (linkedFiles[rawText] || (currentFileId && rawText === currentFileId))) {
        return (
          <div key={key} className="canvas-chip-line">
            {renderSelfOrFileChip(rawText, linkedFiles[rawText]?.permalink ?? undefined, `${key}-chip`)}
          </div>
        );
      }
      return <p key={key}>{renderChildren(el, key)}</p>;
    }

    if (tag === "blockquote") {
      return (
        <blockquote key={key} className="md-quote">
          {renderChildren(el, key)}
        </blockquote>
      );
    }

    if (tag === "pre") {
      return (
        <pre key={key} className="canvas-pre">
          <code>{el.textContent ?? ""}</code>
        </pre>
      );
    }

    if (tag === "code") {
      return (
        <code key={key} className="md-inline-code">
          {el.textContent ?? ""}
        </code>
      );
    }

    if (tag === "strong" || tag === "b") {
      return <strong key={key}>{renderChildren(el, key)}</strong>;
    }
    if (tag === "em" || tag === "i") {
      return <em key={key}>{renderChildren(el, key)}</em>;
    }
    if (tag === "u") {
      return <u key={key}>{renderChildren(el, key)}</u>;
    }
    if (tag === "del" || tag === "s" || tag === "strike") {
      return <del key={key}>{renderChildren(el, key)}</del>;
    }

    // Checkbox inputs inside checklist items are rendered by their parent <li>.
    if (tag === "input") {
      return null;
    }

    if (tag === "ul") {
      const checklist = inChecklist || isChecklistContainer(el);
      return (
        <ul key={key} className={checklist ? "canvas-checklist" : "canvas-ul"}>
          {renderChildren(el, key, checklist)}
        </ul>
      );
    }

    if (tag === "ol") {
      return (
        <ol key={key} className="canvas-ol">
          {renderChildren(el, key, false)}
        </ol>
      );
    }

    if (tag === "li") {
      const checkedState = detectLiChecked(el);
      if (inChecklist || checkedState !== null) {
        const isChecked = checkedState === true;
        return (
          <li key={key} className={`canvas-checklist-item ${isChecked ? "checked" : ""}`}>
            <span
              className={`canvas-checkbox ${isChecked ? "checked" : ""}`}
              aria-hidden="true"
            >
              {isChecked ? "✓" : ""}
            </span>
            <span className="canvas-checklist-body">{renderChildren(el, key, false)}</span>
          </li>
        );
      }
      return <li key={key}>{renderChildren(el, key, false)}</li>;
    }

    // Tables — faithfully renders Slack's 2-column layout tables AND standard data tables!
    if (tag === "table") {
      const layout = isLayoutSectionTable(el);
      return (
        <div key={key} className="canvas-table-wrap">
          <table className={`canvas-table ${layout ? "canvas-layout-table" : ""}`}>
            {renderChildren(el, key, false, true)}
          </table>
        </div>
      );
    }
    if (tag === "thead") return <thead key={key}>{renderChildren(el, key, false, true)}</thead>;
    if (tag === "tbody") return <tbody key={key}>{renderChildren(el, key, false, true)}</tbody>;
    if (tag === "tfoot") return <tfoot key={key}>{renderChildren(el, key, false, true)}</tfoot>;
    if (tag === "tr") return <tr key={key}>{renderChildren(el, key, false, true)}</tr>;
    if (tag === "th") {
      const colSpan = Number(el.getAttribute("colspan")) || undefined;
      const rowSpan = Number(el.getAttribute("rowspan")) || undefined;
      return (
        <th key={key} colSpan={colSpan} rowSpan={rowSpan}>
          {renderChildren(el, key)}
        </th>
      );
    }
    if (tag === "td") {
      const colSpan = Number(el.getAttribute("colspan")) || undefined;
      const rowSpan = Number(el.getAttribute("rowspan")) || undefined;
      return (
        <td key={key} colSpan={colSpan} rowSpan={rowSpan}>
          {renderChildren(el, key)}
        </td>
      );
    }

    // Links (`<a>` and Slack Quip's custom `<lnk href="...">`), Canvas chips, and channel/user links.
    if (tag === "a" || tag === "lnk") {
      const rawHref =
        el.getAttribute("href") ??
        el.getAttribute("data-href") ??
        el.getAttribute("data-url") ??
        "";
      const resolvedUrl = resolveHref(rawHref, workspaceHost);
      const rawText = (el.textContent ?? "").trim();
      const fileId =
        el.getAttribute("data-file-id") ||
        extractFileIdFromHref(rawHref) ||
        (resolvedUrl ? extractFileIdFromHref(resolvedUrl) : null) ||
        (BARE_FILE_ID_RE.test(rawText) && (linkedFiles[rawText] || (currentFileId && rawText === currentFileId))
          ? rawText
          : null);

      if (fileId && !resolvedUrl && currentFileId && fileId === currentFileId) {
        return renderSelfOrFileChip(fileId, undefined, key);
      }
      if (fileId && (linkedFiles[fileId] || SLACK_FILE_URL_RE.test(resolvedUrl ?? "") || RELATIVE_SLACK_FILE_RE.test(rawHref))) {
        const chipLabel =
          linkedFiles[fileId]?.title || (rawText && rawText !== fileId ? rawText : fileId);
        return (
          <button
            key={key}
            type="button"
            className="canvas-file-chip"
            title={`Open ${chipLabel} in OpenIDEA tab`}
            onClick={() => onOpenFile(fileId, resolvedUrl ?? linkedFiles[fileId]?.permalink ?? undefined)}
          >
            <CanvasIcon size={13} />
            <span className="canvas-file-chip-label">
              <EmojiText text={chipLabel} customEmojis={customEmojis} />
            </span>
          </button>
        );
      }

      if (resolvedUrl) {
        // Channel link (`https://.../archives/C...` or text `#channel`)
        const isChannelLink =
          /\/archives\/C[A-Z0-9]+$/i.test(resolvedUrl) || rawText.startsWith("#");
        return (
          <a
            key={key}
            className={isChannelLink ? "md-channel-mention canvas-channel-link" : "canvas-link"}
            href={resolvedUrl}
            title={resolvedUrl}
            onClick={(e) => {
              e.preventDefault();
              if (fileId) onOpenFile(fileId, resolvedUrl);
              else onOpenUrl(resolvedUrl);
            }}
          >
            {renderChildren(el, key)}
          </a>
        );
      }
      return <span key={key}>{renderChildren(el, key)}</span>;
    }

    // Images — distinguish Slack inline emoji `<img>` (`data-is-slack`, `emoji-assets`, `emoji.slack-edge.com`)
    // from real block content images; only render hydrated CSP-safe `data:` URLs (never external URLs).
    if (tag === "img") {
      const src = el.getAttribute("src") ?? "";
      const rawAlt = (el.getAttribute("alt") ?? "").trim();
      const altName = rawAlt.replace(/^:+|:+$/g, "").toLowerCase();
      const isSlackEmojiTag =
        el.hasAttribute("data-is-slack") ||
        (el.getAttribute("class") ?? "").toLowerCase().includes("emoji") ||
        src.includes("production-standard-emoji-assets") ||
        src.includes("emoji.slack-edge.com");

      // Prefer native Unicode glyph for standard Slack emojis (crisp at every font zoom, inline).
      const customImageUrl =
        altName && customEmojis[altName]?.startsWith("data:image/")
          ? customEmojis[altName]
          : undefined;
      if (isSlackEmojiTag && altName) {
        const resolved = resolveEmojiToken(altName, customEmojis);
        if (resolved?.kind === "unicode") {
          return <span key={key} className="canvas-unicode-emoji">{resolved.glyph}</span>;
        }
      }

      const dataUrl =
        (src.startsWith("data:image/") ? src : inlineImages[src]) ??
        customImageUrl;
      if (!dataUrl) {
        if (altName && /^[a-z0-9_+-]+$/i.test(altName)) {
          return <span key={key}>{renderEmojiTokens(`:${altName}:`, customEmojis, key)}</span>;
        }
        return null;
      }
      const isEmoji = isSlackEmojiTag || Boolean(customImageUrl);
      return (
        <img
          key={key}
          className={isEmoji ? "canvas-custom-emoji" : "canvas-inline-img"}
          src={dataUrl}
          alt={rawAlt || (altName ? `:${altName}:` : "")}
        />
      );
    }

    // Slack/Quip controls (`<time>`, `<control>`, `<object>`): emojis, section links, dates, mentions.
    if (tag === "time" || tag === "control" || tag === "object") {
      const rawText = (el.textContent ?? "").trim();
      const emojiImg = el.querySelector("img[data-is-slack], img.emoji");
      if (emojiImg && (!rawText || /^:[a-z0-9_+-]+:$/i.test(rawText))) {
        return renderNode(emojiImg, `${key}-emoji`, false);
      }
      const fileId =
        el.getAttribute("data-file-id") ||
        (BARE_FILE_ID_RE.test(rawText) && (linkedFiles[rawText] || (currentFileId && rawText === currentFileId))
          ? rawText
          : null);
      if (fileId) {
        return renderSelfOrFileChip(fileId, linkedFiles[fileId]?.permalink ?? undefined, key);
      }
      const controlHref = resolveHref(
        el.getAttribute("href") ?? el.getAttribute("data-href") ?? el.getAttribute("data-url"),
        workspaceHost,
      );
      if (controlHref) {
        const fid = extractFileIdFromHref(controlHref);
        return (
          <a
            key={key}
            className="canvas-link"
            href={controlHref}
            title={controlHref}
            onClick={(e) => {
              e.preventDefault();
              if (fid) onOpenFile(fid, controlHref);
              else onOpenUrl(controlHref);
            }}
          >
            {renderChildren(el, key)}
          </a>
        );
      }
      if (tag === "time" || looksLikeDateText(rawText)) {
        return (
          <span key={key} className="canvas-date-pill">
            <span aria-hidden="true">📅</span>
            <span>{rawText}</span>
          </span>
        );
      }
      return <span key={key}>{renderChildren(el, key)}</span>;
    }

    // Semantic wrapper divs (Quip uses `class="flexbox"`/`flexbox-column` and `data-section-style`).
    if (tag === "div" || tag === "section" || tag === "article" || tag === "main" || tag === "header") {
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      const sectionStyle = el.getAttribute("data-section-style") ?? "";
      if (cls.split(/\s+/).includes("flexbox")) {
        return (
          <div key={key} className="canvas-flexbox">
            {renderChildren(el, key, inChecklist)}
          </div>
        );
      }
      if (cls.split(/\s+/).includes("flexbox-column")) {
        return (
          <div key={key} className="canvas-flexbox-column">
            {renderChildren(el, key, inChecklist)}
          </div>
        );
      }
      if (sectionStyle === "7") {
        // Quip checklist wrapper div — mark descendants as checklist if not already inside <ul>.
        const hasUl = !!el.querySelector(":scope > ul");
        if (hasUl) {
          return (
            <div key={key} className="canvas-checklist-section">
              {renderChildren(el, key, true)}
            </div>
          );
        }
      }
      if (sectionStyle === "4") {
        return (
          <pre key={key} className="canvas-pre">
            <code>{el.textContent ?? ""}</code>
          </pre>
        );
      }
      if (sectionStyle === "16") {
        return (
          <blockquote key={key} className="md-quote">
            {renderChildren(el, key)}
          </blockquote>
        );
      }
      const children = renderChildren(el, key, inChecklist);
      if (children.length === 0) return null;
      const parentCls = (el.parentElement?.getAttribute("class") ?? "").toLowerCase();
      const parentTag = el.parentElement?.tagName.toLowerCase() ?? "";
      const firstChildTag = el.firstElementChild?.tagName.toLowerCase() ?? "";
      const isCalloutBox =
        tag === "div" &&
        !cls.trim() &&
        !sectionStyle &&
        (parentCls.includes("quip-canvas-content") || parentTag === "body") &&
        firstChildTag !== "" &&
        !["h1", "h2", "h3", "h4"].includes(firstChildTag);
      return (
        <div key={key} className={isCalloutBox ? "canvas-callout" : undefined}>
          {children}
        </div>
      );
    }

    // Inline span — check for date spans or channel/user mention classes.
    if (tag === "span") {
      const cls = (el.getAttribute("class") ?? "").toLowerCase();
      const rawText = (el.textContent ?? "").trim();
      if ((cls.includes("date") || cls.includes("calendar")) && rawText) {
        return (
          <span key={key} className="canvas-date-pill">
            <span aria-hidden="true">📅</span>
            <span>{rawText}</span>
          </span>
        );
      }
      if (cls.includes("emoji")) {
        const img = el.querySelector("img");
        if (img && (!rawText || /^:[a-z0-9_+-]+:$/i.test(rawText))) {
          return renderNode(img, `${key}-img`, false);
        }
        if (rawText) {
          return <span key={key}>{renderEmojiTokens(rawText, customEmojis, key)}</span>;
        }
      }
      return <span key={key}>{renderChildren(el, key, inChecklist)}</span>;
    }

    // Fallback for any benign inline wrapper tag: render its children safely.
    return <span key={key}>{renderChildren(el, key, inChecklist)}</span>;
  };

  return <div className="canvas-html-body">{renderChildren(doc.body, "c")}</div>;
}
