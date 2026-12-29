// Obsidian grammar extensions for @lezer/markdown. Pass `markdownExtensions` to markdown({ extensions }).
import { Frontmatter } from "./frontmatter";
import { Highlight } from "./highlight";
import { Tag } from "./tag";
import { Wikilink } from "./wikilink";

export { grammarTags } from "./tags";
export { Frontmatter, Highlight, Tag, Wikilink };

export const markdownExtensions = [Wikilink, Tag, Highlight, Frontmatter];
