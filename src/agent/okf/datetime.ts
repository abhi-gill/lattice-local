// Engine-independent port of the OKF oracle's isIso8601DateTime / isIsoDate.
// The oracle is `regex && !Number.isNaN(Date.parse(v))`. Date.parse differs between V8 (Node 22,
// WebView2) and WebKit (macOS WKWebView), so this file reproduces the V8 acceptance rules
// explicitly (measured on Node 22, pinned by fixtures/okf-golden/datetime-cases.json and a live
// differential sweep in datetime.test.ts). It must never call the engine's date parser.

// Verbatim oracle regex. Groups: 1 year, 2 month, 3 day, 4 separator, 5 hour, 6 minute, 7 second,
// 8 fraction digits, 9 zone text.
const DATETIME_RE =
  /^(\d{4})-(\d{2})-(\d{2})(?:([T ])(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d+))?)?(Z|[+-]\d{2}:?\d{2})?)?$/;
const DATE_ONLY_RE = /^\d{4}-\d{2}-\d{2}$/;

/** V8 accepts day 1-31 for every month (2026-02-30 is valid): there is no calendar check. */
function dateFieldsOk(month: number, day: number): boolean {
  return month >= 1 && month <= 12 && day >= 1 && day <= 31;
}

export function isIso8601DateTime(value: string): boolean {
  const m = DATETIME_RE.exec(value);
  if (m === null) return false;
  if (!dateFieldsOk(Number(m[2]), Number(m[3]))) return false;
  if (m[4] === undefined) return true; // date-only form

  const hour = Number(m[5]);
  const minute = Number(m[6]);
  const second = m[7] === undefined ? 0 : Number(m[7]);
  // minute and second 0-59 (no leap second 60).
  if (minute > 59 || second > 59) return false;
  // hour 0-23, or 24 only as exactly 24:00[:00[.000...]] (V8 end-of-day form).
  if (hour > 24) return false;
  if (hour === 24) {
    const fractionZero = m[8] === undefined || /^0+$/.test(m[8]);
    if (minute !== 0 || second !== 0 || !fractionZero) return false;
  }

  const zone = m[9];
  if (zone === undefined || zone === "Z") return true;
  const digits = zone.slice(1).replace(":", "");
  const offH = Number(digits.slice(0, 2));
  const offM = Number(digits.slice(2, 4));
  if (m[4] === "T") {
    // ISO parser path: offset hours 0-23 and minutes 0-59 (+24:00 / +05:60 rejected).
    return offH <= 23 && offM <= 59;
  }
  // Space separator: V8 falls back to its legacy parser, which is laxer about the offset:
  // hours 0-99 in both spellings, minutes 0-59 with a colon but 0-99 in the +hhmm spelling.
  return zone.includes(":") ? offM <= 59 : true;
}

/** Oracle isIsoDate: strict YYYY-MM-DD shape, then month 1-12 and day 1-31 (no calendar check). */
export function isIsoDate(value: string): boolean {
  if (!DATE_ONLY_RE.test(value)) return false;
  return dateFieldsOk(Number(value.slice(5, 7)), Number(value.slice(8, 10)));
}
