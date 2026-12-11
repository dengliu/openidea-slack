import { CloseIcon, ExternalLinkIcon } from "../shared/icons";
import type { LinkPreview } from "../shared/types";

export interface LinkPreviewCardProps {
  preview: LinkPreview;
  compact?: boolean;
  onOpenUrl?: (url: string) => void;
  onDismiss?: () => void;
  onLoadThumbnail?: () => void;
}

export function LinkPreviewCard({
  preview,
  compact = false,
  onOpenUrl,
  onDismiss,
  onLoadThumbnail,
}: LinkPreviewCardProps) {
  const accentColor = preview.color || undefined;
  const open = () => {
    if (preview.url) onOpenUrl?.(preview.url);
  };
  const missingThumbnail =
    Boolean(onLoadThumbnail) &&
    !preview.thumbDataUrl &&
    !preview.imageDataUrl &&
    Boolean(preview.thumbUrl || preview.imageUrl || preview.url);

  return (
    <div
      className={`unfurl-card ${compact ? "compact" : ""} ${preview.isFile ? "file-card" : ""}`}
      style={accentColor ? { borderLeftColor: accentColor } : undefined}
    >
      <div className="unfurl-content">
        <div className="unfurl-main">
          {(preview.siteName || preview.authorName || preview.serviceIconDataUrl) && (
            <div className="unfurl-site-row">
              {preview.serviceIconDataUrl && (
                <img
                  className="unfurl-site-icon"
                  src={preview.serviceIconDataUrl}
                  alt=""
                  aria-hidden="true"
                />
              )}
              {preview.siteName && <span className="unfurl-site">{preview.siteName}</span>}
              {preview.authorName && (
                <span className="unfurl-author">
                  {preview.siteName ? `· ${preview.authorName}` : preview.authorName}
                </span>
              )}
              {onDismiss && (
                <button
                  type="button"
                  className="icon-btn unfurl-dismiss"
                  aria-label="Remove link preview"
                  title="Remove link preview"
                  onClick={onDismiss}
                >
                  <CloseIcon size={11} />
                </button>
              )}
            </div>
          )}

          <div className="unfurl-title-row">
            {preview.url ? (
              <a
                className="unfurl-title"
                href={preview.url}
                title={preview.url}
                onClick={(e) => {
                  e.preventDefault();
                  open();
                }}
              >
                <span>{preview.title || preview.url}</span>
                <ExternalLinkIcon size={11} />
              </a>
            ) : (
              preview.title && <span className="unfurl-title">{preview.title}</span>
            )}
            {onDismiss && !preview.siteName && !preview.authorName && !preview.serviceIconDataUrl && (
              <button
                type="button"
                className="icon-btn unfurl-dismiss"
                aria-label="Remove link preview"
                title="Remove link preview"
                onClick={onDismiss}
              >
                <CloseIcon size={11} />
              </button>
            )}
          </div>

          {preview.text && <p className="unfurl-desc">{preview.text}</p>}

          {preview.footer && <div className="unfurl-footer">{preview.footer}</div>}

          {missingThumbnail && (
            <div className="unfurl-footer">
              <button
                type="button"
                className="btn"
                onClick={onLoadThumbnail}
              >
                Load thumbnail
              </button>
            </div>
          )}
        </div>

        {preview.thumbDataUrl && !preview.imageDataUrl && (
          <button
            type="button"
            className="unfurl-thumb-btn"
            title={`Open ${preview.url || "link"}`}
            onClick={open}
          >
            <img
              className="unfurl-thumb"
              src={preview.thumbDataUrl}
              alt={preview.title || preview.siteName || "Link thumbnail"}
              draggable={false}
            />
          </button>
        )}
      </div>

      {preview.imageDataUrl && (
        <button
          type="button"
          className="unfurl-image-btn"
          title={`Open ${preview.url || "image"}`}
          onClick={open}
        >
          <img
            className="unfurl-image"
            src={preview.imageDataUrl}
            alt={preview.title || preview.siteName || "Preview thumbnail"}
            draggable={false}
          />
        </button>
      )}
    </div>
  );
}
