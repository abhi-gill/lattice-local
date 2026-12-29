// Preload for `node --import`: pins `new Date()` / `Date.now()` to FIXED_NOW_ISO so the
// OKF oracle's date-dependent messages (content-stale, ...) are deterministic.
// All other Date behaviour (constructor forms, Date.parse, Date.UTC) is the real one.
const FIXED_NOW_ISO = "2026-10-25T12:00:00.000Z";
const RealDate = Date;
const FIXED_MS = RealDate.parse(FIXED_NOW_ISO);

class FixedDate extends RealDate {
  constructor(...args) {
    if (args.length === 0) super(FIXED_MS);
    else super(...args);
  }
  static now() {
    return FIXED_MS;
  }
}

globalThis.Date = FixedDate;
