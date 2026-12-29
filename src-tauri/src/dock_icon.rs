//! The app's eye icon, animated only while something the user is waiting on is loading.
//!
//! - **Busy guard** (all platforms): long user-facing operations hold a [`busy()`] guard (first fleet
//!   read, manual refresh, agent snapshot/explain, Open in Warp). Background polling does not.
//! - **Dock (macOS):** the bundle icon (`icons/icon.icns`) is a still frame (macOS can't animate bundle
//!   icons). While any guard is held, a timer swaps `NSApplication.applicationIconImage` through the
//!   frames at 25 fps; when the last guard drops it finishes the current rotation and rests on frame 0
//!   (the same frame as the bundle icon and the in-app still). At rest nothing is swapped — no idle cost.
//!   Frames are embedded (256px palette PNGs, ~0.4 MB) and decoded once on the main thread.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Outstanding busy guards.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
/// Frames decoded / frames shown so far (diagnostics + the e2e selftest).
static DECODED: AtomicUsize = AtomicUsize::new(0);
static SHOWN: AtomicUsize = AtomicUsize::new(0);

/// Held while a user-facing load is in flight; dropping it lets the icon come to rest.
#[must_use = "the icon only animates while the guard is alive"]
pub struct Busy(());

impl Drop for Busy {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Mark a user-facing load as in flight for the lifetime of the returned guard.
pub fn busy() -> Busy {
    ACTIVE.fetch_add(1, Ordering::Relaxed);
    Busy(())
}

/// Whether any user-facing load is in flight.
pub fn is_busy() -> bool {
    ACTIVE.load(Ordering::Relaxed) > 0
}

/// `(frames decoded, frames shown so far)`.
#[allow(dead_code)]
pub fn stats() -> (usize, usize) {
    (DECODED.load(Ordering::Relaxed), SHOWN.load(Ordering::Relaxed))
}

/// Decide the next step: `Some(frame)` to show, or `None` to stay put. Spins while busy; once idle,
/// keeps going until the rotation completes back at frame 0, then rests.
fn next_frame(pos: usize, frames: usize, busy: bool) -> Option<usize> {
    if frames == 0 || (!busy && pos.is_multiple_of(frames)) {
        return None;
    }
    Some((pos + 1) % frames)
}

#[cfg(target_os = "macos")]
pub use mac::start;

#[cfg(not(target_os = "macos"))]
pub fn start<R: tauri::Runtime>(_app: &tauri::AppHandle<R>) {}

#[cfg(target_os = "macos")]
mod mac {
    use super::{next_frame, DECODED, SHOWN};
    use objc2::rc::Retained;
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tauri::{AppHandle, Runtime};

    /// 25 fps — matches the in-app logo (`src/assets/eye.webp`, 40 ms/frame).
    const FRAME_INTERVAL: Duration = Duration::from_millis(40);

    pub(super) static FRAMES: [&[u8]; 54] = [
        include_bytes!("../icons/dock/frame_000.png"),
        include_bytes!("../icons/dock/frame_001.png"),
        include_bytes!("../icons/dock/frame_002.png"),
        include_bytes!("../icons/dock/frame_003.png"),
        include_bytes!("../icons/dock/frame_004.png"),
        include_bytes!("../icons/dock/frame_005.png"),
        include_bytes!("../icons/dock/frame_006.png"),
        include_bytes!("../icons/dock/frame_007.png"),
        include_bytes!("../icons/dock/frame_008.png"),
        include_bytes!("../icons/dock/frame_009.png"),
        include_bytes!("../icons/dock/frame_010.png"),
        include_bytes!("../icons/dock/frame_011.png"),
        include_bytes!("../icons/dock/frame_012.png"),
        include_bytes!("../icons/dock/frame_013.png"),
        include_bytes!("../icons/dock/frame_014.png"),
        include_bytes!("../icons/dock/frame_015.png"),
        include_bytes!("../icons/dock/frame_016.png"),
        include_bytes!("../icons/dock/frame_017.png"),
        include_bytes!("../icons/dock/frame_018.png"),
        include_bytes!("../icons/dock/frame_019.png"),
        include_bytes!("../icons/dock/frame_020.png"),
        include_bytes!("../icons/dock/frame_021.png"),
        include_bytes!("../icons/dock/frame_022.png"),
        include_bytes!("../icons/dock/frame_023.png"),
        include_bytes!("../icons/dock/frame_024.png"),
        include_bytes!("../icons/dock/frame_025.png"),
        include_bytes!("../icons/dock/frame_026.png"),
        include_bytes!("../icons/dock/frame_027.png"),
        include_bytes!("../icons/dock/frame_028.png"),
        include_bytes!("../icons/dock/frame_029.png"),
        include_bytes!("../icons/dock/frame_030.png"),
        include_bytes!("../icons/dock/frame_031.png"),
        include_bytes!("../icons/dock/frame_032.png"),
        include_bytes!("../icons/dock/frame_033.png"),
        include_bytes!("../icons/dock/frame_034.png"),
        include_bytes!("../icons/dock/frame_035.png"),
        include_bytes!("../icons/dock/frame_036.png"),
        include_bytes!("../icons/dock/frame_037.png"),
        include_bytes!("../icons/dock/frame_038.png"),
        include_bytes!("../icons/dock/frame_039.png"),
        include_bytes!("../icons/dock/frame_040.png"),
        include_bytes!("../icons/dock/frame_041.png"),
        include_bytes!("../icons/dock/frame_042.png"),
        include_bytes!("../icons/dock/frame_043.png"),
        include_bytes!("../icons/dock/frame_044.png"),
        include_bytes!("../icons/dock/frame_045.png"),
        include_bytes!("../icons/dock/frame_046.png"),
        include_bytes!("../icons/dock/frame_047.png"),
        include_bytes!("../icons/dock/frame_048.png"),
        include_bytes!("../icons/dock/frame_049.png"),
        include_bytes!("../icons/dock/frame_050.png"),
        include_bytes!("../icons/dock/frame_051.png"),
        include_bytes!("../icons/dock/frame_052.png"),
        include_bytes!("../icons/dock/frame_053.png"),
    ];

