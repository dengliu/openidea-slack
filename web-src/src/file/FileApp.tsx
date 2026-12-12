import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import {
  CanvasIcon,
  CheckIcon,
  CloudDownloadIcon,
  CodeIcon,
  CopyTextIcon,
  ExternalLinkIcon,
  FileDocIcon,
  ImageFileIcon,
  LinkIcon,
  LockIcon,
  RefreshIcon,
  StarFilledIcon,
  StarIcon,
} from "../shared/icons";
import { SlackMarkdown } from "../shared/markdown";
import type { FileTabSnapshot, SlackFile } from "../shared/types";
import { CanvasHtmlView, EmojiText, extractHtmlOutline } from "./CanvasHtmlView";
import { CanvasRichEditor, type RemoteMentionResults } from "./CanvasRichEditor";
import type { CanvasEditPlan, LiveOutlineItem } from "./canvasCodec";

const LazyPdfViewer = lazy(() => import("./PdfViewer"));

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

const DEFAULT_CANVAS_FONT_SIZE = 14;
const MIN_CANVAS_FONT_SIZE = 10;
const MAX_CANVAS_FONT_SIZE = 28;

function clampCanvasFontSize(px: number): number {
  return Math.max(MIN_CANVAS_FONT_SIZE, Math.min(MAX_CANVAS_FONT_SIZE, Math.round(px)));
}

