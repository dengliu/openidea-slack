import { useState, type ReactNode } from "react";
import { Avatar } from "../shared/Avatar";
import {
  CanvasIcon,
  ChevronDownIcon,
  CloseIcon,
  CloudDownloadIcon,
  ExternalLinkIcon,
  LockIcon,
} from "../shared/icons";
import { SlackInlineText, SlackMarkdown } from "../shared/markdown";
import type { LinkPreview, ProviderAuthState, UserView } from "../shared/types";

function formatQuoteDate(ts?: string | null): string {
  if (!ts) return "";
  const sec = Number.parseFloat(ts);
  if (!Number.isFinite(sec) || sec <= 0) return "";
  const d = new Date(sec * 1000);
  const now = new Date();
  const sameYear = d.getFullYear() === now.getFullYear();
  return d.toLocaleDateString(undefined, sameYear
    ? { month: "short", day: "numeric" }
    : { month: "short", day: "numeric", year: "numeric" });
}

function renderInlineCodeText(raw: string): ReactNode[] {
  const parts = raw.split(/(`[^`\n]+`)/g);
  return parts.map((part, idx) =>
    part.startsWith("`") && part.endsWith("`") && part.length > 2 ? (
      <code key={idx} className="md-inline-code">
        {part.slice(1, -1)}
      </code>
    ) : (
      part
    ),
  );
}

export interface LinkPreviewCardProps {
  preview: LinkPreview;
  compact?: boolean;
  authState?: ProviderAuthState | null;
  users?: Record<string, string>;
  userProfiles?: Record<string, UserView>;
  customEmojis?: Record<string, string>;
  onOpenUrl?: (url: string) => void;
  onOpenFile?: (fileId: string, url?: string) => void;
  onDownloadFile?: (fileId: string, url?: string) => void;
  onDismiss?: () => void;
  onLoadThumbnail?: () => void;
  onConnectProvider?: (provider: string, url: string) => void;
  onCancelAuth?: (provider: string) => void;
  onCopyText?: (text: string) => void;
}

function providerDisplayName(provider: string): string {
  if (provider === "github") return "GitHub";
  if (provider === "datadog") return "Datadog";
  return provider;
}

export function LinkPreviewCard({
  preview,
  compact = false,
  authState = null,
  users = {},
  userProfiles = {},
  customEmojis = {},
  onOpenUrl,
  onOpenFile,
  onDownloadFile,
  onDismiss,
  onLoadThumbnail,
  onConnectProvider,
  onCancelAuth,
  onCopyText,
}: LinkPreviewCardProps) {
  const [canvasCollapsed, setCanvasCollapsed] = useState(false);
  const accentColor = preview.color || undefined;
  const open = () => {
    if (preview.fileId && onOpenFile) {
      onOpenFile(preview.fileId, preview.url || undefined);
      return;
    }
    if (preview.url) onOpenUrl?.(preview.url);
  };

  // Native Slack Desktop Canvas preview card (`Canvas ▾` + rounded card with sky-blue icon + rich excerpt).
  const isCanvasCard = Boolean(
    !preview.isSlackQuote &&
      preview.fileId &&
      (preview.badge === "Canvas" ||
        preview.siteName === "Canvas" ||
        /\/(?:docs|canvas)\//.test(preview.url || "")),
  );
  if (isCanvasCard) {
    const title = preview.title || "Canvas";
    const bodyMarkdown =
      preview.canvasPreviewMarkdown?.trim() ||
      (preview.text && preview.text.trim().toLowerCase() !== title.trim().toLowerCase()
        ? preview.text.trim()
        : null);
    return (
      <div className={`slack-canvas-wrap ${compact ? "compact" : ""}`}>
        {!compact && (
          <button
            type="button"
            className="slack-canvas-toggle"
            aria-expanded={!canvasCollapsed}
            onClick={() => setCanvasCollapsed((c) => !c)}
          >
            <span>Canvas</span>
            <ChevronDownIcon
              size={11}
              style={{
                transform: canvasCollapsed ? "rotate(-90deg)" : "none",
                transition: "transform 120ms ease",
              }}
            />
          </button>
        )}
        {!canvasCollapsed && (
          <div
            className="slack-canvas-card"
            role="region"
            aria-label={`Canvas preview: ${title}`}
          >
            {onDismiss && (
              <button
                type="button"
                className="composer-unfurl-dismiss"
                aria-label="Remove link preview"
                title="Remove link preview (send without preview)"
                onClick={onDismiss}
              >
                <CloseIcon size={10} />
              </button>
            )}
            <button
              type="button"
              className="slack-canvas-card-header"
              title={`Open ${title} in OpenIDEA tab`}
              onClick={open}
            >
              <span className="slack-canvas-card-icon" aria-hidden="true">
                <CanvasIcon size={18} />
              </span>
              <span className="slack-canvas-card-titles">
                <span className="slack-canvas-card-title">{title}</span>
                <span className="slack-canvas-card-subtitle">Canvas</span>
              </span>
            </button>
            {bodyMarkdown && (
              <div
                className="slack-canvas-card-body"
                onClick={(e) => {
                  const target = e.target as HTMLElement | null;
                  if (target?.closest("a, button")) return;
                  open();
                }}
              >
                <SlackMarkdown
                  text={bodyMarkdown}
                  users={users}
                  customEmojis={customEmojis}
                  onOpenUrl={onOpenUrl}
                  onOpenFile={onOpenFile}
                />
                <div className="slack-canvas-card-fade" aria-hidden="true" />
              </div>
            )}
          </div>
        )}
      </div>
    );
  }

  // Native Slack Desktop quoted message / thread permalink card.
  if (preview.isSlackQuote) {
    const profile = preview.quoteUserId ? userProfiles[preview.quoteUserId] : undefined;
    const author = preview.authorName || profile?.displayName || "Slack message";
    const avatarSrc = profile?.avatarDataUrl || preview.serviceIconDataUrl || null;
    const dateLabel = formatQuoteDate(preview.quoteMessageTs);
    const channelLabel = preview.quoteChannelName || preview.siteName || "";
    const isThread = Boolean(preview.quoteThreadTs || (preview.quoteReplyCount ?? 0) > 0);
    const subLabel =
      preview.title ||
      (channelLabel ? `${isThread ? "Thread" : "Posted"} in ${channelLabel}` : isThread ? "Slack Thread" : "Slack Message");

    return (
      <div
        className={`slack-quote-card ${compact ? "compact" : ""}`}
        role="region"
        aria-label={`Quoted ${isThread ? "thread" : "message"} from ${author}`}
      >
        {onDismiss && (
          <button
            type="button"
            className="composer-unfurl-dismiss"
            aria-label="Remove link preview"
            title="Remove link preview (send without preview)"
            onClick={onDismiss}
          >
            <CloseIcon size={10} />
          </button>
        )}
        <div className="slack-quote-header">
          <Avatar name={author} src={avatarSrc} size={compact ? "sm" : "md"} />
          <div className="slack-quote-meta">
            <div className="slack-quote-author-row">
              <span className="slack-quote-author">{author}</span>
              {dateLabel && <span className="slack-quote-date">{dateLabel}</span>}
            </div>
            <button
              type="button"
              className="slack-quote-source"
              title={`Open ${subLabel} in OpenIDEA`}
              onClick={open}
            >
              {subLabel}
            </button>
          </div>
        </div>
        {preview.text && (
          <div className="slack-quote-body">
            <SlackInlineText
              text={preview.text}
              users={users}
              customEmojis={customEmojis}
              onOpenUrl={onOpenUrl}
            />
          </div>
        )}
        {!compact && preview.url && (
          <div className="slack-quote-footer">
            <button type="button" className="slack-quote-open-link" onClick={open}>
              {isThread
                ? preview.quoteReplyCount && preview.quoteReplyCount > 0
                  ? `View thread (${preview.quoteReplyCount} ${preview.quoteReplyCount === 1 ? "reply" : "replies"})`
                  : "View thread"
                : "Jump to message"}
            </button>
          </div>
        )}
      </div>
    );
  }

  // Inline just-in-time provider authorization card (no intrusive modal popups!).
  if (preview.authProvider) {
    const provider = preview.authProvider;
    const providerLabel = providerDisplayName(provider);
    const isPending = authState?.provider === provider && authState.status === "pending";
    const authError =
      authState?.provider === provider && authState.status === "error" ? authState.message : null;

    return (
      <div
        className={`composer-unfurl-card provider-auth-card ${compact ? "" : "in-stream"}`}
        role="region"
        aria-label={`${providerLabel} authorization`}
      >
        {onDismiss && (
          <button
            type="button"
            className="composer-unfurl-dismiss"
            aria-label="Remove link preview"
            title="Dismiss preview"
            onClick={onDismiss}
          >
            <CloseIcon size={10} />
          </button>
        )}

        <div className="unfurl-site-row">
          <LockIcon size={12} />
          <span className="unfurl-site">{providerLabel}</span>
          {preview.title && <span className="unfurl-author">· {preview.title}</span>}
        </div>

        {isPending ? (
          <div className="provider-device-box">
            <div className="provider-auth-prompt">
              {authState?.message || `Authorizing ${providerLabel} in browser…`}
            </div>
            <div className="provider-device-row">
              {authState?.userCode && (
                <>
                  <code className="provider-device-code" aria-label="Device authorization code">
                    {authState.userCode}
                  </code>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => onCopyText?.(authState.userCode!)}
                  >
                    Copy code
                  </button>
                </>
              )}
              {authState?.verificationUri && (
                <button
                  type="button"
                  className="btn primary"
                  onClick={() => onOpenUrl?.(authState.verificationUri!)}
                >
                  Open Browser
                </button>
              )}
              <button
                type="button"
                className="btn"
                onClick={() => onCancelAuth?.(provider)}
              >
                Cancel
              </button>
            </div>
          </div>
        ) : (
          <div className="provider-auth-body">
            <div className="provider-auth-prompt">
              {preview.authPrompt || `Sign in to ${providerLabel} to preview this private link`}
            </div>
            {authError && (
              <div className="provider-auth-error" role="alert">
                {authError}
              </div>
            )}
            <div className="provider-auth-actions">
              <button
                type="button"
                className="btn primary"
                onClick={() => onConnectProvider?.(provider, preview.url)}
              >
                Connect {providerLabel}
              </button>
              {preview.url && (
                <button type="button" className="btn" onClick={open}>
                  Open in Browser
                </button>
              )}
            </div>
          </div>
        )}
      </div>
    );
  }

  const missingThumbnail =
    Boolean(onLoadThumbnail) &&
    !preview.thumbDataUrl &&
    !preview.imageDataUrl &&
    (Boolean(preview.needsPermission) || Boolean(preview.thumbUrl || preview.imageUrl));

  const badgeStyle =
    preview.badge && accentColor
      ? {
          backgroundColor: `color-mix(in srgb, ${accentColor} 16%, transparent)`,
          color: accentColor,
          borderColor: `color-mix(in srgb, ${accentColor} 38%, transparent)`,
        }
      : undefined;

  // Native Slack Desktop composer link card: bordered rounded box with floating top-right `×` badge.
  if (compact) {
    const isWideChart =
      Boolean(preview.imageDataUrl) &&
      !preview.thumbDataUrl &&
      (preview.siteName === "Datadog" ||
        preview.imageDataUrl?.startsWith("data:image/svg+xml") ||
        preview.imageUrl?.startsWith("datadog-chart://"));
    const thumbSrc = isWideChart ? null : preview.thumbDataUrl || preview.imageDataUrl || null;
    return (
      <div
        className={`composer-unfurl-card ${isWideChart ? "has-chart" : ""}`}
        role="region"
        aria-label="Link preview"
      >
        {onDismiss && (
          <button
            type="button"
            className="composer-unfurl-dismiss"
            aria-label="Remove link preview"
            title="Remove link preview (send without preview)"
            onClick={onDismiss}
          >
            <CloseIcon size={10} />
          </button>
        )}

        <div className="composer-unfurl-body">
          <div className="composer-unfurl-text">
            {(preview.siteName || preview.authorName || preview.serviceIconDataUrl || preview.badge) && (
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
                {preview.badge && (
                  <span className="unfurl-badge" style={badgeStyle}>
                    {preview.badge}
                  </span>
                )}
                {preview.authorName && (
                  <span className="unfurl-author">
                    {preview.siteName ? `| ${preview.authorName}` : preview.authorName}
                  </span>
                )}
              </div>
            )}

            <a
              className="composer-unfurl-title"
              href={preview.url}
              title={preview.url}
              onClick={(e) => {
                e.preventDefault();
                open();
              }}
            >
              {preview.title || preview.url}
            </a>

            {preview.fields && preview.fields.length > 0 ? (
              <div className="unfurl-fields">
                {preview.fields.slice(0, 4).map((field, idx) => (
                  <span key={idx} className="unfurl-field-chip" title={field}>
                    {field}
                  </span>
                ))}
              </div>
            ) : (
              preview.text && (
                <p className="composer-unfurl-desc">{renderInlineCodeText(preview.text)}</p>
              )
            )}

            {missingThumbnail && (
              <div className="unfurl-footer">
                <button type="button" className="btn" onClick={onLoadThumbnail}>
                  {preview.needsPermission ? "Allow preview" : "Load thumbnail"}
                </button>
              </div>
            )}
          </div>

          {thumbSrc && (
            <button
              type="button"
              className="composer-unfurl-thumb-btn"
              title={`Open ${preview.url || "link"}`}
              onClick={open}
            >
              <img
                className="composer-unfurl-thumb"
                src={thumbSrc}
                alt={preview.title || preview.siteName || "Link thumbnail"}
                draggable={false}
              />
            </button>
          )}
        </div>

        {isWideChart && preview.imageDataUrl && (
          <button
            type="button"
            className="composer-unfurl-chart-btn"
            title={`Open ${preview.url || "chart"}`}
            onClick={open}
          >
            <img
              className="composer-unfurl-chart"
              src={preview.imageDataUrl}
              alt={preview.title || "Datadog widget chart"}
              draggable={false}
            />
          </button>
        )}
      </div>
    );
  }

  return (
    <div
      className={`unfurl-card ${preview.isFile ? "file-card" : ""}`}
      style={accentColor ? { borderLeftColor: accentColor } : undefined}
    >
      <div className="unfurl-content">
        <div className="unfurl-main">
          {(preview.siteName || preview.authorName || preview.serviceIconDataUrl || preview.badge) && (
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
              {preview.badge && (
                <span className="unfurl-badge" style={badgeStyle}>
                  {preview.badge}
                </span>
              )}
              {preview.authorName && (
                <span className="unfurl-author">
                  {preview.siteName ? `· ${preview.authorName}` : preview.authorName}
                </span>
              )}
            </div>
          )}

          <div className="unfurl-title-row">
            {preview.url || preview.fileId ? (
              <a
                className="unfurl-title"
                href={preview.url || "#"}
                title={preview.fileId ? "Open in OpenIDEA Tab" : preview.url}
                onClick={(e) => {
                  e.preventDefault();
                  open();
                }}
              >
                <span>{preview.title || preview.url}</span>
                {preview.fileId ? (
                  <span className="pill" style={{ marginLeft: 4 }}>Open in Tab</span>
                ) : (
                  <ExternalLinkIcon size={11} />
                )}
              </a>
            ) : (
              preview.title && <span className="unfurl-title">{preview.title}</span>
            )}
            {preview.isFile && preview.fileId && onDownloadFile && (
              <button
                type="button"
                className="icon-btn unfurl-download-btn"
                aria-label={`Download ${preview.title || "file"}`}
                title="Download to ~/Downloads"
                onClick={(e) => {
                  e.stopPropagation();
                  onDownloadFile(preview.fileId!, preview.url || undefined);
                }}
              >
                <CloudDownloadIcon size={14} />
              </button>
            )}
          </div>

          {preview.text && <p className="unfurl-desc">{renderInlineCodeText(preview.text)}</p>}

          {preview.fields && preview.fields.length > 0 && (
            <div className="unfurl-fields">
              {preview.fields.map((field, idx) => (
                <span key={idx} className="unfurl-field-chip" title={field}>
                  {field}
                </span>
              ))}
            </div>
          )}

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
        <div className="unfurl-image-wrap">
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
          {preview.isFile && preview.fileId && onDownloadFile && (
            <button
              type="button"
              className="unfurl-image-download-overlay"
              aria-label={`Download ${preview.title || "image"}`}
              title="Download to ~/Downloads"
              onClick={(e) => {
                e.stopPropagation();
                onDownloadFile(preview.fileId!, preview.url || undefined);
              }}
            >
              <CloudDownloadIcon size={16} />
            </button>
          )}
        </div>
      )}
    </div>
  );
}
