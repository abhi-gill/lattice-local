// Highlight tags for the Obsidian constructs; mapped onto grammar nodes via styleTags in each config.
import { Tag } from "@lezer/highlight";

export const grammarTags = {
  wikilink: Tag.define(),
  wikilinkMark: Tag.define(),
  wikilinkTarget: Tag.define(),
  wikilinkAlias: Tag.define(),
  embed: Tag.define(),
  tag: Tag.define(),
  highlight: Tag.define(),
  highlightMark: Tag.define(),
  frontmatter: Tag.define(),
  frontmatterMark: Tag.define(),
};
