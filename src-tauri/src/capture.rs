//! 截图选区。先把整个桌面拍下来，再盖上一层压暗的静止画面让人框选，
//! 所以选的时候画面不会动，盖上去的东西也不会被拍进去。
//!
//! 用 Win32 直接画，不走网页窗口：按下快捷键就要出来，几块屏幕缩放不同也要对得准。

use std::{cell::Cell, ffi::c_void, slice};

use image::{Rgb, RgbImage};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, E_FAIL, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
            DeleteObject, DrawTextW, EndPaint, ExcludeClipRect, FillRect, FrameRect, GetDC, GetMonitorInfoW,
            InflateRect, IntersectRect, InvalidateRect, MonitorFromPoint, ReleaseDC, SelectClipRgn, SelectObject,
            SetBkMode, SetTextColor, UnionRect, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, CLEARTYPE_QUALITY,
            CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
            HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY,
            TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                MDT_EFFECTIVE_DPI,
            },
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
                GetSystemMetrics, GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassW,
                SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, IDC_CROSS, MSG,
                SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, WA_INACTIVE,
                WM_ACTIVATE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
};

const CLASS_NAME: PCWSTR = w!("TransDeskCapture");
const HINT: &str = "拖动鼠标框出要识别的文字，按 Esc 或右键取消";
/// 比这还小的框当成手抖，不算选好了。
const MIN_SIDE: i32 = 5;
const FRAME: i32 = 2;
const FRAME_COLOR: COLORREF = COLORREF(0x00A9_C762);

/// 一张画在内存里的画布，像素可以直接读写。
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> windows::core::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // 负数表示第一行在最上面。
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        if width <= 0 || height <= 0 {
            return Err(E_INVALIDARG.into());
        }
        let mut pixels: *mut c_void = std::ptr::null_mut();
        // SAFETY: info 和 pixels 在调用期间有效；建好的画布和位图由 Drop 释放。
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(E_FAIL.into());
            }
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0).inspect_err(|_| {
                let _ = DeleteDC(dc);
            })?;
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self { dc, bitmap, previous, pixels: pixels.cast(), width, height })
        }
    }

    fn pixels(&self) -> &[u32] {
        // SAFETY: CreateDIBSection 给的 32 位位图正好是 width × height 个 u32，和画布一起释放。
        unsafe { slice::from_raw_parts(self.pixels, self.width as usize * self.height as usize) }
    }

    fn pixels_mut(&mut self) -> &mut [u32] {
        // SAFETY: 同上，&mut self 保证没有别的引用。
        unsafe { slice::from_raw_parts_mut(self.pixels, self.width as usize * self.height as usize) }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: 三个句柄都是 new 里建的，只在这里释放一次。
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 选区窗口的状态。窗口过程可能重入，所以只用共享引用加 Cell。
struct Overlay {
    shot: Canvas,
    dimmed: Canvas,
    anchor: Cell<Option<POINT>>,
    selection: Cell<RECT>,
    active: Cell<bool>,
    done: Cell<bool>,
    closing: Cell<bool>,
}

/// 让人在屏幕上框一块。取消时是 None。会一直等到选完，不要在主线程上调用。
pub fn pick() -> Result<Option<RgbImage>, String> {
    pick_region().map_err(|error| format!("截不了屏：{}", error.message()))
}

fn pick_region() -> windows::core::Result<Option<RgbImage>> {
    // SAFETY: 窗口在这个线程上建、在这个线程上收消息。overlay 活到消息循环结束，
    // 那时窗口已经销毁，不会再有人用存进窗口里的指针。
    unsafe {
        // 坐标一律用真实像素，不受各屏幕缩放的影响。
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (left, top) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (width, height) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));

        let shot = Canvas::new(width, height)?;
        let screen = GetDC(None);
        let copied = BitBlt(shot.dc, 0, 0, width, height, Some(screen), left, top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        copied?;

        let mut dimmed = Canvas::new(width, height)?;
        for (dark, bright) in dimmed.pixels_mut().iter_mut().zip(shot.pixels()) {
            *dark = (bright >> 1) & 0x007F_7F7F;
        }
        draw_hint(&dimmed, left, top);

        let overlay = Overlay {
            shot,
            dimmed,
            anchor: Cell::new(None),
            selection: Cell::new(RECT::default()),
            active: Cell::new(false),
            done: Cell::new(false),
            closing: Cell::new(false),
        };
        let instance = GetModuleHandleW(None)?;
        // 第二次截图时已经登记过，返回失败不要紧。
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("TransDesk 截图识字"),
            WS_POPUP,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetWindowLongPtrW(window, GWLP_USERDATA, &raw const overlay as isize);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));

        let mut message = MSG::default();
        // 出错时返回 -1，也要停下。
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        Ok(overlay.done.get().then(|| crop(&overlay.shot, overlay.selection.get())))
    }
}

fn crop(shot: &Canvas, area: RECT) -> RgbImage {
    let pixels = shot.pixels();
    RgbImage::from_fn((area.right - area.left) as u32, (area.bottom - area.top) as u32, |x, y| {
        let row = (area.top as usize + y as usize) * shot.width as usize;
        let [blue, green, red, _] = pixels[row + area.left as usize + x as usize].to_le_bytes();
        Rgb([red, green, blue])
    })
}

