import { act, fireEvent, render, screen } from "@testing-library/react";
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

  it("renders editable Canvas directly in place without an Edit Canvas button, supports interactive checklist & Markdown source fallback, Star, and Copy link", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(<FileApp initialSnapshot={demoCanvasSnapshot()} />);

    // Editable Canvases open directly in place with NO explicit "Edit Canvas" button!
    expect(screen.queryByRole("button", { name: "Edit Canvas" })).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Slack Canvas document editor" })).toBeInTheDocument();

    // Renders heading outline + document body + read time metadata.
    expect(screen.getByRole("navigation", { name: "Document outline" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Problem" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Proposal" })).toBeInTheDocument();
    expect(screen.getByText(/3 min read/)).toBeInTheDocument();

    // Star file updates immediately (optimistically) without waiting for Refresh and reconciles with host state.
    const starBtn = screen.getByRole("button", { name: "Star file" });
    expect(starBtn).not.toHaveClass("active");
    await user.click(starBtn);
    expect(posted).toContainEqual({ op: "toggleStar" });
    const unstarBtn = screen.getByRole("button", { name: "Unstar file" });
    expect(unstarBtn).toHaveClass("file-star-btn", "active");
    expect(unstarBtn).toHaveAttribute("aria-pressed", "true");

    // Copy link.
    await user.click(screen.getByRole("button", { name: "Copy link" }));
    expect(posted).toContainEqual({
      op: "copyText",
      text: "https://microsoft-ai.enterprise.slack.com/docs/T1/F_RFC_1",
    });

    // Optional Markdown source editor still works for power users.
    await user.click(screen.getByRole("button", { name: "Edit Markdown source" }));
    const editor = screen.getByLabelText("Edit Canvas Markdown");
    await user.clear(editor);
    await user.type(editor, "# Updated RFC\n\nLooks great.");
    await user.click(screen.getByRole("button", { name: "Save to Slack Canvas" }));
    expect(posted).toContainEqual({
      op: "saveCanvas",
      markdown: "# Updated RFC\n\nLooks great.",
      operations: [],
    });
  });

  it("toggles checklist checkboxes in place and saves via surgical section_id operation on Save click", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          contentHtml: `
            <div class="quip-canvas-content">
              <h1 id="temp:C:h1">Checklist Canvas</h1>
              <div data-section-style="7">
                <ul class="checklist">
                  <li id="temp:C:item1" class="unchecked">Ship rich editor</li>
                </ul>
              </div>
            </div>
          `,
        })}
      />,
    );

    const checkbox = screen.getByRole("checkbox", { name: "Toggle checklist item" });
    expect(checkbox).not.toBeChecked();
    await user.click(checkbox);
    expect(checkbox).toBeChecked();

    // Clicking the compact header Save button flushes immediately with surgical `section_id` op!
    await user.click(screen.getByRole("button", { name: "Save" }));
    const saveMsg = posted.find((m) => m.op === "saveCanvas");
    expect(saveMsg).toBeDefined();
    expect(saveMsg?.operations).toEqual([
      {
        operation: "replace",
        sectionId: "temp:C:item1",
        markdown: "- [x] Ship rich editor",
      },
    ]);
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

  it("shows View only pill and hides Edit Canvas when canEdit is false", () => {
    installBridge();
    render(<FileApp initialSnapshot={demoCanvasSnapshot({ canEdit: false })} />);
    expect(screen.getByText("View only")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Edit Canvas" })).not.toBeInTheDocument();
  });

  it("renders native Slack Canvas HTML tables, checklists, linked Canvas chips, custom/standard emojis, and links", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          contentHtml: `
            <h1>:mai: MAI Onboarding guide</h1>
            <hr />
            <p>Welcome! We are so happy to have you onboard with us :candy:</p>
            <p><strong>Last updated:</strong> <time>Monday, November 2nd</time></p>
            <table>
              <tbody>
                <tr>
                  <td><h2>New Hire Onboarding Checklist</h2></td>
                  <td>
                    <p>F09DZULDCDV</p>
                    <ul><li>:herb: Start here!</li></ul>
                  </td>
                </tr>
                <tr>
                  <td><h2>How we work</h2></td>
                  <td>
                    <ul class="checklist">
                      <li class="unchecked">Read <a href="https://microsoft.ai/memo">MAI Philosophy Memo</a></li>
                      <li class="checked">Complete setup</li>
                    </ul>
                  </td>
                </tr>
              </tbody>
            </table>
          `,
          linkedFiles: {
            F09DZULDCDV: {
              id: "F09DZULDCDV",
              title: ":robot_face: MAI Employee Onboarding",
              isCanvas: true,
              permalink: "https://microsoft-ai.enterprise.slack.com/docs/T1/F09DZULDCDV",
            },
          },
          customEmojis: {
            mai: "data:image/png;base64,iVBORw0KGgo=",
          },
          workspaceHost: "microsoft-ai.enterprise.slack.com",
        })}
      />,
    );

    // Table renders as real 2-column layout table (no stray pipe characters!).
    const table = screen.getByRole("table");
    expect(table).toHaveClass("canvas-layout-table");
    expect(table.textContent).not.toContain("| F09DZULDCDV");

    // Standard emojis `:candy:` and `:herb:` resolved + custom `:mai:` rendered as <img>.
    expect(screen.getByText(/🍬/)).toBeInTheDocument();
    expect(screen.getByText(/🌿/)).toBeInTheDocument();
    expect(screen.getAllByAltText(":mai:").length).toBeGreaterThan(0);

    // Date pill and hyperlink preserved.
    expect(screen.getByText("Monday, November 2nd")).toBeInTheDocument();
    const memoLink = screen.getByRole("link", { name: "MAI Philosophy Memo" });
    expect(memoLink).toHaveAttribute("href", "https://microsoft.ai/memo");

    // Linked Canvas chip resolves raw ID -> title with emoji and opens in OpenIDEA tab on click!
    const chip = screen.getByRole("button", { name: /MAI Employee Onboarding/ });
    expect(chip).toHaveTextContent("🤖");
    await user.click(chip);
    expect(posted).toContainEqual({
      op: "openFile",
      fileId: "F09DZULDCDV",
      url: "https://microsoft-ai.enterprise.slack.com/docs/T1/F09DZULDCDV",
      split: false,
    });
  });

  it("supports Cmd+=, Cmd+-, and Cmd+0 to adjust and reset Canvas font size", () => {
    const { posted } = installBridge();
    const { container } = render(<FileApp initialSnapshot={demoCanvasSnapshot()} />);
    const root = container.querySelector(".file-tab") as HTMLElement;
    expect(root.style.getPropertyValue("--canvas-font-size")).toBe("14px");

    fireEvent.keyDown(window, { key: "=", metaKey: true });
    expect(root.style.getPropertyValue("--canvas-font-size")).toBe("15px");
    expect(screen.getByRole("status")).toHaveTextContent("15px");
    expect(posted).toContainEqual({ op: "setCanvasFontSize", fontSize: 15 });

    fireEvent.keyDown(window, { key: "-", metaKey: true });
    fireEvent.keyDown(window, { key: "-", metaKey: true });
    expect(root.style.getPropertyValue("--canvas-font-size")).toBe("13px");
    expect(posted).toContainEqual({ op: "setCanvasFontSize", fontSize: 13 });

    fireEvent.keyDown(window, { key: "0", metaKey: true });
    expect(root.style.getPropertyValue("--canvas-font-size")).toBe("14px");
    expect(posted).toContainEqual({ op: "setCanvasFontSize", fontSize: null });
  });

  it("deduplicates custom emoji img + fallback shortcode, decodes HTML entities in title, and resolves bare @U mentions", () => {
    installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          file: {
            ...demoCanvasSnapshot().file,
            title: ":slack: Slack, :linear: Linear &amp; :claude: Claude Support Hub",
          },
          contentHtml: `
            <h1><span class="emoji"><img class="emoji" src="https://emoji.slack-edge.com/T1/slack/1.png" alt=":slack:" />:slack:</span> Slack, <img class="emoji" src="https://emoji.slack-edge.com/T1/linear/1.png" alt="linear" />:linear: Linear &amp; :claude: Claude</h1>
            <p>Owner: @U09E199MT9R</p>
          `,
          users: { U09E199MT9R: "Jane Doe" },
          customEmojis: {
            slack: "data:image/png;base64,iVBORw0KGgo=",
            linear: "data:image/png;base64,iVBORw0KGgo=",
            claude: "data:image/png;base64,iVBORw0KGgo=",
          },
          inlineImages: {
            "https://emoji.slack-edge.com/T1/slack/1.png": "data:image/png;base64,iVBORw0KGgo=",
            "https://emoji.slack-edge.com/T1/linear/1.png": "data:image/png;base64,iVBORw0KGgo=",
          },
        })}
      />,
    );

    // Header title and H1 both decode `&amp;` -> `&`.
    expect(screen.getAllByText(/Linear &/).length).toBeGreaterThanOrEqual(2);
    expect(screen.queryByText(/&amp;/)).not.toBeInTheDocument();

    // H1 must contain EXACTLY 3 custom emoji icons (never doubled to 6!).
    const h1 = screen.getByRole("heading", { level: 1 });
    expect(h1.querySelectorAll("img.canvas-custom-emoji").length).toBe(3);

    // Bare `@U09E199MT9R` resolves to `@Jane Doe`!
    expect(screen.getByText("@Jane Doe")).toBeInTheDocument();
  });

  it("renders side-by-side flexbox columns, intra-Canvas TOC section chips, #C channel pills, <lnk> links, and inline Slack emoji imgs", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          file: {
            ...demoCanvasSnapshot().file,
            id: "F09QHHRL2M8",
            title: "Support Hub",
          },
          contentHtml: `
            <h1>Support Hub</h1>
            <div class="flexbox">
              <div class="flexbox-column">
                <p>Welcome <control data-remapped="true"><img src="https://slack-imgs.com/1f4ab.png" alt="dizzy" data-is-slack />:dizzy:</control></p>
                <p>Read <lnk href="https://microsoft.ai/memo">MAI Philosophy Memo</lnk></p>
              </div>
              <div class="flexbox-column">
                <h2>Table of Contents:</h2>
                <p><control data-remapped="true"><a>F09QHHRL2M8</a></control></p>
                <p><control data-remapped="true"><a>F09QHHRL2M8</a></control></p>
                <p><control data-remapped="true"><a>#C0AA0FZNQ4X</a></control></p>
              </div>
            </div>
            <div><h2>Slack Resources</h2></div>
            <table><tr><td><h2>Table subheading ignored for TOC</h2></td><td>Detail</td></tr></table>
            <div><h2>Linear Support Requests</h2></div>
          `,
          channels: { C0AA0FZNQ4X: "support-mai" },
        })}
      />,
    );

    // Side-by-side flexbox columns preserved.
    expect(document.querySelector(".canvas-flexbox")).toBeInTheDocument();
    expect(document.querySelectorAll(".canvas-flexbox-column").length).toBe(2);

    // Standard emoji `<img data-is-slack alt="dizzy">` renders inline as 💫 (not a block image).
    expect(screen.getByText("💫")).toBeInTheDocument();
    expect(document.querySelector("img.canvas-inline-img")).toBeNull();

    // Slack Quip `<lnk href="...">` renders as clickable hyperlink!
    const lnk = screen.getByRole("link", { name: "MAI Philosophy Memo" });
    expect(lnk).toHaveAttribute("href", "https://microsoft.ai/memo");
    await user.click(lnk);
    expect(posted).toContainEqual({ op: "openExternal", url: "https://microsoft.ai/memo" });

    // Bare `#C0AA0FZNQ4X` resolves to `#support-mai` pill!
    expect(screen.getByText("#support-mai")).toBeInTheDocument();

    // Intra-Canvas TOC self-links resolve to clickable section jump chips matching top-level sections!
    expect(screen.getByTitle("Jump to Slack Resources")).toHaveClass("canvas-section-chip");
    expect(screen.getByTitle("Jump to Linear Support Requests")).toHaveClass("canvas-section-chip");
    expect(screen.queryByText("F09QHHRL2M8")).not.toBeInTheDocument();

    // Folded minimap TOC starts collapsed with progress ticks, unfolds on hover, and tracks active heading.
    const nav = screen.getByRole("navigation", { name: "Document outline" });
    expect(nav).toHaveAttribute("data-expanded", "false");
    const ticks = nav.querySelectorAll(".canvas-outline-tick");
    expect(ticks.length).toBeGreaterThanOrEqual(4);
    expect(ticks[0]).toHaveClass("active");

    await user.hover(nav);
    expect(nav).toHaveAttribute("data-expanded", "true");
    // Clicking a heading inside a table must scroll `.file-tab-body` directly via scrollTo (not get trapped in table overflow).
    const scroller = document.querySelector(".file-tab-body") as HTMLElement;
    const scrollCalls: ScrollToOptions[] = [];
    scroller.scrollTo = ((opts: ScrollToOptions) => {
      scrollCalls.push(opts);
    }) as typeof scroller.scrollTo;
    await user.click(screen.getByTitle("Table subheading ignored for TOC"));
    expect(scrollCalls.length).toBe(1);
    expect(nav).toHaveAttribute("data-expanded", "false");

    await user.click(screen.getByTitle("Jump to Linear Support Requests"));
    const updatedTicks = nav.querySelectorAll(".canvas-outline-tick");
    expect(updatedTicks[0]).toHaveClass("passed");
    expect(updatedTicks[updatedTicks.length - 1]).toHaveClass("active");
  });

  it("supports @ user and # channel mention autocomplete inside Canvas with avatars, private channel icons, and surgical <@U...>/<#C...> save", async () => {
    const user = userEvent.setup();
    const { posted } = installBridge();
    render(
      <FileApp
        initialSnapshot={demoCanvasSnapshot({
          currentUserId: "U_ME",
          canvasMemberIds: ["U_ME", "U_FARAZ"],
          contentHtml: `
            <div class="quip-canvas-content">
              <h1 id="temp:C:h1">On-call Rotation</h1>
              <p id="temp:C:p1">Assignee </p>
            </div>
          `,
          users: {
            U_ME: "Deng Liu",
            U_FARAZ: "Faraz Shaikh",
            U_JIYANG: "Jiyang Li",
          },
          userProfiles: {
            U_ME: {
              id: "U_ME",
              username: "dengliu",
              displayName: "Deng Liu",
              online: true,
              dndSnoozed: false,
              isBot: false,
            },
            U_FARAZ: {
              id: "U_FARAZ",
              username: "faraz",
              displayName: "Faraz Shaikh",
              online: true,
              dndSnoozed: false,
              isBot: false,
              statusEmoji: ":telescope:",
              statusText: "In focus mode",
            },
            U_JIYANG: {
              id: "U_JIYANG",
              username: "jiyang",
              displayName: "Jiyang Li",
              online: false,
              dndSnoozed: false,
              isBot: false,
              statusEmoji: ":no_entry:",
              statusText: "Out of office",
            },
          },
          channelOptions: [
            { id: "C_PRIV", name: "storage-internal", isPrivate: true },
            { id: "C_PUB", name: "sq-pi-sc-hpc-storage", isPrivate: false },
          ],
        })}
      />,
    );

    const textbox = screen.getByRole("textbox", { name: "Slack Canvas document editor" });
    await user.click(textbox);
    // Type `@` inside the Canvas -> opens user mention listbox with Canvas member first and "Not in canvas" on non-member!
    await user.type(textbox, "@");
    const userListbox = await screen.findByRole("listbox", {
      name: "Canvas user mention suggestions",
    });
    expect(userListbox).toHaveTextContent("Faraz Shaikh");
    expect(userListbox).toHaveTextContent("In focus mode");
    expect(userListbox).toHaveTextContent("Not in canvas");
    expect(userListbox).toHaveTextContent("Only members of the canvas will be notified");

    // Pick Faraz Shaikh -> inserts atomic `@Faraz Shaikh` mention pill!
    await user.click(screen.getByRole("option", { name: /Faraz Shaikh/ }));
    expect(screen.getByText("@Faraz Shaikh")).toHaveClass("md-mention");

    // Type `#stor` -> opens channel listbox with private & public matching channels!
    await user.type(textbox, "#stor");
    const chanListbox = await screen.findByRole("listbox", {
      name: "Canvas channel mention suggestions",
    });
    expect(chanListbox).toHaveTextContent("storage-internal");
    expect(chanListbox).toHaveTextContent("sq-pi-sc-hpc-storage");
    await user.click(screen.getByRole("option", { name: /storage-internal/ }));
    expect(screen.getByText("#storage-internal")).toHaveClass("md-channel-mention");

    // Save flushes surgical Markdown containing `<@U_FARAZ>` and `<#C_PRIV>`!
    await user.click(screen.getByRole("button", { name: "Save" }));
    const saveMsg = posted.find((m) => m.op === "saveCanvas");
    expect(saveMsg).toBeDefined();
    expect(String(saveMsg?.markdown)).toContain("<@U_FARAZ>");
    expect(String(saveMsg?.markdown)).toContain("<#C_PRIV>");
  });

  it("renders PDF files inline via canvas PDF viewer (never CSP-blocked iframe) and assembles chunked MediaChunk transfers", async () => {
    const { emit } = installBridge();
    const pdfSnap = demoCanvasSnapshot({
      file: {
        ...demoCanvasSnapshot().file,
        id: "F_PDF_LARGE",
        title: "many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
        name: "many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
        kind: "pdf",
        filetype: "pdf",
        prettyType: "PDF",
        mimetype: "application/pdf",
        size: 3_800_000,
        isCanvas: false,
      },
      contentHtml: null,
      contentMarkdown: null,
      mediaDataUrl: null,
      mediaChunked: true,
      mediaMime: "application/pdf",
      mediaTransferId: "F_PDF_LARGE:16",
      canEdit: false,
      loading: false,
    });

    render(<FileApp initialSnapshot={pdfSnap} />);
    expect(screen.getByText(/Loading PDF/)).toBeInTheDocument();
    expect(document.querySelector("iframe")).toBeNull();

    // Stream 2 chunks of a minimal valid PDF header; once complete, LazyPdfViewer mounts cleanly!
    const b64 = btoa("%PDF-1.4\n%%EOF");
    const mid = Math.floor(b64.length / 2);
    act(() => {
      emit({
        type: "mediaChunk",
        transferId: "F_PDF_LARGE:16",
        mime: "application/pdf",
        chunkIndex: 0,
        totalChunks: 2,
        data: b64.slice(0, mid),
      });
    });
    expect(screen.getByText("Loading PDF (1/2)…")).toBeInTheDocument();

    act(() => {
      emit({
        type: "mediaChunk",
        transferId: "F_PDF_LARGE:16",
        mime: "application/pdf",
        chunkIndex: 1,
        totalChunks: 2,
        data: b64.slice(mid),
      });
    });

    // Wait for lazy PdfViewer chunk to mount inside `.file-pdf-wrap` (and NEVER an `<iframe>`).
    const pdfWrap = await screen.findByLabelText(
      /PDF document: many-clusters-one-gpu-pool-kubecon-cloudnativecon\.pdf/,
      {},
      { timeout: 5000 },
    );
    expect(pdfWrap).toBeInTheDocument();
    expect(document.querySelector("iframe")).toBeNull();
    expect(screen.getByRole("toolbar", { name: "PDF viewer controls" })).toBeInTheDocument();

    // Cloud-download button dispatches `downloadFile` and shows saved toast on `downloaded` event.
    const downloadBtn = screen.getByRole("button", { name: "Download file" });
    fireEvent.click(downloadBtn);
    act(() => {
      emit({
        type: "downloaded",
        path: "~/Downloads/many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
        filename: "many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf",
      });
    });
    expect(
      screen.getByText("Saved many-clusters-one-gpu-pool-kubecon-cloudnativecon.pdf"),
    ).toBeInTheDocument();
  });
});
