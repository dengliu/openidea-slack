import "@testing-library/jest-dom/vitest";

// ProseMirror / TipTap queries Range geometry in layout passes; provide safe stubs in JSDOM.
if (typeof Range !== "undefined") {
  if (!Range.prototype.getClientRects) {
    Range.prototype.getClientRects = () =>
      ({
        length: 0,
        item: () => null,
        [Symbol.iterator]: function* () {},
      }) as unknown as DOMRectList;
  }
  if (!Range.prototype.getBoundingClientRect) {
    Range.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 0, 0);
  }
}
if (typeof document !== "undefined" && !document.elementFromPoint) {
  document.elementFromPoint = () => null;
}
if (typeof Element !== "undefined" && !Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = () => {};
}
if (typeof Selection !== "undefined" && !(Selection.prototype as unknown as { modify?: unknown }).modify) {
  (Selection.prototype as unknown as { modify: () => void }).modify = () => {};
}

