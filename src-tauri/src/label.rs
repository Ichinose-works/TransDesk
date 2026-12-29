//! 直接画在屏幕上的一行字：截图时的用法说明，和右下角的提示。

use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, POINT, RECT},
        Graphics::Gdi::{
            CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, GetMonitorInfoW, MonitorFromPoint,
            SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
            DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, MONITORINFO,
            MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::GetCursorPos,
        },
    },
};

const BACKGROUND: COLORREF = COLORREF(0x0030_2A26);
const INK: COLORREF = COLORREF(0x00FF_FFFF);

/// 鼠标所在的那块屏幕。
#[derive(Debug, Clone, Copy)]
pub struct Screen {
    /// 整块屏幕。
    pub whole: RECT,
    /// 去掉任务栏以后的部分。
    pub work: RECT,
    dpi: i32,
}

impl Screen {
    /// 调用的线程要先声明按真实像素算坐标。
    pub fn under_cursor() -> Option<Self> {
        let mut cursor = POINT::default();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut dpi, mut dpi_y) = (96, 96);
        // SAFETY: 传进去的都是本地变量，调用期间有效。
        unsafe {
            let _ = GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        }
        Some(Self { whole: info.rcMonitor, work: info.rcWork, dpi: dpi as i32 })
    }

    pub fn scaled(&self, value: i32) -> i32 {
        value * self.dpi / 96
    }

    fn with_font<T>(&self, dc: HDC, draw: impl FnOnce() -> T) -> T {
        // SAFETY: 字体在这里建、换回原来的以后在这里删。dc 由调用方保证有效。
        unsafe {
            let font: HFONT = CreateFontW(
                -self.scaled(16), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI"),
            );
            let previous = SelectObject(dc, font.into());
            let result = draw();
            SelectObject(dc, previous);
            let _ = DeleteObject(font.into());
            result
        }
    }

    /// 写这句话要多宽多高，四周的空也算上。
    pub fn measure(&self, dc: HDC, text: &str) -> (i32, i32) {
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let mut size = RECT::default();
        self.with_font(dc, || unsafe {
            DrawTextW(dc, &mut text, &mut size, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        });
        (size.right + self.scaled(32), size.bottom + self.scaled(16))
    }

    pub fn write(&self, dc: HDC, mut area: RECT, text: &str) {
        let mut text: Vec<u16> = text.encode_utf16().collect();
        self.with_font(dc, || unsafe {
            let background = CreateSolidBrush(BACKGROUND);
            FillRect(dc, &area, background);
            let _ = DeleteObject(background.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, INK);
            DrawTextW(dc, &mut text, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        });
    }
}
