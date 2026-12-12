import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Avatar } from "../shared/Avatar";
import { resolveSlackEmoji } from "../shared/emoji";
import {
  AudioFileIcon,
  CanvasIcon,
  CheckIcon,
  ChevronDownIcon,
  CloseIcon,
  CodeIcon,
  FilterLinesIcon,
  GaugeIcon,
  HashIcon,
  ImageFileIcon,
  ListFileIcon,
  LockIcon,
  MailIcon,
  PdfFileIcon,
  PresentationIcon,
  SlidersIcon,
  SparkIcon,
  SpreadsheetIcon,
  VideoFileIcon,
} from "../shared/icons";
import type { CanvasChannelOption, Conversation, UserView } from "../shared/types";
import {
  countActiveAdvancedFilters,
  createDefaultAdvancedFilters,
  DATE_CUSTOM_OPTIONS,
  DATE_PRESET_OPTIONS,
  DEFAULT_FILE_TYPE_KEYS,
  FILE_TYPE_OPTIONS,
  formatIsoDateLocal,
  formatTypesButtonLabel,
  resolveDateFilter,
  sortLabelOf,
  sortOptionsForState,
  type AdvancedFilesFilters,
  type DateFilterMode,
  type FilesDateFilter,
  type FilesFilterState,
  type FilesScope,
  type FilesSort,
  type FileTypeCategoryKey,
  type SelectedInToken,
  type SelectedPersonToken,
} from "./filesFilterModel";

export interface FilterEntityPool {
  kind: "from" | "in";
  query: string;
  users: UserView[];
  channels: CanvasChannelOption[];
}

interface FilesFilterBarProps {
  state: FilesFilterState;
  channels: Conversation[];
  dms: Conversation[];
  remoteEntities: FilterEntityPool | null;
  onChangeScope: (scope: FilesScope) => void;
  onChangeTypes: (types: FileTypeCategoryKey[]) => void;
  onChangeSort: (sort: FilesSort) => void;
  onApplyAdvanced: (advanced: AdvancedFilesFilters) => void;
  onSearchEntities: (kind: "from" | "in", query: string) => void;
}

function TypeCategoryGlyph({ category }: { category: FileTypeCategoryKey }) {
  switch (category) {
    case "lists":
      return <ListFileIcon size={13} />;
    case "canvasesAndDocuments":
      return <CanvasIcon size={13} />;
    case "spreadsheets":
      return <SpreadsheetIcon size={13} />;
    case "presentations":
      return <PresentationIcon size={13} />;
    case "pdfs":
      return <PdfFileIcon size={13} />;
    case "surfaces":
      return <GaugeIcon size={13} />;
    case "skillSets":
      return <SparkIcon size={13} />;
    case "audio":
      return <AudioFileIcon size={13} />;
    case "videos":
      return <VideoFileIcon size={13} />;
    case "images":
      return <ImageFileIcon size={13} />;
    case "snippets":
      return <CodeIcon size={13} />;
    case "emails":
      return <MailIcon size={13} />;
  }
}

type InCandidate =
  | {
      entryKind: "user";
      id: string;
      name: string;
      secondary?: string;
      avatarDataUrl?: string | null;
      statusEmoji?: string | null;
    }
  | {
      entryKind: "channel";
      id: string;
      name: string;
      isPrivate: boolean;
      kind: "channel" | "privateChannel" | "groupDm";
    };

