//! Connects the input method to the window of the game only while a text is edited. Otherwise
//! it would compose text from the keys of the play.
//!
//! SDL only does this for the first window that took text, which is the one of the launcher, so
//! on Windows the window of the game is connected here.

use sdl2::VideoSubsystem;
use sdl2::rect::Rect;
use sdl2::video::Window;

/// Lets the input method show its candidates, which SDL leaves to the program otherwise.
/// SDL reads this when text input starts for the first time.
pub fn show_candidates() {
    sdl2::hint::set("SDL_IME_SHOW_UI", "1");
}

pub struct Ime {
    video: VideoSubsystem,
    /// Where the caret was last. Input methods react to every message.
    caret: Option<Rect>,
    #[cfg(windows)]
    window: Option<windows::Context>,
}

impl Ime {
    /// Disconnects the input method from the window.
    pub fn new(video: &VideoSubsystem, window: &Window) -> Self {
        #[cfg(not(windows))]
        let _ = window;
        let mut ime = Self {
            video: video.clone(),
            caret: None,
            #[cfg(windows)]
            window: windows::Context::of(video, window),
        };
        ime.stop();
        ime
    }

    pub fn start(&self) {
        // SDL gives up on input methods if the window has none when it starts.
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.connect(true);
        }
        self.video.text_input().start();
    }

    pub fn stop(&mut self) {
        self.caret = None;
        self.cancel();
        self.video.text_input().stop();
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.connect(false);
        }
    }

    /// Drops the text that is being composed.
    pub fn cancel(&self) {
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.cancel();
        }
    }

    /// Shows the candidates next to the caret, whose place is in the units of the window.
    pub fn place(&mut self, caret: Rect) {
        if self.caret.replace(caret) == Some(caret) {
            return;
        }
        self.video.text_input().set_rect(caret);
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.place(caret);
        }
    }
}

#[cfg(windows)]
mod windows {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use sdl2::VideoSubsystem;
    use sdl2::rect::Rect;
    use sdl2::video::Window;
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::UI::Input::Ime::{
        CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, HIMC, IACE_DEFAULT,
        ImmAssociateContextEx, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
        ImmSetCandidateWindow, ImmSetCompositionWindow, NI_CLOSECANDIDATE, NI_COMPOSITIONSTR,
    };

    /// The window lives as long as the host that owns this, on the same thread.
    pub struct Context(HWND);

    impl Context {
        pub fn of(video: &VideoSubsystem, window: &Window) -> Option<Self> {
            // Other drivers have no such window.
            if video.current_video_driver() != "windows" {
                return None;
            }
            match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get() as HWND)),
                _ => None,
            }
        }

        pub fn connect(&self, connects: bool) {
            let flags = if connects { IACE_DEFAULT } else { 0 };
            // SAFETY: the window is open.
            let is_done = unsafe { ImmAssociateContextEx(self.0, std::ptr::null_mut(), flags) };
            if is_done == 0 {
                log::warn!("The input method could not be connected or disconnected");
            }
        }

        /// Does nothing while the window has no input method.
        fn with(&self, action: impl FnOnce(HIMC)) {
            // SAFETY: the window is open, and the context is released after its use.
            unsafe {
                let context = ImmGetContext(self.0);
                if !context.is_null() {
                    action(context);
                    ImmReleaseContext(self.0, context);
                }
            }
        }

        pub fn cancel(&self) {
            self.with(|context| unsafe {
                ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                ImmNotifyIME(context, NI_CLOSECANDIDATE, 0, 0);
            });
        }

        pub fn place(&self, caret: Rect) {
            let corner = POINT {
                x: caret.x(),
                y: caret.y(),
            };
            let area = RECT {
                left: caret.x(),
                top: caret.y(),
                right: caret.right(),
                bottom: caret.bottom(),
            };
            let composition = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: corner,
                rcArea: area,
            };
            let candidates = CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_EXCLUDE,
                ptCurrentPos: corner,
                rcArea: area,
            };
            // SAFETY: both forms outlive the calls.
            self.with(|context| unsafe {
                ImmSetCompositionWindow(context, &composition);
                ImmSetCandidateWindow(context, &candidates);
            });
        }
    }
}
