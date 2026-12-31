//! A bare Windows window inside the app's own, for mpv to show the video in.
//! It is disabled, so the mouse and the keyboard stay with the app, which draws on top of it.

use std::ptr::null;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::SS_BLACKRECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, HWND_TOP, MSG, PM_REMOVE, PeekMessageW, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, TranslateMessage, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_DISABLED,
};
use windows_sys::w;

/// Only for the thread of the app's window.
pub struct Screen {
    window: HWND,
    /// Left, top, width and height in pixels, or hidden.
    place: Option<[i32; 4]>,
}

impl Screen {
    /// `parent` is the app's window, which must still be there.
    pub fn new(parent: isize) -> Option<Self> {
        let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_DISABLED | SS_BLACKRECT;
        // SAFETY: a plain window of a class that Windows has itself.
        let window = unsafe {
            CreateWindowExW(0, w!("STATIC"), null(), style, 0, 0, 16, 9, parent as HWND, std::ptr::null_mut(), std::ptr::null_mut(), null())
        };
        (!window.is_null()).then_some(Self { window, place: None })
    }

    /// For mpv's `--wid`.
    pub fn id(&self) -> i64 {
        self.window as i64
    }

    pub fn put(&mut self, place: Option<[i32; 4]>) {
        if self.place == place {
            return;
        }
        self.place = place;
        // SAFETY: the window belongs to this thread and lives as long as `self`, or its parent is gone and this only fails.
        unsafe {
            match place {
                Some([x, y, w, h]) => SetWindowPos(self.window, HWND_TOP, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW),
                None => SetWindowPos(self.window, HWND_TOP, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW),
            };
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: as in `put`.
        unsafe { DestroyWindow(self.window) };
    }
}

/// Waits without freezing the windows of this thread, which mpv needs to close its own.
pub fn wait(limit: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() && start.elapsed() < limit {
        // SAFETY: an ordinary message loop.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
