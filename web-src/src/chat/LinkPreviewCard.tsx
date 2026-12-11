import { useState } from "react";
import { CloseIcon, ExternalLinkIcon, LockIcon } from "../shared/icons";
import type { LinkPreview, ProviderAuthState } from "../shared/types";

export interface LinkPreviewCardProps {
  preview: LinkPreview;
  compact?: boolean;
  authState?: ProviderAuthState | null;
  onOpenUrl?: (url: string) => void;
  onDismiss?: () => void;
  onLoadThumbnail?: () => void;
  onConnectProvider?: (provider: string, url: string) => void;
  onSaveProviderKeys?: (provider: string, apiKey: string, appKey: string, url: string) => void;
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
  onOpenUrl,
  onDismiss,
  onLoadThumbnail,
  onConnectProvider,
  onSaveProviderKeys,
  onCancelAuth,
  onCopyText,
}: LinkPreviewCardProps) {
  const [ddApiKey, setDdApiKey] = useState("");
  const [ddAppKey, setDdAppKey] = useState("");
  const accentColor = preview.color || undefined;
  const open = () => {
    if (preview.url) onOpenUrl?.(preview.url);
  };

  // Inline just-in-time provider authorization card (no intrusive modal popups!).
  if (preview.authProvider) {
    const provider = preview.authProvider;
    const providerLabel = providerDisplayName(provider);
    const isPending = authState?.provider === provider && authState.status === "pending";
    const authError =
      authState?.provider === provider && authState.status === "error" ? authState.message : null;
    const showDatadogKeyForm =
      provider === "datadog" && (isPending || Boolean(authError));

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

        {isPending && authState?.userCode ? (
          <div className="provider-device-box">
            <div className="provider-auth-prompt">
              {authState.message || `Authorizing ${providerLabel} in browser…`}
            </div>
            <div className="provider-device-row">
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
              {authState.verificationUri && (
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
        ) : showDatadogKeyForm ? (
          <form
            className="provider-keys-form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!ddApiKey.trim() || !ddAppKey.trim()) return;
              onSaveProviderKeys?.("datadog", ddApiKey.trim(), ddAppKey.trim(), preview.url);
              setDdApiKey("");
              setDdAppKey("");
            }}
          >
            <div className="provider-auth-prompt">
              {authState?.message ||
                "Paste your Datadog API Key & read-only Application Key (stored in OS Keychain)."}
            </div>
            {authError && (
              <div className="provider-auth-error" role="alert">
                {authError}
              </div>
            )}
            <div className="provider-keys-inputs">
              <input
                type="password"
                className="provider-key-input"
                aria-label="Datadog API Key"
                placeholder="Datadog API Key"
                value={ddApiKey}
                onChange={(e) => setDdApiKey(e.target.value)}
                autoComplete="off"
              />
              <input
                type="password"
                className="provider-key-input"
                aria-label="Datadog Application Key"
                placeholder="Datadog Application Key"
                value={ddAppKey}
                onChange={(e) => setDdAppKey(e.target.value)}
                autoComplete="off"
              />
            </div>
            <div className="provider-auth-actions">
              <button
                type="submit"
                className="btn primary"
                disabled={!ddApiKey.trim() || !ddAppKey.trim()}
              >
                Save to Keychain
              </button>
              {authState?.verificationUri && (
                <button
                  type="button"
                  className="btn"
                  onClick={() => onOpenUrl?.(authState.verificationUri!)}
                >
                  Open App Keys
                </button>
              )}
              <button
                type="button"
                className="btn"
                onClick={() => {
                  setDdApiKey("");
                  setDdAppKey("");
                  onCancelAuth?.("datadog");
                }}
              >
                Cancel
              </button>
            </div>
          </form>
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
    const thumbSrc = preview.thumbDataUrl || preview.imageDataUrl || null;
    return (
      <div className="composer-unfurl-card" role="region" aria-label="Link preview">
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
                {preview.fields.slice(0, 3).map((field, idx) => (
                  <span key={idx} className="unfurl-field-chip">
                    {field}
                  </span>
                ))}
              </div>
            ) : (
              preview.text && <p className="composer-unfurl-desc">{preview.text}</p>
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
          </div>

          {preview.text && <p className="unfurl-desc">{preview.text}</p>}

          {preview.fields && preview.fields.length > 0 && (
            <div className="unfurl-fields">
              {preview.fields.map((field, idx) => (
                <span key={idx} className="unfurl-field-chip">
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
