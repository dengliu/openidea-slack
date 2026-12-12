import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { OpenIdeaTabSnapshot, TabSnapshot } from "../shared/types";
import { ChatApp, formatReactionActorsText } from "./ChatApp";

function installBridge() {
  const posted: unknown[] = [];
  let messageListener: ((raw: string) => void) | null = null;
  let tabChangeListener: ((snap: OpenIdeaTabSnapshot) => void) | null = null;
  window.openidea = {
    postMessage: vi.fn((text: string) => posted.push(JSON.parse(text))),
    onMessage: vi.fn((fn: (text: string) => void) => {
      messageListener = fn;
    }),
    theme: { dark: false, vars: {} },
    onThemeChange: vi.fn(),
    tab: {
      get: vi.fn(async () => ({
        tabId: "channel",
        key: "ch:C_ALERTS",
        title: "#backend-alerts",
        params: null,
        visible: true,
      })),
      onChange: vi.fn((fn: (snap: OpenIdeaTabSnapshot) => void) => {
        tabChangeListener = fn;
      }),
      close: vi.fn(async () => {}),
    },
  };
  return {
    posted,
    emit(payload: unknown) {
      act(() => {
        messageListener?.(JSON.stringify(payload));
      });
    },
    emitTabChange(snap: OpenIdeaTabSnapshot) {
      act(() => {
        tabChangeListener?.(snap);
      });
    },
  };
}

function channelSnapshot(overrides: Partial<TabSnapshot> = {}): TabSnapshot {
  return {
    tabKey: "ch:C_ALERTS",
    tabId: "channel",
    kind: "channel",
    channelId: "C_ALERTS",
    channelName: "#backend-alerts",
    threadTs: null,
    title: "#backend-alerts",
    subtitle: "Production errors",
    online: null,
    isPinned: false,
    isMuted: false,
    demoMode: true,
    syncMode: "demo",
    dndEnabled: false,
    currentUserId: "U_ME",
    workspaceUrl: "https://acme.slack.com",
    users: { U_ME: "You", U_MAYA: "Maya Chen", U_ALEX: "Alex Rivera" },
    draft: { text: "", fromAgent: false, replyBroadcast: false },
    messages: [
      {
        ts: "1765392100.000100",
        channelId: "C_ALERTS",
        threadTs: null,
        userId: "U_MAYA",
        authorName: "Maya Chen",
        text: "<@U_ME> Checkout 500 in OrderService.java:142\n```diff\n--- a/OrderService.java\n+++ b/OrderService.java\n-old\n+new\n```",
        replyCount: 2,
        latestReplyTs: "1765392420.000300",
        reactions: [{ name: "eyes", count: 2, reactedByMe: false }],
        mentionsMe: true,
        codeAnchors: [{ label: "OrderService.java:142", path: "OrderService.java", line: 142, column: null }],
        diffBlocks: [{ title: "Slack Diff: OrderService.java", fileName: "OrderService.java", left: "old", right: "new" }],
        permalink: "https://acme.slack.com/archives/C_ALERTS/p1765392100000100",
      },
    ],
    ...overrides,
  };
}

afterEach(() => {
  delete window.openidea;
});

