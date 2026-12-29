//! 屏幕右下角的一句提示，过一会儿自己消失。不抢焦点，手上的事不会被打断。

use std::{
    sync::atomic::{AtomicIsize, Ordering},
    thread,
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{BeginPaint, EndPaint, GetDC, ReleaseDC, PAINTSTRUCT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
                GetWindowLongPtrW, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW,
                ShowWindow, GWLP_USERDATA, MSG, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_PAINT,
                WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use crate::label::Screen;

const CLASS_NAME: PCWSTR = w!("TransDeskToast");
const VISIBLE_MS: u32 = 2500;

/// 正显示着的那句，新的来了先关掉它。
static CURRENT: AtomicIsize = AtomicIsize::new(0);

struct Toast {
    screen: Screen,
    text: String,
}

pub fn show(text: impl Into<String>) {
    let text = text.into();
    thread::spawn(move || {
        // 提示出不来不影响已经做完的事。
        let _ = run(text);
    });
}

fn run(text: String) -> windows::core::Result<()> {
    // SAFETY: 窗口在这个线程上建、在这个线程上收消息。toast 活到消息循环结束，那时窗口已经销毁。
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Some(screen) = Screen::under_cursor() else { return Ok(()) };
        let dc = GetDC(None);
        let (width, height) = screen.measure(dc, &text);
        ReleaseDC(None, dc);
        let margin = screen.scaled(16);
        let toast = Toast { screen, text };

        let instance = GetModuleHandleW(None)?;
        // 第二次显示时已经登记过，返回失败不要紧。
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!("TransDesk 提示"),
            WS_POPUP,
            screen.work.right - width - margin,
            screen.work.bottom - height - margin,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetWindowLongPtrW(window, GWLP_USERDATA, &raw const toast as isize);
        let previous = CURRENT.swap(window.0 as isize, Ordering::AcqRel);
        if previous != 0 {
            let _ = PostMessageW(Some(HWND(previous as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        SetTimer(Some(window), 1, VISIBLE_MS, None);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut paint);
            // SAFETY: 指针要么还没存（空），要么指向 run 里还活着的 toast。
            if let Some(toast) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Toast).as_ref() {
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                toast.screen.write(dc, area, &toast.text);
            }
            let _ = EndPaint(window, &paint);
        }
        WM_TIMER | WM_LBUTTONUP | WM_CLOSE => {
            let _ = DestroyWindow(window);
        }
        WM_DESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            let _ = CURRENT.compare_exchange(window.0 as isize, 0, Ordering::AcqRel, Ordering::Relaxed);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    LRESULT(0)
}