/// 在鼠标所在的那块屏幕上方写一句怎么用。
unsafe fn draw_hint(canvas: &Canvas, left: i32, top: i32) {
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dpi, mut dpi_y) = (96, 96);
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return;
    }
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    let scaled = |value: i32| value * dpi as i32 / 96;

    let font = CreateFontW(
        -scaled(16), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI"),
    );
    let previous = SelectObject(canvas.dc, font.into());
    let mut text: Vec<u16> = HINT.encode_utf16().collect();
    let mut size = RECT::default();
    DrawTextW(canvas.dc, &mut text, &mut size, DT_CALCRECT | DT_SINGLELINE);
    let (width, height) = (size.right + scaled(32), size.bottom + scaled(16));
    let x = (info.rcMonitor.left + info.rcMonitor.right - width) / 2 - left;
    let y = info.rcMonitor.top - top + scaled(24);
    let mut area = RECT { left: x, top: y, right: x + width, bottom: y + height };
    let background = CreateSolidBrush(COLORREF(0x0030_2A26));
    FillRect(canvas.dc, &area, background);
    let _ = DeleteObject(background.into());
    SetBkMode(canvas.dc, TRANSPARENT);
    SetTextColor(canvas.dc, COLORREF(0x00FF_FFFF));
    DrawTextW(canvas.dc, &mut text, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    SelectObject(canvas.dc, previous);
    let _ = DeleteObject(font.into());
}

fn between(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let overlay = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Overlay;
    // SAFETY: 指针要么还没存（空），要么指向 pick_region 里还活着的 overlay。
    let Some(overlay) = overlay.as_ref() else {
        return DefWindowProcW(window, message, wparam, lparam);
    };
    // 鼠标拖出屏幕时坐标会越界，也可能是负数。
    let point = || POINT {
        x: i32::from(lparam.0 as i16).clamp(0, overlay.shot.width),
        y: i32::from((lparam.0 >> 16) as i16).clamp(0, overlay.shot.height),
    };
    match message {
        WM_LBUTTONDOWN => {
            SetCapture(window);
            overlay.anchor.set(Some(point()));
            resize(window, overlay, point());
        }
        WM_MOUSEMOVE => resize(window, overlay, point()),
        WM_LBUTTONUP => {
            resize(window, overlay, point());
            overlay.anchor.set(None);
            let _ = ReleaseCapture();
            let area = overlay.selection.get();
            if area.right - area.left >= MIN_SIDE && area.bottom - area.top >= MIN_SIDE {
                overlay.done.set(true);
                close(window, overlay);
            } else {
                select(window, overlay, RECT::default());
            }
        }
        // 等松开才关，不然下面的窗口会收到右键松开，弹出它自己的菜单。
        WM_RBUTTONUP | WM_DISPLAYCHANGE => close(window, overlay),
        WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => close(window, overlay),
        // 切到别的窗口去了，就当不截了。
        WM_ACTIVATE => {
            if wparam.0 as u32 & 0xFFFF != WA_INACTIVE {
                overlay.active.set(true);
            } else if overlay.active.get() {
                close(window, overlay);
            }
        }
        WM_PAINT => paint(window, overlay),
        WM_ERASEBKGND => return LRESULT(1),
        // 窗口横跨几块缩放不同的屏幕，不跟着其中一块改大小。
        WM_DPICHANGED => {}
        WM_DESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    LRESULT(0)
}

/// 销毁窗口的过程里还会收到 WM_ACTIVATE，别销毁第二次。
unsafe fn close(window: HWND, overlay: &Overlay) {
    if !overlay.closing.replace(true) {
        let _ = DestroyWindow(window);
    }
}

unsafe fn resize(window: HWND, overlay: &Overlay, cursor: POINT) {
    if let Some(anchor) = overlay.anchor.get() {
        select(window, overlay, between(anchor, cursor));
    }
}

unsafe fn select(window: HWND, overlay: &Overlay, next: RECT) {
    let previous = overlay.selection.replace(next);
    // 只重画变过的那一块。
    let mut dirty = RECT::default();
    let _ = UnionRect(&mut dirty, &previous, &next);
    let _ = InflateRect(&mut dirty, FRAME, FRAME);
    let _ = InvalidateRect(Some(window), Some(&dirty), false);
}

unsafe fn paint(window: HWND, overlay: &Overlay) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(window, &mut paint);
    let copy = |source: &Canvas, area: RECT| {
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let _ = BitBlt(dc, area.left, area.top, width, height, Some(source.dc), area.left, area.top, SRCCOPY);
    };
    let selection = overlay.selection.get();
    // 每个像素只画一次，拖动时不闪。
    ExcludeClipRect(dc, selection.left, selection.top, selection.right, selection.bottom);
    copy(&overlay.dimmed, paint.rcPaint);
    SelectClipRgn(dc, None);
    let mut bright = RECT::default();
    if IntersectRect(&mut bright, &selection, &paint.rcPaint).as_bool() {
        copy(&overlay.shot, bright);
    }
    if selection.right > selection.left && selection.bottom > selection.top {
        let brush = CreateSolidBrush(FRAME_COLOR);
        let mut frame = selection;
        for _ in 0..FRAME {
            let _ = InflateRect(&mut frame, 1, 1);
            FrameRect(dc, &frame, brush);
        }
        let _ = DeleteObject(brush.into());
    }
    let _ = EndPaint(window, &paint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cropped_area_keeps_its_place_and_colours() {
        let mut shot = Canvas::new(8, 6).unwrap();
        // 位图里是 0x00RRGGBB。每个像素的红和绿记着自己的坐标。
        for (index, pixel) in shot.pixels_mut().iter_mut().enumerate() {
            *pixel = ((index as u32 % 8) << 16) | ((index as u32 / 8) << 8) | 0x77;
        }
        // 从右下往左上拖也一样。
        let area = between(POINT { x: 7, y: 5 }, POINT { x: 2, y: 1 });
        let image = crop(&shot, area);
        assert_eq!(image.dimensions(), (5, 4));
        assert_eq!(image.get_pixel(0, 0).0, [2, 1, 0x77]);
        assert_eq!(image.get_pixel(4, 3).0, [6, 4, 0x77]);
    }
}
