import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { SidebarSnapshot } from "../shared/types";
import { SidebarApp } from "./SidebarApp";

function installBridge() {
  const posted: unknown[] = [];
  let listener: ((raw: string) => void) | null = null;
  window.openidea = {
    postMessage: vi.fn((text: string) => posted.push(JSON.parse(text))),
    onMessage: vi.fn((fn: (text: string) => void) => {
      listener = fn;
    }),
    theme: { dark: false, vars: {} },
    onThemeChange: vi.fn(),
  };
  return {
    posted,
    emit(payload: unknown) {
      act(() => {
        listener?.(JSON.stringify(payload));
      });
    },
  };
}

function demoSnapshot(overrides: Partial<SidebarSnapshot> = {}): SidebarSnapshot {
  return {
    authenticated: true,
    demoMode: true,
    hasAppToken: true,
    syncMode: "demo",
    dndEnabled: false,
    totalMentions: 3,
    totalUnread: 4,
    activeTabKey: "ch:C_ALERTS",
    openTabKeys: ["ch:C_ALERTS"],
    workspace: {
      teamId: "T1",
      teamName: "Acme Engineering",
      teamUrl: "https://acme.slack.com",
      userId: "U_ME",
      userName: "you",
    },
    channels: [
      {
        id: "C_ALERTS",
        kind: "channel",
        name: "#backend-alerts",
        topic: "Prod alerts",
        online: false,
        unreadCount: 2,
        mentionCount: 1,
        isRepoChannel: true,
        isPinned: true,
        isMuted: false,
      },
      {
        id: "C_REVIEWS",
        kind: "privateChannel",
        name: "#pr-reviews",
        topic: "Reviews",
        online: false,
        unreadCount: 1,
        mentionCount: 0,
        isRepoChannel: false,
        isPinned: false,
        isMuted: false,
      },
    ],
    threads: [
      {
        channelId: "C_ALERTS",
        channelName: "#backend-alerts",
        threadTs: "1700.1",
        rootAuthor: "Maya Chen",
        rootPreview: "NullPointerException in OrderService.java:142",
        replyCount: 2,
        latestReplyTs: "1700.3",
        unreadCount: 1,
        mentionCount: 1,
        isPinned: false,
        isMuted: false,
      },
    ],
    dms: [
      {
        id: "D_ALEX",
        kind: "dm",
        name: "@Alex Rivera",
        online: true,
        unreadCount: 1,
        mentionCount: 1,
        isRepoChannel: false,
        isPinned: true,
        isMuted: false,
      },
    ],
    ...overrides,
  };
}

afterEach(() => {
  delete window.openidea;
});

describe("SidebarApp", () => {
  it("renders onboarding actions when unauthenticated and dispatches Session Sign-In, OAuth, Settings, and Demo", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<SidebarApp initialSnapshot={demoSnapshot({ authenticated: false, demoMode: false, syncMode: "disconnected" })} />);

    expect(screen.getByText("Connect Slack to OpenIDEA")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Sign In (Browser / Enterprise Grid Session)" }));
    await user.click(screen.getByRole("button", { name: "Sign In with Slack OAuth" }));
    await user.click(screen.getByRole("button", { name: "Configure Secrets & Workspace Host" }));
    await user.click(screen.getByRole("button", { name: "Explore Demo Workspace" }));

    expect(posted).toContainEqual({ op: "ready" });
    expect(posted).toContainEqual({ op: "startSessionSignIn" });
    expect(posted).toContainEqual({ op: "startOAuth" });
    expect(posted).toContainEqual({ op: "openSettings" });
    expect(posted).toContainEqual({ op: "loadDemo" });
  });

  it("renders Pinned, Mentions, Channels, Active Threads, and DMs with Agents-style click/double-click/split", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<SidebarApp initialSnapshot={demoSnapshot()} />);

    expect(screen.getByText("Pinned")).toBeInTheDocument();
    expect(screen.getByText("Mentions & Unread")).toBeInTheDocument();
    expect(screen.getByText("Channels")).toBeInTheDocument();
    expect(screen.getByText("Active Threads")).toBeInTheDocument();
    expect(screen.getByText("Direct Messages")).toBeInTheDocument();

    // Single-click previews keeping focus in sidebar (focus: false); double-click focuses tab (focus: true).
    const reviewRow = screen.getByText("#pr-reviews").closest("[role='treeitem']")!;
    await user.click(reviewRow);
    expect(posted).toContainEqual({ op: "openConversation", key: "ch:C_REVIEWS", focus: false, split: false });

    await user.dblClick(reviewRow);
    expect(posted).toContainEqual({ op: "openConversation", key: "ch:C_REVIEWS", focus: true, split: false });

    // Split Right button opens conversation beside active editor.
    await user.click(screen.getByRole("button", { name: "Open #pr-reviews in Split Right" }));
    expect(posted).toContainEqual({ op: "openConversation", key: "ch:C_REVIEWS", focus: true, split: true });

    // Pin and Mute row actions.
    await user.click(screen.getByRole("button", { name: "Pin #pr-reviews" }));
    expect(posted).toContainEqual({ op: "togglePin", key: "ch:C_REVIEWS" });
    await user.click(screen.getByRole("button", { name: "Mute #pr-reviews" }));
    expect(posted).toContainEqual({ op: "toggleMute", key: "ch:C_REVIEWS" });
  });

  it("filters conversations and supports ArrowDown/Enter keyboard navigation", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<SidebarApp initialSnapshot={demoSnapshot()} />);

    const search = screen.getByLabelText("Filter Slack conversations");
    await user.type(search, "OrderService");
    expect(screen.queryByText("#pr-reviews")).not.toBeInTheDocument();
    expect(screen.getAllByText(/OrderService\.java:142/).length).toBeGreaterThan(0);

    fireEvent.keyDown(search, { key: "ArrowDown" });
    expect(posted).toContainEqual({ op: "openConversation", key: "th:C_ALERTS:1700.1", focus: false, split: false });

    fireEvent.keyDown(search, { key: "Enter" });
    expect(posted).toContainEqual({ op: "openConversation", key: "th:C_ALERTS:1700.1", focus: true, split: false });

    fireEvent.keyDown(search, { key: "Escape" });
    expect(search).toHaveValue("");
  });

  it("hides badges in Focus Mode (DND), updates from host messages, and supports Socket Mode toggle", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(<SidebarApp initialSnapshot={demoSnapshot({ demoMode: false, syncMode: "polling" })} />);

    await user.click(screen.getByRole("button", { name: "Connect Socket Mode" }));
    expect(posted).toContainEqual({ op: "connectSocket" });

    await user.click(screen.getByRole("button", { name: "Enable Focus Mode" }));
    expect(posted).toContainEqual({ op: "toggleDnd" });

    emit({ type: "state", snapshot: demoSnapshot({ dndEnabled: true, lastError: "Rate limited" }) });
    expect(screen.getByRole("alert")).toHaveTextContent("Rate limited");
    expect(screen.queryByLabelText(/mentions/)).not.toBeInTheDocument();
  });
});
