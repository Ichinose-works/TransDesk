//! 屏幕右下角的一句提示，过一会儿自己消失。不抢焦点，手上的事不会被打断。

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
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

static LAST_TICKET: AtomicU64 = AtomicU64::new(0);

/// 正显示着的那句，新的来了先关掉它。每句在自己的线程上显示，先说的可能后到，
/// 所以按说的先后编号，晚到的旧话不能顶掉新话。
static CURRENT: Mutex<Shown> = Mutex::new(Shown { ticket: 0, window: 0 });

struct Shown {
    ticket: u64,
    window: isize,
}

struct Toast {
    screen: Screen,
    text: String,
}

pub fn show(text: impl Into<String>) {
    let text = text.into();
    let ticket = LAST_TICKET.fetch_add(1, Ordering::AcqRel) + 1;
    thread::spawn(move || {
        // 提示出不来不影响已经做完的事。
        let _ = run(ticket, text);
    });
}

/// 轮到这一句了就登记上，返回要关掉的旧窗口。已经有更新的一句就是 None。
fn take_turn(shown: &mut Shown, ticket: u64, window: isize) -> Option<isize> {
    if shown.ticket > ticket {
        return None;
    }
    shown.ticket = ticket;
    Some(std::mem::replace(&mut shown.window, window))
}

fn run(ticket: u64, text: String) -> windows::core::Result<()> {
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
        // 锁用完就放：销毁窗口时窗口过程也要拿它。
        let turn = CURRENT.lock().ok().and_then(|mut shown| take_turn(&mut shown, ticket, window.0 as isize));
        match turn {
            None => {
                let _ = DestroyWindow(window);
                return Ok(());
            }
            Some(0) => {}
            Some(previous) => {
                let _ = PostMessageW(Some(HWND(previous as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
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
            if let Ok(mut shown) = CURRENT.lock() {
                if shown.window == window.0 as isize {
                    shown.window = 0;
                }
            }
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_message_that_arrives_late_gives_way() {
        let mut shown = Shown { ticket: 0, window: 0 };
        assert_eq!(take_turn(&mut shown, 2, 20), Some(0));
        assert_eq!(take_turn(&mut shown, 1, 10), None);
        assert_eq!(take_turn(&mut shown, 3, 30), Some(20));
        assert_eq!(shown.window, 30);
    }
}
