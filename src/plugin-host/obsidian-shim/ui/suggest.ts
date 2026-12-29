// The Suggest family (PLGN-05): SuggestModal / FuzzySuggestModal (project-manager, obsidian-git,
// icon-folder) and EditorSuggest (icon-folder). DOM-built (createElement/textContent, never
// an HTML-string sink; L-09/D-01), styled by the authored `.suggestion-item` classes (ui.css). FuzzySuggest
// ranks with `fuzzysort` 4.0.2 — the SAME engine as the app quick switcher — for ranking parity
// (05-RESEARCH "Don't Hand-Roll"). SuggestModal reuses the shim Modal for mount/scope lifecycle.
import * as fuzzysort from "fuzzysort";
import type { App, EditorSuggestContext, EditorSuggestTriggerInfo, FuzzyMatch, Instruction, SearchResult } from "obsidian";
import { register } from "../index";
import { Modal } from "./modal";
import { Scope } from "./scope";

export abstract class SuggestModal<T> extends Modal {
  limit = 100;
  emptyStateText = "No results found.";
  readonly inputEl: HTMLInputElement;
  readonly resultContainerEl: HTMLElement;
  private rendered: Array<{ value: T; el: HTMLElement }> = [];
  private activeIndex = -1;

  constructor(app: App) {
    super(app);
    this.modalEl.classList.add("mod-suggester");

    const promptEl = document.createElement("div");
    promptEl.classList.add("prompt");
    this.inputEl = document.createElement("input");
    this.inputEl.type = "text";
    this.inputEl.classList.add("prompt-input");
    promptEl.appendChild(this.inputEl);

    this.resultContainerEl = document.createElement("div");
    this.resultContainerEl.classList.add("prompt-results");
    promptEl.appendChild(this.resultContainerEl);

    this.contentEl.appendChild(promptEl);

    this.inputEl.addEventListener("input", () => void this.updateSuggestions());
    this.scope.register([], "ArrowDown", () => {
      this.move(1);
      return false;
    });
    this.scope.register([], "ArrowUp", () => {
      this.move(-1);
      return false;
    });
    this.scope.register([], "Enter", (evt) => {
      const active = this.rendered[this.activeIndex];
      if (active) this.selectSuggestion(active.value, evt as unknown as KeyboardEvent);
      return false;
    });
  }

  override open(): void {
    super.open();
    void this.updateSuggestions();
    this.inputEl.focus();
  }

  setPlaceholder(placeholder: string): void {
    this.inputEl.placeholder = placeholder;
  }

  setInstructions(instructions: Instruction[]): void {
    void instructions; // Instruction hints are cosmetic; accepted for parity, not rendered in v1.
  }

  onNoSuggestion(): void {
    this.rendered = [];
    this.activeIndex = -1;
    while (this.resultContainerEl.firstChild) this.resultContainerEl.removeChild(this.resultContainerEl.firstChild);
    const empty = document.createElement("div");
    empty.classList.add("suggestion-empty");
    empty.textContent = this.emptyStateText;
    this.resultContainerEl.appendChild(empty);
  }

  private async updateSuggestions(): Promise<void> {
    const values = await this.getSuggestions(this.inputEl.value);
    while (this.resultContainerEl.firstChild) this.resultContainerEl.removeChild(this.resultContainerEl.firstChild);
    this.rendered = [];
    if (!values || values.length === 0) {
      this.onNoSuggestion();
      return;
    }
    for (const value of values.slice(0, this.limit)) {
      const el = document.createElement("div");
      el.classList.add("suggestion-item");
      this.renderSuggestion(value, el);
      el.addEventListener("click", (evt) => this.selectSuggestion(value, evt));
      this.resultContainerEl.appendChild(el);
      this.rendered.push({ value, el });
    }
    this.activeIndex = this.rendered.length > 0 ? 0 : -1;
    this.highlight();
  }

  private move(delta: number): void {
    if (this.rendered.length === 0) return;
    this.activeIndex = (this.activeIndex + delta + this.rendered.length) % this.rendered.length;
    this.highlight();
  }

