import * as pdfjsLib from "pdfjs-dist";
import * as pdfjsWorker from "pdfjs-dist/build/pdf.worker.mjs";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ExternalLinkIcon, RefreshIcon } from "../shared/icons";

// Polyfill ES2025 `Promise.try` for Node 20 test runners and older WebKit versions used by pdfjs-dist v6.
if (typeof (Promise as { try?: unknown }).try !== "function") {
  (Promise as unknown as { try: <T, A extends unknown[]>(fn: (...args: A) => T | PromiseLike<T>, ...args: A) => Promise<T> }).try =
    function promiseTry(fn, ...args) {
      return new Promise((resolve) => resolve(fn(...args)));
    };
}

// Pre-register PDF.js worker module on globalThis so PDF.js uses its in-process loopback port
// directly inside OpenIDEA's opaque-origin `sandbox allow-scripts` iframe (where `new Worker()`
// is blocked by CSP/origin) with zero external network or `blob:` worker dependencies.
(globalThis as unknown as { pdfjsWorker?: unknown }).pdfjsWorker = pdfjsWorker;

export interface PdfViewerProps {
  title: string;
  dataUrl: string;
  permalink?: string | null;
  onOpenExternal?: (url: string) => void;
}

interface PageSize {
  width: number;
  height: number;
}

const MIN_SCALE = 0.4;
const MAX_SCALE = 3.0;
const ZOOM_STEP = 0.2;

export function decodeBase64DataUrl(dataUrl: string): Uint8Array {
  const idx = dataUrl.indexOf(";base64,");
  const b64 = idx >= 0 ? dataUrl.slice(idx + 8) : dataUrl;
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    bytes[i] = bin.charCodeAt(i);
  }
  return bytes;
}

interface PdfPageCanvasProps {
  doc: pdfjsLib.PDFDocumentProxy;
  pageNumber: number;
  baseSize: PageSize;
  scale: number;
  rotation: number;
  isNearViewport: boolean;
  registerElement: (pageNumber: number, el: HTMLDivElement | null) => void;
}

function PdfPageCanvas({
  doc,
  pageNumber,
  baseSize,
  scale,
  rotation,
  isNearViewport,
  registerElement,
}: PdfPageCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const textLayerRef = useRef<HTMLDivElement>(null);
  const [rendered, setRendered] = useState(false);

  const swapAxes = rotation % 180 !== 0;
  const cssWidth = Math.max(1, Math.round((swapAxes ? baseSize.height : baseSize.width) * scale));
  const cssHeight = Math.max(1, Math.round((swapAxes ? baseSize.width : baseSize.height) * scale));

  useEffect(() => {
    if (!isNearViewport) {
      setRendered(false);
      return;
    }
    let cancelled = false;
    let renderTask: pdfjsLib.RenderTask | null = null;
    let textLayer: pdfjsLib.TextLayer | null = null;

    (async () => {
      try {
        const page = await doc.getPage(pageNumber);
        if (cancelled) return;
        const canvas = canvasRef.current;
        if (!canvas) return;

        const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
        const cssViewport = page.getViewport({ scale, rotation });
        canvas.width = Math.max(1, Math.floor(cssViewport.width * dpr));
        canvas.height = Math.max(1, Math.floor(cssViewport.height * dpr));
        canvas.style.width = `${cssViewport.width}px`;
        canvas.style.height = `${cssViewport.height}px`;

        const transform = dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined;
        renderTask = page.render({
          canvas,
          viewport: cssViewport,
          transform,
        });
        await renderTask.promise;
        if (cancelled) return;
        setRendered(true);

        const textEl = textLayerRef.current;
        if (textEl) {
          textEl.replaceChildren();
          textEl.style.setProperty("--scale-factor", String(scale));
          const textContent = await page.getTextContent();
          if (cancelled) return;
          textLayer = new pdfjsLib.TextLayer({
            textContentSource: textContent,
            container: textEl,
            viewport: cssViewport,
          });
          await textLayer.render();
        }
      } catch (err) {
        if (cancelled) return;
        const name = (err as { name?: string } | null)?.name;
        if (name !== "RenderingCancelledException") {
          setRendered(false);
        }
      }
    })();

    return () => {
      cancelled = true;
      try {
        renderTask?.cancel();
      } catch {
        // Ignore cancellation races.
      }
      try {
        textLayer?.cancel();
      } catch {
        // Ignore cancellation races.
      }
    };
  }, [doc, pageNumber, scale, rotation, isNearViewport]);

  return (
    <div
      ref={(el) => registerElement(pageNumber, el)}
      data-pdf-page={pageNumber}
      className="pdf-page-shell"
      style={{ width: `${cssWidth}px`, height: `${cssHeight}px` }}
      aria-label={`Page ${pageNumber}`}
    >
      {isNearViewport ? (
        <>
          <canvas ref={canvasRef} className="pdf-page-canvas" />
          <div ref={textLayerRef} className="pdf-text-layer" />
        </>
      ) : null}
      {!rendered && (
        <div className="pdf-page-placeholder" aria-hidden="true">
          <span>Page {pageNumber}</span>
        </div>
      )}
    </div>
  );
}

