// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Windows 11 only offers snap layouts when the window under the pointer calls
//! itself a maximise button. The web view covers our custom title bar, so a
//! nearly transparent child window sits exactly on top of the button and says so.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use tauri::{Emitter, WebviewWindow};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static CHILD: AtomicIsize = AtomicIsize::new(0);
static HOVER: AtomicBool = AtomicBool::new(false);
static WINDOW: std::sync::OnceLock<WebviewWindow> = std::sync::OnceLock::new();

fn hover(on: bool) {
    if HOVER.swap(on, Ordering::AcqRel) != on
        && let Some(w) = WINDOW.get()
    {
        let _ = w.emit("max-hover", on);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => return LRESULT(HTMAXBUTTON as isize),
            WM_NCMOUSEMOVE => {
                hover(true);
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
            }
            WM_NCMOUSELEAVE => hover(false),
            // The default handler would start its own button drawing.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => return LRESULT(0),
            WM_NCLBUTTONUP => {
                if let Some(w) = WINDOW.get() {
                    let _ = if w.is_maximized().unwrap_or(false) { w.unmaximize() } else { w.maximize() };
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut p);
                let _ = EndPaint(hwnd, &p);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Call once, on the main thread.
pub fn install(window: &WebviewWindow) -> tauri::Result<()> {
    let parent = window.hwnd()?;
    let _ = WINDOW.set(window.clone());
    // Safe: plain window creation on the thread that owns the parent.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance.into(), lpszClassName: w!("FerryboxSnap"), ..Default::default() };
        RegisterClassW(&class);
        let child = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE,
            w!("FerryboxSnap"),
            w!(""),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        );
        if let Ok(child) = child {
            // 1 of 255: invisible, but still hit by the pointer.
            let _ = SetLayeredWindowAttributes(child, COLORREF(0), 1, LWA_ALPHA);
            CHILD.store(child.0 as isize, Ordering::Release);
        }
    }
    Ok(())
}

/// Where the maximise button is, in physical pixels inside the window.
pub fn set_rect(x: i32, y: i32, w: i32, h: i32) {
    let child = CHILD.load(Ordering::Acquire);
    if child == 0 {
        return;
    }
    let child = HWND(child as *mut _);
    // Safe: the handle belongs to this process and is checked by Windows.
    unsafe {
        let _ = SetWindowPos(child, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