  private highlight(): void {
    this.rendered.forEach((r, i) => r.el.classList.toggle("is-selected", i === this.activeIndex));
  }

  selectSuggestion(value: T, evt: MouseEvent | KeyboardEvent): void {
    this.onChooseSuggestion(value, evt);
    this.close();
  }

  selectActiveSuggestion(evt: MouseEvent | KeyboardEvent): void {
    const active = this.rendered[this.activeIndex];
    if (active) this.selectSuggestion(active.value, evt);
  }

  abstract getSuggestions(query: string): T[] | Promise<T[]>;
  abstract renderSuggestion(value: T, el: HTMLElement): void;
  abstract onChooseSuggestion(item: T, evt: MouseEvent | KeyboardEvent): void;
}

/** Map a fuzzysort result into Obsidian's SearchResult (matched indices -> single-char ranges). */
function toSearchResult(indexes: readonly number[], score: number): SearchResult {
  const matches = indexes.map((i) => [i, i + 1] as [number, number]).sort((a, b) => a[0] - b[0]);
  return { score, matches };
}

export abstract class FuzzySuggestModal<T> extends SuggestModal<FuzzyMatch<T>> {
  getSuggestions(query: string): FuzzyMatch<T>[] {
    const items = this.getItems();
    const q = query.trim();
    if (q === "") {
      return items.map((item) => ({ item, match: { score: 0, matches: [] } }));
    }
    const scored: FuzzyMatch<T>[] = [];
    for (const item of items) {
      const result = fuzzysort.single(q, this.getItemText(item));
      if (result) scored.push({ item, match: toSearchResult(result.indexes, result.score) });
    }
    return scored.sort((a, b) => b.match.score - a.match.score);
  }

  renderSuggestion(item: FuzzyMatch<T>, el: HTMLElement): void {
    el.textContent = this.getItemText(item.item);
  }

  onChooseSuggestion(item: FuzzyMatch<T>, evt: MouseEvent | KeyboardEvent): void {
    this.onChooseItem(item.item, evt);
  }

  abstract getItems(): T[];
  abstract getItemText(item: T): string;
  abstract onChooseItem(item: T, evt: MouseEvent | KeyboardEvent): void;
}

export abstract class PopoverSuggest<T> {
  readonly app: App;
  readonly scope: Scope;
  protected readonly suggestEl: HTMLElement;

  constructor(app: App, scope?: Scope) {
    this.app = app;
    this.scope = scope ?? new Scope();
    this.suggestEl = document.createElement("div");
    this.suggestEl.classList.add("suggestion-container");
  }

  open(): void {
    const doc = (globalThis as { activeDocument?: Document }).activeDocument ?? document;
    doc.body.appendChild(this.suggestEl);
  }
  close(): void {
    this.suggestEl.remove();
  }
  onHistoryBack(): void {
    this.close();
  }

  abstract renderSuggestion(value: T, el: HTMLElement): void;
  abstract selectSuggestion(value: T, evt: MouseEvent | KeyboardEvent): void;
}

export abstract class EditorSuggest<T> extends PopoverSuggest<T> {
  context: EditorSuggestContext | null = null;
  limit = 100;

  setInstructions(instructions: Instruction[]): void {
    void instructions; // Accepted for parity; not rendered in v1.
  }

  /** Default selection commits nothing; subclasses typically override via their own handlers. */
  selectSuggestion(value: T, evt: MouseEvent | KeyboardEvent): void {
    void value;
    void evt;
    this.close();
  }

  abstract onTrigger(cursor: unknown, editor: unknown, file: unknown): EditorSuggestTriggerInfo | null;
  abstract getSuggestions(context: EditorSuggestContext): T[] | Promise<T[]>;
}

register("SuggestModal", SuggestModal);
register("FuzzySuggestModal", FuzzySuggestModal);
register("PopoverSuggest", PopoverSuggest);
register("EditorSuggest", EditorSuggest);
