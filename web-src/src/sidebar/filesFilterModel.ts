import type { SlackFile } from "../shared/types";

export type FilesScope = "all" | "createdByYou" | "sharedWithYou" | "starred";
export type FilesSort = "last_engaged" | "timestamp" | "score";

export type FileTypeCategoryKey =
  | "lists"
  | "canvasesAndDocuments"
  | "spreadsheets"
  | "presentations"
  | "pdfs"
  | "surfaces"
  | "skillSets"
  | "audio"
  | "videos"
  | "images"
  | "snippets"
  | "emails";

export interface FileTypeOption {
  key: FileTypeCategoryKey;
  label: string;
  shortLabel: string;
  slackTypes: readonly string[];
  defaultSelected: boolean;
}

/**
 * Exact 12 file type categories from native Slack Desktop's All Files "Types" menu.
 * The first 7 are enabled by default ("7 Types").
 */
export const FILE_TYPE_OPTIONS: readonly FileTypeOption[] = [
  { key: "lists", label: "Lists", shortLabel: "Lists", slackTypes: ["lists"], defaultSelected: true },
  {
    key: "canvasesAndDocuments",
    label: "Canvases and Documents",
    shortLabel: "Canvases & Docs",
    slackTypes: ["quip", "documents"],
    defaultSelected: true,
  },
  {
    key: "spreadsheets",
    label: "Spreadsheets",
    shortLabel: "Spreadsheets",
    slackTypes: ["spreadsheets"],
    defaultSelected: true,
  },
  {
    key: "presentations",
    label: "Presentations",
    shortLabel: "Presentations",
    slackTypes: ["presentations"],
    defaultSelected: true,
  },
  { key: "pdfs", label: "PDFs", shortLabel: "PDFs", slackTypes: ["pdfs"], defaultSelected: true },
  {
    key: "surfaces",
    label: "Surfaces",
    shortLabel: "Surfaces",
    slackTypes: ["surfaces"],
    defaultSelected: true,
  },
  {
    key: "skillSets",
    label: "Skill Sets",
    shortLabel: "Skill Sets",
    slackTypes: ["folder_skill_set"],
    defaultSelected: true,
  },
  { key: "audio", label: "Audio", shortLabel: "Audio", slackTypes: ["audio"], defaultSelected: false },
  { key: "videos", label: "Videos", shortLabel: "Videos", slackTypes: ["videos"], defaultSelected: false },
  { key: "images", label: "Images", shortLabel: "Images", slackTypes: ["images"], defaultSelected: false },
  { key: "snippets", label: "Snippets", shortLabel: "Snippets", slackTypes: ["snippets"], defaultSelected: false },
  { key: "emails", label: "Emails", shortLabel: "Emails", slackTypes: ["emails"], defaultSelected: false },
] as const;

export const DEFAULT_FILE_TYPE_KEYS: readonly FileTypeCategoryKey[] = FILE_TYPE_OPTIONS.filter(
  (o) => o.defaultSelected,
).map((o) => o.key);

export interface SelectedPersonToken {
  id: string;
  label: string;
  avatarDataUrl?: string | null;
}

export interface SelectedInToken {
  id: string;
  kind: "channel" | "privateChannel" | "groupDm" | "dm" | "user";
  name: string;
  avatarDataUrl?: string | null;
}

export type DateFilterMode =
  | "any"
  | "today"
  | "yesterday"
  | "last7d"
  | "last30d"
  | "last3m"
  | "last12m"
  | "last3y"
  | "on"
  | "before"
  | "after"
  | "range";

export interface FilesDateFilter {
  mode: DateFilterMode;
  /** Inclusive YYYY-MM-DD value used for `on`, `before`, `after`, and `range` start. */
  date?: string;
  /** Inclusive YYYY-MM-DD end value used for `range`. */
  endDate?: string;
}

export interface AdvancedFilesFilters {
  from: SelectedPersonToken[];
  inTargets: SelectedInToken[];
  date: FilesDateFilter;
}

export interface FilesFilterState {
  query: string;
  scope: FilesScope;
  selectedTypes: FileTypeCategoryKey[];
  sort: FilesSort;
  advanced: AdvancedFilesFilters;
}

export function createDefaultAdvancedFilters(): AdvancedFilesFilters {
  return {
    from: [],
    inTargets: [],
    date: { mode: "any" },
  };
}

export function createDefaultFilesFilterState(): FilesFilterState {
  return {
    query: "",
    scope: "all",
    selectedTypes: [...DEFAULT_FILE_TYPE_KEYS],
    sort: "last_engaged",
    advanced: createDefaultAdvancedFilters(),
  };
}

