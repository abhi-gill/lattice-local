// Types for the frontmatter Properties model (EDIT-03). All offsets are CM6 document positions
// (UTF-16), which equal offsets into the LF-joined frontmatter text handed to `yaml`.

export type PropertyKind = "string" | "number" | "boolean" | "null" | "list" | "object" | "date-like";

/** A JSON-ish value a property can be set to. */
export type PropertyValue = string | number | boolean | null | PropertyValue[] | { [key: string]: PropertyValue };

export interface FrontmatterRange {
  /** Start of the opening fence line. */
  from: number;
  /** End of the closing fence (`---` or `...`). */
  to: number;
  /** First position of the YAML text (start of line 2). */
  textFrom: number;
  /** End of the YAML text (before the line break that precedes the closing fence). */
  textTo: number;
  /** Start of the closing fence line. */
  closeFrom: number;
  /** YAML text joined with LF (positions map 1:1 onto the document). */
  yamlText: string;
}

export interface PropertyEntry {
  key: string;
  /** Document range of the key scalar. */
  keyRange: [number, number];
  /** Document range of the value node, excluding any trailing comment. Empty when the value is absent. */
  valueRange: [number, number];
  /** True when the value text does not start on the key's line (block list / nested map). */
  block: boolean;
  kind: PropertyKind;
  /** Flow style (`[a, b]`) for lists. */
  flow?: boolean;
  /** True when the value is a quoted scalar. */
  quote?: "single" | "double";
  value: unknown;
  /** Raw source text of the value node (what object/date-like/null rows display). */
  raw: string;
}

export type ParsedProperties =
  | { status: "ok"; entries: PropertyEntry[]; range: FrontmatterRange }
  | { status: "invalid"; error: string; range: FrontmatterRange }
  | { status: "none" };
