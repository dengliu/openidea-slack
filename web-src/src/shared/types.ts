export type ConversationKind = "channel" | "privateChannel" | "thread" | "dm" | "groupDm";
export type SyncMode = "disconnected" | "polling" | "socketMode" | "demo";

export interface WorkspaceInfo {
  teamId: string;
  teamName: string;
  teamUrl: string;
  userId: string;
  userName: string;
}

export interface Reaction {
  name: string;
  count: number;
  reactedByMe: boolean;
}

export interface CodeAnchor {
  label: string;
  path: string;
  line: number;
  column?: number | null;
}

export interface DiffBlock {
  title: string;
  fileName?: string | null;
  left: string;
  right: string;
}

export interface Message {
  ts: string;
  channelId: string;
  threadTs?: string | null;
  userId: string;
  authorName: string;
  text: string;
  replyCount: number;
  latestReplyTs?: string | null;
  reactions: Reaction[];
  mentionsMe: boolean;
  codeAnchors: CodeAnchor[];
  diffBlocks: DiffBlock[];
  permalink?: string | null;
}

export interface Conversation {
  id: string;
  kind: ConversationKind;
  name: string;
  topic?: string | null;
  purpose?: string | null;
  peerUserId?: string | null;
  online: boolean;
  unreadCount: number;
  mentionCount: number;
  lastReadTs?: string | null;
  latestTs?: string | null;
  latestPreview?: string | null;
  isRepoChannel: boolean;
  isPinned: boolean;
  isMuted: boolean;
  memberCount?: number | null;
}

export interface ThreadSummary {
  channelId: string;
  channelName: string;
  threadTs: string;
  rootAuthor: string;
  rootPreview: string;
  replyCount: number;
  latestReplyTs: string;
  unreadCount: number;
  mentionCount: number;
  isPinned: boolean;
  isMuted: boolean;
}

export interface DraftEntry {
  text: string;
  fromAgent: boolean;
  replyBroadcast: boolean;
}

export interface SidebarSnapshot {
  authenticated: boolean;
  demoMode: boolean;
  signingIn?: boolean;
  workspaceHost?: string;
  oauthReady?: boolean;
  hasAppToken: boolean;
  syncMode: SyncMode;
  dndEnabled: boolean;
  rateLimitedUntilHint?: string | null;
  lastError?: string | null;
  workspace?: WorkspaceInfo | null;
  totalMentions: number;
  totalUnread: number;
  activeTabKey?: string | null;
  openTabKeys: string[];
  channels: Conversation[];
  threads: ThreadSummary[];
  dms: Conversation[];
}

export interface TabSnapshot {
  tabKey: string;
  tabId: string;
  kind: ConversationKind;
  channelId: string;
  channelName: string;
  threadTs?: string | null;
  title: string;
  subtitle?: string | null;
  online?: boolean | null;
  isPinned: boolean;
  isMuted: boolean;
  demoMode: boolean;
  syncMode: SyncMode;
  dndEnabled: boolean;
  currentUserId: string;
  workspaceUrl?: string | null;
  messages: Message[];
  draft: DraftEntry;
  users: Record<string, string>;
  lastError?: string | null;
}

export interface OpenIdeaTabSnapshot {
  tabId: string;
  key: string;
  title: string;
  params: string | null;
  visible: boolean;
}

export interface OpenIdeaBridge {
  postMessage(text: string): void;
  onMessage(fn: (text: string) => void): void;
  theme: { dark: boolean; vars: Record<string, string> } | null;
  onThemeChange(fn: (theme: { dark: boolean; vars: Record<string, string> }) => void): void;
  tab?: {
    get(): Promise<OpenIdeaTabSnapshot>;
    onChange(fn: (snap: OpenIdeaTabSnapshot) => void): void;
    close(): Promise<void>;
  };
}

declare global {
  interface Window {
    openidea?: OpenIdeaBridge;
  }
}

export function conversationKeyOf(conv: Conversation): string {
  if (conv.kind === "dm" || conv.kind === "groupDm") return `dm:${conv.id}`;
  return `ch:${conv.id}`;
}

export function threadKeyOf(th: ThreadSummary): string {
  return `th:${th.channelId}:${th.threadTs}`;
}
