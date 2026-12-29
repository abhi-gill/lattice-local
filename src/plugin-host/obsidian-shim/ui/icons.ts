// Obsidian icon helpers: setIcon / getIcon / getIconIds / addIcon (PLGN-05).
//
// Obsidian bundles the Lucide icon library and exposes these helpers. Lattice ships its OWN small
// bundled set, every icon BUILT WITH THE SVG DOM (`createElementNS` + `setAttribute`) — never an
// HTML-string SVG sink (the L-09 HTML-sink ban governs our shim code, D-01). Icons are cosmetic:
// an unknown id renders a neutral placeholder via `setIcon` (so a plugin button is never blank) and
// `getIcon` returns `null` for unknown ids, exactly per the pinned typings.
import { register } from "../index";

const SVG_NS = "http://www.w3.org/2000/svg";

/**
 * Bundled icon path data (24×24 viewBox, Lucide-style stroke paths). Own-authored geometry — no
 * Obsidian/Lucide source is copied; only the small path strings needed by the curated plugins'
 * common calls are reproduced. Add more ids here (or via `addIcon`) as plugins need them.
 */
const CORE_ICONS: Record<string, string[]> = {
  check: ["M20 6 9 17l-5-5"],
  x: ["M18 6 6 18", "M6 6l12 12"],
  plus: ["M5 12h14", "M12 5v14"],
  minus: ["M5 12h14"],
  pencil: ["M12 20h9", "M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"],
  trash: ["M3 6h18", "M8 6V4h8v2", "M19 6l-1 14H6L5 6"],
  folder: ["M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-8l-2-2H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2Z"],
  "folder-open": ["M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-8l-2-2H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2Z"],
  file: ["M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z", "M14 2v6h6"],
  settings: ["M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z", "M19 12a7 7 0 0 0-.1-1l2-1.5-2-3.5-2.4 1a7 7 0 0 0-1.7-1l-.3-2.5h-4l-.3 2.5a7 7 0 0 0-1.7 1l-2.4-1-2 3.5L4.1 11a7 7 0 0 0 0 2l-2 1.5 2 3.5 2.4-1a7 7 0 0 0 1.7 1l.3 2.5h4l.3-2.5a7 7 0 0 0 1.7-1l2.4 1 2-3.5-2-1.5c.1-.3.1-.7.1-1Z"],
  search: ["M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z", "M21 21l-4.3-4.3"],
  "chevron-down": ["M6 9l6 6 6-6"],
  "chevron-right": ["M9 6l6 6-6 6"],
  "git-pull-request": ["M18 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z", "M6 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z", "M6 12v6", "M18 12v3a3 3 0 0 1-3 3h-3"],
  "git-commit": ["M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z", "M3 12h6", "M15 12h6"],
  download: ["M12 3v12", "M7 10l5 5 5-5", "M5 21h14"],
  upload: ["M12 21V9", "M7 14l5-5 5 5", "M5 3h14"],
  "refresh-cw": ["M21 12a9 9 0 1 1-3-6.7L21 8", "M21 3v5h-5"],
  dice: ["M4 4h16v16H4Z", "M9 9h.01", "M15 15h.01", "M12 12h.01"],
  info: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z", "M12 11v5", "M12 7h.01"],
};

/** Custom icons added at runtime via `addIcon`, stored as cloneable SVG nodes. */
const CUSTOM_ICONS = new Map<string, SVGSVGElement>();

function newSvg(): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg") as SVGSVGElement;
  svg.setAttribute("xmlns", SVG_NS);
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "24");
  svg.setAttribute("height", "24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "2");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.classList.add("svg-icon");
  return svg;
}

function buildCore(paths: string[]): SVGSVGElement {
  const svg = newSvg();
  for (const d of paths) {
    const p = document.createElementNS(SVG_NS, "path");
    p.setAttribute("d", d);
    svg.appendChild(p);
  }
  return svg;
}

/** Create an SVG element for an icon id, or `null` if no such icon is bundled (typings parity). */
export function getIcon(iconId: string): SVGSVGElement | null {
  const custom = CUSTOM_ICONS.get(iconId);
  if (custom) return custom.cloneNode(true) as SVGSVGElement;
  const core = CORE_ICONS[iconId];
  return core ? buildCore(core) : null;
}

/** List every bundled + custom icon id. */
export function getIconIds(): string[] {
  return [...Object.keys(CORE_ICONS), ...CUSTOM_ICONS.keys()];
}

/**
 * Mount an icon into `parent`, replacing any existing content. A known id renders its bundled SVG;
 * an unknown id renders a neutral empty SVG placeholder (carrying `data-icon`) so a plugin's button
 * is never visually blank — honest and non-throwing, matching Obsidian's non-fatal behaviour.
 */
export function setIcon(parent: HTMLElement, iconId: string): void {
  while (parent.firstChild) parent.removeChild(parent.firstChild);
  const svg = getIcon(iconId) ?? newSvg();
  svg.setAttribute("data-icon", iconId);
  parent.appendChild(svg);
}

/**
 * Register a custom icon. Obsidian passes an SVG source string; we parse it with `DOMParser`
 * (NOT an HTML sink) and store the parsed node for cloning. Malformed input is ignored (non-fatal).
 */
export function addIcon(iconId: string, svgContent: string): void {
  try {
    const doc = new DOMParser().parseFromString(svgContent.trim(), "image/svg+xml");
    const root = doc.documentElement;
    if (!root || root.nodeName.toLowerCase() === "parsererror") return;
    const svg = newSvg();
    for (const child of Array.from(root.childNodes)) svg.appendChild(svg.ownerDocument.importNode(child, true));
    // Preserve an explicit viewBox if the source supplied one.
    const vb = root.getAttribute("viewBox");
    if (vb) svg.setAttribute("viewBox", vb);
    CUSTOM_ICONS.set(iconId, svg);
  } catch {
    // A bad icon string must never break a plugin load (PLGN-07).
  }
}

register("setIcon", setIcon);
register("getIcon", getIcon);
register("getIconIds", getIconIds);
register("addIcon", addIcon);