export function isDefaultTypeSelection(selectedTypes: readonly FileTypeCategoryKey[]): boolean {
  if (selectedTypes.length !== DEFAULT_FILE_TYPE_KEYS.length) return false;
  const set = new Set(selectedTypes);
  return DEFAULT_FILE_TYPE_KEYS.every((k) => set.has(k));
}

export function formatTypesButtonLabel(selectedTypes: readonly FileTypeCategoryKey[]): {
  label: string;
  active: boolean;
} {
  const n = selectedTypes.length;
  if (n === 0 || n === FILE_TYPE_OPTIONS.length) {
    return { label: "All Types", active: false };
  }
  if (n === 1) {
    const opt = FILE_TYPE_OPTIONS.find((o) => o.key === selectedTypes[0]);
    return { label: opt?.shortLabel ?? "1 Type", active: true };
  }
  return { label: `${n} Types`, active: true };
}

export function selectedSlackTypeTokens(selectedTypes: readonly FileTypeCategoryKey[]): string[] {
  if (selectedTypes.length === 0 || selectedTypes.length === FILE_TYPE_OPTIONS.length) {
    return [];
  }
  const set = new Set(selectedTypes);
  const out: string[] = [];
  for (const opt of FILE_TYPE_OPTIONS) {
    if (set.has(opt.key)) {
      out.push(...opt.slackTypes);
    }
  }
  return out;
}

export function formatIsoDateLocal(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function addDaysLocal(d: Date, days: number): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days);
}

function addMonthsLocal(d: Date, months: number): Date {
  const targetFirst = new Date(d.getFullYear(), d.getMonth() + months, 1);
  const lastDayOfTargetMonth = new Date(targetFirst.getFullYear(), targetFirst.getMonth() + 1, 0).getDate();
  return new Date(targetFirst.getFullYear(), targetFirst.getMonth(), Math.min(d.getDate(), lastDayOfTargetMonth));
}

function parseIsoDateLocal(iso?: string): Date | null {
  if (!iso || !/^\d{4}-\d{2}-\d{2}$/.test(iso)) return null;
  const [y, m, day] = iso.split("-").map(Number);
  if (!y || !m || !day) return null;
  const d = new Date(y, m - 1, day);
  return Number.isNaN(d.getTime()) ? null : d;
}