export function FilesFilterBar({
  state,
  channels,
  dms,
  remoteEntities,
  onChangeScope,
  onChangeTypes,
  onChangeSort,
  onApplyAdvanced,
  onSearchEntities,
}: FilesFilterBarProps) {
  const [openDropdown, setOpenDropdown] = useState<"types" | "sort" | null>(null);
  const [modalOpen, setModalOpen] = useState(false);

  // Modal draft state (only committed when clicking "Done", matching native Slack).
  const [draftFrom, setDraftFrom] = useState<SelectedPersonToken[]>([]);
  const [draftIn, setDraftIn] = useState<SelectedInToken[]>([]);
  const [draftDate, setDraftDate] = useState<FilesDateFilter>({ mode: "any" });
  const [fromInput, setFromInput] = useState("");
  const [inInput, setInInput] = useState("");
  const [activeField, setActiveField] = useState<"from" | "in" | "date" | null>(null);
  const [fromHighlight, setFromHighlight] = useState(0);
  const [inHighlight, setInHighlight] = useState(0);

  const barRef = useRef<HTMLDivElement>(null);
  const modalRef = useRef<HTMLDivElement>(null);

  const typesMeta = formatTypesButtonLabel(state.selectedTypes);
  const sortOptions = useMemo(() => sortOptionsForState(state), [state]);
  const advCount = countActiveAdvancedFilters(state.advanced, state.scope);
  const hideFromInModal = state.scope === "createdByYou";

  // Close Types / Sort dropdowns on outside click or Escape.
  useEffect(() => {
    if (!openDropdown) return;
    const onDown = (e: MouseEvent) => {
      if (barRef.current?.contains(e.target as Node)) return;
      setOpenDropdown(null);
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") setOpenDropdown(null);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [openDropdown]);

  // Escape closes open inner popover first, then the Filter by modal itself.
  useEffect(() => {
    if (!modalOpen) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        if (activeField) {
          setActiveField(null);
        } else {
          setModalOpen(false);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [modalOpen, activeField]);

  // Debounced live Slack people/channel autocomplete while typing in `From` or `In`.
  useEffect(() => {
    if (!modalOpen || activeField !== "from") return;
    const timer = window.setTimeout(() => {
      onSearchEntities("from", fromInput.trim());
    }, fromInput.trim() ? 160 : 0);
    return () => window.clearTimeout(timer);
  }, [modalOpen, activeField, fromInput, onSearchEntities]);

  useEffect(() => {
    if (!modalOpen || activeField !== "in") return;
    const timer = window.setTimeout(() => {
      onSearchEntities("in", inInput.trim());
    }, inInput.trim() ? 160 : 0);
    return () => window.clearTimeout(timer);
  }, [modalOpen, activeField, inInput, onSearchEntities]);

  const openFilterModal = () => {
    setOpenDropdown(null);
    setDraftFrom([...state.advanced.from]);
    setDraftIn([...state.advanced.inTargets]);
    setDraftDate({ ...state.advanced.date });
    setFromInput("");
    setInInput("");
    setActiveField(null);
    setModalOpen(true);
    // Warm up workspace users/channels immediately so focusing `From` or `In` feels instant.
    onSearchEntities("in", "");
  };

  // Build deduplicated `From` candidate list (live remote users + local DM peers).
  const fromCandidates = useMemo(() => {
    const q = fromInput.trim().toLowerCase();
    const picked = new Set(draftFrom.map((u) => u.id));
    const seen = new Set<string>();
    const out: {
      id: string;
      name: string;
      secondary?: string;
      avatarDataUrl?: string | null;
      statusEmoji?: string | null;
    }[] = [];

    const pushUser = (u: {
      id: string;
      name: string;
      secondary?: string;
      avatarDataUrl?: string | null;
      statusEmoji?: string | null;
    }) => {
      if (!u.id || picked.has(u.id) || seen.has(u.id)) return;
      if (
        q &&
        !u.name.toLowerCase().includes(q) &&
        !(u.secondary?.toLowerCase().includes(q) ?? false)
      ) {
        return;
      }
      seen.add(u.id);
      out.push(u);
    };

    if (remoteEntities?.users) {
      for (const u of remoteEntities.users) {
        pushUser({
          id: u.id,
          name: u.displayName,
          secondary: u.username && u.username !== u.displayName ? u.username : u.title ?? undefined,
          avatarDataUrl: u.avatarDataUrl,
          statusEmoji: u.statusEmoji,
        });
      }
    }
    for (const dm of dms) {
      if (!dm.peerUserId) continue;
      const cleanName = dm.name.replace(/^@/, "");
      pushUser({
        id: dm.peerUserId,
        name: cleanName,
        avatarDataUrl: dm.peerAvatarDataUrl,
        statusEmoji: dm.peerStatusEmoji,
      });
    }
    return out.slice(0, 14);
  }, [fromInput, draftFrom, remoteEntities, dms]);

  // Build combined `In` candidate list (people/DMs + public/private channels, matching Slack Desktop).
  const inCandidates = useMemo<InCandidate[]>(() => {
    const q = inInput.trim().replace(/^[@#]/, "").toLowerCase();
    const picked = new Set(draftIn.map((t) => t.id));
    const seenUsers = new Set<string>();
    const seenChannels = new Set<string>();
    const people: InCandidate[] = [];
    const chans: InCandidate[] = [];

    const pushPerson = (u: {
      id: string;
      name: string;
      secondary?: string;
      avatarDataUrl?: string | null;
      statusEmoji?: string | null;
    }) => {
      if (!u.id || picked.has(u.id) || seenUsers.has(u.id)) return;
      if (
        q &&
        !u.name.toLowerCase().includes(q) &&
        !(u.secondary?.toLowerCase().includes(q) ?? false)
      ) {
        return;
      }
      seenUsers.add(u.id);
      people.push({ entryKind: "user", ...u });
    };

    const pushChannel = (c: {
      id: string;
      name: string;
      isPrivate: boolean;
      kind: "channel" | "privateChannel" | "groupDm";
    }) => {
      const clean = c.name.replace(/^#/, "");
      if (!c.id || !clean || picked.has(c.id) || seenChannels.has(c.id)) return;
      if (q && !clean.toLowerCase().includes(q)) return;
      seenChannels.add(c.id);
      chans.push({ entryKind: "channel", id: c.id, name: clean, isPrivate: c.isPrivate, kind: c.kind });
    };

    if (remoteEntities?.users) {
      for (const u of remoteEntities.users) {
        pushPerson({
          id: u.id,
          name: u.displayName,
          secondary: u.username && u.username !== u.displayName ? u.username : u.title ?? undefined,
          avatarDataUrl: u.avatarDataUrl,
          statusEmoji: u.statusEmoji,
        });
      }
    }
    for (const dm of dms) {
      if (!dm.peerUserId) continue;
      pushPerson({
        id: dm.peerUserId,
        name: dm.name.replace(/^@/, ""),
        avatarDataUrl: dm.peerAvatarDataUrl,
        statusEmoji: dm.peerStatusEmoji,
      });
    }
    if (remoteEntities?.channels) {
      for (const ch of remoteEntities.channels) {
        pushChannel({
          id: ch.id,
          name: ch.name,
          isPrivate: Boolean(ch.isPrivate),
          kind: ch.isPrivate ? "privateChannel" : "channel",
        });
      }
    }
    for (const ch of channels) {
      if (ch.kind !== "channel" && ch.kind !== "privateChannel" && ch.kind !== "groupDm") continue;
      pushChannel({
        id: ch.id,
        name: ch.name,
        isPrivate: ch.kind !== "channel",
        kind: ch.kind,
      });
    }

    // If user typed `#...`, put channels first; otherwise interleave top people & channels like Slack.
    if (inInput.trim().startsWith("#")) {
      return [...chans.slice(0, 10), ...people.slice(0, 4)];
    }
    return [...people.slice(0, 4), ...chans.slice(0, 8), ...people.slice(4, 8)];
  }, [inInput, draftIn, remoteEntities, channels, dms]);

  const draftDateResolved = resolveDateFilter(draftDate);
  const draftCount = countActiveAdvancedFilters(
    { from: draftFrom, inTargets: draftIn, date: draftDate },
    state.scope,
  );

  const toggleType = (key: FileTypeCategoryKey) => {
    const exists = state.selectedTypes.includes(key);
    const next = exists
      ? state.selectedTypes.filter((k) => k !== key)
      : [...state.selectedTypes, key];
    onChangeTypes(next);
  };

  const selectDateMode = (mode: DateFilterMode) => {
    const todayIso = formatIsoDateLocal(new Date());
    if (mode === "on" || mode === "before" || mode === "after") {
      setDraftDate({ mode, date: draftDate.date || todayIso });
    } else if (mode === "range") {
      setDraftDate({
        mode: "range",
        date: draftDate.date || todayIso,
        endDate: draftDate.endDate || todayIso,
      });
    } else {
      setDraftDate({ mode });
    }
    setActiveField(null);
  };

  const handleFromKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Backspace" && !fromInput && draftFrom.length > 0) {
      setDraftFrom((prev) => prev.slice(0, -1));
      return;
    }
    if (e.key === "ArrowDown" && fromCandidates.length > 0) {
      e.preventDefault();
      setFromHighlight((i) => (i + 1) % fromCandidates.length);
    } else if (e.key === "ArrowUp" && fromCandidates.length > 0) {
      e.preventDefault();
      setFromHighlight((i) => (i <= 0 ? fromCandidates.length - 1 : i - 1));
    } else if (e.key === "Enter" && fromCandidates.length > 0) {
      e.preventDefault();
      const pick = fromCandidates[Math.min(fromHighlight, fromCandidates.length - 1)]!;
      setDraftFrom((prev) => [...prev, { id: pick.id, label: pick.name, avatarDataUrl: pick.avatarDataUrl }]);
      setFromInput("");
      setFromHighlight(0);
    }
  };

  const handleInKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Backspace" && !inInput && draftIn.length > 0) {
      setDraftIn((prev) => prev.slice(0, -1));
      return;
    }
    if (e.key === "ArrowDown" && inCandidates.length > 0) {
      e.preventDefault();
      setInHighlight((i) => (i + 1) % inCandidates.length);
    } else if (e.key === "ArrowUp" && inCandidates.length > 0) {
      e.preventDefault();
      setInHighlight((i) => (i <= 0 ? inCandidates.length - 1 : i - 1));
    } else if (e.key === "Enter" && inCandidates.length > 0) {
      e.preventDefault();
      const pick = inCandidates[Math.min(inHighlight, inCandidates.length - 1)]!;
      if (pick.entryKind === "user") {
        setDraftIn((prev) => [
          ...prev,
          { id: pick.id, kind: "user", name: pick.name, avatarDataUrl: pick.avatarDataUrl },
        ]);
      } else {
        setDraftIn((prev) => [...prev, { id: pick.id, kind: pick.kind, name: pick.name }]);
      }
      setInInput("");
      setInHighlight(0);
    }
  };

  return (
    <div ref={barRef} className="files-filter-bar">
      <div className="files-scope-pills" role="group" aria-label="Filter files by scope">
        {(
          [
            ["all", "All"],
            ["createdByYou", "Created by you"],
            ["sharedWithYou", "Shared with you"],
            ["starred", "Starred"],
          ] as const
        ).map(([val, lbl]) => (
          <button
            key={val}
            type="button"
            className={`files-filter-pill ${state.scope === val ? "active" : ""}`}
            aria-pressed={state.scope === val}
            onClick={() => onChangeScope(val)}
          >
            {lbl}
          </button>
        ))}
      </div>

      <div className="files-quick-filters" role="group" aria-label="Quick file filters">
        <div className="files-dropdown-anchor">
          <button
            type="button"
            className={`files-quick-btn ${typesMeta.active ? "active" : ""}`}
            aria-haspopup="menu"
            aria-expanded={openDropdown === "types"}
            aria-label={`Filter by file types: ${typesMeta.label}`}
            onClick={() => setOpenDropdown((cur) => (cur === "types" ? null : "types"))}
          >
            <FilterLinesIcon size={12} />
            <span>{typesMeta.label}</span>
            <ChevronDownIcon size={10} />
          </button>
          {openDropdown === "types" && (
            <div className="files-dropdown-menu files-types-menu" role="menu" aria-label="File types">
              {FILE_TYPE_OPTIONS.map((opt) => {
                const checked = state.selectedTypes.includes(opt.key);
                return (
                  <button
                    key={opt.key}
                    type="button"
                    role="menuitemcheckbox"
                    aria-checked={checked}
                    className={`files-dropdown-item ${checked ? "checked" : ""}`}
                    onClick={() => toggleType(opt.key)}
                  >
                    <span className="files-dropdown-check" aria-hidden="true">
                      {checked ? <CheckIcon size={12} /> : null}
                    </span>
                    <span className="files-dropdown-icon" aria-hidden="true">
                      <TypeCategoryGlyph category={opt.key} />
                    </span>
                    <span className="files-dropdown-label">{opt.label}</span>
                  </button>
                );
              })}
              <div className="files-dropdown-footer">
                <button
                  type="button"
                  className="files-dropdown-link"
                  onClick={() => onChangeTypes(FILE_TYPE_OPTIONS.map((o) => o.key))}
                >
                  Select all
                </button>
                <button
                  type="button"
                  className="files-dropdown-link"
                  onClick={() => onChangeTypes([...DEFAULT_FILE_TYPE_KEYS])}
                >
                  Default (7)
                </button>
              </div>
            </div>
          )}
        </div>

        <div className="files-dropdown-anchor">
          <button
            type="button"
            className="files-quick-btn active"
            aria-haspopup="menu"
            aria-expanded={openDropdown === "sort"}
            aria-label={`Sort files: ${sortLabelOf(state.sort)}`}
            onClick={() => setOpenDropdown((cur) => (cur === "sort" ? null : "sort"))}
          >
            <span>{sortLabelOf(state.sort)}</span>
            <ChevronDownIcon size={10} />
          </button>
          {openDropdown === "sort" && (
            <div className="files-dropdown-menu files-sort-menu" role="menu" aria-label="Sort files">
              {sortOptions.map((opt) => {
                const selected = state.sort === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="menuitemradio"
                    aria-checked={selected}
                    className={`files-dropdown-item ${selected ? "checked" : ""}`}
                    onClick={() => {
                      onChangeSort(opt.value);
                      setOpenDropdown(null);
                    }}
                  >
                    <span className="files-dropdown-check" aria-hidden="true">
                      {selected ? <CheckIcon size={12} /> : null}
                    </span>
                    <span className="files-dropdown-label">{opt.label}</span>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <button
          type="button"
          className={`files-sliders-btn ${advCount > 0 ? "active" : ""}`}
          aria-label={advCount > 0 ? `Filter by (${advCount} active)` : "Filter by"}
          title="Filter by From, In, and Date"
          onClick={openFilterModal}
        >
          <SlidersIcon size={13} />
          {advCount > 0 && <span className="files-sliders-badge">{advCount}</span>}
        </button>
      </div>

      {modalOpen && (
        <div
          className="files-modal-backdrop"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setModalOpen(false);
          }}
        >
          <div
            ref={modalRef}
            className="files-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="files-filter-modal-title"
          >
            <div className="files-modal-header">
              <h3 id="files-filter-modal-title">Filter by</h3>
              <button
                type="button"
                className="icon-btn"
                aria-label="Close Filter by"
                onClick={() => setModalOpen(false)}
              >
                <CloseIcon size={13} />
              </button>
            </div>

            <div className="files-modal-body">
              {!hideFromInModal && (
                <div className="files-modal-field">
                  <label className="files-modal-label" htmlFor="files-filter-from-input">
                    From
                  </label>
                  <div className={`files-token-box ${activeField === "from" ? "focused" : ""}`}>
                    {draftFrom.map((person) => (
                      <span key={person.id} className="files-token-chip">
                        <Avatar
                          name={person.label}
                          src={person.avatarDataUrl ?? undefined}
                          size="xs"
                        />
                        <span className="files-token-chip-label">{person.label}</span>
                        <button
                          type="button"
                          className="files-token-chip-remove"
                          aria-label={`Remove ${person.label}`}
                          onClick={() =>
                            setDraftFrom((prev) => prev.filter((p) => p.id !== person.id))
                          }
                        >
                          <CloseIcon size={10} />
                        </button>
                      </span>
                    ))}
                    <input
                      id="files-filter-from-input"
                      type="text"
                      className="files-token-input"
                      placeholder={draftFrom.length === 0 ? "ex. Zoe Maxwell" : ""}
                      value={fromInput}
                      autoComplete="off"
                      spellCheck={false}
                      onFocus={() => {
                        setActiveField("from");
                        setFromHighlight(0);
                      }}
                      onChange={(e) => {
                        setFromInput(e.target.value);
                        setActiveField("from");
                        setFromHighlight(0);
                      }}
                      onKeyDown={handleFromKeyDown}
                    />
                  </div>
                  {activeField === "from" && (
                    <div className="files-entity-menu" role="listbox" aria-label="People suggestions">
                      {fromCandidates.length > 0 ? (
                        fromCandidates.map((u, idx) => (
                          <button
                            key={u.id}
                            type="button"
                            role="option"
                            aria-selected={idx === fromHighlight}
                            className={`files-entity-option ${idx === fromHighlight ? "highlighted" : ""}`}
                            onMouseDown={(e) => {
                              e.preventDefault();
                              setDraftFrom((prev) => [
                                ...prev,
                                { id: u.id, label: u.name, avatarDataUrl: u.avatarDataUrl },
                              ]);
                              setFromInput("");
                              setActiveField(null);
                            }}
                          >
                            <Avatar name={u.name} src={u.avatarDataUrl ?? undefined} size="sm" />
                            <span className="files-entity-primary">{u.name}</span>
                            {u.secondary && (
                              <span className="files-entity-secondary">{u.secondary}</span>
                            )}
                            {u.statusEmoji && (
                              <span className="files-entity-status" aria-hidden="true">
                                {resolveSlackEmoji(u.statusEmoji)}
                              </span>
                            )}
                          </button>
                        ))
                      ) : (
                        <div className="files-entity-empty">No matching people</div>
                      )}
                    </div>
                  )}
                </div>
              )}

              <div className="files-modal-field">
                <label className="files-modal-label" htmlFor="files-filter-in-input">
                  In
                </label>
                <div className={`files-token-box ${activeField === "in" ? "focused" : ""}`}>
                  {draftIn.map((target) => (
                    <span key={target.id} className="files-token-chip">
                      {target.kind === "user" || target.kind === "dm" ? (
                        <Avatar
                          name={target.name}
                          src={target.avatarDataUrl ?? undefined}
                          size="xs"
                        />
                      ) : target.kind === "privateChannel" || target.kind === "groupDm" ? (
                        <LockIcon size={11} />
                      ) : (
                        <HashIcon size={11} />
                      )}
                      <span className="files-token-chip-label">{target.name}</span>
                      <button
                        type="button"
                        className="files-token-chip-remove"
                        aria-label={`Remove ${target.name}`}
                        onClick={() =>
                          setDraftIn((prev) => prev.filter((item) => item.id !== target.id))
                        }
                      >
                        <CloseIcon size={10} />
                      </button>
                    </span>
                  ))}
                  <input
                    id="files-filter-in-input"
                    type="text"
                    className="files-token-input"
                    placeholder={draftIn.length === 0 ? "ex. #project-unicorn" : ""}
                    value={inInput}
                    autoComplete="off"
                    spellCheck={false}
                    onFocus={() => {
                      setActiveField("in");
                      setInHighlight(0);
                    }}
                    onChange={(e) => {
                      setInInput(e.target.value);
                      setActiveField("in");
                      setInHighlight(0);
                    }}
                    onKeyDown={handleInKeyDown}
                  />
                </div>
                {activeField === "in" && (
                  <div
                    className="files-entity-menu"
                    role="listbox"
                    aria-label="Channel and DM suggestions"
                  >
                    {inCandidates.length > 0 ? (
                      inCandidates.map((item, idx) => (
                        <button
                          key={`${item.entryKind}:${item.id}`}
                          type="button"
                          role="option"
                          aria-selected={idx === inHighlight}
                          className={`files-entity-option ${idx === inHighlight ? "highlighted" : ""}`}
                          onMouseDown={(e) => {
                            e.preventDefault();
                            if (item.entryKind === "user") {
                              setDraftIn((prev) => [
                                ...prev,
                                {
                                  id: item.id,
                                  kind: "user",
                                  name: item.name,
                                  avatarDataUrl: item.avatarDataUrl,
                                },
                              ]);
                            } else {
                              setDraftIn((prev) => [
                                ...prev,
                                { id: item.id, kind: item.kind, name: item.name },
                              ]);
                            }
                            setInInput("");
                            setActiveField(null);
                          }}
                        >
                          {item.entryKind === "user" ? (
                            <>
                              <Avatar
                                name={item.name}
                                src={item.avatarDataUrl ?? undefined}
                                size="sm"
                              />
                              <span className="files-entity-primary">{item.name}</span>
                              {item.secondary && (
                                <span className="files-entity-secondary">{item.secondary}</span>
                              )}
                              {item.statusEmoji && (
                                <span className="files-entity-status" aria-hidden="true">
                                  {resolveSlackEmoji(item.statusEmoji)}
                                </span>
                              )}
                            </>
                          ) : (
                            <>
                              <span className="files-entity-glyph" aria-hidden="true">
                                {item.isPrivate ? <LockIcon size={13} /> : <HashIcon size={13} />}
                              </span>
                              <span className="files-entity-primary">{item.name}</span>
                            </>
                          )}
                        </button>
                      ))
                    ) : (
                      <div className="files-entity-empty">No matching channels or people</div>
                    )}
                  </div>
                )}
              </div>

              <div className="files-modal-field">
                <label className="files-modal-label" id="files-filter-date-label">
                  Date
                </label>
                <button
                  type="button"
                  className="files-date-trigger"
                  aria-labelledby="files-filter-date-label"
                  aria-haspopup="menu"
                  aria-expanded={activeField === "date"}
                  onClick={() => setActiveField((cur) => (cur === "date" ? null : "date"))}
                >
                  <span>{draftDateResolved.label}</span>
                  <ChevronDownIcon size={11} />
                </button>

                {activeField === "date" && (
                  <div className="files-date-menu" role="menu" aria-label="Date filter options">
                    {DATE_PRESET_OPTIONS.map((opt) => {
                      const selected = draftDate.mode === opt.mode;
                      return (
                        <button
                          key={opt.mode}
                          type="button"
                          role="menuitemradio"
                          aria-checked={selected}
                          className={`files-dropdown-item ${selected ? "checked" : ""}`}
                          onClick={() => selectDateMode(opt.mode)}
                        >
                          <span className="files-dropdown-check" aria-hidden="true">
                            {selected ? <CheckIcon size={12} /> : null}
                          </span>
                          <span className="files-dropdown-label">{opt.label}</span>
                        </button>
                      );
                    })}
                    <div className="files-dropdown-divider" role="separator" />
                    {DATE_CUSTOM_OPTIONS.map((opt) => {
                      const selected = draftDate.mode === opt.mode;
                      return (
                        <button
                          key={opt.mode}
                          type="button"
                          role="menuitemradio"
                          aria-checked={selected}
                          className={`files-dropdown-item ${selected ? "checked" : ""}`}
                          onClick={() => selectDateMode(opt.mode)}
                        >
                          <span className="files-dropdown-check" aria-hidden="true">
                            {selected ? <CheckIcon size={12} /> : null}
                          </span>
                          <span className="files-dropdown-label">{opt.label}</span>
                        </button>
                      );
                    })}
                  </div>
                )}

                {(draftDate.mode === "on" ||
                  draftDate.mode === "before" ||
                  draftDate.mode === "after") && (
                  <div className="files-date-custom-row">
                    <input
                      type="date"
                      className="files-date-input"
                      aria-label={
                        draftDate.mode === "on"
                          ? "On date"
                          : draftDate.mode === "before"
                            ? "Before date"
                            : "After date"
                      }
                      value={draftDate.date ?? ""}
                      onChange={(e) => setDraftDate({ ...draftDate, date: e.target.value })}
                    />
                  </div>
                )}

                {draftDate.mode === "range" && (
                  <div className="files-date-custom-row">
                    <input
                      type="date"
                      className="files-date-input"
                      aria-label="Start date"
                      value={draftDate.date ?? ""}
                      onChange={(e) => setDraftDate({ ...draftDate, date: e.target.value })}
                    />
                    <span className="files-date-range-sep">to</span>
                    <input
                      type="date"
                      className="files-date-input"
                      aria-label="End date"
                      value={draftDate.endDate ?? ""}
                      onChange={(e) => setDraftDate({ ...draftDate, endDate: e.target.value })}
                    />
                  </div>
                )}
              </div>
            </div>

            <div className="files-modal-footer">
              <button
                type="button"
                className="btn"
                disabled={draftCount === 0}
                onClick={() => {
                  const empty = createDefaultAdvancedFilters();
                  setDraftFrom(empty.from);
                  setDraftIn(empty.inTargets);
                  setDraftDate(empty.date);
                  setFromInput("");
                  setInInput("");
                  setActiveField(null);
                }}
              >
                Clear Filters
              </button>
              <button
                type="button"
                className="btn files-modal-done-btn"
                onClick={() => {
                  onApplyAdvanced({
                    from: draftFrom,
                    inTargets: draftIn,
                    date: draftDate,
                  });
                  setModalOpen(false);
                }}
              >
                Done
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
