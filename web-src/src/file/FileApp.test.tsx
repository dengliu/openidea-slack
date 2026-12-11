import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { FileTabSnapshot } from "../shared/types";
import { FileApp } from "./FileApp";

function installBridge() {
  const posted: Record<string, unknown>[] = [];
  let listener: ((raw: string) => void) | null = null;
  window.openidea = {
    theme: { dark: true, vars: {} },
    onThemeChange: () => {},
    postMessage: (raw: string) => posted.push(JSON.parse(raw)),
    onMessage: (cb) => {
      listener = cb;
    },
    tab: {
      get: async () => ({
        tabId: "file:F_RFC_1",
        key: "file:F_RFC_1",
        title: "Canvas",
        params: "{}",
        active: true,
        visible: true,
        focused: true,
      }),
      onChange: () => {},
      close: async () => {},
    },
  };
  return {
    posted,
    emit: (payload: unknown) => listener?.(JSON.stringify(payload)),
  };
}

function demoCanvasSnapshot(overrides: Partial<FileTabSnapshot> = {}): FileTabSnapshot {
  return {
    tabKey: "file:F_RFC_1",
    file: {
      id: "F_RFC_1",
      title: "[RFC] Tachyon new mai-dev branch and CI/CD improvement",
      name: "rfc-tachyon.canvas",
      filetype: "quip",
      prettyType: "Canvas",
      mimetype: "application/vnd.slack-docs",
      size: 4096,
      userId: "U_ME",
      authorName: "Deng Liu",
      created: 1765900000,
      updated: 1765905000,
      permalink: "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC_1",
      kind: "canvas",
      isCanvas: true,
      isStarred: false,
      readTimeMin: 3,
      channels: ["C_ENG"],
    },
    contentMarkdown: [
      "# [RFC] Tachyon new mai-dev branch and CI/CD improvement",
      "",
      "## Problem",
      "",
      "Our current CI/CD pipeline runs on `main` directly.",
      "",
      "## Proposal",
      "",
      "- Introduce `mai-dev` branch",
      "- Gate production rollouts",
    ].join("\n"),
    loading: false,
    canEdit: true,
    demoMode: false,
    users: { U_ME: "Deng Liu" },
    ...overrides,
  };
}

describe("FileApp (Slack Canvas & File Tab)", () => {
  beforeEach(() => {
    delete window.openidea;
  });

  it("renders Canvas Markdown with left heading outline, Star, Copy link, Open in Agent, and inline Canvas editor", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<FileApp initialSnapshot={demoCanvasSnapshot()} />);

    // Renders heading outline + document body + read time metadata.
    expect(screen.getByRole("navigation", { name: "Document outline" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Problem" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Proposal" })).toBeInTheDocument();
    expect(screen.getByText(/3 min read/)).toBeInTheDocument();

    // Star file.
    await user.click(screen.getByRole("button", { name: "Star file" }));
    expect(posted).toContainEqual({ op: "toggleStar" });

    // Copy link.
    await user.click(screen.getByRole("button", { name: "Copy link" }));
    expect(posted).toContainEqual({
      op: "copyText",
      text: "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC_1",
    });

    // Open in Agent.
    await user.click(screen.getByRole("button", { name: "Open in Agent" }));
    expect(posted).toContainEqual({ op: "investigateInAgent" });

    // Edit Canvas -> modify Markdown -> Save sends `saveCanvas`.
    await user.click(screen.getByRole("button", { name: "Edit Canvas" }));
    const editor = screen.getByLabelText("Edit Canvas Markdown");
    await user.clear(editor);
    await user.type(editor, "# Updated RFC\n\nLooks great.");
    await user.click(screen.getByRole("button", { name: "Save to Slack Canvas" }));
    expect(posted).toContainEqual({
      op: "saveCanvas",
      markdown: "# Updated RFC\n\nLooks great.",
    });
  });

  it("shows Grant Files & Canvases Access banner when missing_scope is reported", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          contentMarkdown: undefined,
          missingScope: "files:read",
        })}
      />,
    );

    expect(screen.getByText(/files:read/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Grant Files & Canvases Access" }));
    expect(posted).toContainEqual({ op: "authorizeFilesScopes" });
  });
});
