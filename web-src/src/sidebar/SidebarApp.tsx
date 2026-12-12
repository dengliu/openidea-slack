import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Avatar } from "../shared/Avatar";
import { resolveEmojiToken, resolveSlackEmoji } from "../shared/emoji";
import { FilesFilterBar, type FilterEntityPool } from "./FilesFilterBar";
import {
  countActiveAdvancedFilters,
  createDefaultFilesFilterState,
  disallowsRecentlyViewedSort,
  fileMatchesLocalFilter,
  isDefaultFilesBrowseState,
  resolveDateFilter,
  resolveSortForTypeChange,
  selectedSlackTypeTokens,
  sortFilesLocally,
  type AdvancedFilesFilters,
  type FilesFilterState,
  type FilesScope,
  type FilesSort,
  type FileTypeCategoryKey,
} from "./filesFilterModel";
import {
  BellIcon,
  BellOffIcon,
  BoltIcon,
  CanvasIcon,
  CheckIcon,
  ChevronIcon,
  CloudDownloadIcon,
  CodeIcon,
  FileDocIcon,
  FolderIcon,
  GlobeIcon,
  HashIcon,
  ImageFileIcon,
  LockIcon,
  MoreIcon,
  PinIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  SettingsIcon,
  SplitRightIcon,
  StarFilledIcon,
  StarIcon,
  ThreadIcon,
  TrashIcon,
  UserIcon,
  UsersGroupIcon,
} from "../shared/icons";
import {
  conversationKeyOf,
  threadKeyOf,
  type CanvasChannelOption,
  type Conversation,
  type SectionFilter,
  type SectionSort,
  type SidebarSection,
  type SidebarSnapshot,
  type SlackFile,
  type ThreadSummary,
  type UserView,
} from "../shared/types";

interface RowItem {
  id: string;
  key: string;
  title: string;
  subtitle?: string;
  kind: "channel" | "privateChannel" | "thread" | "dm" | "groupDm";
  unread: number;
  mentions: number;
  isPinned: boolean;
  isMuted: boolean;
  isRepoChannel?: boolean;
  isExtShared?: boolean;
  online?: boolean;
  dndSnoozed?: boolean;
  avatarDataUrl?: string | null;
  statusEmoji?: string | null;
  statusText?: string | null;
  latestTs?: string | null;
  isOpen: boolean;
  replyCount?: number;
}

interface RenderedSection {
  id: string;
  label: string;
  sectionKind: SidebarSection["kind"] | "pinned" | "mentions";
  collapsed: boolean;
  filter: SectionFilter;
  sort: SectionSort;
  manageable: boolean;
  canDelete: boolean;
  canRename: boolean;
  rows: RowItem[];
  unreadTotal: number;
}

function send(op: Record<string, unknown>) {
  window.openidea?.postMessage(JSON.stringify(op));
}

function convToRow(c: Conversation, openSet: ReadonlySet<string>): RowItem {
  const key = conversationKeyOf(c);
  return {
    id: c.id,
    key,
    title: c.name,
    subtitle: c.latestPreview ?? c.topic ?? undefined,
    kind: c.kind,
    unread: c.unreadCount,
    mentions: c.mentionCount,
    isPinned: c.isPinned,
    isMuted: c.isMuted,
    isRepoChannel: c.isRepoChannel,
    isExtShared: c.isExtShared,
    online: c.kind === "dm" ? c.online : undefined,
    dndSnoozed: c.peerDnd,
    avatarDataUrl: c.peerAvatarDataUrl,
    statusEmoji: c.peerStatusEmoji,
    statusText: c.peerStatusText,
    latestTs: c.latestTs,
    isOpen: openSet.has(key),
  };
}

function threadToRow(th: ThreadSummary, openSet: ReadonlySet<string>): RowItem {
  const key = threadKeyOf(th);
  return {
    id: `${th.channelId}:${th.threadTs}`,
    key,
    title: `${th.channelName}: ${th.rootPreview || "Thread"}`,
    subtitle: `${th.rootAuthor} · ${th.replyCount} ${th.replyCount === 1 ? "reply" : "replies"}`,
    kind: "thread",
    unread: th.unreadCount,
    mentions: th.mentionCount,
    isPinned: th.isPinned,
    isMuted: th.isMuted,
    latestTs: th.latestReplyTs,
    isOpen: openSet.has(key),
    replyCount: th.replyCount,
  };
}

function applyFilterAndSort(rows: RowItem[], filter: SectionFilter, sort: SectionSort): RowItem[] {
  let out = rows;
  if (filter === "unreadsOnly") {
    out = out.filter((r) => !r.isMuted && (r.unread > 0 || r.mentions > 0));
  } else if (filter === "activeOnly") {
    out = out.filter((r) => !r.isMuted && (r.unread > 0 || r.mentions > 0 || r.online || r.isOpen));
  }
  const sorted = [...out];
  sorted.sort((a, b) => {
    if (sort === "recent") {
      return (b.latestTs ?? "").localeCompare(a.latestTs ?? "") || a.title.localeCompare(b.title);
    }
    if (sort === "priority") {
      return (
        b.mentions - a.mentions ||
        b.unread - a.unread ||
        Number(!!b.online) - Number(!!a.online) ||
        a.title.localeCompare(b.title)
      );
    }
    return a.title.replace(/^[#@]/, "").localeCompare(b.title.replace(/^[#@]/, ""), undefined, {
      sensitivity: "base",
    });
  });
  return sorted;
}

function formatFileEditedAgo(epochSec: number): string {
  if (!epochSec || epochSec <= 0) return "";
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSec);
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  const days = Math.floor(diff / 86400);
  if (days === 1) return "yesterday";
  if (days < 30) return `${days}d ago`;
  return new Date(epochSec * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

function highlightQueryTokens(text: string, query: string, keyPrefix: string): ReactNode[] {
  const tokens = query
    .trim()
    .split(/\s+/)
    .filter((t) => t.length >= 2);
  if (tokens.length === 0) return [text];
  const escaped = tokens.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const re = new RegExp(`(${escaped.join("|")})`, "gi");
  const parts = text.split(re);
  return parts.map((part, i) =>
    i % 2 === 1 ? (
      <mark key={`${keyPrefix}-hl-${i}`} className="file-match-hl">
        {part}
      </mark>
    ) : (
      part
    ),
  );
}

function renderFileTitleWithEmojis(
  raw: string,
  customEmojis: Record<string, string> = {},
  highlightQuery = "",
): ReactNode[] {
  const decoded = raw
    .replaceAll("&amp;", "&")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&apos;", "'");
  const re = /:([a-z0-9_+-]+(?:::skin-tone-\d)?):/gi;
  const out: ReactNode[] = [];
  let last = 0;
  let idx = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(decoded)) !== null) {
    if (m.index > last) {
      out.push(...highlightQueryTokens(decoded.slice(last, m.index), highlightQuery, `seg-${idx++}`));
    }
    const name = m[1]!.split("::")[0]!.toLowerCase();
    const resolved = resolveEmojiToken(m[0], customEmojis);
    if (resolved?.kind === "image") {
      out.push(
        <img
          key={`fe-${idx++}`}
          className="canvas-custom-emoji"
          src={resolved.src}
          alt={`:${name}:`}
          title={`:${name}:`}
        />,
      );
    } else if (resolved?.kind === "unicode") {
      out.push(resolved.glyph);
    } else {
      out.push(m[0]);
    }
    last = m.index + m[0].length;
  }
  if (last < decoded.length) {
    out.push(...highlightQueryTokens(decoded.slice(last), highlightQuery, `seg-${idx++}`));
  }
  return out;
}

function SidebarFileGlyph({ file }: { file: SlackFile }) {
  if (file.isCanvas || file.kind === "canvas") return <CanvasIcon size={13} />;
  if (file.kind === "image") return <ImageFileIcon size={13} />;
  if (file.kind === "code") return <CodeIcon size={13} />;
  return <FileDocIcon size={13} />;
}