export function FileApp({ initialSnapshot = null }: FileAppProps) {
  const [snapshot, setSnapshot] = useState<FileTabSnapshot | null>(initialSnapshot);
  const [canvasFontSize, setCanvasFontSize] = useState<number>(() =>
    clampCanvasFontSize(initialSnapshot?.canvasFontSize ?? DEFAULT_CANVAS_FONT_SIZE),
  );
  const [fontZoomBadgeVisible, setFontZoomBadgeVisible] = useState(false);
  const fontZoomTimerRef = useRef<number | null>(null);
  const tabVisibleRef = useRef(true);
  const [sourceEditing, setSourceEditing] = useState(false);
  const [draftMd, setDraftMd] = useState("");
  const [saving, setSaving] = useState(false);
  const [dirtyPlan, setDirtyPlan] = useState<CanvasEditPlan | null>(null);
  const [savedNonce, setSavedNonce] = useState(0);
  const [reloadNonce, setReloadNonce] = useState(0);
  const [liveOutline, setLiveOutline] = useState<LiveOutlineItem[] | null>(null);
  const [remoteMentionResults, setRemoteMentionResults] = useState<RemoteMentionResults | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [downloading, setDownloading] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [assembledMedia, setAssembledMedia] = useState<{
    transferId: string;
    dataUrl: string;
  } | null>(null);
  const [chunkProgress, setChunkProgress] = useState<{ received: number; total: number } | null>(
    null,
  );
  const pendingChunksRef = useRef<{
    transferId: string;
    mime: string;
    total: number;
    parts: Map<number, string>;
  } | null>(null);
  const assembledTransferIdRef = useRef<string | null>(null);
  const [activeOutlineIdx, setActiveOutlineIdx] = useState(0);
  const [outlineExpanded, setOutlineExpanded] = useState(false);
  const autoSaveTimerRef = useRef<number | null>(null);
  const savingRef = useRef(false);
  const dirtyPlanRef = useRef<CanvasEditPlan | null>(null);
  const queuedPlanRef = useRef<CanvasEditPlan | null>(null);
  const scrollBodyRef = useRef<HTMLDivElement>(null);
  const docBodyRef = useRef<HTMLDivElement>(null);
  const outlinePopoverRef = useRef<HTMLDivElement>(null);

  const dispatchSavePlan = useCallback((plan: CanvasEditPlan) => {
    if (!plan.markdown.trim() && plan.operations.length === 0) return;
    if (autoSaveTimerRef.current !== null) {
      window.clearTimeout(autoSaveTimerRef.current);
      autoSaveTimerRef.current = null;
    }
    dirtyPlanRef.current = null;
    if (savingRef.current) {
      queuedPlanRef.current = plan;
      return;
    }
    savingRef.current = true;
    setSaving(true);
    setDirtyPlan(null);
    setErrorMsg(null);
    send({
      op: "saveCanvas",
      markdown: plan.markdown,
      operations: plan.operations,
      ...(plan.title ? { title: plan.title } : {}),
    });
  }, []);

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as {
          type?: string;
          snapshot?: FileTabSnapshot;
          message?: string;
          kind?: "user" | "channel";
          query?: string;
          users?: import("../shared/types").UserView[];
          channels?: import("../shared/types").CanvasChannelOption[];
          transferId?: string;
          mime?: string;
          chunkIndex?: number;
          totalChunks?: number;
          data?: string;
          filename?: string;
          path?: string;
        };
        if (msg.type === "state" && msg.snapshot) {
          setSnapshot(msg.snapshot);
          setErrorMsg(msg.snapshot.lastError ?? null);
          if (msg.snapshot.mediaDataUrl) {
            assembledTransferIdRef.current = null;
            pendingChunksRef.current = null;
            setAssembledMedia(null);
            setChunkProgress(null);
          } else if (
            msg.snapshot.mediaChunked &&
            msg.snapshot.mediaTransferId &&
            msg.snapshot.mediaTransferId !== assembledTransferIdRef.current
          ) {
            setChunkProgress({ received: 0, total: 1 });
          }
          if (msg.snapshot.canvasFontSize !== undefined) {
            setCanvasFontSize(
              clampCanvasFontSize(msg.snapshot.canvasFontSize ?? DEFAULT_CANVAS_FONT_SIZE),
            );
          }
        } else if (
          msg.type === "mediaChunk" &&
          typeof msg.transferId === "string" &&
          typeof msg.chunkIndex === "number" &&
          typeof msg.totalChunks === "number" &&
          typeof msg.data === "string"
        ) {
          if (assembledTransferIdRef.current === msg.transferId) {
            return;
          }
          let cur = pendingChunksRef.current;
          if (!cur || cur.transferId !== msg.transferId) {
            cur = {
              transferId: msg.transferId,
              mime: msg.mime || "application/pdf",
              total: Math.max(1, msg.totalChunks),
              parts: new Map(),
            };
            pendingChunksRef.current = cur;
          }
          cur.parts.set(msg.chunkIndex, msg.data);
          setChunkProgress({ received: cur.parts.size, total: cur.total });
          if (cur.parts.size >= cur.total) {
            const ordered: string[] = [];
            for (let i = 0; i < cur.total; i++) {
              ordered.push(cur.parts.get(i) ?? "");
            }
            const fullDataUrl = `data:${cur.mime};base64,${ordered.join("")}`;
            assembledTransferIdRef.current = cur.transferId;
            pendingChunksRef.current = null;
            setAssembledMedia({ transferId: cur.transferId, dataUrl: fullDataUrl });
            setChunkProgress(null);
          }
        } else if (
          msg.type === "mentionSearchResults" &&
          (msg.kind === "user" || msg.kind === "channel") &&
          typeof msg.query === "string"
        ) {
          setRemoteMentionResults({
            kind: msg.kind,
            query: msg.query,
            users: msg.users ?? [],
            channels: msg.channels ?? [],
          });
        } else if (msg.type === "saved") {
          savingRef.current = false;
          setSaving(false);
          setSourceEditing(false);
          setSavedNonce((n) => n + 1);
          const nextQueued = queuedPlanRef.current;
          if (nextQueued) {
            queuedPlanRef.current = null;
            dispatchSavePlan(nextQueued);
          } else {
            setToast("Saved");
            window.setTimeout(() => setToast(null), 1800);
          }
        } else if (msg.type === "downloaded") {
          setDownloading(false);
          setToast(msg.filename ? `Saved ${msg.filename}` : "Downloaded");
          window.setTimeout(() => setToast(null), 2600);
        } else if (msg.type === "error" && msg.message) {
          savingRef.current = false;
          queuedPlanRef.current = null;
          setSaving(false);
          setDownloading(false);
          setErrorMsg(msg.message);
        }
      } catch {
        // Ignore malformed envelopes.
      }
    });

    window.openidea?.tab?.onChange((tabState) => {
      tabVisibleRef.current = tabState.visible;
      if (!tabState.visible && dirtyPlanRef.current) {
        dispatchSavePlan(dirtyPlanRef.current);
      } else if (tabState.visible) {
        send({ op: "ready" });
      }
    });
    const onWindowBlur = () => {
      if (dirtyPlanRef.current) {
        dispatchSavePlan(dirtyPlanRef.current);
      }
    };
    window.addEventListener("blur", onWindowBlur);
    send({ op: "ready" });
    return () => {
      window.removeEventListener("blur", onWindowBlur);
    };
  }, [dispatchSavePlan]);

  useEffect(() => {
    return () => {
      if (autoSaveTimerRef.current !== null) {
        window.clearTimeout(autoSaveTimerRef.current);
      }
    };
  }, []);

  const handleRichDirtyChange = useCallback(
    (plan: CanvasEditPlan) => {
      dirtyPlanRef.current = plan;
      setDirtyPlan(plan);
      if (autoSaveTimerRef.current !== null) {
        window.clearTimeout(autoSaveTimerRef.current);
      }
      autoSaveTimerRef.current = window.setTimeout(() => {
        autoSaveTimerRef.current = null;
        dispatchSavePlan(plan);
      }, 750);
    },
    [dispatchSavePlan],
  );

  const stepCanvasFontSize = useCallback((delta: -1 | 0 | 1) => {
    setCanvasFontSize((prev) => {
      const next = delta === 0 ? DEFAULT_CANVAS_FONT_SIZE : clampCanvasFontSize(prev + delta);
      send({
        op: "setCanvasFontSize",
        fontSize: next === DEFAULT_CANVAS_FONT_SIZE ? null : next,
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

  // Keyboard shortcuts: Cmd/Ctrl + `=` / `+`, `-` / `_`, `0` zoom Canvas/File font size.
  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey) {
        if (e.key === "=" || e.key === "+" || e.code === "Equal" || e.code === "NumpadAdd") {
          e.preventDefault();
          e.stopPropagation();
          stepCanvasFontSize(1);
          return;
        }
        if (e.key === "-" || e.key === "_" || e.code === "Minus" || e.code === "NumpadSubtract") {
          e.preventDefault();
          e.stopPropagation();
          stepCanvasFontSize(-1);
          return;
        }
        if (e.key === "0" || e.code === "Digit0" || e.code === "Numpad0") {
          e.preventDefault();
          e.stopPropagation();
          stepCanvasFontSize(0);
          return;
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [stepCanvasFontSize]);

  // Also intercept host-initiated View -> Zoom (`fontZoomDelta`) so toolbar/outline stay crisp.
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
          stepCanvasFontSize(m.fontZoomDelta);
        }
      }
    };
    window.addEventListener("message", onHostMessage);
    return () => window.removeEventListener("message", onHostMessage);
  }, [stepCanvasFontSize]);

  const outline = useMemo(() => {
    if (liveOutline && snapshot?.canEdit && snapshot?.file.isCanvas && !sourceEditing) {
      return liveOutline;
    }
    if (snapshot?.contentHtml) return extractHtmlOutline(snapshot.contentHtml);
    if (snapshot?.contentMarkdown) return extractMarkdownOutline(snapshot.contentMarkdown);
    return [];
  }, [
    liveOutline,
    snapshot?.canEdit,
    snapshot?.file.isCanvas,
    sourceEditing,
    snapshot?.contentHtml,
    snapshot?.contentMarkdown,
  ]);

  // Track scroll position in `.file-tab-body` so the folded minimap TOC shows live progress.
  useEffect(() => {
    const scroller = scrollBodyRef.current;
    const root = docBodyRef.current;
    if (!scroller || !root || outline.length <= 1) return;

    let rafId: number | null = null;
    const computeActive = () => {
      rafId = null;
      const headings = Array.from(root.querySelectorAll<HTMLElement>("[data-outline-idx]"));
      const list = headings.length > 0 ? headings : Array.from(root.querySelectorAll<HTMLElement>("h1, h2, h3, h4"));
      if (list.length === 0) return;
      if (scroller.scrollTop <= 4) {
        setActiveOutlineIdx(0);
        return;
      }
      const scrollerRect = scroller.getBoundingClientRect();
      // If scrolled to the very bottom, mark the final heading active.
      if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 8) {
        setActiveOutlineIdx(outline.length - 1);
        return;
      }
      const threshold = scrollerRect.top + 88;
      let current = 0;
      for (let i = 0; i < list.length; i++) {
        const el = list[i]!;
        const idxAttr = el.getAttribute("data-outline-idx");
        const idx = idxAttr !== null ? Number(idxAttr) : i;
        if (el.getBoundingClientRect().top <= threshold) {
          current = Number.isFinite(idx) ? idx : i;
        }
      }
      setActiveOutlineIdx(Math.max(0, Math.min(outline.length - 1, current)));
    };

    const onScroll = () => {
      if (rafId !== null) return;
      rafId = window.requestAnimationFrame(computeActive);
    };

    scroller.addEventListener("scroll", onScroll, { passive: true });
    computeActive();
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      if (rafId !== null) window.cancelAnimationFrame(rafId);
    };
  }, [outline, snapshot?.file.id, snapshot?.loading, sourceEditing]);

  // Center the active heading inside the unfolded TOC popover when hovering.
  useEffect(() => {
    if (!outlineExpanded) return;
    const pop = outlinePopoverRef.current;
    const activeBtn = pop?.querySelector<HTMLElement>(".canvas-outline-item.active");
    activeBtn?.scrollIntoView?.({ block: "nearest" });
  }, [outlineExpanded, activeOutlineIdx]);

  const jumpToHeading = (headingIndex: number) => {
    const root = docBodyRef.current;
    const scroller = scrollBodyRef.current;
    if (!root) return;
    setActiveOutlineIdx(headingIndex);
    setOutlineExpanded(false);
    const byAttr = root.querySelector<HTMLElement>(`[data-outline-idx="${headingIndex}"]`);
    const target = byAttr ?? root.querySelectorAll<HTMLElement>("h1, h2, h3, h4")[headingIndex];
    if (!target) return;
    if (scroller && typeof scroller.scrollTo === "function") {
      const scrollerRect = scroller.getBoundingClientRect();
      const targetRect = target.getBoundingClientRect();
      const nextTop = Math.max(0, scroller.scrollTop + (targetRect.top - scrollerRect.top) - 16);
      scroller.scrollTo({ top: nextTop, behavior: "smooth" });
    } else {
      target.scrollIntoView?.({ behavior: "smooth", block: "start" });
    }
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

  const handleToggleMarkdownSource = () => {
    if (sourceEditing) {
      setSourceEditing(false);
      return;
    }
    setDraftMd(dirtyPlan?.markdown ?? snapshot.contentMarkdown ?? `# ${file.title}\n\n`);
    setSourceEditing(true);
    setErrorMsg(null);
  };

  const handleSaveMarkdownSource = () => {
    if (!draftMd.trim()) return;
    dispatchSavePlan({ markdown: draftMd, operations: [] });
  };

  const isInlineEditableCanvas =
    snapshot.canEdit &&
    file.isCanvas &&
    !snapshot.loading &&
    !sourceEditing &&
    Boolean(snapshot.contentHtml || snapshot.contentMarkdown);

  return (
    <div
      className="file-tab"
      style={{ "--canvas-font-size": `${canvasFontSize}px` } as CSSProperties}
    >
      {fontZoomBadgeVisible && (
        <div className="font-zoom-pill" role="status" aria-live="polite">
          <span>{canvasFontSize}px</span>
          {canvasFontSize !== DEFAULT_CANVAS_FONT_SIZE && (
            <button
              type="button"
              className="font-zoom-reset"
              onClick={() => stepCanvasFontSize(0)}
            >
              Reset
            </button>
          )}
        </div>
      )}
      <header className="file-header">
        <div className="file-header-main">
          <button
            type="button"
            className={`icon-btn file-star-btn ${file.isStarred ? "active" : ""}`}
            aria-label={file.isStarred ? "Unstar file" : "Star file"}
            aria-pressed={file.isStarred}
            title={file.isStarred ? "Remove star" : "Star file"}
            onClick={() => {
              setSnapshot((prev) =>
                prev
                  ? {
                      ...prev,
                      file: { ...prev.file, isStarred: !prev.file.isStarred },
                    }
                  : prev,
              );
              send({ op: "toggleStar" });
            }}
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
          {saving ? (
            <span className="pill canvas-save-status" role="status">
              Saving…
            </span>
          ) : dirtyPlan ? (
            <button
              type="button"
              className="btn primary canvas-save-now-btn"
              title="Save changes immediately (⌘S)"
              onClick={() => dispatchSavePlan(dirtyPlan)}
            >
              Save
            </button>
          ) : toast ? (
            <span className="msg-copied-pill" role="status">
              <CheckIcon size={11} />
              <span>{toast}</span>
            </span>
          ) : null}
          {!snapshot.canEdit && file.isCanvas && (
            <span className="pill view-only-pill" title="You have view-only access to this Slack Canvas">
              View only
            </span>
          )}
          {snapshot.canEdit && file.isCanvas && (snapshot.contentHtml || snapshot.contentMarkdown) && (
            <button
              type="button"
              className={`icon-btn ${sourceEditing ? "active" : ""}`}
              aria-label={sourceEditing ? "Back to rich editor" : "Edit Markdown source"}
              title={sourceEditing ? "Back to rich editor" : "Edit Markdown source"}
              onClick={handleToggleMarkdownSource}
            >
              <CodeIcon size={14} />
            </button>
          )}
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
                  dirtyPlan?.markdown ?? snapshot.contentMarkdown ?? snapshot.contentCode ?? "",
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
            aria-label="Download file"
            title={file.isCanvas ? "Download as Markdown to ~/Downloads" : "Download to ~/Downloads"}
            disabled={downloading}
            onClick={() => {
              setDownloading(true);
              setErrorMsg(null);
              send({ op: "downloadFile" });
            }}
          >
            <CloudDownloadIcon size={14} />
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Refresh file"
            title="Refresh"
            onClick={() => {
              if (autoSaveTimerRef.current !== null) {
                window.clearTimeout(autoSaveTimerRef.current);
                autoSaveTimerRef.current = null;
              }
              setDirtyPlan(null);
              setReloadNonce((n) => n + 1);
              send({ op: "refresh" });
            }}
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
          {(errorMsg.includes("expired") || errorMsg.includes("Re-sign In")) && (
            <button
              type="button"
              className="btn primary"
              onClick={() => send({ op: "authorizeFilesScopes" })}
            >
              Re-sign In
            </button>
          )}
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

      <div className="file-tab-stage">
        {!snapshot.loading && !sourceEditing && (snapshot.contentHtml || snapshot.contentMarkdown) && outline.length > 1 && (
          <nav
            className={`canvas-outline-dock ${outlineExpanded ? "expanded" : ""}`}
            aria-label="Document outline"
            data-expanded={outlineExpanded ? "true" : "false"}
            onMouseEnter={() => setOutlineExpanded(true)}
            onMouseLeave={() => setOutlineExpanded(false)}
            onFocus={() => setOutlineExpanded(true)}
            onBlur={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
                setOutlineExpanded(false);
              }
            }}
          >
            <div className="canvas-outline-rail" aria-hidden="true">
              {outline.map((h) => {
                const stateCls =
                  h.index === activeOutlineIdx
                    ? "active"
                    : h.index < activeOutlineIdx
                      ? "passed"
                      : "upcoming";
                return (
                  <span
                    key={`tick-${h.index}`}
                    className={`canvas-outline-tick level-${h.level} ${stateCls}`}
                  />
                );
              })}
            </div>
            <div className="canvas-outline-popover" ref={outlinePopoverRef}>
              {outline.map((h) => (
                <button
                  key={`${h.index}:${h.text}`}
                  type="button"
                  className={`canvas-outline-item level-${h.level} ${
                    h.index === activeOutlineIdx
                      ? "active"
                      : h.index < activeOutlineIdx
                        ? "passed"
                        : ""
                  }`}
                  aria-current={h.index === activeOutlineIdx ? "location" : undefined}
                  title={h.text}
                  onClick={() => jumpToHeading(h.index)}
                >
                  <EmojiText text={h.text} customEmojis={snapshot.customEmojis} />
                </button>
              ))}
            </div>
          </nav>
        )}

      <div className="file-tab-body" ref={scrollBodyRef}>
        {snapshot.loading ? (
          <div className="empty-state">Loading {file.isCanvas ? "Canvas" : "file"} content…</div>
        ) : sourceEditing ? (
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
                  onClick={() => setSourceEditing(false)}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="btn primary"
                  disabled={saving || !draftMd.trim()}
                  onClick={handleSaveMarkdownSource}
                >
                  {saving ? "Saving…" : "Save to Slack Canvas"}
                </button>
              </div>
            </div>
          </div>
        ) : isInlineEditableCanvas ? (
          <div className="canvas-layout">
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
              <article className="canvas-doc canvas-doc-editable" ref={docBodyRef}>
                <CanvasRichEditor
                  fileId={file.id}
                  contentHtml={snapshot.contentHtml}
                  contentMarkdown={snapshot.contentMarkdown}
                  reloadNonce={reloadNonce}
                  editable={snapshot.canEdit}
                  users={snapshot.users}
                  userProfiles={snapshot.userProfiles}
                  channels={snapshot.channels}
                  channelOptions={snapshot.channelOptions}
                  currentUserId={snapshot.currentUserId}
                  canvasMemberIds={snapshot.canvasMemberIds}
                  remoteMentionResults={remoteMentionResults}
                  linkedFiles={snapshot.linkedFiles}
                  inlineImages={snapshot.inlineImages}
                  customEmojis={snapshot.customEmojis}
                  workspaceHost={snapshot.workspaceHost}
                  onOpenUrl={(url) => send({ op: "openExternal", url })}
                  onOpenFile={(targetId, url) =>
                    send({ op: "openFile", fileId: targetId, url: url ?? null, split: false })
                  }
                  onJumpToHeading={jumpToHeading}
                  onOutlineChange={setLiveOutline}
                  onSearchMentions={(kind, query) => send({ op: "searchMentions", kind, query })}
                  onDirtyChange={handleRichDirtyChange}
                  onRequestImmediateSave={dispatchSavePlan}
                  savedNonce={savedNonce}
                />
              </article>
            </div>
          </div>
        ) : snapshot.contentHtml || snapshot.contentMarkdown ? (
          <div className="canvas-layout">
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
                    currentFileId={file.id}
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
                    onJumpToHeading={jumpToHeading}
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
        ) : (snapshot.mediaDataUrl || (assembledMedia && assembledMedia.transferId === snapshot.mediaTransferId)) && file.kind === "image" ? (
          <div className="file-media-stage">
            <img
              className="file-media-img"
              src={snapshot.mediaDataUrl ?? assembledMedia!.dataUrl}
              alt={file.title}
            />
          </div>
        ) : file.kind === "pdf" &&
          (snapshot.mediaDataUrl ||
            (assembledMedia && assembledMedia.transferId === snapshot.mediaTransferId)) ? (
          <div className="file-pdf-wrap">
            <Suspense fallback={<div className="empty-state">Loading PDF viewer…</div>}>
              <LazyPdfViewer
                title={file.title}
                dataUrl={snapshot.mediaDataUrl ?? assembledMedia!.dataUrl}
                permalink={file.permalink}
                onOpenExternal={(url) => send({ op: "openExternal", url })}
              />
            </Suspense>
          </div>
        ) : file.kind === "pdf" && snapshot.mediaChunked ? (
          <div className="empty-state">
            {chunkProgress
              ? `Loading PDF (${chunkProgress.received}/${chunkProgress.total})…`
              : "Loading PDF…"}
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
            <div className="file-fallback-actions">
              <button
                type="button"
                className="btn primary"
                disabled={downloading}
                onClick={() => {
                  setDownloading(true);
                  setErrorMsg(null);
                  send({ op: "downloadFile" });
                }}
              >
                <CloudDownloadIcon size={14} />
                <span>{downloading ? "Downloading…" : "Download"}</span>
              </button>
              {file.permalink && (
                <button
                  type="button"
                  className="btn"
                  onClick={() => send({ op: "openExternal", url: file.permalink })}
                >
                  <ExternalLinkIcon size={13} />
                  <span>Open in Slack</span>
                </button>
              )}
            </div>
          </div>
        )}
      </div>
      </div>
    </div>
  );
}