export default function PdfViewer({
  title,
  dataUrl,
  permalink,
  onOpenExternal,
}: PdfViewerProps) {
  const stageRef = useRef<HTMLDivElement>(null);
  const pageElsRef = useRef<Map<number, HTMLDivElement>>(new Map());

  const [doc, setDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [pageSizes, setPageSizes] = useState<PageSize[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [currentPage, setCurrentPage] = useState(1);
  const [pageInput, setPageInput] = useState("1");
  const [fitWidth, setFitWidth] = useState(true);
  const [manualScale, setManualScale] = useState(1);
  const [rotation, setRotation] = useState(0);
  const [stageWidth, setStageWidth] = useState(720);
  const [visiblePages, setVisiblePages] = useState<ReadonlySet<number>>(() => new Set([1, 2, 3]));

  const registerPageEl = useCallback((pageNumber: number, el: HTMLDivElement | null) => {
    if (el) {
      pageElsRef.current.set(pageNumber, el);
    } else {
      pageElsRef.current.delete(pageNumber);
    }
  }, []);

  // Measure available stage width for crisp Fit Width rendering across split panes.
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const updateWidth = () => {
      const w = el.clientWidth;
      if (w > 0) setStageWidth(w);
    };
    updateWidth();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Parse PDF document from base64 data URL.
  useEffect(() => {
    let cancelled = false;
    let loadingTask: pdfjsLib.PDFDocumentLoadingTask | null = null;
    let loadedDoc: pdfjsLib.PDFDocumentProxy | null = null;

    setLoading(true);
    setLoadError(null);
    setDoc(null);
    setPageSizes([]);
    setCurrentPage(1);
    setPageInput("1");
    setVisiblePages(new Set([1, 2, 3]));

    (async () => {
      try {
        const bytes = decodeBase64DataUrl(dataUrl);
        loadingTask = pdfjsLib.getDocument({
          data: bytes,
          useSystemFonts: true,
        });
        loadedDoc = await loadingTask.promise;
        if (cancelled) {
          void loadingTask.destroy();
          return;
        }
        const firstPage = await loadedDoc.getPage(1);
        const firstVp = firstPage.getViewport({ scale: 1 });
        const defaultSize: PageSize = { width: firstVp.width, height: firstVp.height };

        // Read exact sizes for up to first 60 pages (slides can mix portrait/landscape);
        // fall back to page 1 size for huge decks to stay instant.
        const sizes: PageSize[] = [defaultSize];
        const exactCount = Math.min(loadedDoc.numPages, 60);
        for (let p = 2; p <= exactCount; p++) {
          const pg = await loadedDoc.getPage(p);
          if (cancelled) return;
          const vp = pg.getViewport({ scale: 1 });
          sizes.push({ width: vp.width, height: vp.height });
        }
        for (let p = exactCount + 1; p <= loadedDoc.numPages; p++) {
          sizes.push(defaultSize);
        }
        if (cancelled) return;
        setDoc(loadedDoc);
        setPageSizes(sizes);
        setLoading(false);
      } catch (err) {
        if (cancelled) return;
        setLoadError(
          err instanceof Error && err.message
            ? err.message
            : "Could not render this PDF inline.",
        );
        setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
      void loadingTask?.destroy();
    };
  }, [dataUrl]);

  // Compute effective display scale (Fit Width or manual zoom).
  const effectiveScale = useMemo(() => {
    if (!fitWidth) return manualScale;
    const first = pageSizes[0];
    if (!first) return 1;
    const swapAxes = rotation % 180 !== 0;
    const naturalW = swapAxes ? first.height : first.width;
    if (naturalW <= 0) return 1;
    const available = Math.max(240, stageWidth - 36);
    return Math.max(MIN_SCALE, Math.min(MAX_SCALE, available / naturalW));
  }, [fitWidth, manualScale, pageSizes, rotation, stageWidth]);

  // Track which pages are near the viewport for lazy canvas rendering + active page tracking.
  useEffect(() => {
    const root = stageRef.current;
    if (!root || pageSizes.length === 0 || typeof IntersectionObserver === "undefined") return;

    const nearSet = new Set<number>([1, 2, 3]);
    const observer = new IntersectionObserver(
      (entries) => {
        let changed = false;
        for (const entry of entries) {
          const raw = (entry.target as HTMLElement).dataset.pdfPage;
          const num = raw ? Number(raw) : 0;
          if (!num) continue;
          if (entry.isIntersecting) {
            if (!nearSet.has(num)) {
              nearSet.add(num);
              changed = true;
            }
          } else if (nearSet.has(num)) {
            nearSet.delete(num);
            changed = true;
          }
        }
        if (changed) {
          setVisiblePages(new Set(nearSet));
        }
      },
      { root, rootMargin: "500px 0px" },
    );

    for (const el of pageElsRef.current.values()) {
      observer.observe(el);
    }
    return () => observer.disconnect();
  }, [pageSizes.length, effectiveScale, rotation]);

  const updateActivePageOnScroll = useCallback(() => {
    const root = stageRef.current;
    if (!root || pageSizes.length === 0) return;
    const rootTop = root.getBoundingClientRect().top;
    const anchor = rootTop + Math.min(140, root.clientHeight * 0.25);
    let bestPage = 1;
    let bestDist = Number.POSITIVE_INFINITY;
    for (const [num, el] of pageElsRef.current.entries()) {
      const rect = el.getBoundingClientRect();
      const dist = Math.abs(rect.top - anchor);
      if (dist < bestDist) {
        bestDist = dist;
        bestPage = num;
      }
    }
    setCurrentPage(bestPage);
    setPageInput(String(bestPage));
  }, [pageSizes.length]);

  const scrollToPage = useCallback(
    (targetPage: number) => {
      const clamped = Math.max(1, Math.min(pageSizes.length || 1, Math.round(targetPage)));
      setCurrentPage(clamped);
      setPageInput(String(clamped));
      setVisiblePages((prev) => {
        const next = new Set(prev);
        for (let p = Math.max(1, clamped - 1); p <= Math.min(pageSizes.length, clamped + 1); p++) {
          next.add(p);
        }
        return next;
      });
      const el = pageElsRef.current.get(clamped);
      el?.scrollIntoView({ behavior: "smooth", block: "start" });
    },
    [pageSizes.length],
  );

  const zoomBy = useCallback(
    (delta: number) => {
      const next = Math.max(MIN_SCALE, Math.min(MAX_SCALE, Number((effectiveScale + delta).toFixed(2))));
      setFitWidth(false);
      setManualScale(next);
    },
    [effectiveScale],
  );

  // Keyboard zoom shortcuts (Cmd/Ctrl + / - / 0).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey)) return;
      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        zoomBy(ZOOM_STEP);
      } else if (e.key === "-") {
        e.preventDefault();
        zoomBy(-ZOOM_STEP);
      } else if (e.key === "0") {
        e.preventDefault();
        setFitWidth(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [zoomBy]);

  if (loadError) {
    return (
      <div className="file-fallback-card">
        <h3>{title}</h3>
        <p className="muted-hint">{loadError}</p>
        {permalink && onOpenExternal && (
          <button
            type="button"
            className="btn primary"
            onClick={() => onOpenExternal(permalink)}
          >
            <ExternalLinkIcon size={13} />
            <span>Open in Slack</span>
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="pdf-viewer" aria-label={`PDF document: ${title}`}>
      <div className="pdf-toolbar" role="toolbar" aria-label="PDF viewer controls">
        <div className="pdf-toolbar-group">
          <button
            type="button"
            className="pdf-tool-btn"
            aria-label="Previous page"
            title="Previous page"
            disabled={loading || currentPage <= 1}
            onClick={() => scrollToPage(currentPage - 1)}
          >
            ‹
          </button>
          <form
            className="pdf-page-form"
            onSubmit={(e) => {
              e.preventDefault();
              const parsed = Number(pageInput);
              if (Number.isFinite(parsed) && parsed >= 1) {
                scrollToPage(parsed);
              } else {
                setPageInput(String(currentPage));
              }
            }}
          >
            <input
              type="text"
              inputMode="numeric"
              className="pdf-page-input"
              aria-label="Current page"
              value={pageInput}
              disabled={loading}
              onChange={(e) => setPageInput(e.target.value)}
              onBlur={() => setPageInput(String(currentPage))}
            />
            <span className="pdf-page-total">/ {pageSizes.length || "–"}</span>
          </form>
          <button
            type="button"
            className="pdf-tool-btn"
            aria-label="Next page"
            title="Next page"
            disabled={loading || currentPage >= pageSizes.length}
            onClick={() => scrollToPage(currentPage + 1)}
          >
            ›
          </button>
        </div>

        <div className="pdf-toolbar-divider" aria-hidden="true" />

        <div className="pdf-toolbar-group">
          <button
            type="button"
            className="pdf-tool-btn"
            aria-label="Zoom out"
            title="Zoom out (⌘-)"
            disabled={loading || effectiveScale <= MIN_SCALE}
            onClick={() => zoomBy(-ZOOM_STEP)}
          >
            −
          </button>
          <button
            type="button"
            className={`pdf-tool-btn pdf-zoom-label ${fitWidth ? "active" : ""}`}
            aria-label={fitWidth ? "Fit width active" : `Zoom ${Math.round(effectiveScale * 100)}%`}
            title="Click to toggle Fit Width (⌘0)"
            disabled={loading}
            onClick={() => {
              if (fitWidth) {
                setFitWidth(false);
                setManualScale(1);
              } else {
                setFitWidth(true);
              }
            }}
          >
            {fitWidth ? `Fit · ${Math.round(effectiveScale * 100)}%` : `${Math.round(effectiveScale * 100)}%`}
          </button>
          <button
            type="button"
            className="pdf-tool-btn"
            aria-label="Zoom in"
            title="Zoom in (⌘+)"
            disabled={loading || effectiveScale >= MAX_SCALE}
            onClick={() => zoomBy(ZOOM_STEP)}
          >
            +
          </button>
          <button
            type="button"
            className="pdf-tool-btn"
            aria-label="Rotate clockwise"
            title="Rotate 90° clockwise"
            disabled={loading}
            onClick={() => setRotation((r) => (r + 90) % 360)}
          >
            <RefreshIcon size={12} />
          </button>
        </div>
      </div>

      <div
        ref={stageRef}
        className="pdf-stage"
        onScroll={updateActivePageOnScroll}
      >
        {loading ? (
          <div className="empty-state">Rendering PDF pages…</div>
        ) : doc ? (
          <div className="pdf-pages-column">
            {pageSizes.map((sz, i) => {
              const pageNumber = i + 1;
              return (
                <PdfPageCanvas
                  key={pageNumber}
                  doc={doc}
                  pageNumber={pageNumber}
                  baseSize={sz}
                  scale={effectiveScale}
                  rotation={rotation}
                  isNearViewport={visiblePages.has(pageNumber)}
                  registerElement={registerPageEl}
                />
              );
            })}
          </div>
        ) : null}
      </div>
    </div>
  );
}
