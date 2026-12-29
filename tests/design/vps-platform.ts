// Which machines can run the Python suite of the VPS-side bridge (scripts/vps/lattice-bridge/tests).
//
// The suite tests the per-fleet stream cap, whose slots are Linux abstract-namespace unix sockets (a NUL-prefixed name, no file):
// `s.bind("\0lattice-bridge/...")` does not exist on macOS, so 30 of its 82 tests fail there. The bridge itself only ever runs on
// the Linux VPS, so on any other platform the suite is skipped (with the reason in the test name) and a platform-neutral case
// (tests/design/ssh-bridge-vps.test.ts) still checks that the files are there and parse.

/**
 * The platform the Python suite is judged by: `LATTICE_TEST_PLATFORM` when set (used only to prove the skip on a Linux host), else
 * `real`, which the test takes from Python's own `sys.platform` ("linux", "darwin", "win32"): the suite is Python, so Python's answer is the
 * one that matters (and it needs no Node typings beyond what the tests already use).
 */
export function testPlatform(env: Record<string, string | undefined>, real: string): string {
  return env.LATTICE_TEST_PLATFORM || real;
}

export const LINUX_ONLY_REASON = "skipped: Linux-only, abstract-namespace sockets";

/** The reason to skip the Python suite on `platform`, or `null` when it can run. */
export function pythonSuiteSkipReason(platform: string): string | null {
  return platform === "linux" ? null : LINUX_ONLY_REASON;
}