    thread_local! {
        static IMAGES: RefCell<Vec<Retained<NSImage>>> = const { RefCell::new(Vec::new()) };
    }

    /// Decode every frame and show the resting frame (frame 0). Main thread.
    fn init() {
        IMAGES.with(|imgs| {
            let mut imgs = imgs.borrow_mut();
            if imgs.is_empty() {
                for bytes in FRAMES.iter() {
                    let data = NSData::with_bytes(bytes);
                    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
                        imgs.push(img);
                    }
                }
                DECODED.store(imgs.len(), Ordering::Relaxed);
            }
        });
        show(0);
    }

    /// Show frame `i` as the Dock icon. Main thread.
    fn show(i: usize) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        IMAGES.with(|imgs| {
            let imgs = imgs.borrow();
            if let Some(img) = imgs.get(i % imgs.len().max(1)) {
                let app = NSApplication::sharedApplication(mtm);
                unsafe { app.setApplicationIconImage(Some(img)) };
            }
        });
    }

    /// Install the icon and start the timer. The timer owns the position and only hops to the main
    /// thread when the frame actually changes, so a resting icon costs nothing. Call once from `setup`.
    pub fn start<R: Runtime>(app: &AppHandle<R>) {
        if app.run_on_main_thread(init).is_err() {
            return;
        }
        let handle = app.clone();
        let _ = std::thread::Builder::new().name("dock-icon".into()).spawn(move || {
            let mut pos = 0usize;
            loop {
                std::thread::sleep(FRAME_INTERVAL);
                let Some(next) = next_frame(pos, FRAMES.len(), super::is_busy()) else {
                    continue;
                };
                pos = next;
                if handle.run_on_main_thread(move || show(next)).is_err() {
                    break;
                }
                SHOWN.fetch_add(1, Ordering::Relaxed);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use super::mac::FRAMES;

    #[cfg(target_os = "macos")]
    #[test]
    fn all_frames_are_embedded_pngs() {
        assert_eq!(FRAMES.len(), 54);
        for (i, f) in FRAMES.iter().enumerate() {
            assert!(f.starts_with(b"\x89PNG\r\n\x1a\n"), "frame {i} is not a PNG");
            // IHDR width/height (big-endian u32 at bytes 16..24) must be 256x256.
            let w = u32::from_be_bytes([f[16], f[17], f[18], f[19]]);
            let h = u32::from_be_bytes([f[20], f[21], f[22], f[23]]);
            assert_eq!((w, h), (256, 256), "frame {i}");
        }
    }

    #[test]
    fn spins_while_busy_and_rests_on_frame_zero() {
        // Busy: always advances, wrapping.
        assert_eq!(next_frame(0, 54, true), Some(1));
        assert_eq!(next_frame(53, 54, true), Some(0));
        // Idle at rest: stays put.
        assert_eq!(next_frame(0, 54, false), None);
        // Idle mid-rotation: finishes the turn back to frame 0, then rests.
        let mut pos = 40;
        let mut steps = 0;
        while let Some(n) = next_frame(pos, 54, false) {
            pos = n;
            steps += 1;
        }
        assert_eq!((pos, steps), (0, 14));
        assert_eq!(next_frame(0, 0, true), None);
    }

    #[test]
    fn busy_guards_nest_and_release() {
        assert!(!is_busy() || ACTIVE.load(Ordering::Relaxed) > 0);
        let before = ACTIVE.load(Ordering::Relaxed);
        let a = busy();
        let b = busy();
        assert_eq!(ACTIVE.load(Ordering::Relaxed), before + 2);
        drop(a);
        assert!(is_busy());
        drop(b);
        assert_eq!(ACTIVE.load(Ordering::Relaxed), before);
    }
}
