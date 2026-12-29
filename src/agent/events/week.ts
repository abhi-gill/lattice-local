// The owner's week (Decision on issue #6): Monday 00:00 to the next Monday 00:00 in America/Chicago, and the UTC ISO-week
// files (design 5.2) that overlap it. Pure date math with Intl; no IO.

export const OWNER_TIME_ZONE = "America/Chicago";
const DAY_MS = 86_400_000;

/** The zone's offset from UTC at `ms`, in milliseconds (negative west of UTC). */
function offsetMs(ms: number, timeZone: string): number {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone,
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).formatToParts(new Date(ms));
  const n = (t: string) => Number(parts.find((p) => p.type === t)?.value);
  const asUtc = Date.UTC(n("year"), n("month") - 1, n("day"), n("hour"), n("minute"), n("second"));
  return asUtc - Math.floor(ms / 1000) * 1000;
}

/** The UTC instant of local midnight on a calendar date in the zone (DST-safe: the offset is re-read at the result). */
function zonedMidnight(y: number, m: number, d: number, timeZone: string): number {
  const guess = Date.UTC(y, m - 1, d);
  const first = guess - offsetMs(guess, timeZone);
  return guess - offsetMs(first, timeZone);
}

/** The local calendar date (y, m, d) and weekday (0 = Monday) of `ms` in the zone. */
function localDate(ms: number, timeZone: string): { y: number; m: number; d: number; monday0: number } {
  const local = new Date(ms + offsetMs(ms, timeZone));
  return {
    y: local.getUTCFullYear(),
    m: local.getUTCMonth() + 1,
    d: local.getUTCDate(),
    monday0: (local.getUTCDay() + 6) % 7,
  };
}

/** The owner's week that contains `now`: [Monday 00:00, next Monday 00:00) in the zone, as UTC instants. */
export function ownerWeek(now: Date, timeZone = OWNER_TIME_ZONE): { from: Date; to: Date } {
  const t = localDate(now.getTime(), timeZone);
  const monday = new Date(Date.UTC(t.y, t.m - 1, t.d - t.monday0));
  const next = new Date(monday.getTime() + 7 * DAY_MS);
  return {
    from: new Date(zonedMidnight(monday.getUTCFullYear(), monday.getUTCMonth() + 1, monday.getUTCDate(), timeZone)),
    to: new Date(zonedMidnight(next.getUTCFullYear(), next.getUTCMonth() + 1, next.getUTCDate(), timeZone)),
  };
}

/** The ISO week name (`2026-W45`) of a UTC instant: the file a collector writes it into. Same rule as the Rust writer. */
export function isoWeek(ms: number): string {
  const days = Math.floor(ms / DAY_MS);
  const weekday = (((days + 3) % 7) + 7) % 7; // 0 = Monday; 1970-01-01 was a Thursday
  const thursday = days - weekday + 3;
  const year = new Date(thursday * DAY_MS).getUTCFullYear();
  const jan4 = Math.floor(Date.UTC(year, 0, 4) / DAY_MS);
  const week1Thursday = jan4 - ((((jan4 + 3) % 7) + 7) % 7) + 3;
  const week = Math.floor((thursday - week1Thursday) / 7) + 1;
  return `${year}-W${String(week).padStart(2, "0")}`;
}

/** The weekly files to load for a window, oldest first (a Chicago week overlaps two UTC ISO weeks). */
export function weeksOverlapping(window: { from: Date; to: Date }): string[] {
  const out: string[] = [];
  for (let t = window.from.getTime(); t < window.to.getTime(); t += DAY_MS) {
    const w = isoWeek(t);
    if (!out.includes(w)) out.push(w);
  }
  const last = isoWeek(window.to.getTime() - 1);
  if (!out.includes(last)) out.push(last);
  return out;
}