function formatReadableDate(iso?: string): string {
  const d = parseIsoDateLocal(iso);
  if (!d) return "";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

export interface ResolvedDateBounds {
  /** Exclusive `after:YYYY-MM-DD` modifier sent to Slack search API. */
  afterDate?: string;
  /** Exclusive `before:YYYY-MM-DD` modifier sent to Slack search API. */
  beforeDate?: string;
  /** Inclusive epoch-seconds range used for local client-side fallback filtering. */
  minEpochSec?: number;
  maxEpochSec?: number;
  /** Human-readable label shown inside the `Date` dropdown button. */
  label: string;
  active: boolean;
}

export const DATE_PRESET_OPTIONS: readonly { mode: DateFilterMode; label: string }[] = [
  { mode: "any", label: "Any time" },
  { mode: "today", label: "Today" },
  { mode: "yesterday", label: "Yesterday" },
  { mode: "last7d", label: "Last 7 days" },
  { mode: "last30d", label: "Last 30 days" },
  { mode: "last3m", label: "Last 3 months" },
  { mode: "last12m", label: "Last 12 months" },
  { mode: "last3y", label: "Last 3 years" },
];

export const DATE_CUSTOM_OPTIONS: readonly { mode: DateFilterMode; label: string }[] = [
  { mode: "on", label: "On…" },
  { mode: "before", label: "Before…" },
  { mode: "after", label: "After…" },
  { mode: "range", label: "Range…" },
];

export function resolveDateFilter(filter: FilesDateFilter, now: Date = new Date()): ResolvedDateBounds {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const tomorrow = addDaysLocal(today, 1);
  const tomorrowIso = formatIsoDateLocal(tomorrow);
  const endOfTodaySec = Math.floor(tomorrow.getTime() / 1000) - 1;

  switch (filter.mode) {
    case "any":
      return { label: "Any time", active: false };
    case "today":
      return {
        afterDate: formatIsoDateLocal(addDaysLocal(today, -1)),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(today.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Today",
        active: true,
      };
    case "yesterday": {
      const yesterday = addDaysLocal(today, -1);
      return {
        afterDate: formatIsoDateLocal(addDaysLocal(today, -2)),
        beforeDate: formatIsoDateLocal(today),
        minEpochSec: Math.floor(yesterday.getTime() / 1000),
        maxEpochSec: Math.floor(today.getTime() / 1000) - 1,
        label: "Yesterday",
        active: true,
      };
    }
    case "last7d": {
      const start = addDaysLocal(today, -7);
      return {
        afterDate: formatIsoDateLocal(start),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(start.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Last 7 days",
        active: true,
      };
    }
    case "last30d": {
      const start = addDaysLocal(today, -30);
      return {
        afterDate: formatIsoDateLocal(start),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(start.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Last 30 days",
        active: true,
      };
    }
    case "last3m": {
      const start = addMonthsLocal(today, -3);
      return {
        afterDate: formatIsoDateLocal(start),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(start.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Last 3 months",
        active: true,
      };
    }
    case "last12m": {
      const start = addMonthsLocal(today, -12);
      return {
        afterDate: formatIsoDateLocal(start),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(start.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Last 12 months",
        active: true,
      };
    }
    case "last3y": {
      const start = addMonthsLocal(today, -36);
      return {
        afterDate: formatIsoDateLocal(start),
        beforeDate: tomorrowIso,
        minEpochSec: Math.floor(start.getTime() / 1000),
        maxEpochSec: endOfTodaySec,
        label: "Last 3 years",
        active: true,
      };
    }
    case "on": {
      const d = parseIsoDateLocal(filter.date);
      if (!d) return { label: "On…", active: false };
      return {
        afterDate: formatIsoDateLocal(addDaysLocal(d, -1)),
        beforeDate: formatIsoDateLocal(addDaysLocal(d, 1)),
        minEpochSec: Math.floor(d.getTime() / 1000),
        maxEpochSec: Math.floor(addDaysLocal(d, 1).getTime() / 1000) - 1,
        label: `On ${formatReadableDate(filter.date)}`,
        active: true,
      };
    }
    case "before": {
      const d = parseIsoDateLocal(filter.date);
      if (!d) return { label: "Before…", active: false };
      return {
        beforeDate: formatIsoDateLocal(d),
        maxEpochSec: Math.floor(d.getTime() / 1000) - 1,
        label: `Before ${formatReadableDate(filter.date)}`,
        active: true,
      };
    }
    case "after": {
      const d = parseIsoDateLocal(filter.date);
      if (!d) return { label: "After…", active: false };
      return {
        afterDate: formatIsoDateLocal(d),
        minEpochSec: Math.floor(addDaysLocal(d, 1).getTime() / 1000),
        label: `After ${formatReadableDate(filter.date)}`,
        active: true,
      };
    }
    case "range": {
      const start = parseIsoDateLocal(filter.date);
      const end = parseIsoDateLocal(filter.endDate);
      if (!start && !end) return { label: "Range…", active: false };
      if (start && end) {
        const [lo, hi] = start <= end ? [start, end] : [end, start];
        const loIso = formatIsoDateLocal(lo);
        const hiIso = formatIsoDateLocal(hi);
        return {
          afterDate: formatIsoDateLocal(addDaysLocal(lo, -1)),
          beforeDate: formatIsoDateLocal(addDaysLocal(hi, 1)),
          minEpochSec: Math.floor(lo.getTime() / 1000),
          maxEpochSec: Math.floor(addDaysLocal(hi, 1).getTime() / 1000) - 1,
          label: `${formatReadableDate(loIso)} – ${formatReadableDate(hiIso)}`,
          active: true,
        };
      }
      if (start) {
        return {
          afterDate: formatIsoDateLocal(addDaysLocal(start, -1)),
          minEpochSec: Math.floor(start.getTime() / 1000),
          label: `From ${formatReadableDate(filter.date)}`,
          active: true,
        };
      }
      return {
        beforeDate: formatIsoDateLocal(addDaysLocal(end!, 1)),
        maxEpochSec: Math.floor(addDaysLocal(end!, 1).getTime() / 1000) - 1,
        label: `Until ${formatReadableDate(filter.endDate)}`,
        active: true,
      };
    }
  }
}

export function countActiveAdvancedFilters(adv: AdvancedFilesFilters, scope: FilesScope): number {
  let n = 0;
  if (scope !== "createdByYou" && adv.from.length > 0) n++;
  if (adv.inTargets.length > 0) n++;
  if (resolveDateFilter(adv.date).active) n++;
  return n;
}

export function isDefaultFilesBrowseState(state: FilesFilterState): boolean {
  return (
    state.query.trim() === "" &&
    state.scope === "all" &&
    state.sort === "last_engaged" &&
    isDefaultTypeSelection(state.selectedTypes) &&
    countActiveAdvancedFilters(state.advanced, state.scope) === 0
  );
}

/**
 * Matches native Slack Desktop's `search.modules.files` sort constraint:
 * Slack's `sort=last_engaged` ("Recently viewed") browse backend does not support
 * `type:snippets` when `Canvases and Documents` (`type:quip`) is not also selected —
 * sending `query=type:snippets` with `sort=last_engaged` causes Slack to fall back to
 * returning unrelated recently viewed Canvases. Native Slack Desktop automatically
 * switches to `sort=timestamp` ("Last updated") and omits "Recently viewed" from the
 * Sort menu whenever the search query is empty and `snippets` is selected without
 * `canvasesAndDocuments`.
 */
export function disallowsRecentlyViewedSort(
  selectedTypes: readonly FileTypeCategoryKey[],
): boolean {
  return (
    selectedTypes.includes("snippets") &&
    !selectedTypes.includes("canvasesAndDocuments")
  );
}

/**
 * Computes the next `sort` when the user updates `selectedTypes`, matching native Slack Desktop:
 * - Entering a `disallowsRecentlyViewedSort` selection (e.g. `Snippets` without `Canvases & Docs`)
 *   with an empty search query switches `last_engaged` -> `timestamp`.
 * - Leaving that selection back to a selection that allows `last_engaged` (with empty query and
 *   non-`createdByYou` scope) restores `timestamp` -> `last_engaged`.
 */
export function resolveSortForTypeChange(
  prev: FilesFilterState,
  nextTypes: readonly FileTypeCategoryKey[],
): FilesSort {
  if (prev.query.trim().length > 0) {
    return prev.sort;
  }
  const prevDisallowed = disallowsRecentlyViewedSort(prev.selectedTypes);
  const nextDisallowed = disallowsRecentlyViewedSort(nextTypes);
  if (nextDisallowed && prev.sort === "last_engaged") {
    return "timestamp";
  }
  if (
    prevDisallowed &&
    !nextDisallowed &&
    prev.sort === "timestamp" &&
    prev.scope !== "createdByYou"
  ) {
    return "last_engaged";
  }
  return prev.sort;
}

export function sortOptionsForState(state: FilesFilterState): { value: FilesSort; label: string }[] {
  const hasQuery = state.query.trim().length > 0;
  const hasSearchOrAdv =
    hasQuery || countActiveAdvancedFilters(state.advanced, state.scope) > 0;
  const allowRecentlyViewed = hasQuery || !disallowsRecentlyViewedSort(state.selectedTypes);

  if (hasSearchOrAdv) {
    return [
      { value: "score", label: "Most relevant" },
      ...(allowRecentlyViewed ? [{ value: "last_engaged" as const, label: "Recently viewed" }] : []),
      { value: "timestamp", label: "Last updated" },
    ];
  }
  if (state.scope === "createdByYou") {
    return [
      { value: "timestamp", label: "Last updated" },
      ...(allowRecentlyViewed ? [{ value: "last_engaged" as const, label: "Recently viewed" }] : []),
    ];
  }
  return [
    ...(allowRecentlyViewed ? [{ value: "last_engaged" as const, label: "Recently viewed" }] : []),
    { value: "timestamp", label: "Last updated" },
  ];
}

export function sortLabelOf(sort: FilesSort): string {
  switch (sort) {
    case "score":
      return "Most relevant";
    case "timestamp":
      return "Last updated";
    default:
      return "Recently viewed";
  }
}

/** Classifies a cached `SlackFile` into one of the 12 native Slack file categories for local filtering. */
export function classifyFileCategory(file: SlackFile): FileTypeCategoryKey {
  const ft = (file.filetype || "").toLowerCase();
  const mt = (file.mimetype || "").toLowerCase();
  const pt = (file.prettyType || "").toLowerCase();

  if (
    file.isCanvas ||
    file.kind === "canvas" ||
    ft === "quip" ||
    ft === "canvas" ||
    ft === "canvas_template" ||
    ft === "space" ||
    ft === "docs"
  ) {
    return "canvasesAndDocuments";
  }
  if (ft === "list" || ft === "list_template" || pt === "list" || pt === "slack list") return "lists";
  if (ft === "surface" || ft === "surfaces" || pt === "surface") return "surfaces";
  if (ft === "folder_skill_set" || pt.includes("skill set")) return "skillSets";
  if (ft === "pdf" || file.kind === "pdf" || mt === "application/pdf") return "pdfs";
  if (
    ["xls", "xlsx", "xlsm", "gsheet", "numbers", "ods", "csv", "tsv"].includes(ft) ||
    mt.includes("spreadsheet") ||
    mt.includes("excel")
  ) {
    return "spreadsheets";
  }
  if (
    ["ppt", "pptx", "key", "keynote", "gpres", "zohoshow", "odp"].includes(ft) ||
    mt.includes("presentation") ||
    mt.includes("powerpoint")
  ) {
    return "presentations";
  }
  if (
    ft === "audio" ||
    mt.startsWith("audio/") ||
    ["mp3", "m4a", "wav", "ogg", "flac", "aac"].includes(ft)
  ) {
    return "audio";
  }
  if (
    ft === "video" ||
    mt.startsWith("video/") ||
    ["mp4", "mov", "qt", "webm", "mkv", "avi", "m4v", "3gp", "flv", "mpg", "mpeg", "wmv", "ogv"].includes(ft)
  ) {
    return "videos";
  }
  if (
    file.kind === "image" ||
    mt.startsWith("image/") ||
    ["jpg", "jpeg", "png", "gif", "webp", "tiff", "bmp", "svg", "heic", "heif", "ico"].includes(ft)
  ) {
    return "images";
  }
  if (ft === "email" || ft === "eml" || mt === "message/rfc822" || pt === "email") {
    return "emails";
  }
  if (file.kind === "code" || ft === "snippet") {
    return "snippets";
  }
  return "canvasesAndDocuments";
}

/** Local client-side matching for Demo mode, Starred scope, and optimistic pre-response filtering. */
export function fileMatchesLocalFilter(
  file: SlackFile,
  state: FilesFilterState,
  selfUserId?: string | null,
  dmIdToPeerUserId?: ReadonlyMap<string, string>,
): boolean {
  if (state.scope === "starred" && !file.isStarred) return false;
  if (state.scope === "createdByYou" && selfUserId && file.userId && file.userId !== selfUserId) {
    return false;
  }
  if (state.scope === "sharedWithYou" && selfUserId && file.userId && file.userId === selfUserId) {
    return false;
  }

  if (state.selectedTypes.length > 0 && state.selectedTypes.length < FILE_TYPE_OPTIONS.length) {
    const cat = classifyFileCategory(file);
    if (!state.selectedTypes.includes(cat)) return false;
  }

  const q = state.query.trim().toLowerCase();
  if (q) {
    const hit =
      file.title.toLowerCase().includes(q) ||
      file.name.toLowerCase().includes(q) ||
      file.authorName.toLowerCase().includes(q) ||
      file.prettyType.toLowerCase().includes(q) ||
      (file.previewText?.toLowerCase().includes(q) ?? false);
    if (!hit) return false;
  }

  if (state.scope !== "createdByYou" && state.advanced.from.length > 0) {
    const fromIds = new Set(state.advanced.from.map((u) => u.id));
    if (!fromIds.has(file.userId)) return false;
  }

  if (state.advanced.inTargets.length > 0) {
    const fileChans = new Set(file.channels ?? []);
    const matchedIn = state.advanced.inTargets.some((t) => {
      if (fileChans.has(t.id)) return true;
      if (t.kind === "user" && dmIdToPeerUserId) {
        for (const [dmId, peerUid] of dmIdToPeerUserId.entries()) {
          if (peerUid === t.id && fileChans.has(dmId)) return true;
        }
      }
      return false;
    });
    if (!matchedIn) return false;
  }

  const bounds = resolveDateFilter(state.advanced.date);
  if (bounds.active) {
    const ts = file.updated || file.created;
    if (bounds.minEpochSec !== undefined && ts < bounds.minEpochSec) return false;
    if (bounds.maxEpochSec !== undefined && ts > bounds.maxEpochSec) return false;
  }

  return true;
}

export function sortFilesLocally(files: readonly SlackFile[], sort: FilesSort): SlackFile[] {
  const copy = [...files];
  if (sort === "timestamp") {
    copy.sort((a, b) => (b.updated || b.created) - (a.updated || a.created) || a.title.localeCompare(b.title));
  } else if (sort === "last_engaged") {
    copy.sort(
      (a, b) =>
        (b.lastViewedAt ?? b.updated ?? b.created) - (a.lastViewedAt ?? a.updated ?? a.created) ||
        a.title.localeCompare(b.title),
    );
  }
  return copy;
}
