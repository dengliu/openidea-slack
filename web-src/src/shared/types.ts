export type ConversationKind = "channel" | "privateChannel" | "thread" | "dm" | "groupDm";
export type SyncMode = "disconnected" | "polling" | "socketMode" | "desktopRtm" | "demo";
export type SectionType =
  | "stars"
  | "standard"
  | "slackConnect"
  | "userGroup"
  | "channels"
  | "directMessages"
  | "threads";
export type SectionFilter = "all" | "activeOnly" | "unreadsOnly";
export type SectionSort = "alpha" | "recent" | "priority";
export type SectionSource = "slackApi" | "slackDesktop" | "local";

export interface WorkspaceInfo {
  teamId: string;
  teamName: string;
  teamUrl: string;
  userId: string;
  userName: string;
}

export interface UserView {
  id: string;
  username?: string;
  displayName: string;
  title?: string | null;
  online: boolean;
  dndSnoozed: boolean;
  isBot: boolean;
  avatarDataUrl?: string | null;
  statusEmoji?: string | null;
  statusText?: string | null;
}

export interface SidebarSection {
  id: string;
  kind: SectionType;
  name: string;
  emoji?: string | null;
  channelIds: string[];
  collapsed: boolean;
  filter: SectionFilter;
  sort: SectionSort;
  source: SectionSource;
}

export interface Reaction {
  name: string;
  count: number;
  reactedByMe: boolean;
  users?: string[];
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

export interface LinkPreview {
  url: string;
  title?: string | null;
  text?: string | null;
  siteName?: string | null;
  authorName?: string | null;
  badge?: string | null;
  fields?: string[];
  color?: string | null;
  footer?: string | null;
  serviceIconUrl?: string | null;
  serviceIconDataUrl?: string | null;
  thumbUrl?: string | null;
  thumbDataUrl?: string | null;
  imageUrl?: string | null;
  imageDataUrl?: string | null;
  isFile?: boolean;
  fileId?: string | null;
  canvasPreviewMarkdown?: string | null;
  isSlackQuote?: boolean;
  quoteChannelId?: string | null;
  quoteChannelName?: string | null;
  quoteMessageTs?: string | null;
  quoteThreadTs?: string | null;
  quoteUserId?: string | null;
  quoteReplyCount?: number | null;
  needsPermission?: boolean;
  authProvider?: string | null;
  authPrompt?: string | null;
}

export interface ProviderAuthState {
  provider: string;
  status: string;
  url?: string | null;
  userCode?: string | null;
  verificationUri?: string | null;
  message?: string | null;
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
  replyUsers?: string[];
  reactions: Reaction[];
  mentionsMe: boolean;
  codeAnchors: CodeAnchor[];
  diffBlocks: DiffBlock[];
  attachments?: LinkPreview[];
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
  peerDnd?: boolean;
  peerAvatarDataUrl?: string | null;
  peerStatusEmoji?: string | null;
  peerStatusText?: string | null;
  isExtShared?: boolean;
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
  desktopPushConfigured?: boolean;
  desktopApiActive?: boolean;
  desktopTokenAutoDetected?: boolean;
  desktopPushPausedReason?: string | null;
  desktopPushSyncCommand?: string;
  syncMode: SyncMode;
  dndEnabled: boolean;
  rateLimitedUntilHint?: string | null;
  lastError?: string | null;
  authExpired?: boolean;
  workspace?: WorkspaceInfo | null;
  totalMentions: number;
  totalUnread: number;
  activeTabKey?: string | null;
  openTabKeys: string[];
  sections?: SidebarSection[];
  sectionsSource?: string | null;
  channels: Conversation[];
  threads: ThreadSummary[];
  dms: Conversation[];
  files?: SlackFile[];
  filesTotalCount?: number | null;
  filesHasMore?: boolean;
  recentFileIds?: string[];
  filesMissingScope?: string | null;
  customEmojis?: Record<string, string>;
}

export type SlackFileKind = "canvas" | "pdf" | "image" | "code" | "document" | "other";

export interface SlackFile {
  id: string;
  title: string;
  name: string;
  kind: SlackFileKind;
  filetype: string;
  prettyType: string;
  mimetype: string;
  size: number;
  userId: string;
  authorName: string;
  created: number;
  updated: number;
  urlPrivate?: string | null;
  urlPrivateDownload?: string | null;
  permalink?: string | null;
  previewText?: string | null;
  channels?: string[];
  isStarred: boolean;
  isCanvas: boolean;
  readTimeMin?: number | null;
  lastViewedAt?: number | null;
  headerImageUrl?: string | null;
}

export interface LinkedFileRef {
  id: string;
  title: string;
  isCanvas: boolean;
  permalink?: string | null;
}

export interface CanvasChannelOption {
  id: string;
  name: string;
  isPrivate?: boolean;
}

export interface FileTabSnapshot {
  tabKey: string;
  file: SlackFile;
  contentHtml?: string | null;
  contentMarkdown?: string | null;
  contentCode?: string | null;
  mediaDataUrl?: string | null;
  mediaChunked?: boolean;
  mediaMime?: string | null;
  mediaTransferId?: string | null;
  coverImageDataUrl?: string | null;
  inlineImages?: Record<string, string>;
  linkedFiles?: Record<string, LinkedFileRef>;
  customEmojis?: Record<string, string>;
  channels?: Record<string, string>;
  channelOptions?: CanvasChannelOption[];
  workspaceHost?: string | null;
  currentUserId?: string | null;
  canvasMemberIds?: string[];
  canEdit: boolean;
  loading: boolean;
  missingScope?: string | null;
  lastError?: string | null;
  users: Record<string, string>;
  userProfiles?: Record<string, UserView>;
  canvasFontSize?: number | null;
  demoMode: boolean;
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
  peerProfile?: UserView | null;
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
  userProfiles?: Record<string, UserView>;
  customEmojis?: Record<string, string>;
  mentionCandidates?: UserView[];
  chatFontSize?: number | null;
  scrollToTs?: string | null;
  hasMoreOlder?: boolean;
  lastError?: string | null;
  authExpired?: boolean;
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
