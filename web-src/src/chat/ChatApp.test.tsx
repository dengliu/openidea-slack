import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { OpenIdeaTabSnapshot, TabSnapshot } from "../shared/types";
import { ChatApp } from "./ChatApp";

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
    expect(screen.getByText(/@You Checkout 500/)).toBeInTheDocument();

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

    // Investigate in Agent button
    await user.click(screen.getByRole("button", { name: "Investigate in Agent" }));
    expect(posted).toContainEqual({ op: "investigateInAgent" });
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

    // Attach active selection
    await user.click(screen.getByRole("button", { name: "Attach @file:line" }));
    expect(posted).toContainEqual({ op: "attachActiveSelection" });
    emit({ type: "selectionAttached", snippet: "`OrderService.java:142`" });

    const composer = screen.getByLabelText("Message composer");
    expect(composer).toHaveValue("Proposed fix ready in PR #42.\n\n`OrderService.java:142`");

    // Check "Also send to #backend-alerts"
    await user.click(screen.getByLabelText("Also send to #backend-alerts"));
    fireEvent.keyDown(composer, { key: "Enter" });
    expect(posted).toContainEqual({
      op: "sendMessage",
      text: "Proposed fix ready in PR #42.\n\n`OrderService.java:142`",
      replyBroadcast: true,
    });
    expect(composer).toHaveValue("");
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
});
