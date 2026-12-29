import type { Extension } from "@codemirror/state";
import { blockDecorations } from "./blocks";
import { livePreviewInline } from "./inline";
import { selectionGuard } from "./selection-guard";
import { livePreviewTheme } from "./theme";

export { blockDecorations } from "./blocks";
export { livePreviewInline } from "./inline";
export { markersAlwaysHidden, revealEnabled, touches } from "./reveal";
export { selectionGuard } from "./selection-guard";
export { livePreviewTheme } from "./theme";
export { BulletWidget, CheckboxWidget, HrWidget, ImageChipWidget, toggleTaskAt } from "./widgets";

/** Inline Live Preview: decorations, atomic ranges, selection guard and styling. */
export function livePreview(): Extension {
  return [livePreviewInline, blockDecorations, selectionGuard, livePreviewTheme];
}
