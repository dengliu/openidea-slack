import { describe, expect, it } from "vitest";
import {
  DEFAULT_FILE_TYPE_KEYS,
  FILE_TYPE_OPTIONS,
  classifyFileCategory,
  countActiveAdvancedFilters,
  createDefaultFilesFilterState,
  disallowsRecentlyViewedSort,
  fileMatchesLocalFilter,
  formatTypesButtonLabel,
  resolveDateFilter,
  resolveSortForTypeChange,
  selectedSlackTypeTokens,
  sortOptionsForState,
} from "./filesFilterModel";

describe("filesFilterModel", () => {
  it("matches native Slack's 12 file categories with the default 7 selected", () => {
    expect(FILE_TYPE_OPTIONS).toHaveLength(12);
    expect(DEFAULT_FILE_TYPE_KEYS).toHaveLength(7);
    expect(formatTypesButtonLabel(DEFAULT_FILE_TYPE_KEYS)).toEqual({
      label: "7 Types",
      active: true,
    });
    expect(formatTypesButtonLabel(["pdfs"])).toEqual({ label: "PDFs", active: true });
    expect(formatTypesButtonLabel(FILE_TYPE_OPTIONS.map((o) => o.key))).toEqual({
      label: "All Types",
      active: false,
    });
    expect(selectedSlackTypeTokens(["canvasesAndDocuments", "skillSets"])).toEqual([
      "quip",
      "documents",
      "folder_skill_set",
    ]);
    expect(selectedSlackTypeTokens(FILE_TYPE_OPTIONS.map((o) => o.key))).toEqual([]);
  });

  it("computes exclusive Slack after:/before: YYYY-MM-DD bounds for presets and custom ranges", () => {
    const now = new Date(2026, 11, 11, 14, 0, 0); // Dec 11, 2026
    expect(resolveDateFilter({ mode: "any" }, now)).toMatchObject({
      label: "Any time",
      active: false,
    });
    expect(resolveDateFilter({ mode: "today" }, now)).toMatchObject({
      afterDate: "2026-12-10",
      beforeDate: "2026-12-12",
      label: "Today",
      active: true,
    });
    expect(resolveDateFilter({ mode: "yesterday" }, now)).toMatchObject({
      afterDate: "2026-12-09",
      beforeDate: "2026-12-11",
      label: "Yesterday",
      active: true,
    });
    expect(resolveDateFilter({ mode: "last12m" }, now)).toMatchObject({
      afterDate: "2025-12-11",
      beforeDate: "2026-12-12",
      label: "Last 12 months",
      active: true,
    });
    expect(resolveDateFilter({ mode: "on", date: "2026-11-05" }, now)).toMatchObject({
      afterDate: "2026-11-04",
      beforeDate: "2026-11-06",
      active: true,
    });
    expect(
      resolveDateFilter({ mode: "range", date: "2026-11-01", endDate: "2026-11-10" }, now),
    ).toMatchObject({
      afterDate: "2026-10-31",
      beforeDate: "2026-11-11",
      active: true,
    });
  });

  it("filters locally by scope, From, In, and Date and excludes From count under Created by you", () => {
    const state = createDefaultFilesFilterState();
    state.advanced.from = [{ id: "U_FARAZ", label: "Faraz Shaikh" }];
    state.advanced.inTargets = [{ id: "C_HPC", kind: "channel", name: "sq-pi-sc-hpc-storage" }];
    state.advanced.date = { mode: "after", date: "2025-01-01" };

    expect(countActiveAdvancedFilters(state.advanced, "all")).toBe(3);
    expect(countActiveAdvancedFilters(state.advanced, "createdByYou")).toBe(2);

    const matchingFile = {
      id: "F1",
      title: "HPC Storage",
      name: "hpc.canvas",
      kind: "canvas" as const,
      filetype: "quip",
      prettyType: "Canvas",
      mimetype: "application/vnd.slack-docs",
      size: 1024,
      userId: "U_FARAZ",
      authorName: "Faraz Shaikh",
      created: 1765900000,
      updated: 1765905000,
      channels: ["C_HPC"],
      isStarred: false,
      isCanvas: true,
    };
    expect(fileMatchesLocalFilter(matchingFile, state, "U_ME")).toBe(true);
    expect(fileMatchesLocalFilter({ ...matchingFile, channels: ["C_OTHER"] }, state, "U_ME")).toBe(
      false,
    );
  });

  it("switches away from Recently viewed (last_engaged) for Snippets without Canvases and restores on reset", () => {
    expect(disallowsRecentlyViewedSort(["snippets"])).toBe(true);
    expect(disallowsRecentlyViewedSort(["snippets", "images"])).toBe(true);
    expect(disallowsRecentlyViewedSort(["snippets", "canvasesAndDocuments"])).toBe(false);
    expect(disallowsRecentlyViewedSort(DEFAULT_FILE_TYPE_KEYS)).toBe(false);
    expect(disallowsRecentlyViewedSort(FILE_TYPE_OPTIONS.map((o) => o.key))).toBe(false);
    expect(disallowsRecentlyViewedSort([])).toBe(false);

    const def = createDefaultFilesFilterState();
    expect(resolveSortForTypeChange(def, ["snippets"])).toBe("timestamp");

    const snippetsOnly = { ...def, selectedTypes: ["snippets" as const], sort: "timestamp" as const };
    expect(sortOptionsForState(snippetsOnly).map((o) => o.value)).toEqual(["timestamp"]);
    expect(resolveSortForTypeChange(snippetsOnly, [...DEFAULT_FILE_TYPE_KEYS])).toBe("last_engaged");
    expect(
      resolveSortForTypeChange(
        { ...snippetsOnly, scope: "createdByYou" },
        [...DEFAULT_FILE_TYPE_KEYS],
      ),
    ).toBe("timestamp");

    // Non-empty keyword queries keep `score` and retain all 3 sort choices.
    const snippetsWithQuery = { ...snippetsOnly, query: "config", sort: "score" as const };
    expect(sortOptionsForState(snippetsWithQuery).map((o) => o.value)).toEqual([
      "score",
      "last_engaged",
      "timestamp",
    ]);
    expect(resolveSortForTypeChange(snippetsWithQuery, ["snippets", "images"])).toBe("score");

    // When both Canvases & Documents and Snippets are selected, Recently viewed stays available.
    const canvasesAndSnippets = {
      ...def,
      selectedTypes: ["canvasesAndDocuments" as const, "snippets" as const],
    };
    expect(sortOptionsForState(canvasesAndSnippets).map((o) => o.value)).toEqual([
      "last_engaged",
      "timestamp",
    ]);

    // Local classification never categorizes a Canvas as a Snippet and maps CSV/list_template accurately.
    const base = {
      id: "F_C",
      title: "Doc",
      name: "doc",
      size: 100,
      userId: "U1",
      authorName: "Alice",
      created: 1765900000,
      updated: 1765905000,
      isStarred: false,
    };
    expect(
      classifyFileCategory({
        ...base,
        kind: "canvas",
        isCanvas: true,
        filetype: "quip",
        prettyType: "Canvas",
        mimetype: "application/vnd.slack-docs",
      }),
    ).toBe("canvasesAndDocuments");
    expect(
      classifyFileCategory({
        ...base,
        kind: "code",
        isCanvas: false,
        filetype: "rust",
        prettyType: "Rust",
        mimetype: "text/plain",
      }),
    ).toBe("snippets");
    expect(
      classifyFileCategory({
        ...base,
        kind: "code",
        isCanvas: false,
        filetype: "csv",
        prettyType: "CSV",
        mimetype: "text/csv",
      }),
    ).toBe("spreadsheets");
    expect(
      classifyFileCategory({
        ...base,
        kind: "document",
        isCanvas: false,
        filetype: "list_template",
        prettyType: "List",
        mimetype: "application/octet-stream",
      }),
    ).toBe("lists");
  });
});
