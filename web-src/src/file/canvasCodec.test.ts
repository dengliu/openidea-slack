import { describe, expect, it } from "vitest";
import {
  canvasHtmlToTipTapDoc,
  canvasMarkdownToTipTapDoc,
  computeCanvasEditPlan,
  extractCanvasSections,
  tiptapDocToCanvasMarkdown,
} from "./canvasCodec";

const baseCtx = {
  currentFileId: "F0BNN6JBPFT",
  users: { U_ME: "Deng Liu", U_SRINATH: "Srinath Premachandran" },
  channels: { C_HPC: "sq-pi-sc-hpc-storage" },
  linkedFiles: {
    F09F2GCF6SU: {
      id: "F09F2GCF6SU",
      title: ":mai: MAI Onboarding guide",
      isCanvas: true,
      permalink: "https://microsoft-ai.enterprise.slack.com/docs/T1/F09F2GCF6SU",
    },
  },
  customEmojis: { mai: "data:image/png;base64,iVBORw0KGgo=" },
  workspaceHost: "microsoft-ai.enterprise.slack.com",
};

describe("canvasCodec (TipTap <-> Slack Canvas HTML/Markdown & surgical section diff)", () => {
  it("parses real Slack Quip Canvas HTML with section IDs, tables, <lnk>, emojis, and linked Canvas chips, and produces surgical section_id edits", () => {
    const html = `
      <div class="quip-canvas-content">
        <h1 id="temp:C:title1">HPC Storage Canvas.</h1>
        <h3 id="temp:C:nav1"><control id="temp:C:emo1" data-remapped="true"><img src="https://slack-imgs.com/1f9ed.png" alt="compass" data-is-slack>:compass:</img></control> Quick nav</h3>
        <table data-header="row">
          <tr>
            <th><p id="temp:C:th1">Section</p></th>
            <th><p id="temp:C:th2">Jump to</p></th>
          </tr>
          <tr>
            <td><p id="temp:C:td1"><b>Dashboards</b></p></td>
            <td><p id="temp:C:td2"><lnk href="https://microsoft-ai.slack.com/docs/T1/F0BNN6JBPFT?focus_section_id=temp%3AC%3Agen1">Blob/Endpoint</lnk></p></td>
          </tr>
          <tr>
            <td><p id="temp:C:td3"><b>Onboarding</b></p></td>
            <td><p id="temp:C:td4"><control><a>F09F2GCF6SU</a></control></p></td>
          </tr>
        </table>
        <div data-section-style="5">
          <ul>
            <li id="temp:C:li1"><span id="temp:C:li1"><lnk href="https://linear.app/scsto">Linear — SCSTO</lnk></span><br/></li>
          </ul>
        </div>
        <div data-section-style="7">
          <ul class="checklist">
            <li id="temp:C:chk1" class="unchecked">Verify backup quota</li>
          </ul>
        </div>
      </div>
    `;

    const doc = canvasHtmlToTipTapDoc(html, baseCtx);
    const baseline = extractCanvasSections(doc);
    expect(baseline.some((s) => s.sectionId === "temp:C:title1" && s.kind === "title")).toBe(true);
    expect(baseline.some((s) => s.sectionId === "temp:C:li1" && s.kind === "listItem")).toBe(true);
    expect(baseline.some((s) => s.sectionId === "temp:C:chk1" && s.kind === "listItem")).toBe(true);
    expect(baseline.some((s) => s.sectionId === "temp:C:td1" && s.kind === "cell")).toBe(true);

    // Toggle checklist item `temp:C:chk1` to checked -> surgical single-section replace!
    const edited = structuredClone(doc);
    const taskList = edited.content!.find((n) => n.type === "canvasTaskList")!;
    taskList.content![0]!.attrs!.checked = true;

    const plan = computeCanvasEditPlan(baseline, edited);
    expect(plan.operations).toEqual([
      {
        operation: "replace",
        sectionId: "temp:C:chk1",
        markdown: "- [x] Verify backup quota",
      },
    ]);

    // Insert a brand-new bullet after `temp:C:li1` (without sectionId) -> surgical `insert_after`!
    const inserted = structuredClone(doc);
    const bulletList = inserted.content!.find((n) => n.type === "bulletList")!;
    bulletList.content!.push({
      type: "listItem",
      content: [{ type: "paragraph", content: [{ type: "text", text: "New runbook entry" }] }],
    });
    const insertPlan = computeCanvasEditPlan(baseline, inserted);
    expect(insertPlan.operations).toEqual([
      {
        operation: "insert_after",
        sectionId: "temp:C:li1",
        markdown: "- New runbook entry",
      },
    ]);
  });

  it("normalizes Slack Canvas API nesting gotchas (code blocks in lists/tables, lists/headings in blockquotes, data: images, mentions)", () => {
    const doc = {
      type: "doc",
      content: [
        {
          type: "blockquote",
          content: [
            { type: "heading", attrs: { level: 2 }, content: [{ type: "text", text: "Quoted Head" }] },
            {
              type: "bulletList",
              content: [
                {
                  type: "listItem",
                  content: [{ type: "paragraph", content: [{ type: "text", text: "Item A" }] }],
                },
              ],
            },
          ],
        },
        {
          type: "bulletList",
          content: [
            {
              type: "listItem",
              content: [
                { type: "paragraph", content: [{ type: "text", text: "Run command" }] },
                { type: "codeBlock", content: [{ type: "text", text: "kubectl get pods" }] },
              ],
            },
          ],
        },
        {
          type: "canvasTable",
          content: [
            {
              type: "canvasTableRow",
              content: [
                {
                  type: "canvasTableHeader",
                  content: [{ type: "paragraph", content: [{ type: "text", text: "Command" }] }],
                },
              ],
            },
            {
              type: "canvasTableRow",
              content: [
                {
                  type: "canvasTableCell",
                  content: [{ type: "codeBlock", content: [{ type: "text", text: "cargo test" }] }],
                },
              ],
            },
          ],
        },
        {
          type: "paragraph",
          content: [
            { type: "canvasMention", attrs: { kind: "user", id: "U_ME", label: "Deng Liu" } },
            { type: "text", text: " in " },
            { type: "canvasMention", attrs: { kind: "channel", id: "C_HPC", label: "sq-pi-sc-hpc-storage" } },
            { type: "canvasImage", attrs: { src: "data:image/png;base64,AAA", origSrc: "data:image/png;base64,AAA", alt: "inline" } },
          ],
        },
      ],
    };

    const md = tiptapDocToCanvasMarkdown(doc);
    // No fenced code block inside list item or table cell, no list/heading syntax inside blockquote, no base64 data URI.
    expect(md).not.toContain("```");
    expect(md).toContain("> **Quoted Head**");
    expect(md).toContain("> • Item A");
    expect(md).toContain("`kubectl get pods`");
    expect(md).toContain("| `cargo test` |");
    expect(md).toContain("<@U_ME> in <#C_HPC>");
    expect(md).not.toContain("data:image/png");
  });

  it("round-trips Markdown tables, checklists, headings, and inline marks when contentHtml is absent", () => {
    const md = [
      "# Sprint Plan",
      "",
      "| Owner | Task |",
      "| --- | --- |",
      "| **Deng** | Ship editor |",
      "",
      "- [ ] Polish toolbar",
      "- [x] Fix Canvas auth",
    ].join("\n");
    const doc = canvasMarkdownToTipTapDoc(md, baseCtx);
    const out = tiptapDocToCanvasMarkdown(doc);
    expect(out).toContain("# Sprint Plan");
    expect(out).toContain("| **Deng** | Ship editor |");
    expect(out).toContain("- [ ] Polish toolbar");
    expect(out).toContain("- [x] Fix Canvas auth");
  });

  it("renders Slack Quip bare callout <div> boxes as editable canvasCallout containers while keeping inner section_ids surgical", () => {
    const html = `
      <div class="quip-canvas-content">
        <h1 id="temp:C:title">On-call Rotation</h1>
        <div><p id="temp:C:callout1" class="line">Shift: <b>Monday 09:00 → Monday 09:00 Pacific</b>.</p></div>
        <div><h2 id="temp:C:collapse1">Collapsible Heading</h2></div>
      </div>
    `;
    const doc = canvasHtmlToTipTapDoc(html, baseCtx);
    const callouts = doc.content!.filter((n) => n.type === "canvasCallout");
    expect(callouts).toHaveLength(1);
    expect(doc.content!.some((n) => n.type === "heading" && n.attrs?.level === 2)).toBe(true);

    const baseline = extractCanvasSections(doc);
    const edited = structuredClone(doc);
    const calloutPara = edited.content!.find((n) => n.type === "canvasCallout")!.content![0]!;
    calloutPara.content = [{ type: "text", text: "Shift: Tuesday 09:00 Pacific." }];

    const plan = computeCanvasEditPlan(baseline, edited);
    expect(plan.operations).toEqual([
      {
        operation: "replace",
        sectionId: "temp:C:callout1",
        markdown: "Shift: Tuesday 09:00 Pacific.",
      },
    ]);
  });
});
