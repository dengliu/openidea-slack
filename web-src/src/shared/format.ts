/** Formats a Slack epoch timestamp (`"1765392100.000100"`) in the user's local timezone. */
export function formatSlackTimestamp(ts: string): string {
  const sec = Number.parseFloat(ts);
  if (!Number.isFinite(sec) || sec <= 0) return "";
  const date = new Date(sec * 1000);
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) {
    return new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(date);
  }
  return new Intl.DateTimeFormat(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export type MessageBlock =
  | { kind: "text"; text: string }
  | { kind: "code"; language: string; code: string };

/** Splits Slack message text into prose and fenced code blocks. */
export function parseMessageBlocks(text: string): MessageBlock[] {
  const blocks: MessageBlock[] = [];
  const lines = text.split("\n");
  let prose: string[] = [];
  let i = 0;

  const flushProse = () => {
    if (prose.length > 0) {
      blocks.push({ kind: "text", text: prose.join("\n") });
      prose = [];
    }
  };

  while (i < lines.length) {
    const line = lines[i]!;
    const trimmed = line.trim();
    if (trimmed.startsWith("```")) {
      flushProse();
      const language = trimmed.slice(3).trim();
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i]!.trim().startsWith("```")) {
        codeLines.push(lines[i]!);
        i++;
      }
      blocks.push({ kind: "code", language, code: codeLines.join("\n") });
      i++;
    } else {
      prose.push(line);
      i++;
    }
  }
  flushProse();
  return blocks;
}

/** Replaces Slack mrkdwn user/channel/link tokens with clean readable display text. */
export function expandSlackMrkdwn(text: string, users: Record<string, string>): string {
  return text
    .replace(/<@([A-Z0-9_]+)(?:\|([^>]+))?>/g, (_m, id: string, label?: string) => {
      const name = label || users[id] || id;
      return `@${name}`;
    })
    .replace(/<#([A-Z0-9_]+)\|([^>]+)>/g, (_m, _id: string, name: string) => `#${name}`)
    .replace(/<!(here|channel|everyone)>/g, (_m, tag: string) => `@${tag}`)
    .replace(/<(https?:\/\/[^|>]+)\|([^>]+)>/g, (_m, _url: string, label: string) => label)
    .replace(/<(https?:\/\/[^>]+)>/g, (_m, url: string) => url);
}

export function authorInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0]!.slice(0, 2).toUpperCase();
  return `${parts[0]![0] ?? ""}${parts[parts.length - 1]![0] ?? ""}`.toUpperCase();
}

export function reactionLabel(name: string): string {
  return `:${name}:`;
}