export function SidebarApp({ initialSnapshot = null }: { initialSnapshot?: SidebarSnapshot | null }) {
  const [snapshot, setSnapshot] = useState<SidebarSnapshot | null>(initialSnapshot);
  const [workspaceInput, setWorkspaceInput] = useState(initialSnapshot?.workspaceHost ?? "");
  const [sidebarTab, setSidebarTab] = useState<"home" | "files">("home");
  const [filesFilter, setFilesFilter] = useState<FilesFilterState>(() =>
    createDefaultFilesFilterState(),
  );
  const [remoteFileSearch, setRemoteFileSearch] = useState<{
    query: string;
    filter: string;
    files: SlackFile[];
    page: number;
    hasMore: boolean;
    totalCount?: number | null;
    requestId?: number;
    error?: string | null;
  } | null>(null);
  const [remoteFilterEntities, setRemoteFilterEntities] = useState<FilterEntityPool | null>(null);
  const [fileSearchLoading, setFileSearchLoading] = useState(false);
  const [loadingMoreFiles, setLoadingMoreFiles] = useState(false);
  const [selectedFileIndex, setSelectedFileIndex] = useState(-1);
  const filesScrollRef = useRef<HTMLDivElement>(null);
  const filesSentinelRef = useRef<HTMLDivElement>(null);
  const loadingMoreFilesRef = useRef(false);
  const loadMoreSafetyTimerRef = useRef<number | null>(null);
  const filesRequestIdRef = useRef(0);
  const activeFilesRequestIdRef = useRef(0);
  const prevFileQueryRef = useRef("");
  const [showNewCanvas, setShowNewCanvas] = useState(false);
  const [newCanvasTitle, setNewCanvasTitle] = useState("");
  const [query, setQuery] = useState("");
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [localCollapsed, setLocalCollapsed] = useState<Record<string, boolean>>({});
  const [openMenuSectionId, setOpenMenuSectionId] = useState<string | null>(null);
  const [newSectionName, setNewSectionName] = useState("");
  const [renamingSectionId, setRenamingSectionId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [moveRowChannelId, setMoveRowChannelId] = useState<string | null>(null);
  const [showDesktopPushPanel, setShowDesktopPushPanel] = useState(false);
  const [connectingDesktopPush, setConnectingDesktopPush] = useState(false);
  const [copiedSyncCmd, setCopiedSyncCmd] = useState(false);
  const [showManualDesktopPaste, setShowManualDesktopPaste] = useState(false);
  const [manualCookieD, setManualCookieD] = useState("");
  const [manualTokenXoxc, setManualTokenXoxc] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    window.openidea?.onMessage((raw) => {
      try {
        const msg = JSON.parse(raw) as {
          type?: string;
          snapshot?: SidebarSnapshot;
          query?: string;
          filter?: string;
          files?: SlackFile[];
          page?: number;
          hasMore?: boolean;
          totalCount?: number | null;
          requestId?: number;
          error?: string | null;
          kind?: "from" | "in";
          users?: UserView[];
          channels?: CanvasChannelOption[];
        };
        if (msg.type === "state" && msg.snapshot) {
          setSnapshot(msg.snapshot);
          setConnectingDesktopPush(false);
          if (loadingMoreFilesRef.current) {
            loadingMoreFilesRef.current = false;
            setLoadingMoreFiles(false);
            if (loadMoreSafetyTimerRef.current !== null) {
              window.clearTimeout(loadMoreSafetyTimerRef.current);
              loadMoreSafetyTimerRef.current = null;
            }
          }
          if (msg.snapshot.workspaceHost) {
            setWorkspaceInput((prev) => (prev ? prev : msg.snapshot!.workspaceHost ?? ""));
          }
        } else if (msg.type === "fileSearchResults") {
          if (
            msg.requestId !== undefined &&
            activeFilesRequestIdRef.current > 0 &&
            msg.requestId !== activeFilesRequestIdRef.current
          ) {
            return;
          }
          const incomingPage = msg.page ?? 1;
          const incomingFiles = msg.files ?? [];
          setRemoteFileSearch((prev) => {
            if (incomingPage > 1 && prev && prev.requestId === msg.requestId) {
              const seen = new Set(prev.files.map((f) => f.id));
              const merged = [...prev.files];
              for (const f of incomingFiles) {
                if (!seen.has(f.id)) {
                  seen.add(f.id);
                  merged.push(f);
                }
              }
              return {
                query: msg.query ?? prev.query,
                filter: msg.filter ?? prev.filter,
                files: merged,
                page: incomingPage,
                hasMore: Boolean(msg.hasMore),
                totalCount: msg.totalCount ?? prev.totalCount ?? null,
                requestId: msg.requestId,
                error: msg.error ?? null,
              };
            }
            return {
              query: msg.query ?? "",
              filter: msg.filter ?? "all",
              files: incomingFiles,
              page: incomingPage,
              hasMore: Boolean(msg.hasMore),
              totalCount: msg.totalCount ?? null,
              requestId: msg.requestId,
              error: msg.error ?? null,
            };
          });
          setFileSearchLoading(false);
          if (loadingMoreFilesRef.current) {
            loadingMoreFilesRef.current = false;
            setLoadingMoreFiles(false);
            if (loadMoreSafetyTimerRef.current !== null) {
              window.clearTimeout(loadMoreSafetyTimerRef.current);
              loadMoreSafetyTimerRef.current = null;
            }
          }
        } else if (msg.type === "filterEntityResults") {
          setRemoteFilterEntities({
            kind: msg.kind === "from" ? "from" : "in",
            query: msg.query ?? "",
            users: msg.users ?? [],
            channels: msg.channels ?? [],
          });
        }
      } catch {
        // Ignore malformed envelopes.
      }
    });
    send({ op: "ready" });
  }, []);

  const isDefaultFilesBrowse = useMemo(
    () => isDefaultFilesBrowseState(filesFilter),
    [filesFilter],
  );

  const buildQueryFilesPayload = useCallback(
    (state: FilesFilterState, page: number, requestId: number) => {
      const dateBounds = resolveDateFilter(state.advanced.date);
      return {
        op: "queryFiles",
        query: state.query.trim(),
        scope: state.scope,
        types: selectedSlackTypeTokens(state.selectedTypes),
        sort: state.sort,
        fromUsers: state.scope === "createdByYou" ? [] : state.advanced.from.map((u) => u.id),
        inTargets: state.advanced.inTargets.map((t) => ({
          id: t.id,
          kind: t.kind,
          name: t.name,
        })),
        afterDate: dateBounds.afterDate ?? null,
        beforeDate: dateBounds.beforeDate ?? null,
        page,
        requestId,
      };
    },
    [],
  );

  // Live backend Slack Files query whenever search text, scope, Types, Sort, or Filter by changes.
  useEffect(() => {
    const q = filesFilter.query.trim();
    const queryChanged = q !== prevFileQueryRef.current;
    prevFileQueryRef.current = q;
    setSelectedFileIndex(-1);

    const onlyShortQuery =
      q.length === 1 &&
      filesFilter.scope === "all" &&
      filesFilter.sort === "score" &&
      countActiveAdvancedFilters(filesFilter.advanced, filesFilter.scope) === 0;

    if (
      sidebarTab !== "files" ||
      !snapshot?.authenticated ||
      snapshot.demoMode ||
      filesFilter.scope === "starred" ||
      isDefaultFilesBrowse ||
      onlyShortQuery
    ) {
      setFileSearchLoading(false);
      if (isDefaultFilesBrowse || filesFilter.scope === "starred") {
        activeFilesRequestIdRef.current = 0;
        setRemoteFileSearch(null);
      }
      return;
    }

    const reqId = ++filesRequestIdRef.current;
    activeFilesRequestIdRef.current = reqId;
    setFileSearchLoading(true);
    const delayMs = queryChanged && q.length > 0 ? 260 : 0;
    const timer = window.setTimeout(() => {
      send(buildQueryFilesPayload(filesFilter, 1, reqId));
    }, delayMs);
    return () => {
      window.clearTimeout(timer);
    };
  }, [
    sidebarTab,
    filesFilter,
    isDefaultFilesBrowse,
    snapshot?.authenticated,
    snapshot?.demoMode,
    buildQueryFilesPayload,
  ]);

  const canLoadMoreFiles =
    sidebarTab === "files" &&
    filesFilter.scope !== "starred" &&
    Boolean(snapshot?.authenticated) &&
    !snapshot?.demoMode &&
    (isDefaultFilesBrowse
      ? Boolean(snapshot?.filesHasMore)
      : Boolean(remoteFileSearch?.hasMore) && !fileSearchLoading);

  const triggerLoadMoreFiles = () => {
    if (!canLoadMoreFiles || loadingMoreFilesRef.current) return;
    loadingMoreFilesRef.current = true;
    setLoadingMoreFiles(true);
    if (loadMoreSafetyTimerRef.current !== null) {
      window.clearTimeout(loadMoreSafetyTimerRef.current);
    }
    loadMoreSafetyTimerRef.current = window.setTimeout(() => {
      loadingMoreFilesRef.current = false;
      setLoadingMoreFiles(false);
      loadMoreSafetyTimerRef.current = null;
    }, 8000);
    if (isDefaultFilesBrowse) {
      send({ op: "loadMoreFiles" });
    } else if (remoteFileSearch) {
      const nextPage = (remoteFileSearch.page || 1) + 1;
      const reqId = activeFilesRequestIdRef.current || ++filesRequestIdRef.current;
      activeFilesRequestIdRef.current = reqId;
      send(buildQueryFilesPayload(filesFilter, nextPage, reqId));
    }
  };

  useEffect(() => {
    if (!canLoadMoreFiles || typeof IntersectionObserver === "undefined") return;
    const sentinel = filesSentinelRef.current;
    const root = filesScrollRef.current;
    if (!sentinel) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          triggerLoadMoreFiles();
        }
      },
      { root: root ?? null, rootMargin: "0px 0px 180px 0px" },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [canLoadMoreFiles, snapshot?.files?.length, remoteFileSearch?.files?.length, filesFilter]);

  const handleSearchFilterEntities = useCallback((kind: "from" | "in", q: string) => {
    send({ op: "searchFilterEntities", kind, query: q });
  }, []);

  const handleChangeFileScope = useCallback((scope: FilesScope) => {
    setFilesFilter((prev) => {
      const hasSearchOrAdv =
        prev.query.trim().length > 0 || countActiveAdvancedFilters(prev.advanced, scope) > 0;
      const disallowRecent =
        prev.query.trim().length === 0 && disallowsRecentlyViewedSort(prev.selectedTypes);
      let nextSort: FilesSort = prev.sort;
      if (disallowRecent && nextSort === "last_engaged") {
        nextSort = "timestamp";
      } else if (!hasSearchOrAdv) {
        if (scope === "createdByYou" && prev.sort === "last_engaged") {
          nextSort = "timestamp";
        } else if (
          scope !== "createdByYou" &&
          prev.scope === "createdByYou" &&
          prev.sort === "timestamp" &&
          !disallowRecent
        ) {
          nextSort = "last_engaged";
        }
      }
      return { ...prev, scope, sort: nextSort };
    });
  }, []);

  const handleChangeFileTypes = useCallback((selectedTypes: FileTypeCategoryKey[]) => {
    setFilesFilter((prev) => ({
      ...prev,
      selectedTypes,
      sort: resolveSortForTypeChange(prev, selectedTypes),
    }));
  }, []);

  const handleChangeFileSort = useCallback((sort: FilesSort) => {
    setFilesFilter((prev) => ({ ...prev, sort }));
  }, []);

  const handleApplyAdvancedFilters = useCallback((advanced: AdvancedFilesFilters) => {
    setFilesFilter((prev) => {
      const hasAdv = countActiveAdvancedFilters(advanced, prev.scope) > 0;
      const hasQuery = prev.query.trim().length > 0;
      const disallowRecent = !hasQuery && disallowsRecentlyViewedSort(prev.selectedTypes);
      let nextSort = prev.sort;
      if (!hasAdv && !hasQuery && prev.sort === "score") {
        nextSort =
          prev.scope === "createdByYou" || disallowRecent ? "timestamp" : "last_engaged";
      } else if (disallowRecent && nextSort === "last_engaged") {
        nextSort = "timestamp";
      }
      return { ...prev, advanced, sort: nextSort };
    });
  }, []);

  const handleChangeFileQuery = useCallback((nextQuery: string) => {
    setFilesFilter((prev) => {
      const wasEmpty = prev.query.trim().length === 0;
      const nowEmpty = nextQuery.trim().length === 0;
      const disallowRecent = disallowsRecentlyViewedSort(prev.selectedTypes);
      let nextSort = prev.sort;
      if (wasEmpty && !nowEmpty) {
        nextSort = "score";
      } else if (!wasEmpty && nowEmpty) {
        if (prev.sort === "score") {
          const hasAdv = countActiveAdvancedFilters(prev.advanced, prev.scope) > 0;
          if (!hasAdv) {
            nextSort =
              prev.scope === "createdByYou" || disallowRecent ? "timestamp" : "last_engaged";
          }
        } else if (disallowRecent && prev.sort === "last_engaged") {
          nextSort = "timestamp";
        }
      }
      return { ...prev, query: nextQuery, sort: nextSort };
    });
  }, []);

  useEffect(() => {
    return () => {
      if (loadMoreSafetyTimerRef.current !== null) {
        window.clearTimeout(loadMoreSafetyTimerRef.current);
      }
    };
  }, []);

  // Close floating section / move menus when clicking outside.
  useEffect(() => {
    if (!openMenuSectionId && !moveRowChannelId) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.closest(".section-menu, .section-menu-trigger, .move-menu, .move-menu-trigger")) {
        return;
      }
      setOpenMenuSectionId(null);
      setMoveRowChannelId(null);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [openMenuSectionId, moveRowChannelId]);

  const openSet = useMemo(() => new Set(snapshot?.openTabKeys ?? []), [snapshot?.openTabKeys]);

  const customSections = useMemo(
    () => (snapshot?.sections ?? []).filter((s) => s.kind === "standard" || s.kind === "stars"),
    [snapshot?.sections],
  );

  const sections = useMemo<RenderedSection[]>(() => {
    if (!snapshot) return [];
    const q = query.trim().toLowerCase();
    const matches = (row: RowItem) =>
      !q ||
      row.title.toLowerCase().includes(q) ||
      (row.subtitle?.toLowerCase().includes(q) ?? false) ||
      (row.statusText?.toLowerCase().includes(q) ?? false);

    const channels = snapshot.channels.map((c) => convToRow(c, openSet));
    const threads = snapshot.threads.map((t) => threadToRow(t, openSet));
    const dms = snapshot.dms.map((d) => convToRow(d, openSet));

    const convById = new Map<string, RowItem>();
    for (const row of [...channels, ...dms]) {
      convById.set(row.id, row);
    }

    const syncedSections = snapshot.sections ?? [];
    if (syncedSections.length === 0) {
      // Classic fallback layout when no Slack sections are configured yet.
      const filtCh = channels.filter(matches);
      const filtTh = threads.filter(matches);
      const filtDm = dms.filter(matches);
      const all = [...filtCh, ...filtTh, ...filtDm];
      const pinned = all.filter((r) => r.isPinned);
      const mentions = all.filter((r) => !r.isMuted && (r.mentions > 0 || (r.kind === "dm" && r.unread > 0)));
      const out: RenderedSection[] = [];
      if (pinned.length > 0) {
        out.push({
          id: "pinned",
          label: "Pinned",
          sectionKind: "pinned",
          collapsed: !!localCollapsed["pinned"],
          filter: "all",
          sort: "alpha",
          manageable: false,
          canDelete: false,
          canRename: false,
          rows: pinned,
          unreadTotal: pinned.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
        });
      }
      if (mentions.length > 0) {
        out.push({
          id: "mentions",
          label: "Mentions & Unread",
          sectionKind: "mentions",
          collapsed: !!localCollapsed["mentions"],
          filter: "all",
          sort: "priority",
          manageable: false,
          canDelete: false,
          canRename: false,
          rows: mentions,
          unreadTotal: mentions.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
        });
      }
      out.push({
        id: "channels",
        label: "Channels",
        sectionKind: "channels",
        collapsed: !!localCollapsed["channels"],
        filter: "all",
        sort: "alpha",
        manageable: false,
        canDelete: false,
        canRename: false,
        rows: filtCh,
        unreadTotal: filtCh.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
      });
      out.push({
        id: "threads",
        label: "Active Threads",
        sectionKind: "threads",
        collapsed: !!localCollapsed["threads"],
        filter: "all",
        sort: "recent",
        manageable: false,
        canDelete: false,
        canRename: false,
        rows: filtTh,
        unreadTotal: filtTh.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
      });
      out.push({
        id: "dms",
        label: "Direct Messages",
        sectionKind: "directMessages",
        collapsed: !!localCollapsed["dms"],
        filter: "all",
        sort: "priority",
        manageable: false,
        canDelete: false,
        canRename: false,
        rows: filtDm,
        unreadTotal: filtDm.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
      });
      return out;
    }

    // Slack Desktop-faithful section layout!
    const assignedChannelIds = new Set<string>();
    for (const s of syncedSections) {
      if (s.kind === "standard" || s.kind === "userGroup" || s.kind === "stars") {
        for (const cid of s.channelIds) assignedChannelIds.add(cid);
      }
    }

    const rendered: RenderedSection[] = [];
    for (const sec of syncedSections) {
      let rawRows: RowItem[] = [];
      if (sec.kind === "stars") {
        const seen = new Set<string>();
        for (const cid of sec.channelIds) {
          const r = convById.get(cid);
          if (r && !seen.has(r.key)) {
            seen.add(r.key);
            rawRows.push(r);
          }
        }
        for (const r of [...channels, ...threads, ...dms]) {
          if (r.isPinned && !seen.has(r.key)) {
            seen.add(r.key);
            rawRows.push(r);
          }
        }
      } else if (sec.kind === "standard" || sec.kind === "userGroup") {
        const seen = new Set<string>();
        for (const cid of sec.channelIds) {
          const r = convById.get(cid);
          if (r && !seen.has(r.key)) {
            seen.add(r.key);
            rawRows.push(r);
          }
        }
      } else if (sec.kind === "slackConnect") {
        const seen = new Set<string>();
        for (const cid of sec.channelIds) {
          const r = convById.get(cid);
          if (r && !seen.has(r.key)) {
            seen.add(r.key);
            rawRows.push(r);
          }
        }
        for (const r of channels) {
          if (r.isExtShared && !seen.has(r.key)) {
            seen.add(r.key);
            rawRows.push(r);
          }
        }
      } else if (sec.kind === "channels") {
        rawRows = channels.filter((c) => !c.isExtShared && !assignedChannelIds.has(c.id));
      } else if (sec.kind === "directMessages") {
        rawRows = dms;
      } else if (sec.kind === "threads") {
        rawRows = threads;
      }

      const unreadTotal = rawRows.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0);
      const filteredRows = applyFilterAndSort(rawRows.filter(matches), q ? "all" : sec.filter, sec.sort);

      // Hide empty Starred / External connections sections when searching or unpopulated.
      if (q && filteredRows.length === 0) continue;
      if (!q && (sec.kind === "stars" || sec.kind === "slackConnect") && rawRows.length === 0) {
        continue;
      }

      rendered.push({
        id: sec.id,
        label: sec.name,
        sectionKind: sec.kind,
        collapsed: q ? false : sec.collapsed,
        filter: sec.filter,
        sort: sec.sort,
        manageable: true,
        canDelete: sec.kind === "standard",
        canRename: sec.kind === "standard",
        rows: filteredRows,
        unreadTotal,
      });
    }

    // Always surface Active Threads if present and not already a section.
    if (!syncedSections.some((s) => s.kind === "threads") && threads.length > 0) {
      const filtTh = threads.filter(matches);
      if (!q || filtTh.length > 0) {
        rendered.push({
          id: "threads",
          label: "Active Threads",
          sectionKind: "threads",
          collapsed: q ? false : !!localCollapsed["threads"],
          filter: "all",
          sort: "recent",
          manageable: false,
          canDelete: false,
          canRename: false,
          rows: filtTh,
          unreadTotal: filtTh.reduce((acc, r) => acc + (r.isMuted ? 0 : r.unread), 0),
        });
      }
    }

    return rendered;
  }, [snapshot, openSet, query, localCollapsed]);

  const flatRows = useMemo(() => {
    const out: RowItem[] = [];
    const seen = new Set<string>();
    for (const sec of sections) {
      if (sec.collapsed) continue;
      for (const row of sec.rows) {
        if (!seen.has(row.key)) {
          seen.add(row.key);
          out.push(row);
        }
      }
    }
    return out;
  }, [sections]);

  const handleSearchKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (flatRows.length === 0) return;
      const curIdx = flatRows.findIndex((r) => r.key === (selectedKey ?? snapshot?.activeTabKey));
      const delta = e.key === "ArrowDown" ? 1 : -1;
      const nextIdx = curIdx < 0 ? 0 : (curIdx + delta + flatRows.length) % flatRows.length;
      const target = flatRows[nextIdx]!;
      setSelectedKey(target.key);
      // Mirror AgentsView: arrowing previews the tab while keeping focus in the sidebar list.
      send({ op: "openConversation", key: target.key, focus: false, split: false });
    } else if (e.key === "Enter") {
      const targetKey = selectedKey ?? flatRows[0]?.key;
      if (targetKey) {
        e.preventDefault();
        send({ op: "openConversation", key: targetKey, focus: true, split: false });
      }
    } else if (e.key === "Escape" && query) {
      e.preventDefault();
      setQuery("");
    }
  };

  if (!snapshot) {
    return (
      <div className="sidebar">
        <div className="empty-state">Loading Slack workspace…</div>
      </div>
    );
  }

  const syncPill = snapshot.authExpired
    ? { label: "Expired", cls: "pill warning", clickable: false, title: "Slack session expired" }
    : snapshot.syncMode === "desktopRtm"
      ? {
          label: "Live",
          cls: "pill success",
          clickable: true,
          title: "Instant Push active via Slack Desktop (<1s) — click to manage",
        }
      : snapshot.syncMode === "socketMode"
        ? { label: "Live", cls: "pill success", clickable: false, title: "Socket Mode active" }
        : snapshot.syncMode === "demo"
          ? { label: "Demo", cls: "pill warning", clickable: false, title: "Demo workspace" }
          : snapshot.syncMode === "polling"
            ? {
                label: "Sync",
                cls: "pill",
                clickable: true,
                title: "Adaptive polling active — click to enable <1s Instant Push via Slack Desktop",
              }
            : null;

  const sectionGlyph = (kind: RenderedSection["sectionKind"]) => {
    switch (kind) {
      case "stars":
      case "pinned":
        return <StarIcon size={12} />;
      case "slackConnect":
        return <GlobeIcon size={12} />;
      case "userGroup":
        return <UsersGroupIcon size={12} />;
      case "standard":
        return <FolderIcon size={12} />;
      default:
        return null;
    }
  };

  return (
    <div className="sidebar">
      <header className="sidebar-header">
        <span className="sidebar-title">{snapshot.workspace?.teamName ?? "Slack"}</span>
        {syncPill &&
          (syncPill.clickable && snapshot.authenticated && !snapshot.demoMode ? (
            <button
              type="button"
              className={`${syncPill.cls} pill-btn`}
              title={syncPill.title}
              aria-expanded={showDesktopPushPanel}
              aria-label={`Sync status: ${syncPill.label}`}
              onClick={() => setShowDesktopPushPanel((v) => !v)}
            >
              {syncPill.label}
            </button>
          ) : (
            <span className={syncPill.cls} title={syncPill.title}>
              {syncPill.label}
            </span>
          ))}
        <div className="sidebar-actions">
          {snapshot.authenticated && !snapshot.demoMode && (
            <button
              type="button"
              className="icon-btn"
              aria-label="Sync sections from Slack App"
              title={
                snapshot.sectionsSource
                  ? `Sections synced from ${snapshot.sectionsSource} — click to re-sync`
                  : "Sync sidebar sections from Slack App"
              }
              onClick={() => send({ op: "syncSections" })}
            >
              <FolderIcon size={13} />
            </button>
          )}
          {snapshot.hasAppToken && !snapshot.demoMode && (
            <button
              type="button"
              className={`icon-btn ${snapshot.syncMode === "socketMode" ? "active" : ""}`}
              aria-label={snapshot.syncMode === "socketMode" ? "Disconnect Socket Mode" : "Connect Socket Mode"}
              title={snapshot.syncMode === "socketMode" ? "Disconnect Socket Mode" : "Connect Realtime Socket Mode"}
              onClick={() => send({ op: snapshot.syncMode === "socketMode" ? "disconnectSocket" : "connectSocket" })}
            >
              <BoltIcon />
            </button>
          )}
          <button
            type="button"
            className={`icon-btn ${snapshot.dndEnabled ? "active" : ""}`}
            aria-label={snapshot.dndEnabled ? "Disable Focus Mode" : "Enable Focus Mode"}
            title={snapshot.dndEnabled ? "Focus Mode active (click to resume badges)" : "Focus Mode (mute badges)"}
            onClick={() => send({ op: "toggleDnd" })}
          >
            {snapshot.dndEnabled ? <BellOffIcon /> : <BellIcon />}
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Sync Slack"
            title="Sync Now"
            onClick={() => send({ op: "refresh" })}
          >
            <RefreshIcon />
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Slack Settings"
            title="Slack Settings"
            onClick={() => send({ op: "openSettings" })}
          >
            <SettingsIcon />
          </button>
        </div>
      </header>

      {snapshot.authenticated && !snapshot.demoMode && showDesktopPushPanel && (
        <section className="desktop-push-panel" aria-label="Slack Desktop Instant Push">
          <div className="desktop-push-panel-header">
            <span>
              {snapshot.syncMode === "desktopRtm"
                ? "Live Push · Slack Desktop (<1s)"
                : "Enable Instant Push (<1s)"}
            </span>
            <button
              type="button"
              className="icon-btn"
              aria-label="Close Instant Push panel"
              onClick={() => setShowDesktopPushPanel(false)}
            >
              ×
            </button>
          </div>
          {snapshot.syncMode === "desktopRtm" ? (
            <>
              <p className="desktop-push-desc">
                Connected to Slack Desktop RTM with bidirectional read-cursor sync
                {snapshot.desktopApiActive ? " and high-tier API fetches" : ""}. OAuth remains ready as automatic
                fallback.
              </p>
              <div className="desktop-push-actions">
                <button
                  type="button"
                  className="btn"
                  onClick={() => send({ op: "reconcileDesktopCounts" })}
                >
                  Sync Unreads
                </button>
                <button
                  type="button"
                  className="btn"
                  onClick={() => {
                    send({ op: "disconnectDesktopPush" });
                    setShowDesktopPushPanel(false);
                  }}
                >
                  Disconnect
                </button>
              </div>
            </>
          ) : (
            <>
              <p className="desktop-push-desc">
                Sync directly with your running Slack Desktop app for &lt;1s push, bidirectional read-state sync, and
                higher API rate limits. Only macOS Keychain approval is required (click Always Allow once so future
                rotations auto-heal).
              </p>
              {snapshot.desktopTokenAutoDetected && (
                <div className="desktop-push-detected">
                  ✓ Slack Desktop session detected automatically
                </div>
              )}
              <div className="desktop-push-actions">
                <button
                  type="button"
                  className="btn primary"
                  disabled={connectingDesktopPush}
                  onClick={() => {
                    setConnectingDesktopPush(true);
                    send({ op: "autoConnectDesktopPush" });
                  }}
                >
                  {connectingDesktopPush ? "Waiting for Keychain…" : "Enable Instant Push (1-Click)"}
                </button>
              </div>
              <button
                type="button"
                className="desktop-push-link"
                onClick={() => setShowManualDesktopPaste((v) => !v)}
              >
                {showManualDesktopPaste ? "Hide manual / Terminal options" : "Manual paste or Terminal fallback…"}
              </button>
              {showManualDesktopPaste && (
                <div className="desktop-push-manual">
                  <div className="desktop-push-actions">
                    <button
                      type="button"
                      className="btn"
                      onClick={() => {
                        send({ op: "copyDesktopSyncCommand" });
                        setCopiedSyncCmd(true);
                      }}
                    >
                      {copiedSyncCmd ? "Copied! Run in Terminal" : "Copy Mac Sync Command"}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      onClick={() => send({ op: "connectDesktopPushFromClipboard" })}
                    >
                      Connect from Clipboard
                    </button>
                  </div>
                  <input
                    type="password"
                    className="onboarding-input"
                    aria-label="Slack d cookie (xoxd-...)"
                    placeholder="xoxd-..."
                    value={manualCookieD}
                    onChange={(e) => setManualCookieD(e.target.value)}
                  />
                  {!snapshot.desktopTokenAutoDetected && (
                    <input
                      type="password"
                      className="onboarding-input"
                      aria-label="Slack xoxc- token (optional)"
                      placeholder="xoxc-... (optional if auto-detected)"
                      value={manualTokenXoxc}
                      onChange={(e) => setManualTokenXoxc(e.target.value)}
                    />
                  )}
                  <button
                    type="button"
                    className="btn primary"
                    disabled={!manualCookieD.trim()}
                    onClick={() => {
                      send({
                        op: "connectDesktopPush",
                        cookieD: manualCookieD.trim(),
                        tokenXoxc: manualTokenXoxc.trim() || null,
                      });
                      setManualCookieD("");
                      setManualTokenXoxc("");
                    }}
                  >
                    Connect Instant Push
                  </button>
                </div>
              )}
            </>
          )}
        </section>
      )}

      {snapshot.authenticated && !snapshot.demoMode && snapshot.desktopPushPausedReason && (
        <div className="banner info desktop-push-paused" role="status">
          <span>{snapshot.desktopPushPausedReason}</span>
          <div className="desktop-push-chip-actions">
            <button
              type="button"
              className="btn primary"
              disabled={connectingDesktopPush}
              onClick={() => {
                setConnectingDesktopPush(true);
                send({ op: "autoConnectDesktopPush" });
              }}
            >
              {connectingDesktopPush ? "Reconnecting…" : "Reconnect"}
            </button>
            <button
              type="button"
              className="icon-btn"
              aria-label="Dismiss desktop push notice"
              onClick={() => send({ op: "dismissDesktopPushPaused" })}
            >
              ×
            </button>
          </div>
        </div>
      )}

      {snapshot.lastError && (
        <div className="banner error" role="alert">
          <span>{snapshot.lastError}</span>
          {snapshot.authExpired && (
            <button
              type="button"
              className="btn primary"
              disabled={Boolean(snapshot.signingIn)}
              onClick={() =>
                send(
                  snapshot.oauthReady
                    ? { op: "startOAuth", workspaceHost: snapshot.workspaceHost || null }
                    : { op: "startSessionSignIn" },
                )
              }
            >
              {snapshot.signingIn ? "Signing in…" : "Re-sign In"}
            </button>
          )}
        </div>
      )}

      {snapshot.demoMode && (
        <div className="banner info">
          <span>Demo workspace active</span>
          <button type="button" className="btn" onClick={() => send({ op: "exitDemo" })}>
            Sign In
          </button>
        </div>
      )}

      {!snapshot.authenticated ? (
        <div className="onboarding">
          <h2>Connect Slack to OpenIDEA</h2>
          <p>
            Opens your default browser to sign in to Slack, then automatically returns here with your channels, active
            threads, and 1:1 DMs ready as splittable editor tabs.
          </p>
          <label className="onboarding-field">
            <span>Workspace host (optional, for Enterprise Grid)</span>
            <input
              type="text"
              className="onboarding-input"
              value={workspaceInput}
              placeholder="slack.com or org.enterprise.slack.com"
              aria-label="Slack workspace host"
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              spellCheck={false}
              disabled={!!snapshot.signingIn}
              onChange={(e) => setWorkspaceInput(e.target.value)}
            />
          </label>
          <div className="onboarding-actions">
            <button
              type="button"
              className="btn primary"
              disabled={!!snapshot.signingIn}
              onClick={() =>
                send({
                  op: "startOAuth",
                  workspaceHost: workspaceInput.trim() || null,
                })
              }
            >
              {snapshot.signingIn ? "Waiting for Browser Sign-In…" : "Sign In with Slack"}
            </button>
            {snapshot.signingIn && (
              <div className="banner info" role="status">
                <span>Complete sign-in in your browser — OpenIDEA will connect automatically.</span>
              </div>
            )}
          </div>
          <div className="onboarding-secondary">
            <button type="button" className="btn" onClick={() => send({ op: "startSessionSignIn" })}>
              Paste Browser Session (xoxc / Cookie)
            </button>
            <button type="button" className="btn" onClick={() => send({ op: "openSettings" })}>
              Slack Settings & Secrets
            </button>
            <button type="button" className="btn" onClick={() => send({ op: "loadDemo" })}>
              Explore Demo Workspace
            </button>
          </div>
        </div>
      ) : (
        <>
          <div className="sidebar-mode-tabs" role="tablist" aria-label="Slack sidebar views">
            <button
              type="button"
              role="tab"
              aria-selected={sidebarTab === "home"}
              className={`sidebar-mode-tab ${sidebarTab === "home" ? "active" : ""}`}
              onClick={() => setSidebarTab("home")}
            >
              <span>Home</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={sidebarTab === "files"}
              className={`sidebar-mode-tab ${sidebarTab === "files" ? "active" : ""}`}
              onClick={() => {
                setSidebarTab("files");
                if (!(snapshot.files?.length)) {
                  send({ op: "refreshFiles" });
                }
              }}
            >
              <CanvasIcon size={12} />
              <span>Files</span>
              {((snapshot.filesTotalCount ?? snapshot.files?.length ?? 0) > 0) && (
                <span className="pill">
                  {(() => {
                    const n = snapshot.filesTotalCount ?? snapshot.files?.length ?? 0;
                    return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : n;
                  })()}
                </span>
              )}
            </button>
          </div>

          {sidebarTab === "files" ? (() => {
            const allFiles = snapshot.files ?? [];
            const recentIds = snapshot.recentFileIds ?? [];
            const trimmedQuery = filesFilter.query.trim();
            const selfUserId = snapshot.workspace?.userId ?? null;
            const dmIdToPeer = new Map<string, string>();
            for (const dm of snapshot.dms ?? []) {
              if (dm.peerUserId) dmIdToPeer.set(dm.id, dm.peerUserId);
            }
            const fileById = new Map(allFiles.map((f) => [f.id, f]));
            const localFiltered = sortFilesLocally(
              allFiles.filter((f) =>
                fileMatchesLocalFilter(f, filesFilter, selfUserId, dmIdToPeer),
              ),
              filesFilter.sort,
            );
            const hasActiveRemoteResults =
              !isDefaultFilesBrowse &&
              filesFilter.scope !== "starred" &&
              remoteFileSearch !== null &&
              (remoteFileSearch.requestId === undefined
                ? remoteFileSearch.query.toLowerCase() === trimmedQuery.toLowerCase()
                : remoteFileSearch.requestId === activeFilesRequestIdRef.current);

            // Overlay fresher authorName/isStarred from snapshot.files so background author
            // enrichment and star toggles update filtered/search hits live without re-querying.
            const overlayFresh = (f: SlackFile): SlackFile => {
              const fresh = fileById.get(f.id);
              if (!fresh) return f;
              return {
                ...f,
                authorName:
                  fresh.authorName && fresh.authorName !== fresh.userId
                    ? fresh.authorName
                    : f.authorName,
                isStarred: fresh.isStarred,
              };
            };

            const filteredFiles: SlackFile[] = [];
            const seenIds = new Set<string>();
            if (hasActiveRemoteResults && remoteFileSearch) {
              for (const f of remoteFileSearch.files) {
                if (!seenIds.has(f.id)) {
                  seenIds.add(f.id);
                  filteredFiles.push(overlayFresh(f));
                }
              }
            } else {
              for (const f of localFiltered) {
                if (!seenIds.has(f.id)) {
                  seenIds.add(f.id);
                  filteredFiles.push(f);
                }
              }
            }

            const recentFiles = isDefaultFilesBrowse
              ? recentIds
                  .map((id) => fileById.get(id))
                  .filter((f): f is SlackFile => !!f)
                  .slice(0, 5)
              : [];
            const handleFileSearchKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                if (filteredFiles.length > 0) {
                  setSelectedFileIndex((prev) => (prev + 1) % filteredFiles.length);
                }
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                if (filteredFiles.length > 0) {
                  setSelectedFileIndex((prev) =>
                    prev <= 0 ? filteredFiles.length - 1 : prev - 1,
                  );
                }
              } else if (e.key === "Enter") {
                e.preventDefault();
                const target =
                  selectedFileIndex >= 0 && selectedFileIndex < filteredFiles.length
                    ? filteredFiles[selectedFileIndex]
                    : filteredFiles[0];
                if (target) {
                  send({ op: "openFile", fileId: target.id, focus: true, split: false });
                } else if (trimmedQuery && snapshot.authenticated && !snapshot.demoMode) {
                  const reqId = ++filesRequestIdRef.current;
                  activeFilesRequestIdRef.current = reqId;
                  setFileSearchLoading(true);
                  send(buildQueryFilesPayload(filesFilter, 1, reqId));
                }
              } else if (e.key === "Escape" && filesFilter.query) {
                e.preventDefault();
                handleChangeFileQuery("");
                setSelectedFileIndex(-1);
              }
            };
            const renderFileRow = (f: SlackFile, sectionPrefix: string, rowIdx = -1) => {
              const edited = formatFileEditedAgo(f.updated || f.created);
              const isSelected = sectionPrefix === "all" && rowIdx >= 0 && rowIdx === selectedFileIndex;
              return (
                <div
                  key={`${sectionPrefix}:${f.id}`}
                  role="treeitem"
                  aria-selected={isSelected}
                  className={`file-row ${isSelected ? "selected" : ""}`}
                  onClick={() => send({ op: "openFile", fileId: f.id, focus: true, split: false })}
                >
                  <span className={`file-type-badge kind-${f.kind}`} aria-hidden="true">
                    <SidebarFileGlyph file={f} />
                  </span>
                  <div className="file-row-main">
                    <div className="file-row-title">
                      {renderFileTitleWithEmojis(f.title, snapshot.customEmojis, trimmedQuery)}
                    </div>
                    <div className="file-row-meta">
                      <span>{f.isCanvas ? "Canvas" : f.prettyType}</span>
                      {f.authorName && <span>· {f.authorName}</span>}
                      {edited && <span>· {edited}</span>}
                      {f.readTimeMin ? <span>· {f.readTimeMin} min read</span> : null}
                    </div>
                  </div>
                  <div className="file-row-actions">
                    {!f.isCanvas && (
                      <button
                        type="button"
                        className="icon-btn file-row-split-btn"
                        aria-label={`Download ${f.title}`}
                        title="Download to ~/Downloads"
                        onClick={(e) => {
                          e.stopPropagation();
                          send({ op: "downloadFile", fileId: f.id });
                        }}
                      >
                        <CloudDownloadIcon size={12} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="icon-btn file-row-split-btn"
                      aria-label={`Open ${f.title} in Split Right`}
                      title="Open in Split Right"
                      onClick={(e) => {
                        e.stopPropagation();
                        send({ op: "openFile", fileId: f.id, focus: true, split: true });
                      }}
                    >
                      <SplitRightIcon size={12} />
                    </button>
                    <button
                      type="button"
                      className={`icon-btn file-star-btn ${f.isStarred ? "active" : ""}`}
                      aria-label={f.isStarred ? `Unstar ${f.title}` : `Star ${f.title}`}
                      title={f.isStarred ? "Remove star" : "Star"}
                      onClick={(e) => {
                        e.stopPropagation();
                        send({ op: "toggleStarFile", fileId: f.id });
                      }}
                    >
                      {f.isStarred ? <StarFilledIcon size={12} /> : <StarIcon size={12} />}
                    </button>
                  </div>
                </div>
              );
            };

            return (
              <div className="files-hub">
                <div className="files-hub-toolbar">
                  <div className="search-wrap" style={{ flex: 1 }}>
                    <SearchIcon />
                    <input
                      type="search"
                      className="search-input"
                      value={filesFilter.query}
                      placeholder="Search files…"
                      aria-label="Search Slack canvases and files"
                      autoComplete="off"
                      autoCorrect="off"
                      autoCapitalize="off"
                      spellCheck={false}
                      onChange={(e) => handleChangeFileQuery(e.target.value)}
                      onKeyDown={handleFileSearchKeyDown}
                    />
                  </div>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label="New Canvas"
                    title="Create new Slack Canvas"
                    onClick={() => setShowNewCanvas((v) => !v)}
                  >
                    <PlusIcon size={13} />
                  </button>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label="Refresh files and canvases"
                    title="Refresh files & canvases"
                    onClick={() => {
                      if (isDefaultFilesBrowse || filesFilter.scope === "starred") {
                        send({ op: "refreshFiles" });
                      } else {
                        const reqId = ++filesRequestIdRef.current;
                        activeFilesRequestIdRef.current = reqId;
                        setFileSearchLoading(true);
                        send(buildQueryFilesPayload(filesFilter, 1, reqId));
                      }
                    }}
                  >
                    <RefreshIcon size={13} />
                  </button>
                </div>

                {showNewCanvas && (
                  <form
                    className="files-new-canvas-form"
                    onSubmit={(e) => {
                      e.preventDefault();
                      const title = newCanvasTitle.trim();
                      if (!title) return;
                      send({ op: "createCanvas", title });
                      setNewCanvasTitle("");
                      setShowNewCanvas(false);
                    }}
                  >
                    <input
                      type="text"
                      className="section-inline-input"
                      placeholder="New Canvas title…"
                      aria-label="New Canvas title"
                      value={newCanvasTitle}
                      onChange={(e) => setNewCanvasTitle(e.target.value)}
                      autoFocus
                    />
                    <button type="submit" className="btn primary" disabled={!newCanvasTitle.trim()}>
                      Create
                    </button>
                  </form>
                )}

                <FilesFilterBar
                  state={filesFilter}
                  channels={snapshot.channels ?? []}
                  dms={snapshot.dms ?? []}
                  remoteEntities={remoteFilterEntities}
                  onChangeScope={handleChangeFileScope}
                  onChangeTypes={handleChangeFileTypes}
                  onChangeSort={handleChangeFileSort}
                  onApplyAdvanced={handleApplyAdvancedFilters}
                  onSearchEntities={handleSearchFilterEntities}
                />

                {snapshot.filesMissingScope && (
                  <div className="banner info" role="status" style={{ margin: "6px 8px" }}>
                    <span>
                      Grant <code>{snapshot.filesMissingScope}</code> to list all Slack Canvases &amp; Files.
                    </span>
                    <button
                      type="button"
                      className="btn primary"
                      onClick={() => send({ op: "authorizeFilesScopes" })}
                    >
                      Grant Access
                    </button>
                  </div>
                )}

                <div
                  ref={filesScrollRef}
                  className="sidebar-list"
                  role="tree"
                  aria-label="Slack files and canvases"
                  onScroll={(e) => {
                    if (!canLoadMoreFiles || loadingMoreFilesRef.current) return;
                    const el = e.currentTarget;
                    if (el.scrollHeight - el.scrollTop - el.clientHeight <= 180) {
                      triggerLoadMoreFiles();
                    }
                  }}
                >
                  {recentFiles.length > 0 && (
                    <div className="section">
                      <div className="section-header-row">
                        <span className="files-section-heading">Recently viewed</span>
                      </div>
                      {recentFiles.map((f) => renderFileRow(f, "recent"))}
                    </div>
                  )}

                  <div className="section">
                    <div className="section-header-row">
                      <span className="files-section-heading">
                        {trimmedQuery
                          ? `Results for "${trimmedQuery}"`
                          : filesFilter.scope === "createdByYou"
                            ? "Created by you"
                            : filesFilter.scope === "sharedWithYou"
                              ? "Shared with you"
                              : filesFilter.scope === "starred"
                                ? "Starred"
                                : "All files"}
                      </span>
                      {fileSearchLoading && (
                        <span className="pill" role="status" aria-live="polite">
                          {trimmedQuery ? "Searching Slack…" : "Filtering…"}
                        </span>
                      )}
                    </div>
                    {remoteFileSearch?.error && !isDefaultFilesBrowse && !fileSearchLoading && (
                      <div className="banner info" role="status" style={{ margin: "4px 8px" }}>
                        <span>Slack file search: {remoteFileSearch.error}</span>
                      </div>
                    )}
                    {filteredFiles.length > 0 ? (
                      <>
                        {filteredFiles.map((f, idx) => renderFileRow(f, "all", idx))}
                        {canLoadMoreFiles && (
                          <div
                            ref={filesSentinelRef}
                            className="files-infinite-sentinel"
                            role="status"
                            aria-live="polite"
                            aria-busy={loadingMoreFiles}
                          >
                            {loadingMoreFiles && (
                              <>
                                <div className="files-skeleton-list" aria-hidden="true">
                                  {[0, 1, 2].map((i) => (
                                    <div key={i} className="files-skeleton-row">
                                      <span className="files-skeleton-icon" />
                                      <div className="files-skeleton-lines">
                                        <span
                                          className="files-skeleton-bar title"
                                          style={{ width: i === 0 ? "72%" : i === 1 ? "58%" : "66%" }}
                                        />
                                        <span
                                          className="files-skeleton-bar meta"
                                          style={{ width: i === 0 ? "48%" : i === 1 ? "40%" : "52%" }}
                                        />
                                      </div>
                                    </div>
                                  ))}
                                </div>
                                <div className="files-loading-row">
                                  <span className="files-spinner" aria-hidden="true" />
                                  <span>Loading more files…</span>
                                </div>
                              </>
                            )}
                          </div>
                        )}
                      </>
                    ) : (
                      <div className="empty-state" style={{ padding: "18px 12px" }}>
                        {fileSearchLoading
                          ? trimmedQuery
                            ? `Searching Slack for "${trimmedQuery}"…`
                            : "Loading matching files…"
                          : allFiles.length === 0 && isDefaultFilesBrowse
                            ? "No canvases or files synced yet. Open a channel with shared files or click Refresh."
                            : (
                              <div className="files-empty-filtered">
                                <span>No matching canvases or files.</span>
                                {!isDefaultFilesBrowse && (
                                  <button
                                    type="button"
                                    className="btn"
                                    onClick={() => setFilesFilter(createDefaultFilesFilterState())}
                                  >
                                    Clear filters
                                  </button>
                                )}
                              </div>
                            )}
                      </div>
                    )}
                  </div>
                </div>
              </div>
            );
          })() : (
          <>
          <div className="search-wrap">
            <SearchIcon />
            <input
              ref={searchRef}
              type="search"
              className="search-input"
              value={query}
              placeholder="Filter channels, threads, DMs…"
              aria-label="Filter Slack conversations"
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              spellCheck={false}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={handleSearchKeyDown}
            />
          </div>

          <div className="sidebar-list" role="tree" aria-label="Slack conversations">
            {sections.map((section) => {
              const menuOpen = openMenuSectionId === section.id;
              const isRenaming = renamingSectionId === section.id;
              const unreadBadge =
                !snapshot.dndEnabled && section.unreadTotal > 0
                  ? section.unreadTotal > 9
                    ? "9+"
                    : String(section.unreadTotal)
                  : null;
              return (
                <div className="section" key={section.id}>
                  <div className="section-header-row">
                    {isRenaming ? (
                      <form
                        className="section-rename-form"
                        onSubmit={(e) => {
                          e.preventDefault();
                          if (renameDraft.trim()) {
                            send({ op: "renameSection", sectionId: section.id, name: renameDraft.trim() });
                          }
                          setRenamingSectionId(null);
                        }}
                      >
                        <input
                          type="text"
                          className="section-inline-input"
                          value={renameDraft}
                          autoFocus
                          aria-label="Rename section"
                          onChange={(e) => setRenameDraft(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Escape") setRenamingSectionId(null);
                          }}
                          onBlur={() => setRenamingSectionId(null)}
                        />
                      </form>
                    ) : (
                      <button
                        type="button"
                        className="section-header"
                        aria-expanded={!section.collapsed}
                        onClick={() => {
                          if (section.manageable) {
                            send({ op: "toggleSectionCollapse", sectionId: section.id });
                          } else {
                            setLocalCollapsed((c) => ({ ...c, [section.id]: !c[section.id] }));
                          }
                        }}
                      >
                        <ChevronIcon expanded={!section.collapsed} size={11} />
                        {sectionGlyph(section.sectionKind)}
                        <span className="section-label">{section.label}</span>
                        {section.filter !== "all" && (
                          <span className="pill section-filter-pill">
                            {section.filter === "unreadsOnly" ? "Unreads" : "Active"}
                          </span>
                        )}
                        {unreadBadge ? (
                          <span className="pill accent section-unread-pill">{unreadBadge}</span>
                        ) : (
                          <span className="section-count">{section.rows.length}</span>
                        )}
                      </button>
                    )}

                    {section.manageable && !isRenaming && (
                      <button
                        type="button"
                        className={`icon-btn section-menu-trigger ${menuOpen ? "active" : ""}`}
                        aria-label={`Manage section ${section.label}`}
                        title="Manage section"
                        onClick={(e) => {
                          e.stopPropagation();
                          setOpenMenuSectionId((cur) => (cur === section.id ? null : section.id));
                        }}
                      >
                        <MoreIcon size={13} />
                      </button>
                    )}

                    {menuOpen && (
                      <div className="section-menu" role="menu" aria-label={`${section.label} options`}>
                        <button
                          type="button"
                          className="menu-item"
                          role="menuitem"
                          onClick={() => {
                            send({ op: "markSectionRead", sectionId: section.id });
                            setOpenMenuSectionId(null);
                          }}
                        >
                          <span>Mark all as read</span>
                        </button>
                        <div className="menu-sep" />
                        <div className="menu-heading">Show</div>
                        {(
                          [
                            ["all", "All conversations"],
                            ["activeOnly", "Active only"],
                            ["unreadsOnly", "Unreads only"],
                          ] as [SectionFilter, string][]
                        ).map(([val, lbl]) => (
                          <button
                            key={val}
                            type="button"
                            className="menu-item"
                            role="menuitemradio"
                            aria-checked={section.filter === val}
                            onClick={() => {
                              send({ op: "setSectionFilter", sectionId: section.id, filter: val });
                              setOpenMenuSectionId(null);
                            }}
                          >
                            <span>{lbl}</span>
                            {section.filter === val && <CheckIcon size={12} />}
                          </button>
                        ))}
                        <div className="menu-sep" />
                        <div className="menu-heading">Sort</div>
                        {(
                          [
                            ["alpha", "Alphabetically"],
                            ["recent", "Recent activity"],
                            ["priority", "Priority"],
                          ] as [SectionSort, string][]
                        ).map(([val, lbl]) => (
                          <button
                            key={val}
                            type="button"
                            className="menu-item"
                            role="menuitemradio"
                            aria-checked={section.sort === val}
                            onClick={() => {
                              send({ op: "setSectionSort", sectionId: section.id, sort: val });
                              setOpenMenuSectionId(null);
                            }}
                          >
                            <span>{lbl}</span>
                            {section.sort === val && <CheckIcon size={12} />}
                          </button>
                        ))}
                        <div className="menu-sep" />
                        <button
                          type="button"
                          className="menu-item"
                          role="menuitem"
                          onClick={() => {
                            send({ op: "muteSection", sectionId: section.id, mute: true });
                            setOpenMenuSectionId(null);
                          }}
                        >
                          <span>Mute section</span>
                        </button>
                        {section.canRename && (
                          <button
                            type="button"
                            className="menu-item"
                            role="menuitem"
                            onClick={() => {
                              setRenameDraft(section.label);
                              setRenamingSectionId(section.id);
                              setOpenMenuSectionId(null);
                            }}
                          >
                            <span>Rename section</span>
                          </button>
                        )}
                        <button
                          type="button"
                          className="menu-item"
                          role="menuitem"
                          onClick={() => {
                            send({ op: "syncSections" });
                            setOpenMenuSectionId(null);
                          }}
                        >
                          <span>Sync sections from Slack App</span>
                        </button>
                        {section.canDelete && (
                          <button
                            type="button"
                            className="menu-item danger"
                            role="menuitem"
                            onClick={() => {
                              send({ op: "deleteSection", sectionId: section.id });
                              setOpenMenuSectionId(null);
                            }}
                          >
                            <TrashIcon size={12} />
                            <span>Delete section</span>
                          </button>
                        )}
                        <div className="menu-sep" />
                        <form
                          className="menu-create-form"
                          onSubmit={(e) => {
                            e.preventDefault();
                            if (newSectionName.trim()) {
                              send({ op: "createSection", name: newSectionName.trim() });
                              setNewSectionName("");
                              setOpenMenuSectionId(null);
                            }
                          }}
                        >
                          <input
                            type="text"
                            className="section-inline-input"
                            placeholder="New section name…"
                            aria-label="New section name"
                            value={newSectionName}
                            onChange={(e) => setNewSectionName(e.target.value)}
                          />
                          <button type="submit" className="icon-btn" aria-label="Create section" title="Create section">
                            <PlusIcon size={12} />
                          </button>
                        </form>
                      </div>
                    )}
                  </div>

                  {!section.collapsed &&
                    section.rows.map((row) => {
                      const active = (selectedKey ?? snapshot.activeTabKey) === row.key;
                      const hasMention = !row.isMuted && (row.mentions > 0 || (row.kind === "dm" && row.unread > 0));
                      const hasUnread = !row.isMuted && row.unread > 0;
                      const statusGlyph = resolveSlackEmoji(row.statusEmoji);
                      const statusTooltip = [statusGlyph, row.statusText].filter(Boolean).join(" ");
                      const isMoveOpen = moveRowChannelId === `${section.id}:${row.id}`;
                      return (
                        <div
                          key={`${section.id}:${row.key}`}
                          role="treeitem"
                          aria-selected={active}
                          className={`conv-row ${active ? "selected" : ""} ${hasUnread ? "unread" : ""} ${
                            row.isMuted ? "muted" : ""
                          }`}
                          onClick={() => {
                            setSelectedKey(row.key);
                            send({ op: "openConversation", key: row.key, focus: false, split: false });
                          }}
                          onDoubleClick={() => {
                            setSelectedKey(row.key);
                            send({ op: "openConversation", key: row.key, focus: true, split: false });
                          }}
                        >
                          <span className="conv-icon">
                            {row.kind === "dm" ? (
                              <Avatar
                                name={row.title}
                                src={row.avatarDataUrl}
                                size="sm"
                                online={!!row.online}
                                dndSnoozed={!!row.dndSnoozed}
                                showPresence
                              />
                            ) : row.kind === "privateChannel" ? (
                              <LockIcon />
                            ) : row.kind === "thread" ? (
                              <ThreadIcon />
                            ) : row.kind === "groupDm" ? (
                              <UsersGroupIcon />
                            ) : row.isExtShared ? (
                              <GlobeIcon />
                            ) : (
                              <HashIcon />
                            )}
                          </span>

                          <div className="conv-main">
                            <div className="conv-top">
                              <span className="conv-name">{row.title}</span>
                              {statusGlyph && (
                                <span
                                  className="status-emoji"
                                  title={statusTooltip || undefined}
                                  aria-label={row.statusText ? `Status: ${row.statusText}` : "Custom status"}
                                >
                                  {statusGlyph}
                                </span>
                              )}
                              {row.isRepoChannel && <span className="pill">repo</span>}
                            </div>
                            {row.subtitle && <span className="conv-sub">{row.subtitle}</span>}
                          </div>

                          {!snapshot.dndEnabled && hasMention ? (
                            <span className="pill accent" aria-label={`${row.mentions || row.unread} mentions`}>
                              {row.mentions || row.unread}
                            </span>
                          ) : !snapshot.dndEnabled && hasUnread ? (
                            <span className="dot unread" aria-label={`${row.unread} unread`} />
                          ) : null}

                          <div className="conv-row-actions">
                            {customSections.length > 0 && row.kind !== "thread" && (
                              <button
                                type="button"
                                className="icon-btn move-menu-trigger"
                                aria-label={`Move ${row.title} to section`}
                                title="Move to section"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  const token = `${section.id}:${row.id}`;
                                  setMoveRowChannelId((cur) => (cur === token ? null : token));
                                }}
                              >
                                <FolderIcon size={12} />
                              </button>
                            )}
                            <button
                              type="button"
                              className="icon-btn"
                              aria-label={`Open ${row.title} in Split Right`}
                              title="Open in Split Right"
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "openConversation", key: row.key, focus: true, split: true });
                              }}
                            >
                              <SplitRightIcon size={13} />
                            </button>
                            <button
                              type="button"
                              className={`icon-btn ${row.isPinned ? "active" : ""}`}
                              aria-label={row.isPinned ? `Unpin ${row.title}` : `Pin ${row.title}`}
                              title={row.isPinned ? "Unpin" : "Pin"}
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "togglePin", key: row.key });
                              }}
                            >
                              <PinIcon size={13} />
                            </button>
                            <button
                              type="button"
                              className={`icon-btn ${row.isMuted ? "active" : ""}`}
                              aria-label={row.isMuted ? `Unmute ${row.title}` : `Mute ${row.title}`}
                              title={row.isMuted ? "Unmute" : "Mute"}
                              onClick={(e) => {
                                e.stopPropagation();
                                send({ op: "toggleMute", key: row.key });
                              }}
                            >
                              <BellOffIcon size={13} />
                            </button>
                          </div>

                          {isMoveOpen && (
                            <div
                              className="move-menu"
                              role="menu"
                              onClick={(e) => e.stopPropagation()}
                            >
                              <div className="menu-heading">Move to section</div>
                              {customSections.map((target) => (
                                <button
                                  key={target.id}
                                  type="button"
                                  className="menu-item"
                                  role="menuitem"
                                  onClick={() => {
                                    send({ op: "moveToSection", channelId: row.id, sectionId: target.id });
                                    setMoveRowChannelId(null);
                                  }}
                                >
                                  <span>{target.name}</span>
                                </button>
                              ))}
                            </div>
                          )}
                        </div>
                      );
                    })}
                </div>
              );
            })}
          </div>
          </>
          )}
        </>
      )}
    </div>
  );
}
