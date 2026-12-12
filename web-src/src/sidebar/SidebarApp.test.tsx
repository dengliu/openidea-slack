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
  it("renders 1-click browser Sign In with workspace host, waiting state, and secondary options", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          authenticated: false,
          demoMode: false,
          syncMode: "disconnected",
          workspaceHost: "example.enterprise.slack.com",
        })}
      />,
    );

    expect(screen.getByText("Connect Slack to OpenIDEA")).toBeInTheDocument();
    const hostInput = screen.getByLabelText("Slack workspace host");
    expect(hostInput).toHaveValue("example.enterprise.slack.com");
    expect(hostInput).toHaveAttribute("autocorrect", "off");
    expect(hostInput).toHaveAttribute("autocapitalize", "off");
    expect(hostInput).toHaveAttribute("spellcheck", "false");

    await user.click(screen.getByRole("button", { name: "Sign In with Slack" }));
    expect(posted).toContainEqual({
      op: "startOAuth",
      workspaceHost: "example.enterprise.slack.com",
    });

    // Waiting state while browser sign-in is in progress.
    emit({
      type: "state",
      snapshot: demoSnapshot({
        authenticated: false,
        demoMode: false,
        signingIn: true,
        syncMode: "disconnected",
      }),
    });
    expect(screen.getByRole("status")).toHaveTextContent(/Complete sign-in in your browser/);
    expect(screen.getByRole("button", { name: "Waiting for Browser Sign-In…" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Paste Browser Session (xoxc / Cookie)" }));
    await user.click(screen.getByRole("button", { name: "Slack Settings & Secrets" }));
    await user.click(screen.getByRole("button", { name: "Explore Demo Workspace" }));

    expect(posted).toContainEqual({ op: "ready" });
    expect(posted).toContainEqual({ op: "startSessionSignIn" });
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
    expect(search).toHaveAttribute("autocomplete", "off");
    expect(search).toHaveAttribute("autocorrect", "off");
    expect(search).toHaveAttribute("autocapitalize", "off");
    expect(search).toHaveAttribute("spellcheck", "false");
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

  it("renders synced Slack Desktop sections, DM profile photos/statuses, and Manage Section menu actions", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "polling",
          sectionsSource: "Slack App",
          sections: [
            {
              id: "L_MY",
              kind: "standard",
              name: "MyChannels",
              channelIds: ["C_ALERTS"],
              collapsed: false,
              filter: "all",
              sort: "alpha",
              source: "slackDesktop",
            },
            {
              id: "L_EXT",
              kind: "slackConnect",
              name: "External connections",
              channelIds: [],
              collapsed: false,
              filter: "all",
              sort: "alpha",
              source: "slackDesktop",
            },
            {
              id: "L_DMS",
              kind: "directMessages",
              name: "Direct messages",
              channelIds: [],
              collapsed: false,
              filter: "all",
              sort: "recent",
              source: "slackDesktop",
            },
          ],
          channels: [
            {
              id: "C_ALERTS",
              kind: "channel",
              name: "#storage-internal",
              topic: "Storage",
              online: false,
              unreadCount: 12,
              mentionCount: 0,
              isRepoChannel: false,
              isPinned: false,
              isMuted: false,
            },
            {
              id: "C_EXT",
              kind: "channel",
              name: "#shared-dd-microsoftai",
              online: false,
              isExtShared: true,
              unreadCount: 0,
              mentionCount: 0,
              isRepoChannel: false,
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
              peerAvatarDataUrl: "data:image/png;base64,iVBORw0KGgo=",
              peerStatusEmoji: ":speech_balloon:",
              peerStatusText: "In a design review",
              unreadCount: 0,
              mentionCount: 0,
              isRepoChannel: false,
              isPinned: false,
              isMuted: false,
            },
          ],
        })}
      />,
    );

    // Synced sections + 9+ unread badge on MyChannels + External connections channel.
    expect(screen.getByText("MyChannels")).toBeInTheDocument();
    expect(screen.getByText("9+")).toBeInTheDocument();
    expect(screen.getByText("External connections")).toBeInTheDocument();
    expect(screen.getByText("#shared-dd-microsoftai")).toBeInTheDocument();

    // DM profile photo + presence badge + custom status emoji with tooltip.
    const avatarImg = screen.getByAltText("Alex Rivera");
    expect(avatarImg).toHaveAttribute("src", "data:image/png;base64,iVBORw0KGgo=");
    expect(screen.getByLabelText("Status: In a design review")).toHaveTextContent("💬");

    // Open Manage section menu and trigger Filter, Sort, Create section, and Sync.
    await user.click(screen.getByRole("button", { name: "Manage section MyChannels" }));
    await user.click(screen.getByRole("menuitemradio", { name: "Unreads only" }));
    expect(posted).toContainEqual({ op: "setSectionFilter", sectionId: "L_MY", filter: "unreadsOnly" });

    await user.click(screen.getByRole("button", { name: "Manage section MyChannels" }));
    await user.click(screen.getByRole("menuitem", { name: "Mark all as read" }));
    expect(posted).toContainEqual({ op: "markSectionRead", sectionId: "L_MY" });

    await user.click(screen.getByRole("button", { name: "Manage section MyChannels" }));
    await user.type(screen.getByLabelText("New section name"), "Incidents{Enter}");
    expect(posted).toContainEqual({ op: "createSection", name: "Incidents" });

    // Header button syncs sections from Slack App.
    await user.click(screen.getByRole("button", { name: "Sync sections from Slack App" }));
    expect(posted).toContainEqual({ op: "syncSections" });
  });

  it("shows Expired status pill and one-click Re-sign In button when Slack session expires", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "polling",
          oauthReady: true,
          workspaceHost: "microsoft-ai.enterprise.slack.com",
          authExpired: true,
          lastError: "Slack session expired — click Re-sign In to reconnect.",
        })}
      />,
    );

    expect(screen.getByText("Expired")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Slack session expired");
    await user.click(screen.getByRole("button", { name: "Re-sign In" }));
    expect(posted).toContainEqual({
      op: "startOAuth",
      workspaceHost: "microsoft-ai.enterprise.slack.com",
    });
  });

  it("switches to Files hub, filters Canvases vs Files, opens a Canvas in OpenIDEA tab, and creates a new Canvas", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          files: [
            {
              id: "F_RFC",
              title: ":slack: Slack &amp; :robot_face: Tachyon CI/CD",
              name: "rfc.canvas",
              filetype: "quip",
              prettyType: "Canvas",
              mimetype: "application/vnd.slack-docs",
              size: 2048,
              userId: "U_ME",
              authorName: "Deng Liu",
              created: 1765900000,
              updated: 1765905000,
              permalink: "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC",
              kind: "canvas",
              isCanvas: true,
              isStarred: false,
              readTimeMin: 4,
              channels: ["C_ENG"],
            },
            {
              id: "F_PDF",
              title: "Architecture Spec.pdf",
              name: "architecture.pdf",
              filetype: "pdf",
              prettyType: "PDF",
              mimetype: "application/pdf",
              size: 120000,
              userId: "U_ALEX",
              authorName: "Alex Rivera",
              created: 1765800000,
              updated: 1765800000,
              permalink: "https://microsoft-ai.enterprise.slack.com/files/F_PDF",
              kind: "pdf",
              isCanvas: false,
              isStarred: true,
              channels: ["C_ENG"],
            },
          ],
          recentFileIds: ["F_RFC"],
          customEmojis: { slack: "data:image/png;base64,iVBORw0KGgo=" },
        })}
      />,
    );

    // Switch to Files hub tab.
    await user.click(screen.getByRole("tab", { name: /Files/ }));
    expect(screen.getAllByText("Recently viewed").length).toBeGreaterThan(0);
    expect(screen.getAllByAltText(":slack:").length).toBeGreaterThan(0);
    expect(screen.getAllByText(/Slack & 🤖 Tachyon CI\/CD/).length).toBeGreaterThan(0);
    expect(screen.getByText("Architecture Spec.pdf")).toBeInTheDocument();

    // Toggle PDFs off in the native 7 Types dropdown so only the Canvas remains.
    await user.click(screen.getByRole("button", { name: /Filter by file types: 7 Types/ }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: "PDFs" }));
    expect(screen.getByRole("button", { name: /Filter by file types: 6 Types/ })).toBeInTheDocument();
    expect(screen.getByText(/Slack & 🤖 Tachyon CI\/CD/)).toBeInTheDocument();
    expect(screen.queryByText("Architecture Spec.pdf")).not.toBeInTheDocument();

    // Click Canvas row opens it in an OpenIDEA editor tab!
    await user.click(screen.getByText(/Slack & 🤖 Tachyon CI\/CD/));
    expect(posted).toContainEqual({
      op: "openFile",
      fileId: "F_RFC",
      focus: true,
      split: false,
    });

    // Create new Canvas from Files hub.
    await user.click(screen.getByRole("button", { name: "New Canvas" }));
    await user.type(screen.getByLabelText("New Canvas title"), "Release Plan{Enter}");
    expect(posted).toContainEqual({ op: "createCanvas", title: "Release Plan" });
  });

  it("manages Slack Desktop Instant Push onboarding, live status, and calm rotation recovery chip", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "polling",
          desktopTokenAutoDetected: true,
        })}
      />,
    );

    // 1. Clicking the header Sync pill opens the 1-click Instant Push setup panel.
    await user.click(screen.getByRole("button", { name: "Sync status: Sync" }));
    expect(screen.getByText("Enable Instant Push (<1s)")).toBeInTheDocument();
    expect(screen.getByText(/Slack Desktop session detected automatically/)).toBeInTheDocument();

    // 2. Primary 1-click CTA sends `autoConnectDesktopPush` directly (no Terminal / clipboard steps!).
    await user.click(screen.getByRole("button", { name: "Enable Instant Push (1-Click)" }));
    expect(posted).toContainEqual({ op: "autoConnectDesktopPush" });
    expect(screen.getByRole("button", { name: "Waiting for Keychain…" })).toBeDisabled();

    // 3. Expand manual / Terminal fallback options (Copy Mac Sync Command + Clipboard + manual paste).
    await user.click(screen.getByRole("button", { name: /Manual paste or Terminal fallback/ }));
    await user.click(screen.getByRole("button", { name: "Copy Mac Sync Command" }));
    expect(posted).toContainEqual({ op: "copyDesktopSyncCommand" });
    expect(screen.getByRole("button", { name: "Copied! Run in Terminal" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Connect from Clipboard" }));
    expect(posted).toContainEqual({ op: "connectDesktopPushFromClipboard" });

    await user.type(screen.getByLabelText("Slack d cookie (xoxd-...)"), "xoxd-manual-test");
    await user.click(screen.getByRole("button", { name: "Connect Instant Push" }));
    expect(posted).toContainEqual({
      op: "connectDesktopPush",
      cookieD: "xoxd-manual-test",
      tokenXoxc: null,
    });

    // 4. Connected live Desktop RTM state shows Live pill + Sync Unreads & Disconnect actions.
    emit({
      type: "state",
      snapshot: demoSnapshot({
        demoMode: false,
        syncMode: "desktopRtm",
        desktopApiActive: true,
        desktopTokenAutoDetected: true,
      }),
    });
    expect(screen.getByRole("button", { name: "Sync status: Live" })).toBeInTheDocument();
    expect(screen.getByText("Live Push · Slack Desktop (<1s)")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Sync Unreads" }));
    expect(posted).toContainEqual({ op: "reconcileDesktopCounts" });

    // 5. Session rotation shows a calm info chip (NOT a red role="alert" error wall) with 1-click Reconnect + Dismiss.
    emit({
      type: "state",
      snapshot: demoSnapshot({
        demoMode: false,
        syncMode: "polling",
        desktopPushPausedReason: "Slack Desktop session rotated — click Reconnect to resume <1s push",
      }),
    });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(/Slack Desktop session rotated/);
    await user.click(screen.getByRole("button", { name: "Reconnect" }));
    expect(posted.filter((m) => (m as { op?: string }).op === "autoConnectDesktopPush")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Dismiss desktop push notice" }));
    expect(posted).toContainEqual({ op: "dismissDesktopPushPaused" });
  });

  it("queries Slack backend live when typing in Files hub, highlights matches, and supports Arrow/Enter open", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "desktopRtm",
          files: [
            {
              id: "F_LOCAL",
              title: "Local Cached Note",
              name: "local.canvas",
              filetype: "quip",
              prettyType: "Canvas",
              mimetype: "application/vnd.slack-docs",
              size: 512,
              userId: "U_ME",
              authorName: "Deng Liu",
              created: 1765900000,
              updated: 1765905000,
              kind: "canvas",
              isCanvas: true,
              isStarred: false,
            },
          ],
        })}
      />,
    );

    await user.click(screen.getByRole("tab", { name: /Files/ }));
    const input = screen.getByLabelText("Search Slack canvases and files");
    await user.type(input, "storage");

    // Wait past 260ms debounce for backend queryFiles command.
    await new Promise((r) => setTimeout(r, 320));
    const queryMsg = posted.find(
      (m) => (m as { op?: string; query?: string }).op === "queryFiles" && (m as { query?: string }).query === "storage",
    ) as { requestId?: number; sort?: string; scope?: string } | undefined;
    expect(queryMsg).toBeDefined();
    expect(queryMsg?.sort).toBe("score");
    expect(queryMsg?.scope).toBe("all");

    // Host returns remote workspace Canvases discovered via Slack search API!
    emit({
      type: "fileSearchResults",
      query: "storage",
      filter: "all",
      page: 1,
      hasMore: false,
      requestId: queryMsg?.requestId,
      files: [
        {
          id: "F_REMOTE_1",
          title: "HPC Storage Canvas.",
          name: "hpc-storage.canvas",
          filetype: "quip",
          prettyType: "Canvas",
          mimetype: "application/vnd.slack-docs",
          size: 4096,
          userId: "U_SRINATH",
          authorName: "Srinath Premachandran",
          created: 1765900000,
          updated: 1765906000,
          kind: "canvas",
          isCanvas: true,
          isStarred: false,
        },
        {
          id: "F_REMOTE_2",
          title: "RFC : Storage Governance",
          name: "rfc-storage.canvas",
          filetype: "quip",
          prettyType: "Canvas",
          mimetype: "application/vnd.slack-docs",
          size: 2048,
          userId: "U_ALEX",
          authorName: "Alex Rivera",
          created: 1765900000,
          updated: 1765904000,
          kind: "canvas",
          isCanvas: true,
          isStarred: false,
        },
      ],
    });

    expect(screen.getByText("Srinath Premachandran", { exact: false })).toBeInTheDocument();
    const marks = document.querySelectorAll("mark.file-match-hl");
    expect(marks.length).toBeGreaterThanOrEqual(2);
    expect(marks[0]?.textContent?.toLowerCase()).toBe("storage");

    // When a remote hit initially arrives with a raw user ID and a later snapshot resolves it,
    // the visible search hit updates to the resolved display name without re-querying!
    emit({
      type: "fileSearchResults",
      query: "storage",
      filter: "all",
      files: [
        {
          id: "F_REMOTE_1",
          title: "HPC Storage Canvas.",
          name: "hpc-storage.canvas",
          filetype: "quip",
          prettyType: "Canvas",
          mimetype: "application/vnd.slack-docs",
          size: 4096,
          userId: "U0BPW570DK5",
          authorName: "U0BPW570DK5",
          created: 1765900000,
          updated: 1765906000,
          kind: "canvas",
          isCanvas: true,
          isStarred: false,
        },
        {
          id: "F_REMOTE_2",
          title: "RFC : Storage Governance",
          name: "rfc-storage.canvas",
          filetype: "quip",
          prettyType: "Canvas",
          mimetype: "application/vnd.slack-docs",
          size: 2048,
          userId: "U_ALEX",
          authorName: "Alex Rivera",
          created: 1765900000,
          updated: 1765904000,
          kind: "canvas",
          isCanvas: true,
          isStarred: false,
        },
      ],
    });
    expect(screen.getByText("U0BPW570DK5", { exact: false })).toBeInTheDocument();
    emit({
      type: "state",
      snapshot: demoSnapshot({
        demoMode: false,
        syncMode: "desktopRtm",
        files: [
          {
            id: "F_REMOTE_1",
            title: "HPC Storage Canvas.",
            name: "hpc-storage.canvas",
            filetype: "quip",
            prettyType: "Canvas",
            mimetype: "application/vnd.slack-docs",
            size: 4096,
            userId: "U0BPW570DK5",
            authorName: "Jane Doe",
            created: 1765900000,
            updated: 1765906000,
            kind: "canvas",
            isCanvas: true,
            isStarred: false,
          },
        ],
      }),
    });
    expect(screen.getByText("Jane Doe", { exact: false })).toBeInTheDocument();
    expect(screen.queryByText("U0BPW570DK5", { exact: false })).not.toBeInTheDocument();

    // ArrowDown twice selects the second remote Canvas ("RFC : Storage Governance"), Enter opens it!
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(posted).toContainEqual({
      op: "openFile",
      fileId: "F_REMOTE_2",
      focus: true,
      split: false,
    });
  });

  it("uses infinite scroll in Files hub without a Load more files button and deduplicates in-flight loads", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "desktopRtm",
          filesTotalCount: 500,
          filesHasMore: true,
          files: [
            {
              id: "F_1",
              title: "Storage Design",
              name: "storage.canvas",
              filetype: "quip",
              prettyType: "Canvas",
              mimetype: "application/vnd.slack-docs",
              size: 1024,
              userId: "U_ME",
              authorName: "Deng Liu",
              created: 1765900000,
              updated: 1765905000,
              kind: "canvas",
              isCanvas: true,
              isStarred: false,
            },
          ],
        })}
      />,
    );

    await user.click(screen.getByRole("tab", { name: /Files/ }));
    expect(screen.queryByRole("button", { name: "Load more files" })).not.toBeInTheDocument();
    // Star button is always rendered on file rows (with `file-star-btn`), while Split Right stays hover-only.
    expect(screen.getByRole("button", { name: "Star Storage Design" })).toHaveClass("file-star-btn");
    expect(screen.getByRole("button", { name: "Open Storage Design in Split Right" })).toHaveClass("file-row-split-btn");

    const tree = screen.getByRole("tree", { name: "Slack files and canvases" });
    Object.defineProperty(tree, "scrollHeight", { value: 600, configurable: true });
    Object.defineProperty(tree, "clientHeight", { value: 300, configurable: true });
    Object.defineProperty(tree, "scrollTop", { value: 260, configurable: true });

    // Scrolling near the bottom automatically dispatches `loadMoreFiles` once while in-flight
    // and shows shimmering skeleton rows + spinner progress indicator.
    fireEvent.scroll(tree);
    fireEvent.scroll(tree);
    expect(posted.filter((m) => (m as { op?: string }).op === "loadMoreFiles")).toHaveLength(1);
    expect(screen.getByText("Loading more files…")).toBeInTheDocument();
    expect(document.querySelectorAll(".files-skeleton-row")).toHaveLength(3);
    expect(document.querySelector(".files-spinner")).toBeInTheDocument();

    // When the next state snapshot arrives with `filesHasMore: false`, loading clears and no more requests fire.
    emit({
      type: "state",
      snapshot: demoSnapshot({
        demoMode: false,
        syncMode: "desktopRtm",
        filesTotalCount: 500,
        filesHasMore: false,
        files: [
          {
            id: "F_1",
            title: "Storage Design",
            name: "storage.canvas",
            filetype: "quip",
            prettyType: "Canvas",
            mimetype: "application/vnd.slack-docs",
            size: 1024,
            userId: "U_ME",
            authorName: "Deng Liu",
            created: 1765900000,
            updated: 1765905000,
            kind: "canvas",
            isCanvas: true,
            isStarred: false,
          },
        ],
      }),
    });
    expect(screen.queryByText("Loading more files…")).not.toBeInTheDocument();
    fireEvent.scroll(tree);
    expect(posted.filter((m) => (m as { op?: string }).op === "loadMoreFiles")).toHaveLength(1);
  });

  it("matches native Slack Files filter UX: scope pills, 7 Types checklist, Sort dropdown, and Filter by modal (From, In, Date)", async () => {
    const user = userEvent.setup();
    const { posted, emit } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "desktopRtm",
          channels: [
            {
              id: "C_HPC",
              kind: "channel",
              name: "#sq-pi-sc-hpc-storage",
              online: false,
              unreadCount: 0,
              mentionCount: 0,
              isRepoChannel: false,
              isPinned: false,
              isMuted: false,
            },
          ],
          dms: [
            {
              id: "D_FARAZ",
              kind: "dm",
              name: "@Faraz Shaikh",
              peerUserId: "U_FARAZ",
              online: true,
              unreadCount: 0,
              mentionCount: 0,
              isRepoChannel: false,
              isPinned: false,
              isMuted: false,
            },
          ],
          files: [
            {
              id: "F_1",
              title: "HPC Storage Canvas.",
              name: "hpc.canvas",
              filetype: "quip",
              prettyType: "Canvas",
              mimetype: "application/vnd.slack-docs",
              size: 1024,
              userId: "U_FARAZ",
              authorName: "Faraz Shaikh",
              created: 1765900000,
              updated: 1765905000,
              kind: "canvas",
              isCanvas: true,
              isStarred: false,
              channels: ["C_HPC"],
            },
          ],
        })}
      />,
    );

    await user.click(screen.getByRole("tab", { name: /Files/ }));

    // 1. Default 7 Types pill & Recently viewed sort dropdown match native Slack.
    expect(screen.getByRole("button", { name: /Filter by file types: 7 Types/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Sort files: Recently viewed/ })).toBeInTheDocument();

    // 2. Toggle Sort to "Last updated" and verify backend `queryFiles` receives `sort: "timestamp"`.
    await user.click(screen.getByRole("button", { name: /Sort files: Recently viewed/ }));
    await user.click(screen.getByRole("menuitemradio", { name: "Last updated" }));
    await new Promise((r) => setTimeout(r, 20));
    expect(posted).toContainEqual(
      expect.objectContaining({
        op: "queryFiles",
        scope: "all",
        sort: "timestamp",
      }),
    );

    // 3. Open native "Filter by" modal, select From = Faraz Shaikh, In = #sq-pi-sc-hpc-storage, Date = Last 12 months, and click Done.
    await user.click(screen.getByRole("button", { name: "Filter by" }));
    expect(screen.getByRole("dialog", { name: "Filter by" })).toBeInTheDocument();

    // Simulate remote entity results arriving for the modal.
    emit({
      type: "filterEntityResults",
      kind: "in",
      query: "",
      users: [
        {
          id: "U_FARAZ",
          username: "faraz",
          displayName: "Faraz Shaikh",
          online: true,
          dndSnoozed: false,
          isBot: false,
        },
      ],
      channels: [{ id: "C_HPC", name: "sq-pi-sc-hpc-storage", isPrivate: false }],
    });

    await user.click(screen.getByLabelText("From"));
    await user.click(screen.getByRole("option", { name: /Faraz Shaikh/ }));

    await user.click(screen.getByLabelText("In"));
    await user.click(screen.getByRole("option", { name: /sq-pi-sc-hpc-storage/ }));

    await user.click(screen.getByRole("button", { name: /Date/ }));
    await user.click(screen.getByRole("menuitemradio", { name: "Last 12 months" }));

    await user.click(screen.getByRole("button", { name: "Done" }));
    await new Promise((r) => setTimeout(r, 20));

    // Sliders button displays badge count `3` and backend receives structured `fromUsers`, `inTargets`, and date bounds!
    expect(screen.getByRole("button", { name: "Filter by (3 active)" })).toBeInTheDocument();
    const lastQuery = [...posted]
      .reverse()
      .find((m) => (m as { op?: string }).op === "queryFiles") as Record<string, unknown> | undefined;
    expect(lastQuery).toMatchObject({
      op: "queryFiles",
      fromUsers: ["U_FARAZ"],
      inTargets: [{ id: "C_HPC", kind: "channel", name: "sq-pi-sc-hpc-storage" }],
    });
    expect(typeof lastQuery?.afterDate).toBe("string");
    expect(typeof lastQuery?.beforeDate).toBe("string");

    // 4. Switching scope to "Created by you" hides `From` inside the modal and sends `scope: "createdByYou"`.
    await user.click(screen.getByRole("button", { name: "Created by you" }));
    await new Promise((r) => setTimeout(r, 20));
    const mineQuery = [...posted]
      .reverse()
      .find((m) => (m as { op?: string }).op === "queryFiles") as Record<string, unknown> | undefined;
    expect(mineQuery).toMatchObject({
      op: "queryFiles",
      scope: "createdByYou",
      fromUsers: [],
    });
    await user.click(screen.getByRole("button", { name: "Filter by (2 active)" }));
    expect(screen.queryByLabelText("From")).not.toBeInTheDocument();
  });

  it("auto-switches Sort to Last updated and hides Recently viewed when selecting only Snippets", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <SidebarApp
        initialSnapshot={demoSnapshot({
          demoMode: false,
          syncMode: "desktopRtm",
          files: [
            {
              id: "F_CANVAS",
              title: "Onboarding guide",
              name: "onboarding.canvas",
              filetype: "quip",
              prettyType: "Canvas",
              mimetype: "application/vnd.slack-docs",
              size: 1024,
              userId: "U_A",
              authorName: "Alice",
              created: 1765900000,
              updated: 1765905000,
              kind: "canvas",
              isCanvas: true,
              isStarred: false,
            },
          ],
        })}
      />,
    );

    await user.click(screen.getByRole("tab", { name: /Files/ }));
    expect(screen.getByRole("button", { name: /Sort files: Recently viewed/ })).toBeInTheDocument();

    // Open Types dropdown, enable Snippets, and uncheck all 7 default types so ONLY Snippets is checked.
    await user.click(screen.getByRole("button", { name: /Filter by file types: 7 Types/ }));
    await user.click(screen.getByRole("menuitemcheckbox", { name: "Snippets" }));
    for (const lbl of [
      "Lists",
      "Canvases and Documents",
      "Spreadsheets",
      "Presentations",
      "PDFs",
      "Surfaces",
      "Skill Sets",
    ]) {
      await user.click(screen.getByRole("menuitemcheckbox", { name: lbl }));
    }
    await new Promise((r) => setTimeout(r, 20));

    // Button shows Snippets, Sort auto-switched to Last updated, and Recently viewed is hidden.
    expect(screen.getByRole("button", { name: /Filter by file types: Snippets/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Sort files: Last updated/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Sort files: Last updated/ }));
    expect(screen.queryByRole("menuitemradio", { name: "Recently viewed" })).not.toBeInTheDocument();
    expect(screen.getByRole("menuitemradio", { name: "Last updated" })).toBeInTheDocument();
    // Close sort dropdown by clicking Last updated.
    await user.click(screen.getByRole("menuitemradio", { name: "Last updated" }));

    // Backend queryFiles for snippets-only MUST use sort: "timestamp" (never "last_engaged").
    const snippetsOnlyQueries = posted.filter(
      (m): m is Record<string, unknown> =>
        (m as { op?: string }).op === "queryFiles" &&
        Array.isArray((m as { types?: unknown }).types) &&
        ((m as { types: string[] }).types).length === 1 &&
        ((m as { types: string[] }).types)[0] === "snippets",
    );
    expect(snippetsOnlyQueries.length).toBeGreaterThan(0);
    for (const q of snippetsOnlyQueries) {
      expect(q.sort).toBe("timestamp");
    }

    // Typing and clearing a search query while only Snippets is selected stays on Last updated (not Recently viewed).
    const searchInput = screen.getByPlaceholderText(/Search files/i);
    await user.type(searchInput, "rs");
    expect(screen.getByRole("button", { name: /Sort files: Most relevant/ })).toBeInTheDocument();
    await user.clear(searchInput);
    expect(screen.getByRole("button", { name: /Sort files: Last updated/ })).toBeInTheDocument();

    // Resetting back to Default (7) restores Sort to Recently viewed.
    await user.click(screen.getByRole("button", { name: /Filter by file types: Snippets/ }));
    await user.click(screen.getByRole("button", { name: "Default (7)" }));
    expect(screen.getByRole("button", { name: /Sort files: Recently viewed/ })).toBeInTheDocument();
  });
});
