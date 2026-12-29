// jsdom lacks layout APIs that CodeMirror's measure pass calls from requestAnimationFrame.
if (typeof Range !== "undefined") {
  const empty = () => [] as unknown as DOMRectList;
  const rect = () => ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON() {} }) as DOMRect;
  Range.prototype.getClientRects ??= empty;
  Range.prototype.getBoundingClientRect ??= rect;
}
