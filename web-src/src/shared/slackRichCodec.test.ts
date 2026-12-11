import { describe, expect, it } from "vitest";
import { serializeEditorToSlack, slackTextToEditorDoc } from "./slackRichCodec";

describe("slackRichCodec", () => {
  it("round-trips rich Slack mrkdwn & Markdown blocks cleanly between wire text and WYSIWYG doc", () => {
    const input = [
      "## Incident Summary",
      "<@U_FARAZ> check *critical* _latency_, ~old~ `PR418`, and <https://example.com/doc|Design Doc>",
      "> Canary passed",
      "• First item",
      "• Second item",
      "1. Step one",
      "2. Step two",
      "```rust",
      "fn main() {}",
      "```",
      "---",
    ].join("\n");

    const doc = slackTextToEditorDoc(input, { U_FARAZ: "Faraz Shaikh" });
    expect(doc.content?.[0]?.type).toBe("heading");
    expect(doc.content?.[1]?.content?.[0]).toMatchObject({
      type: "slackMention",
      attrs: { id: "U_FARAZ", label: "Faraz Shaikh", slackToken: "<@U_FARAZ>" },
    });

    const roundTripped = serializeEditorToSlack(doc);
    expect(roundTripped).toBe(input);
  });

  it("serializes underline, hardBreak, and plain-text @here mentions", () => {
    const out = serializeEditorToSlack({
      type: "doc",
      content: [
        {
          type: "paragraph",
          content: [
            { type: "text", text: "@here " },
            { type: "text", text: "note", marks: [{ type: "underline" }] },
            { type: "hardBreak" },
            { type: "text", text: "done", marks: [{ type: "bold" }] },
          ],
        },
      ],
    });
    expect(out).toBe("<!here> n\u0332o\u0332t\u0332e\u0332\n*done*");
  });
});