describe("ChatApp", () => {
  it("renders messages with mrkdwn expansion, code anchors, diff viewer button, reactions, and split thread opener", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<ChatApp initialSnapshot={channelSnapshot()} />);

    expect(screen.getByText("#backend-alerts")).toBeInTheDocument();
    expect(screen.getByText("@You")).toBeInTheDocument();
    expect(screen.getByText(/Checkout 500/)).toBeInTheDocument();

    // Code anchor click -> openLocation
    await user.click(screen.getByRole("button", { name: "OrderService.java:142" }));
    expect(posted).toContainEqual({ op: "openLocation", path: "OrderService.java", line: 142, column: null });

    // Diff block click -> openDiff
    await user.click(screen.getByRole("button", { name: "Open in Diff Viewer" }));
    expect(posted).toContainEqual({
      op: "openDiff",
      title: "Slack Diff: OrderService.java",
      fileName: "OrderService.java",
      left: "old",
      right: "new",
    });

    // Reaction toggle -> toggleReaction
    await user.click(screen.getByRole("button", { name: /:eyes:/ }));
    expect(posted).toContainEqual({ op: "toggleReaction", ts: "1765392100.000100", name: "eyes", add: true });

    // Open thread tab -> split right by default
    await user.click(screen.getByRole("button", { name: /2 replies · Open Thread Tab/ }));
    expect(posted).toContainEqual({
      op: "openThread",
      channelId: "C_ALERTS",
      threadTs: "1765392100.000100",
      split: true,
    });

    // Investigate in Agent header button is removed
    expect(screen.queryByRole("button", { name: "Investigate in Agent" })).toBeNull();
  });

  it("supports Thread replyBroadcast checkbox, AI agent draft banner, @file:line attach, and Enter-to-send", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          tabKey: "th:C_ALERTS:1765392100.000100",
          tabId: "thread",
          kind: "thread",
          threadTs: "1765392100.000100",
          title: "#backend-alerts: Checkout 500",
          draft: { text: "Proposed fix ready in PR #42.", fromAgent: true, replyBroadcast: false },
        })}
      />,
    );

    expect(screen.getByRole("status")).toHaveTextContent(/Drafted by AI Agent/);
    await user.click(screen.getByRole("button", { name: "Acknowledge" }));
    expect(posted).toContainEqual({ op: "clearAgentDraftFlag" });

    // Attach active selection via `+` attach menu — renders formatted inline code pill right inside composer!
    await user.click(screen.getByRole("button", { name: "Attach or insert" }));
    await user.click(screen.getByRole("menuitem", { name: "Attach @file:line" }));
    expect(posted).toContainEqual({ op: "attachActiveSelection" });
    emit({ type: "selectionAttached", snippet: "`OrderService.java:142`" });

    const composer = screen.getByLabelText("Message composer");
    expect(composer.querySelector("code.md-inline-code")).toHaveTextContent("OrderService.java:142");
    expect(composer.textContent).toContain("Proposed fix ready in PR #42.");

    // Check "Also send to #backend-alerts" and send via Enter
    await user.click(screen.getByLabelText("Also send to #backend-alerts"));
    fireEvent.keyDown(composer, { key: "Enter" });
    expect(posted).toContainEqual({
      op: "sendMessage",
      text: "Proposed fix ready in PR #42.\n`OrderService.java:142`",
      replyBroadcast: true,
      unfurlLinks: true,
      dismissedUrls: [],
    });
    expect(composer.textContent?.trim()).toBe("");
  });

  it("supports 1:1 DM presence dot, in-tab Cmd/Ctrl+F find filter, and visibility re-sync", async () => {
    const user = userEvent.setup();
    const { posted, emitTabChange } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          tabKey: "dm:D_ALEX",
          tabId: "dm",
          kind: "dm",
          channelId: "D_ALEX",
          title: "@Alex Rivera",
          online: true,
          messages: [
            {
              ts: "1765392500.000100",
              channelId: "D_ALEX",
              userId: "U_ALEX",
              authorName: "Alex Rivera",
              text: "Pair on retry backoff?",
              replyCount: 0,
              reactions: [],
              mentionsMe: true,
              codeAnchors: [],
              diffBlocks: [],
            },
            {
              ts: "1765392600.000200",
              channelId: "D_ALEX",
              userId: "U_ME",
              authorName: "You",
              text: "Sure, see you at 2pm",
              replyCount: 0,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    expect(screen.getByLabelText("Online")).toBeInTheDocument();

    // Open in-tab find with Ctrl+F
    fireEvent.keyDown(window, { key: "f", ctrlKey: true });
    const findInput = screen.getByLabelText("Filter messages");
    await user.type(findInput, "backoff");
    expect(screen.getByText("1 matches")).toBeInTheDocument();
    expect(screen.queryByText("Sure, see you at 2pm")).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByLabelText("Filter messages")).not.toBeInTheDocument();
    expect(screen.getByText("Sure, see you at 2pm")).toBeInTheDocument();

    // Tab visibility becoming true triggers ready re-sync
    const readyCountBefore = posted.filter((m) => (m as { op?: string }).op === "ready").length;
    emitTabChange({ tabId: "dm", key: "dm:D_ALEX", title: "@Alex Rivera", params: null, visible: true });
    const readyCountAfter = posted.filter((m) => (m as { op?: string }).op === "ready").length;
    expect(readyCountAfter).toBe(readyCountBefore + 1);
  });

  it("renders real profile photos, custom status tooltips, and thread replier mini-avatars", () => {
    installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          kind: "channel",
          userProfiles: {
            U_MAYA: {
              id: "U_MAYA",
              displayName: "Maya Chen",
              title: "SRE On-Call",
              online: true,
              dndSnoozed: false,
              isBot: false,
              avatarDataUrl: "data:image/png;base64,MAYA_IMG",
              statusEmoji: ":headphones:",
              statusText: "On-call triage",
            },
            U_ALEX: {
              id: "U_ALEX",
              displayName: "Alex Rivera",
              title: "Backend Lead",
              online: false,
              dndSnoozed: false,
              isBot: false,
              avatarDataUrl: "data:image/png;base64,ALEX_IMG",
              statusEmoji: ":palm_tree:",
              statusText: "PTO",
            },
          },
          messages: [
            {
              ts: "1765392100.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_MAYA",
              authorName: "Maya Chen",
              text: "Checking the storage metrics now",
              replyCount: 1,
              latestReplyTs: "1765392420.000300",
              replyUsers: ["U_ALEX"],
              reactions: [{ name: "thumbsup", count: 1, reactedByMe: false }],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    expect(screen.getByAltText("Maya Chen")).toHaveAttribute("src", "data:image/png;base64,MAYA_IMG");
    expect(screen.getByLabelText("Status: On-call triage")).toHaveTextContent("🎧");
    expect(screen.getByAltText("Alex Rivera")).toHaveAttribute("src", "data:image/png;base64,ALEX_IMG");
    expect(screen.getByRole("button", { name: /:thumbsup: 1/ })).toHaveTextContent("👍");
  });

  it("supports native Slack @ mention popover with avatars, (you), Enter hint, and serializes to <@U...> on send", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          demoMode: false,
          currentUserId: "U_ME",
          mentionCandidates: [
            {
              id: "U_FARAZ",
              username: "faraz",
              displayName: "Faraz Shaikh",
              online: true,
              dndSnoozed: false,
              isBot: false,
              avatarDataUrl: "data:image/png;base64,FARAZ",
            },
            {
              id: "U_ME",
              username: "dengliu",
              displayName: "Deng Liu",
              online: true,
              dndSnoozed: false,
              isBot: false,
            },
          ],
        })}
      />,
    );

    const composer = screen.getByLabelText("Message composer");
    await user.click(screen.getByRole("button", { name: "Mention someone" }));

    expect(posted).toContainEqual({ op: "loadMentions" });
    expect(screen.getByRole("listbox", { name: "Mention suggestions" })).toBeInTheDocument();
    expect(screen.getByText("Faraz Shaikh")).toBeInTheDocument();
    expect(screen.getByText("Deng Liu (you)")).toBeInTheDocument();
    expect(screen.getByText("Enter")).toBeInTheDocument();

    // Press Enter to pick highlighted Faraz Shaikh -> inserts atomic blue mention pill in send box!
    fireEvent.keyDown(composer, { key: "Enter" });
    const chip = composer.querySelector("span.md-mention");
    expect(chip).toHaveTextContent("@Faraz Shaikh");
    expect(chip).toHaveAttribute("data-slack-mention", "<@U_FARAZ>");

    // Click Send button -> serializes mention pill back to Slack `<@U_FARAZ>` wire format.
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(posted).toContainEqual({
      op: "sendMessage",
      text: "<@U_FARAZ>",
      replyBroadcast: false,
      unfurlLinks: true,
      dismissedUrls: [],
    });
  });

  it("renders live WYSIWYG rich formatting inside the send box (Bold, Lists, Links, Emojis) and serializes to Slack mrkdwn", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          draft: { text: "Check *critical* `PR418`", fromAgent: false, replyBroadcast: false },
        })}
      />,
    );

    const composer = screen.getByLabelText("Message composer");

    // Initial draft hydrates as real WYSIWYG <strong> and <code class="md-inline-code"> inside the editor box!
    expect(composer.querySelector("strong")).toHaveTextContent("critical");
    expect(composer.querySelector("code.md-inline-code")).toHaveTextContent("PR418");

    // Formatting toolbar visible by default and toggled via Aa
    expect(screen.getByRole("toolbar", { name: "Text formatting" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Toggle formatting toolbar" }));
    expect(screen.queryByRole("toolbar", { name: "Text formatting" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Toggle formatting toolbar" }));
    expect(screen.getByRole("toolbar", { name: "Text formatting" })).toBeInTheDocument();

    // Bulleted list button converts current paragraph into live <ul><li> inside the editor box!
    await user.click(screen.getByRole("button", { name: "Bulleted list" }));
    expect(composer.querySelector("ul li")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Bulleted list" })).toHaveAttribute("aria-pressed", "true");

    // Link popover inserts a real styled <a class="md-link"> right inside the editor box!
    await user.click(screen.getByRole("button", { name: "Link" }));
    await user.type(screen.getByLabelText("Link text"), "PR 418");
    await user.type(screen.getByLabelText("Link URL"), "https://github.com/org/repo/pull/418");
    await user.click(screen.getByRole("button", { name: "Save link" }));
    const linkEl = composer.querySelector("a.md-link");
    expect(linkEl).toHaveTextContent("PR 418");
    expect(linkEl).toHaveAttribute("href", "https://github.com/org/repo/pull/418");

    // Emoji picker inserts live emoji directly into the rich composer
    await user.click(screen.getByRole("button", { name: "Emoji" }));
    await user.type(screen.getByLabelText("Search emoji"), "rocket");
    await user.click(screen.getByRole("option", { name: ":rocket:" }));
    expect(composer.textContent).toContain("🚀");

    // Sending serializes rich WYSIWYG nodes cleanly to Slack mrkdwn
    await user.click(screen.getByRole("button", { name: "Send" }));
    const sent = posted.find((p) => (p as { op?: string }).op === "sendMessage") as
      | { text: string }
      | undefined;
    expect(sent?.text).toContain("• ");
    expect(sent?.text).toContain("*critical*");
    expect(sent?.text).toContain("`PR418`");
    expect(sent?.text).toContain("<https://github.com/org/repo/pull/418|PR 418>");
    expect(sent?.text).toContain("🚀");

    // Message add-reaction button opens EmojiPicker and sends toggleReaction
    await user.click(screen.getByRole("button", { name: "Add reaction" }));
    await user.click(screen.getByRole("option", { name: ":fire:" }));
    expect(posted).toContainEqual({
      op: "toggleReaction",
      ts: "1765392100.000100",
      name: "fire",
      add: true,
    });
  });

  it("renders full Markdown & Slack mrkdwn (headings, tables, lists, blockquotes, links, inline code, emojis)", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          messages: [
            {
              ts: "1765399999.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_MAYA",
              authorName: "Maya Chen",
              text: [
                "## Rollout Plan :rocket:",
                "",
                "Please check **critical** `PR418`, _notes_, and ~~old~~ [Design Doc](https://example.com/doc).",
                "",
                "> Canary passed 100% SLO",
                "",
                "- [x] Build image",
                "- [ ] Flip flag",
                "",
                "| Metric | Value |",
                "| --- | --- |",
                "| p99 | 12ms |",
                "",
                "---",
              ].join("\n"),
              replyCount: 0,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("Rollout Plan 🚀");
    expect(screen.getByText("critical").tagName).toBe("STRONG");
    expect(screen.getByText("PR418").tagName).toBe("CODE");
    expect(screen.getByText("notes").tagName).toBe("EM");
    expect(screen.getByText("old").tagName).toBe("DEL");
    expect(screen.getByText("Canary passed 100% SLO")).toBeInTheDocument();
    expect(screen.getByText("Build image")).toBeInTheDocument();
    expect(screen.getByText("12ms")).toBeInTheDocument();

    await user.click(screen.getByRole("link", { name: "Design Doc" }));
    expect(posted).toContainEqual({ op: "openInSlack", url: "https://example.com/doc" });
  });

  it("renders message link unfurl thumbnails and live composer thumbnail preview with dismiss", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          draft: { text: "See <https://github.com/l0ng-ai/openidea/pull/9450|PR #9450>", fromAgent: false, replyBroadcast: false },
          messages: [
            {
              ts: "1765398888.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_MAYA",
              authorName: "Maya Chen",
              text: "Shared <https://youtu.be/dQw4w9WgXcQ>",
              replyCount: 0,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
              attachments: [
                {
                  url: "https://youtu.be/dQw4w9WgXcQ",
                  title: "Release Demo",
                  text: "Walkthrough of Slack tabs",
                  siteName: "YouTube",
                  color: "#ff0000",
                  thumbDataUrl: "data:image/png;base64,YT_THUMB",
                },
              ],
            },
          ],
        })}
      />,
    );

    // Message unfurl card renders thumbnail image and clickable title
    expect(screen.getByAltText("Release Demo")).toHaveAttribute("src", "data:image/png;base64,YT_THUMB");
    await user.click(screen.getByRole("link", { name: "Release Demo" }));
    expect(posted).toContainEqual({ op: "openInSlack", url: "https://youtu.be/dQw4w9WgXcQ" });

    // Host pushes live composer link preview card with image thumbnail
    emit({
      type: "linkPreview",
      preview: {
        url: "https://github.com/l0ng-ai/openidea/pull/9450",
        title: "feat: keyed web tabs (#9450)",
        siteName: "GitHub",
        color: "#24292f",
        imageDataUrl: "data:image/png;base64,GH_OG",
      },
    });
    expect(screen.getByAltText("feat: keyed web tabs (#9450)")).toHaveAttribute(
      "src",
      "data:image/png;base64,GH_OG",
    );

    // Dismissing composer preview suppresses unfurlLinks on send
    await user.click(screen.getByRole("button", { name: "Remove link preview" }));
    expect(screen.queryByAltText("feat: keyed web tabs (#9450)")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(posted).toContainEqual({
      op: "sendMessage",
      text: "See <https://github.com/l0ng-ai/openidea/pull/9450|PR #9450>",
      replyBroadcast: false,
      unfurlLinks: false,
      dismissedUrls: ["https://github.com/l0ng-ai/openidea/pull/9450"],
    });
  });

  it("renders horizontal preview cards for multiple URLs with per-card dismiss and unavailable cleanup", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          draft: {
            text: [
              "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/",
              "https://msi.datadoghq.com/s/private-dash",
              "https://www.youtube.com/watch?v=Rnwi4jhwDlM&list=PLHFvt47dEyHo",
            ].join("\n"),
            fromAgent: false,
            replyBroadcast: false,
          },
        })}
      />,
    );

    // Emit previews for URL 1 and URL 3, and unavailable for private SSO URL 2.
    emit({
      type: "linkPreview",
      preview: {
        url: "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/",
        title: "RL infrastructure at Microsoft AI",
        siteName: "Microsoft AI",
        imageDataUrl: "data:image/jpeg;base64,MSAI",
      },
    });
    emit({
      type: "linkPreviewUnavailable",
      url: "https://msi.datadoghq.com/s/private-dash",
    });
    emit({
      type: "linkPreview",
      preview: {
        url: "https://www.youtube.com/watch?v=Rnwi4jhwDlM&list=PLHFvt47dEyHo",
        title: "Welcome to Cloud Native University",
        siteName: "YouTube",
        authorName: "CNCF",
        thumbDataUrl: "data:image/jpeg;base64,YT",
      },
    });

    // Both valid cards appear side-by-side in the multi-card strip; SSO URL does not spin forever.
    expect(screen.getByAltText("RL infrastructure at Microsoft AI")).toBeInTheDocument();
    expect(screen.getByAltText("Welcome to Cloud Native University")).toBeInTheDocument();
    expect(screen.queryByText("Loading link preview…")).not.toBeInTheDocument();

    // Dismiss ONLY the first card -> second card stays, and Send sends unfurlLinks: true + dismissedUrls: [URL1].
    const dismissButtons = screen.getAllByRole("button", { name: "Remove link preview" });
    expect(dismissButtons).toHaveLength(2);
    await user.click(dismissButtons[0]!);
    expect(screen.queryByAltText("RL infrastructure at Microsoft AI")).not.toBeInTheDocument();
    expect(screen.getByAltText("Welcome to Cloud Native University")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(posted).toContainEqual({
      op: "sendMessage",
      text: [
        "https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/",
        "https://msi.datadoghq.com/s/private-dash",
        "https://www.youtube.com/watch?v=Rnwi4jhwDlM&list=PLHFvt47dEyHo",
      ].join("\n"),
      replyBroadcast: false,
      unfurlLinks: true,
      dismissedUrls: ["https://microsoft.ai/news/rl-infrastructure-at-microsoft-ai/"],
    });
  });

  it("supports Cmd/Ctrl +=/- and 0 to scale chat font size only (never zooming root/icons/avatars)", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    const { container } = render(<ChatApp initialSnapshot={channelSnapshot()} />);
    const root = container.querySelector(".chat-root") as HTMLElement;

    expect(root.style.getPropertyValue("--chat-font-size")).toBe("13px");

    // Cmd+= increases font size by 1px and persists via setChatFontSize
    fireEvent.keyDown(window, { key: "=", code: "Equal", metaKey: true });
    expect(root.style.getPropertyValue("--chat-font-size")).toBe("14px");
    expect(posted).toContainEqual({ op: "setChatFontSize", fontSize: 14 });
    expect(screen.getByRole("status")).toHaveTextContent("14px");
    expect(document.documentElement.style.zoom || "").toBe("");

    // Cmd+= again -> 15px
    fireEvent.keyDown(window, { key: "+", code: "Equal", metaKey: true, shiftKey: true });
    expect(root.style.getPropertyValue("--chat-font-size")).toBe("15px");

    // Cmd+- decreases back to 14px
    fireEvent.keyDown(window, { key: "-", code: "Minus", metaKey: true });
    expect(root.style.getPropertyValue("--chat-font-size")).toBe("14px");
    expect(posted).toContainEqual({ op: "setChatFontSize", fontSize: 14 });

    // Host View->Zoom fontZoomDelta clears root.style.zoom (so icons/avatars never zoom) and steps text size
    document.documentElement.style.zoom = "1.08";
    fireEvent(
      window,
      new MessageEvent("message", { data: { tag: "openidea-view", fontZoomDelta: 1 } }),
    );
    expect(document.documentElement.style.zoom).toBe("");
    expect(root.style.getPropertyValue("--chat-font-size")).toBe("15px");

    // Reset button (or Cmd+0) returns to default 13px and persists null
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(root.style.getPropertyValue("--chat-font-size")).toBe("13px");
    expect(posted).toContainEqual({ op: "setChatFontSize", fontSize: null });
  });

  it("supports end-to-end inline Connect GitHub Device Flow and swaps into rich PR preview card", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    const prUrl = "https://github.com/infinity-microsoft/mango/pull/57331";

    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          draft: { text: prUrl, fromAgent: false, replyBroadcast: false },
        })}
      />,
    );

    // 1. Host detects private GitHub PR -> renders inline Connect GitHub card (no intrusive modal).
    emit({
      type: "linkPreview",
      preview: {
        url: prUrl,
        siteName: "GitHub",
        title: "infinity-microsoft/mango#57331",
        color: "#24292f",
        authProvider: "github",
        authPrompt: "Sign in to GitHub to preview infinity-microsoft/mango#57331",
      },
    });
    expect(screen.getByText("Sign in to GitHub to preview infinity-microsoft/mango#57331")).toBeInTheDocument();

    // 2. User clicks Connect GitHub -> sends connectProvider op to plugin.
    await user.click(screen.getByRole("button", { name: "Connect GitHub" }));
    expect(posted).toContainEqual({
      op: "connectProvider",
      provider: "github",
      url: prUrl,
    });

    // 3. Host emits pending Device Flow code -> card shows code, Copy, Open Browser, and Cancel buttons.
    emit({
      type: "providerAuth",
      state: {
        provider: "github",
        status: "pending",
        url: prUrl,
        userCode: "WDJB-MJHT",
        verificationUri: "https://github.com/login/device",
        message: "Code copied to clipboard — paste it in your browser to authorize.",
      },
    });
    expect(screen.getByLabelText("Device authorization code")).toHaveTextContent("WDJB-MJHT");

    await user.click(screen.getByRole("button", { name: "Copy code" }));
    expect(posted).toContainEqual({ op: "copyText", text: "WDJB-MJHT" });

    await user.click(screen.getByRole("button", { name: "Open Browser" }));
    expect(posted).toContainEqual({ op: "openInSlack", url: "https://github.com/login/device" });

    // 4. User finishes authorizing in browser -> host saves token to Keychain & pushes rich PR card!
    emit({
      type: "providerAuth",
      state: { provider: "github", status: "connected", url: prUrl },
    });
    emit({
      type: "linkPreview",
      preview: {
        url: prUrl,
        siteName: "GitHub",
        title: "#57331 fix(local-path-provisioner): bound runtime",
        badge: "Open",
        authorName: "@dengliu_microsoft",
        fields: ["+12 -0", "2 files", "fix/pv-cleanup -> main"],
        color: "#1a7f37",
        footer: "infinity-microsoft/mango",
        thumbDataUrl: "data:image/png;base64,AUTHOR_AVATAR",
      },
    });

    expect(screen.queryByRole("button", { name: "Connect GitHub" })).not.toBeInTheDocument();
    expect(screen.getByText("#57331 fix(local-path-provisioner): bound runtime")).toBeInTheDocument();
    expect(screen.getByText("Open")).toBeInTheDocument();
    expect(screen.getByText("+12 -0")).toBeInTheDocument();
    expect(screen.getByText("2 files")).toBeInTheDocument();
    expect(screen.getByAltText("#57331 fix(local-path-provisioner): bound runtime")).toHaveAttribute(
      "src",
      "data:image/png;base64,AUTHOR_AVATAR",
    );
  });

  it("extracts bare github.com/owner/repo URLs and renders non-blocking inline Datadog Connect card without bogus Load thumbnail button", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    const ddUrl = "https://msi.datadoghq.com/s/bfce9af8-fe0d-11f0-b87b-2a3a916c815e/2h7-85e-asn";

    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          draft: {
            text: `github.com/infinity-microsoft/mango/pull/57331 ${ddUrl}`,
            fromAgent: false,
            replyBroadcast: false,
          },
        })}
      />,
    );

    // Bare github.com/... URL must normalize to https:// and trigger fetchLinkPreview.
    await vi.waitFor(() => {
      expect(posted).toContainEqual({
        op: "fetchLinkPreview",
        url: "https://github.com/infinity-microsoft/mango/pull/57331",
      });
      expect(posted).toContainEqual({
        op: "fetchLinkPreview",
        url: ddUrl,
      });
    });

    // Datadog /s/ card without keys shows Connect Datadog + Open in Browser (never bogus Load thumbnail).
    emit({
      type: "linkPreview",
      preview: {
        url: ddUrl,
        siteName: "Datadog",
        title: "Share Link (msi.datadoghq.com)",
        color: "#632ca6",
        authProvider: "datadog",
        authPrompt: "Connect Datadog API keys to preview Share Link (msi.datadoghq.com)",
      },
    });
    expect(screen.queryByRole("button", { name: "Load thumbnail" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Connect Datadog" }));
    expect(posted).toContainEqual({
      op: "connectProvider",
      provider: "datadog",
      url: ddUrl,
    });

    // Pending OAuth state shows waiting prompt + Open Browser + Cancel (zero API key inputs!).
    emit({
      type: "providerAuth",
      state: {
        provider: "datadog",
        status: "pending",
        url: ddUrl,
        verificationUri: "https://msi.datadoghq.com/oauth2/v1/authorize?client_id=dd-dcr",
        message: "Opened Datadog in your browser — click Authorize to connect (no API keys needed).",
      },
    });
    expect(screen.queryByLabelText("Datadog API Key")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Browser" }));
    expect(posted).toContainEqual({
      op: "openInSlack",
      url: "https://msi.datadoghq.com/oauth2/v1/authorize?client_id=dd-dcr",
    });

    // Connected Datadog widget chart renders full-width chart preview in the composer without bogus Load thumbnail button.
    emit({
      type: "providerAuth",
      state: { provider: "datadog", status: "connected", url: ddUrl },
    });
    emit({
      type: "linkPreview",
      preview: {
        url: ddUrl,
        siteName: "Datadog",
        title: "Active pv-cleanup Jobs",
        badge: "Timeseries",
        fields: ["Latest 42", "Max 42", "30d"],
        color: "#632ca6",
        imageUrl: "datadog-chart://dash-vdq-4501",
        imageDataUrl: "data:image/svg+xml;base64,PHN2Zy8+",
      },
    });
    expect(screen.queryByRole("button", { name: "Load thumbnail" })).not.toBeInTheDocument();
    expect(screen.getByAltText("Active pv-cleanup Jobs")).toHaveAttribute(
      "src",
      "data:image/svg+xml;base64,PHN2Zy8+",
    );
  });

  it("renders Slack-style hover quick actions (✅ 👀 🙌, Reply in thread, ⋮ menu) with Copy link, inline Edit, and Delete confirmation", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          currentUserId: "U_ME",
          workspaceUrl: "https://microsoft-ai.enterprise.slack.com/",
          messages: [
            {
              ts: "1765392100.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_MAYA",
              authorName: "Maya Chen",
              text: "CPU pinning rollout starts today",
              replyCount: 0,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
              permalink: "https://microsoft-ai.enterprise.slack.com/archives/C_ALERTS/p1765392100000100",
            },
            {
              ts: "1765392200.000200",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_ME",
              authorName: "Deng Liu",
              text: "Original status update",
              replyCount: 0,
              reactions: [{ name: "eyes", count: 1, reactedByMe: true }],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    const toolbars = screen.getAllByRole("toolbar", { name: "Message actions" });
    expect(toolbars).toHaveLength(2);

    // 1. Quick reactions on Maya's message (✅ adds; Reply in thread opens thread).
    const mayaCompleted = toolbars[0]!.querySelector('button[aria-label="Completed"]') as HTMLButtonElement;
    await user.click(mayaCompleted);
    expect(posted).toContainEqual({
      op: "toggleReaction",
      ts: "1765392100.000100",
      name: "white_check_mark",
      add: true,
    });

    const mayaReply = toolbars[0]!.querySelector('button[aria-label="Reply in thread"]') as HTMLButtonElement;
    await user.click(mayaReply);
    expect(posted).toContainEqual({
      op: "openThread",
      channelId: "C_ALERTS",
      threadTs: "1765392100.000100",
      split: true,
    });

    // 2. Other user's `⋮` menu has Copy link / Copy message, but NO Edit or Delete!
    const mayaMore = toolbars[0]!.querySelector('button[aria-label="More actions"]') as HTMLButtonElement;
    await user.click(mayaMore);
    expect(screen.queryByRole("menuitem", { name: /Edit message/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: /Delete message/ })).not.toBeInTheDocument();
    await user.click(screen.getByRole("menuitem", { name: /Copy link/ }));
    expect(posted).toContainEqual({
      op: "copyText",
      text: "https://microsoft-ai.enterprise.slack.com/archives/C_ALERTS/p1765392100000100",
    });
    expect(screen.getByText("Link copied")).toBeInTheDocument();

    // 3. Clicking active quick reaction (👀) on own message toggles it OFF.
    const ownEyes = toolbars[1]!.querySelector('button[aria-label="Taking a look"]') as HTMLButtonElement;
    await user.click(ownEyes);
    expect(posted).toContainEqual({
      op: "toggleReaction",
      ts: "1765392200.000200",
      name: "eyes",
      add: false,
    });

    // 4. Own message `⋮` menu supports Copy link (auto-built permalink), inline Edit message, and Delete confirmation!
    await user.click(screen.getAllByRole("button", { name: "More actions" })[1]!);
    await user.click(screen.getByRole("menuitem", { name: /Copy link/ }));
    expect(posted).toContainEqual({
      op: "copyText",
      text: "https://microsoft-ai.enterprise.slack.com/archives/C_ALERTS/p1765392200000200",
    });

    await user.click(screen.getAllByRole("button", { name: "More actions" })[1]!);
    await user.click(screen.getByRole("menuitem", { name: /Edit message/ }));
    const editBox = screen.getByLabelText("Edit message");
    expect(editBox).toHaveValue("Original status update");
    await user.clear(editBox);
    await user.type(editBox, "Updated status update");
    await user.click(screen.getByRole("button", { name: "Save Changes" }));
    expect(posted).toContainEqual({
      op: "editMessage",
      ts: "1765392200.000200",
      text: "Updated status update",
    });

    await user.click(screen.getAllByRole("button", { name: "More actions" })[1]!);
    await user.click(screen.getByRole("menuitem", { name: /Delete message/ }));
    expect(screen.getByRole("alertdialog", { name: "Confirm delete message" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(posted).toContainEqual({
      op: "deleteMessage",
      ts: "1765392200.000200",
    });
  });

  it("renders workspace custom emoji images, custom aliases, :thread:, and skin-tone modifiers in messages and reactions", () => {
    installBridge();
    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          customEmojis: {
            ty: "data:image/png;base64,TY_PNG",
            thanks_alias: "alias:pray",
          },
          messages: [
            {
              ts: "1765393000.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_ALEX",
              authorName: "Alex Rivera",
              text: "PR review :thread: :ty: :thanks_alias: :thumbsup::skin-tone-3:",
              replyCount: 0,
              reactions: [
                { name: "ty", count: 2, reactedByMe: false },
                { name: "thanks_alias", count: 1, reactedByMe: false },
                { name: "thumbsup::skin-tone-3", count: 3, reactedByMe: false },
              ],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    // Custom `:ty:` renders as image both in message body and in the reaction pill.
    const tyImages = screen.getAllByAltText(":ty:");
    expect(tyImages).toHaveLength(2);
    for (const img of tyImages) {
      expect(img).toHaveAttribute("src", "data:image/png;base64,TY_PNG");
    }

    // `:thread:` renders as 🧵, `thanks_alias` (`alias:pray`) renders as 🙏, skin tone renders 👍🏼.
    expect(screen.getByText("🧵")).toBeInTheDocument();
    expect(screen.getAllByText("🙏")).toHaveLength(2);
    expect(screen.getAllByText("👍🏼")).toHaveLength(2);
  });

  it("jumps from a thread header title/subtitle back to the parent channel and scrolls/highlights the thread root message", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    const { unmount } = render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          tabKey: "th:C_STORAGE:1765392100.000100",
          tabId: "thread",
          kind: "thread",
          channelId: "C_STORAGE",
          channelName: "#storage-internal",
          threadTs: "1765392100.000100",
          title: "#storage-internal: Tachyon nightly tests",
          subtitle: "3 replies in #storage-internal",
        })}
      />,
    );

    const titleJumpBtn = screen.getByRole("button", {
      name: /#storage-internal\s*:\s*Tachyon nightly tests/,
    });
    await user.click(titleJumpBtn);
    expect(posted).toContainEqual({
      op: "openParentChannel",
      channelId: "C_STORAGE",
      messageTs: "1765392100.000100",
    });

    const subJumpBtn = screen.getByRole("button", { name: "3 replies in #storage-internal" });
    await user.click(subJumpBtn);
    expect(posted.filter((p: any) => p.op === "openParentChannel")).toHaveLength(2);
    unmount();

    // Parent channel tab receiving `scrollToMessage` scrolls target message into view and highlights it.
    const { emit } = installBridge();
    const scrollIntoViewSpy = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoViewSpy;
    const { container } = render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          tabKey: "ch:C_STORAGE",
          tabId: "channel",
          kind: "channel",
          channelId: "C_STORAGE",
          channelName: "#storage-internal",
          title: "#storage-internal",
          messages: [
            {
              ts: "1765392100.000100",
              channelId: "C_STORAGE",
              threadTs: null,
              userId: "U_ALEX",
              authorName: "Bingyu Shen",
              text: "Tachyon nightly tests and release qualification",
              replyCount: 3,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
            {
              ts: "1765399999.000900",
              channelId: "C_STORAGE",
              threadTs: null,
              userId: "U_ME",
              authorName: "Deng Liu",
              text: "Latest message much later",
              replyCount: 0,
              reactions: [],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    scrollIntoViewSpy.mockClear();
    emit({ type: "scrollToMessage", ts: "1765392100.000100" });

    await vi.waitFor(() => {
      const targetArticle = container.querySelector('article[data-msg-ts="1765392100.000100"]');
      expect(targetArticle).toHaveClass("jump-highlight");
    });
    expect(scrollIntoViewSpy).toHaveBeenCalledWith({ behavior: "smooth", block: "center" });
  });

  it("renders multi-line channel topic mrkdwn with resolved @mentions, custom emojis, and clickable links", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    const { container } = render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          title: "#sq-pi-sc-hpc-storage",
          subtitle:
            "Page via <https://dd.example/oncall|DD> for critical issues (24/7) :oncall:\nPrimary: <@U0B50UMHX7X> | Secondary: <@U0BL5D4A5ND> | Shadow <@U0CBN9HDDKQ>",
          users: {
            U0B50UMHX7X: "Faraz Shaikh",
            U0BL5D4A5ND: "Haram Kim",
            U0CBN9HDDKQ: "Deng Liu",
          },
          customEmojis: {
            oncall: "data:image/png;base64,ONCALL_PNG",
          },
        })}
      />,
    );

    const topicEl = container.querySelector(".chat-header-topic");
    expect(topicEl).not.toBeNull();
    expect(topicEl?.textContent).not.toContain("<@U0B50UMHX7X>");
    expect(topicEl?.textContent).toContain("@Faraz Shaikh");
    expect(topicEl?.textContent).toContain("@Haram Kim");
    expect(topicEl?.textContent).toContain("@Deng Liu");
    expect(topicEl?.querySelectorAll("br")).toHaveLength(1);
    expect(topicEl?.querySelector('img[alt=":oncall:"]')).toHaveAttribute(
      "src",
      "data:image/png;base64,ONCALL_PNG",
    );

    await user.click(screen.getByRole("link", { name: "DD" }));
    expect(posted).toContainEqual({ op: "openInSlack", url: "https://dd.example/oncall" });
  });

  it("loads older messages on top button click or scroll-near-top, anchors scroll position, and shows beginning marker when exhausted", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    const initial = channelSnapshot({
      demoMode: false,
      hasMoreOlder: true,
      title: "#sq-pi-sc-hpc-storage",
      messages: [
        {
          ts: "1765392100.000100",
          channelId: "C_ALERTS",
          threadTs: null,
          userId: "U_ALEX",
          authorName: "Alex Rivera",
          text: "Current oldest loaded message",
          replyCount: 0,
          reactions: [],
          mentionsMe: false,
          codeAnchors: [],
          diffBlocks: [],
        },
        {
          ts: "1765392200.000200",
          channelId: "C_ALERTS",
          threadTs: null,
          userId: "U_ME",
          authorName: "Deng Liu",
          text: "Newest message",
          replyCount: 0,
          reactions: [],
          mentionsMe: false,
          codeAnchors: [],
          diffBlocks: [],
        },
      ],
    });
    render(<ChatApp initialSnapshot={initial} />);

    // 1. Clicking "Load older messages" sends loadOlderMessages with the oldest ts and enters loading state.
    const loadBtn = screen.getByRole("button", { name: "Load older messages" });
    await user.click(loadBtn);
    expect(posted).toContainEqual({
      op: "loadOlderMessages",
      beforeTs: "1765392100.000100",
    });
    expect(screen.getByRole("button", { name: "Loading earlier messages…" })).toBeDisabled();

    // 2. Host prepends an older page and keeps hasMoreOlder=true -> loading clears and older message appears above.
    const olderMsg = {
      ts: "1765000000.000100",
      channelId: "C_ALERTS",
      threadTs: null,
      userId: "U_ALEX",
      authorName: "Alex Rivera",
      text: "Earlier March 26 message",
      replyCount: 0,
      reactions: [],
      mentionsMe: false,
      codeAnchors: [],
      diffBlocks: [],
    };
    emit({
      type: "state",
      snapshot: {
        ...initial,
        hasMoreOlder: true,
        messages: [olderMsg, ...initial.messages],
      },
    });
    expect(await screen.findByText("Earlier March 26 message")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Load older messages" })).toBeEnabled();

    // 3. Scrolling near the top of an overflowing stream auto-requests the next older page.
    const stream = screen.getByRole("log", { name: "#sq-pi-sc-hpc-storage" });
    Object.defineProperty(stream, "scrollHeight", { value: 1200, configurable: true });
    Object.defineProperty(stream, "clientHeight", { value: 400, configurable: true });
    stream.scrollTop = 40;
    fireEvent.scroll(stream);
    expect(posted).toContainEqual({
      op: "loadOlderMessages",
      beforeTs: "1765000000.000100",
    });

    // 4. When Slack reports hasMoreOlder=false, button disappears and beginning banner renders.
    emit({
      type: "state",
      snapshot: {
        ...initial,
        hasMoreOlder: false,
        messages: [olderMsg, ...initial.messages],
      },
    });
    expect(screen.queryByRole("button", { name: /older messages/i })).toBeNull();
    expect(screen.getByText("Beginning of #sq-pi-sc-hpc-storage")).toBeInTheDocument();
  });

  it("renders native Slack quoted thread permalink card with avatar, emojis, and in-IDE open action", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    const permalink = "https://microsoft-ai.enterprise.slack.com/archives/C0ALG8PC91B/p1796248596630519";
    const snap = channelSnapshot({
      userProfiles: {
        U_SRINATH: {
          id: "U_SRINATH",
          displayName: "Srinath Premachandran",
          online: false,
          dndSnoozed: false,
          isBot: false,
          avatarDataUrl: "data:image/png;base64,SRINATH_AVATAR",
        },
      },
      customEmojis: {
        storage: "data:image/png;base64,STORAGE_PNG",
      },
      messages: [
        {
          ts: "1797047134.546829",
          channelId: "D0CBS5CB2HX",
          threadTs: null,
          userId: "U_ME",
          authorName: "Deng Liu",
          text: `<${permalink}>`,
          replyCount: 0,
          reactions: [],
          mentionsMe: false,
          codeAnchors: [],
          diffBlocks: [],
          attachments: [
            {
              url: permalink,
              title: "Thread in #sq-pi-sc-hpc-storage",
              text: "MIV Storage Capacity Updates 12/2/26 :thread: :storage:",
              siteName: "#sq-pi-sc-hpc-storage",
              authorName: "Srinath Premachandran",
              isSlackQuote: true,
              quoteChannelId: "C0ALG8PC91B",
              quoteChannelName: "#sq-pi-sc-hpc-storage",
              quoteMessageTs: "1796248596.630519",
              quoteThreadTs: "1796248596.630519",
              quoteUserId: "U_SRINATH",
              quoteReplyCount: 4,
            },
          ],
        },
      ],
    });
    render(<ChatApp initialSnapshot={snap} />);

    const card = screen.getByRole("region", { name: "Quoted thread from Srinath Premachandran" });
    expect(card).toHaveTextContent("Srinath Premachandran");
    expect(card).toHaveTextContent("Thread in #sq-pi-sc-hpc-storage");
    expect(card).toHaveTextContent("MIV Storage Capacity Updates 12/2/26 🧵");
    expect(card.querySelector('img[alt=":storage:"]')).toHaveAttribute(
      "src",
      "data:image/png;base64,STORAGE_PNG",
    );

    await user.click(screen.getByRole("button", { name: "View thread (4 replies)" }));
    expect(posted).toContainEqual({ op: "openInSlack", url: permalink });
  });

  it("shows native Slack dark reaction hover popover with large emoji and resolved reactor names, and lazily resolves unknown reactors", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();

    // Verify natural Slack English formatting across counts & self-reaction positions.
    expect(
      formatReactionActorsText(
        { count: 1, reactedByMe: true, users: ["U_ME"] },
        "U_ME",
        {},
        {},
      ),
    ).toBe("You");
    expect(
      formatReactionActorsText(
        { count: 4, reactedByMe: true, users: ["U_B", "U_S", "U_ME", "U_H"] },
        "U_ME",
        { U_B: "Bingyu Shen", U_S: "Srinath Premachandran", U_H: "Haram Kim" },
        {},
      ),
    ).toBe("Bingyu Shen, Srinath Premachandran, you, and Haram Kim");

    render(
      <ChatApp
        initialSnapshot={channelSnapshot({
          currentUserId: "U_ME",
          users: {
            U_B: "Bingyu Shen",
            U_S: "Srinath Premachandran",
            U_H: "Haram Kim",
          },
          customEmojis: {
            ty: "data:image/png;base64,TY_EMOJI",
          },
          messages: [
            {
              ts: "1765392100.000100",
              channelId: "C_ALERTS",
              threadTs: null,
              userId: "U_B",
              authorName: "Bingyu Shen",
              text: "Thanks everyone!",
              replyCount: 0,
              reactions: [
                {
                  name: "ty",
                  count: 4,
                  reactedByMe: true,
                  users: ["U_B", "U_S", "U_ME", "U_H"],
                },
                {
                  name: "eyes",
                  count: 2,
                  reactedByMe: false,
                  users: [],
                },
              ],
              mentionsMe: false,
              codeAnchors: [],
              diffBlocks: [],
            },
          ],
        })}
      />,
    );

    const tyPill = screen.getByRole("button", { name: ":ty: 4" });
    await user.hover(tyPill);

    const tooltip = screen.getByRole("tooltip");
    expect(tooltip).toHaveTextContent(
      "Bingyu Shen, Srinath Premachandran, you, and Haram Kim reacted with :ty:",
    );
    expect(tooltip.querySelector("img.reaction-popover-custom-img")).toHaveAttribute(
      "src",
      "data:image/png;base64,TY_EMOJI",
    );
    // All 4 reactors were already resolved, so no redundant backend call is fired.
    expect(posted.filter((p) => (p as { op?: string }).op === "resolveReactionUsers")).toHaveLength(0);

    await user.unhover(tyPill);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    // Hovering a cached reaction missing reactor IDs triggers lazy `resolveReactionUsers` once!
    const eyesPill = screen.getByRole("button", { name: ":eyes: 2" });
    await user.hover(eyesPill);
    expect(screen.getByRole("tooltip")).toHaveTextContent("2 people reacted with :eyes:");
    expect(posted).toContainEqual({
      op: "resolveReactionUsers",
      ts: "1765392100.000100",
      name: "eyes",
    });
  });

  it("renders native Slack inline Canvas pill (resolving bare F0... IDs) and collapsible rich Canvas preview card with formatted body", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    const canvasUrl = "https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F0CS1554Y8Z";
    const snap = channelSnapshot({
      messages: [
        {
          ts: "1797047200.000100",
          channelId: "C_ALERTS",
          threadTs: null,
          userId: "U_DANIEL",
          authorName: "Daniel Ahlin",
          text: "RFC: We can't have a Node Condition per assessment as before F0CS1554Y8Z proposes a grouping, comments please.",
          replyCount: 1,
          reactions: [],
          mentionsMe: false,
          codeAnchors: [],
          diffBlocks: [],
          attachments: [
            {
              url: canvasUrl,
              title: "mstreamer NodeCondition grouping proposal",
              siteName: "Canvas",
              badge: "Canvas",
              isFile: true,
              fileId: "F0CS1554Y8Z",
              canvasPreviewMarkdown: [
                "Related: [mstreamer assessments](https://microsoft-ai.enterprise.slack.com/docs/E06TQF57079/F0OTHER123), which lists assessments.",
                "",
                "## Why",
                "",
                "Every GPU node now carries 36 to 37 `Mstreamer*` NodeConditions.",
                "",
                "| Cluster (GPU nodes) | Mstreamer* conditions |",
                "| --- | --- |",
                "| gb | 36 |",
              ].join("\n"),
            },
          ],
        },
      ],
    });
    render(<ChatApp initialSnapshot={snap} />);

    // Bare `F0CS1554Y8Z` in prose resolves to clickable inline Canvas pill with the real title!
    expect(screen.queryByText(/F0CS1554Y8Z/)).not.toBeInTheDocument();
    const inlinePill = document.querySelector("button.md-canvas-pill");
    expect(inlinePill).toHaveTextContent("mstreamer NodeCondition grouping proposal");

    // Native Slack collapsible Canvas preview card renders rich Markdown body (heading, inline code, table).
    const card = screen.getByRole("region", {
      name: "Canvas preview: mstreamer NodeCondition grouping proposal",
    });
    expect(card).toHaveTextContent("Why");
    expect(card).toHaveTextContent("Mstreamer*");
    expect(card).toHaveTextContent("Cluster (GPU nodes)");

    // Clicking the card header opens the Canvas directly inside an OpenIDEA editor tab!
    await user.click(card.querySelector(".slack-canvas-card-header") as HTMLElement);
    expect(posted).toContainEqual({
      op: "openFile",
      fileId: "F0CS1554Y8Z",
      url: canvasUrl,
      split: true,
    });

    // Clicking `Canvas` toggle collapses and re-expands the preview card.
    const toggle = screen.getByRole("button", { name: "Canvas" });
    await user.click(toggle);
    expect(
      screen.queryByRole("region", {
        name: "Canvas preview: mstreamer NodeCondition grouping proposal",
      }),
    ).not.toBeInTheDocument();
    await user.click(toggle);
    expect(
      screen.getByRole("region", {
        name: "Canvas preview: mstreamer NodeCondition grouping proposal",
      }),
    ).toBeInTheDocument();
  });
});
