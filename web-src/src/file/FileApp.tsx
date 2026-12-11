import { useEffect, useMemo, useRef, useState } from "react";
import {
  CanvasIcon,
  CheckIcon,
  CodeIcon,
  CopyTextIcon,
  ExternalLinkIcon,
  FileDocIcon,
  ImageFileIcon,
  LinkIcon,
  LockIcon,
  PencilIcon,
  RefreshIcon,
  SparkIcon,
  StarFilledIcon,
  StarIcon,
} from "../shared/icons";
import { SlackMarkdown } from "../shared/markdown";
import type { FileTabSnapshot, SlackFile } from "../shared/types";
import { CanvasHtmlView, EmojiText, extractHtmlOutline } from "./CanvasHtmlView";

function send(msg: Record<string, unknown>) {
  window.openidea?.postMessage(JSON.stringify(msg));
}

function formatByteSize(bytes: number): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${bytes} B`;
}

function formatEditedAgo(epochSec: number): string {
  if (!epochSec || epochSec <= 0) return "";
  const nowSec = Math.floor(Date.now() / 1000);
  const diff = Math.max(0, nowSec - epochSec);
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  const days = Math.floor(diff / 86400);
  if (days === 1) return "yesterday";
  if (days < 30) return `${days}d ago`;
  const d = new Date(epochSec * 1000);
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

interface OutlineHeading {
  level: 1 | 2 | 3 | 4;
  text: string;
  index: number;
}

function extractMarkdownOutline(markdown: string): OutlineHeading[] {
  const out: OutlineHeading[] = [];
  let inCode = false;
  let headingIdx = 0;
  for (const raw of markdown.split("\n")) {
    const line = raw.trim();
    if (line.startsWith("```")) {
      inCode = !inCode;
      continue;
    }
    if (inCode) continue;
    const m = /^(#{1,4})\s+(.+)$/.exec(line);
    if (m) {
      out.push({
        level: m[1]!.length as 1 | 2 | 3 | 4,
        text: m[2]!.trim().replace(/[*_`~]/g, ""),
        index: headingIdx++,
      });
    }
  }
  return out;
}

function FileGlyph({ file, size = 15 }: { file: SlackFile; size?: number }) {
  if (file.isCanvas || file.kind === "canvas") return <CanvasIcon size={size} />;
  if (file.kind === "image") return <ImageFileIcon size={size} />;
  if (file.kind === "code") return <CodeIcon size={size} />;
  return <FileDocIcon size={size} />;
}

export interface FileAppProps {
  initialSnapshot?: FileTabSnapshot | null;
}

export function FileApp({ initialSnapshot = null }: FileAppProps) {
  const [snapshot, setSnapshot] = useState<FileTabSnapshot | null>(initialSnapshot);
  const [editing, setEditing] = useState(false);
  const [draftMd, setDraftMd] = useState("");
  const [saving, setSaving] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const docBodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as {
          type?: string;
          snapshot?: FileTabSnapshot;
          message?: string;
        };
        if (msg.type === "state" && msg.snapshot) {
          setSnapshot(msg.snapshot);
          setErrorMsg(msg.snapshot.lastError ?? null);
        } else if (msg.type === "saved") {
          setSaving(false);
          setEditing(false);
          setToast("Saved to Slack Canvas");
          window.setTimeout(() => setToast(null), 2200);
        } else if (msg.type === "error" && msg.message) {
          setSaving(false);
          setErrorMsg(msg.message);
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

  const outline = useMemo(() => {
    if (snapshot?.contentHtml) return extractHtmlOutline(snapshot.contentHtml);
    if (snapshot?.contentMarkdown) return extractMarkdownOutline(snapshot.contentMarkdown);
    return [];
  }, [snapshot?.contentHtml, snapshot?.contentMarkdown]);

  const jumpToHeading = (headingIndex: number) => {
    const root = docBodyRef.current;
    if (!root) return;
    const byAttr = root.querySelector(`[data-outline-idx="${headingIndex}"]`);
    const target = byAttr ?? root.querySelectorAll("h1, h2, h3, h4")[headingIndex];
    target?.scrollIntoView?.({ behavior: "smooth", block: "start" });
  };

  if (!snapshot) {
    return (
      <div className="file-tab">
        <div className="empty-state">Loading Slack Canvas / File…</div>
      </div>
    );
  }

  const { file } = snapshot;
  const edited = formatEditedAgo(file.updated || file.created);
  const sizeLabel = formatByteSize(file.size);
  const badgeClass = `file-type-badge kind-${file.kind}`;

  const copyWithFeedback = (text: string, label: string) => {
    send({ op: "copyText", text });
    setToast(label);
    window.setTimeout(() => setToast(null), 1800);
  };

  const handleStartEdit = () => {
    setDraftMd(snapshot.contentMarkdown ?? `# ${file.title}\n\n`);
    setEditing(true);
    setErrorMsg(null);
  };

  const handleSaveCanvas = () => {
    if (!draftMd.trim()) return;
    setSaving(true);
    setErrorMsg(null);
    send({ op: "saveCanvas", markdown: draftMd });
  };

  return (
    <div className="file-tab">
      <header className="file-header">
        <div className="file-header-main">
          <button
            type="button"
            className={`icon-btn ${file.isStarred ? "active" : ""}`}
            aria-label={file.isStarred ? "Unstar file" : "Star file"}
            title={file.isStarred ? "Remove star" : "Star file"}
            onClick={() => send({ op: "toggleStar" })}
          >
            {file.isStarred ? <StarFilledIcon size={14} /> : <StarIcon size={14} />}
          </button>
          <span className={badgeClass} aria-hidden="true">
            <FileGlyph file={file} size={13} />
          </span>
          <div className="file-header-titles">
            <div className="file-header-title-row">
              <span className="file-header-title">
                <EmojiText text={file.title} customEmojis={snapshot.customEmojis} />
              </span>
              {snapshot.demoMode && <span className="pill warning">Demo</span>}
            </div>
            <div className="file-header-meta">
              <span>{file.prettyType}</span>
              {file.authorName && <span>· {file.authorName}</span>}
              {edited && <span>· Edited {edited}</span>}
              {file.readTimeMin ? <span>· {file.readTimeMin} min read</span> : null}
              {!file.isCanvas && sizeLabel && <span>· {sizeLabel}</span>}
            </div>
          </div>
        </div>

        <div className="file-header-actions">
          {toast && (
            <span className="msg-copied-pill" role="status">
              <CheckIcon size={11} />
              <span>{toast}</span>
            </span>
          )}
          {snapshot.canEdit && !editing && (
            <button type="button" className="btn" onClick={handleStartEdit}>
              <PencilIcon size={13} />
              <span>Edit Canvas</span>
            </button>
          )}
          <button
            type="button"
            className="btn"
            title="Start a Coding Agent task preloaded with this Canvas / File"
            onClick={() => send({ op: "investigateInAgent" })}
          >
            <SparkIcon size={13} />
            <span>Open in Agent</span>
          </button>
          {file.permalink && (
            <button
              type="button"
              className="icon-btn"
              aria-label="Copy link"
              title="Copy Slack link"
              onClick={() => copyWithFeedback(file.permalink!, "Link copied")}
            >
              <LinkIcon size={14} />
            </button>
          )}
          {(snapshot.contentMarkdown || snapshot.contentCode) && (
            <button
              type="button"
              className="icon-btn"
              aria-label="Copy content"
              title="Copy content"
              onClick={() =>
                copyWithFeedback(
                  snapshot.contentMarkdown ?? snapshot.contentCode ?? "",
                  "Content copied",
                )
              }
            >
              <CopyTextIcon size={14} />
            </button>
          )}
          <button
            type="button"
            className="icon-btn"
            aria-label="Refresh file"
            title="Refresh"
            onClick={() => send({ op: "refresh" })}
          >
            <RefreshIcon size={14} />
          </button>
          {file.permalink && (
            <button
              type="button"
              className="icon-btn"
              aria-label="Open in Slack"
              title="Open in Slack"
              onClick={() => send({ op: "openExternal", url: file.permalink })}
            >
              <ExternalLinkIcon size={14} />
            </button>
          )}
        </div>
      </header>

      {errorMsg && (
        <div className="banner error" role="alert">
          <span>{errorMsg}</span>
        </div>
      )}

      {snapshot.missingScope && (
        <div className="banner info" role="status">
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <LockIcon size={13} />
            <span>
              Slack scope <code>{snapshot.missingScope}</code> is required to fetch full Canvas &amp; File content.
            </span>
          </span>
          <div style={{ display: "flex", gap: 6 }}>
            <button
              type="button"
              className="btn primary"
              onClick={() => send({ op: "authorizeFilesScopes" })}
            >
              Grant Files &amp; Canvases Access
            </button>
            {file.permalink && (
              <button
                type="button"
                className="btn"
                onClick={() => send({ op: "openExternal", url: file.permalink })}
              >
                Open in Slack
              </button>
            )}
          </div>
        </div>
      )}

      <div className="file-tab-body">
        {snapshot.loading ? (
          <div className="empty-state">Loading {file.isCanvas ? "Canvas" : "file"} content…</div>
        ) : editing ? (
          <div className="canvas-editor-wrap">
            <textarea
              className="canvas-editor-textarea"
              aria-label="Edit Canvas Markdown"
              value={draftMd}
              onChange={(e) => setDraftMd(e.target.value)}
            />
            <div className="canvas-editor-footer">
              <span className="muted-hint">Markdown changes sync back via Slack Canvases API.</span>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  type="button"
                  className="btn"
                  disabled={saving}
                  onClick={() => setEditing(false)}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="btn primary"
                  disabled={saving || !draftMd.trim()}
                  onClick={handleSaveCanvas}
                >
                  {saving ? "Saving…" : "Save to Slack Canvas"}
                </button>
              </div>
            </div>
          </div>
        ) : snapshot.contentHtml || snapshot.contentMarkdown ? (
          <div className="canvas-layout">
            {outline.length > 1 && (
              <nav className="canvas-outline" aria-label="Document outline">
                <div className="canvas-outline-title">Outline</div>
                {outline.map((h) => (
                  <button
                    key={`${h.index}:${h.text}`}
                    type="button"
                    className={`canvas-outline-item level-${h.level}`}
                    title={h.text}
                    onClick={() => jumpToHeading(h.index)}
                  >
                    <EmojiText text={h.text} customEmojis={snapshot.customEmojis} />
                  </button>
                ))}
              </nav>
            )}
            <div className="canvas-main-col">
              {snapshot.coverImageDataUrl && (
                <div className="canvas-cover-wrap">
                  <img
                    className="canvas-cover-banner"
                    src={snapshot.coverImageDataUrl}
                    alt=""
                  />
                </div>
              )}
              <article className="canvas-doc" ref={docBodyRef}>
                {snapshot.contentHtml ? (
                  <CanvasHtmlView
                    html={snapshot.contentHtml}
                    users={snapshot.users}
                    channels={snapshot.channels}
                    linkedFiles={snapshot.linkedFiles}
                    inlineImages={snapshot.inlineImages}
                    customEmojis={snapshot.customEmojis}
                    workspaceHost={snapshot.workspaceHost}
                    onOpenUrl={(url) => send({ op: "openExternal", url })}
                    onOpenFile={(targetId, url) =>
                      send({ op: "openFile", fileId: targetId, url: url ?? null, split: false })
                    }
                  />
                ) : (
                  <SlackMarkdown
                    text={snapshot.contentMarkdown!}
                    users={snapshot.users}
                    onOpenUrl={(url) => send({ op: "openExternal", url })}
                  />
                )}
              </article>
            </div>
          </div>
        ) : snapshot.mediaDataUrl && file.kind === "image" ? (
          <div className="file-media-stage">
            <img
              className="file-media-img"
              src={snapshot.mediaDataUrl}
              alt={file.title}
            />
          </div>
        ) : snapshot.mediaDataUrl && file.kind === "pdf" ? (
          <div className="file-pdf-wrap">
            <iframe
              className="file-pdf-frame"
              title={file.title}
              src={snapshot.mediaDataUrl}
            />
          </div>
        ) : snapshot.contentCode ? (
          <div className="file-code-wrap">
            <pre className="file-code-pre">
              <code>{snapshot.contentCode}</code>
            </pre>
          </div>
        ) : (
          <div className="file-fallback-card">
            <div className={badgeClass}>
              <FileGlyph file={file} size={22} />
            </div>
            <h3>{file.title}</h3>
            <p className="muted-hint">
              {file.previewText ||
                `Preview is not available inline for ${file.prettyType} files (${sizeLabel || "external"}).`}
            </p>
            {file.permalink && (
              <button
                type="button"
                className="btn primary"
                onClick={() => send({ op: "openExternal", url: file.permalink })}
              >
                <ExternalLinkIcon size={13} />
                <span>Open in Slack</span>
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
