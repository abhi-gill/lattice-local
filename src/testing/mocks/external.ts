// Test-only mock of `open_external`: same allowlist as Rust, records accepted URLs instead of launching a browser.
import { registerMockCommand } from "../mock-ipc";

/** URLs the mocked system opener would have launched. */
export const externalOpens: string[] = [];

const MAX = 2048;
const BAD = /[\u0000-\u001f\u007f\s]/u;
const ALLOW = /^(https?:\/\/|mailto:)./i;

export function resetExternalOpens(): void {
  externalOpens.length = 0;
}

registerMockCommand("open_external", (a) => {
  const url = String(a.url);
  if (url.length === 0 || url.length > MAX || BAD.test(url) || !ALLOW.test(url)) throw "link scheme not allowed";
  externalOpens.push(url);
});

if (typeof window !== "undefined") {
  (window as unknown as { externalOpens: string[] }).externalOpens = externalOpens;
}
