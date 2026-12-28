//! 桌面上的那些事：托盘、全局快捷键、呼出时带入剪贴板、截图识字、两种窗口版式。

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};

use serde::Serialize;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalSize, Manager, WebviewWindow, WindowEvent,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};

use crate::{
    capture,
    settings::{Layout, Settings},
    AppState,
};

pub const MAIN_WINDOW: &str = "main";
const SUMMON_EVENT: &str = "transdesk-summon";
const CAPTURE_EVENT: &str = "transdesk-capture";
const TRAY_ID: &str = "transdesk-tray";
const SHOW_MENU_ID: &str = "transdesk-show";
const CAPTURE_MENU_ID: &str = "transdesk-capture";
const QUIT_MENU_ID: &str = "transdesk-quit";

/// 全局快捷键能做的事。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Summon,
    Capture,
}

/// 截图识字是从哪里点的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureFrom {
    Hotkey,
    Tray,
    Window,
}

#[derive(Default)]
struct Binding {
    /// 现在注册着的全局快捷键。
    shortcut: Mutex<Option<Shortcut>>,
    // 快捷键的回调跑在主线程上，而注册快捷键要等主线程，
    // 所以回调里只读下面这些原子量，不碰上面那把锁。
    active_id: AtomicU32,
    pressed: AtomicBool,
}

pub struct DesktopState {
    summon: Binding,
    capture: Binding,
    /// 正在框选屏幕。同一时间只能有一次。
    capturing: AtomicBool,
    paste_on_summon: AtomicBool,
    tray_ready: AtomicBool,
    quitting: AtomicBool,
}

impl DesktopState {
    fn binding(&self, action: Action) -> &Binding {
        match action {
            Action::Summon => &self.summon,
            Action::Capture => &self.capture,
        }
    }
}

#[derive(Clone, Serialize)]
struct Summon {
    /// 呼出时带进来的剪贴板文字；没有就是 null。
    text: Option<String>,
}

#[derive(Clone, Serialize)]
struct Captured {
    /// 没截成的原因；截好了就是 null，图片等界面来取。
    problem: Option<String>,
}

pub fn parse_hotkey(value: &str) -> Result<Shortcut, String> {
    let shortcut = value
        .trim()
        .parse::<Shortcut>()
        .map_err(|error| format!("快捷键 {value} 的写法不对：{error}"))?;
    let modifier_only = matches!(
        shortcut.key,
        Code::AltLeft
            | Code::AltRight
            | Code::ControlLeft
            | Code::ControlRight
            | Code::ShiftLeft
            | Code::ShiftRight
            | Code::MetaLeft
            | Code::MetaRight
    );
    if modifier_only {
        return Err(format!("快捷键 {value} 里要有一个不是修饰键的键。"));
    }
    Ok(shortcut)
}

/// 照设置注册两个全局快捷键。返回没注册上的原因，都好了就是空的。
pub fn apply_hotkeys(app: &AppHandle, settings: &Settings) -> Vec<String> {
    [(Action::Summon, &settings.hotkey), (Action::Capture, &settings.ocr_hotkey)]
        .into_iter()
        .filter_map(|(action, value)| apply_hotkey(app, action, value).err())
        .collect()
}

/// 换成新的全局快捷键。新的注册不了时，原来那个继续有效。
fn apply_hotkey(app: &AppHandle, action: Action, value: &str) -> Result<(), String> {
    let state = app.state::<DesktopState>();
    let next = parse_hotkey(value)?;
    let own = state.binding(action);
    let unavailable = |_| "快捷键状态不可用，重启 TransDesk 再试。".to_owned();
    let mut binding = own.shortcut.lock().map_err(unavailable)?;
    if *binding == Some(next) {
        return Ok(());
    }
    let other = if action == Action::Summon { Action::Capture } else { Action::Summon };
    if state.binding(other).active_id.load(Ordering::Acquire) == next.id() {
        return Err(format!("快捷键 {value} 已经用在另一个功能上了，换一个组合。"));
    }
    // 插件给的出错信息是一串内部结构，对作者没有用，不往界面上放。
    app.global_shortcut().register(next).map_err(|_| {
        format!("快捷键 {value} 注册不了，多半被别的程序占着。换一个组合；或者等那个程序放开以后，在设置里把它重按一遍。")
    })?;
    if let Some(previous) = binding.take() {
        let _ = app.global_shortcut().unregister(previous);
    }
    *binding = Some(next);
    own.active_id.store(next.id(), Ordering::Release);
    Ok(())
}

pub fn set_paste_on_summon(app: &AppHandle, enabled: bool) {
    app.state::<DesktopState>()
        .paste_on_summon
        .store(enabled, Ordering::Release);
}

/// 把窗口叫到前面。from_hotkey 时按设置带入剪贴板里的文字。
pub fn summon(app: &AppHandle, from_hotkey: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MAIN_WINDOW) else {
            return;
        };
        let state = handle.state::<DesktopState>();
        let text = if from_hotkey && state.paste_on_summon.load(Ordering::Acquire) {
            // 剪贴板里不是文字时读不出来，当作没有。
            handle
                .clipboard()
                .read_text()
                .ok()
                .filter(|text| !text.trim().is_empty())
        } else {
            None
        };
        reveal(&window);
        let _ = window.emit(SUMMON_EVENT, Summon { text });
    });
}

/// 窗口和里面的内容一直留着，这里只是把它显示出来。
fn reveal(window: &WebviewWindow) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// 截图识字：让人在屏幕上框一块，截好的图留在后端，再通知界面来识别。
/// 从主窗口里点的，先把主窗口收起来，免得挡住要截的内容。
pub fn capture(app: &AppHandle, from: CaptureFrom) {
    let state = app.state::<DesktopState>();
    if state.capturing.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        let window = app.get_webview_window(MAIN_WINDOW);
        let from_window = from == CaptureFrom::Window;
        if let (true, Some(window)) = (from_window, &window) {
            let _ = window.hide();
        }
        if from != CaptureFrom::Hotkey {
            // 等窗口或托盘菜单淡出的动画放完，不然残影会拍进去。
            thread::sleep(Duration::from_millis(250));
        }
        let picked = capture::pick();
        app.state::<DesktopState>().capturing.store(false, Ordering::Release);

        let problem = match picked {
            Ok(Some(image)) => {
                let state = app.state::<AppState>();
                state.set_picture(state.next_picture(), Some(image));
                None
            }
            Ok(None) => {
                if let (true, Some(window)) = (from_window, &window) {
                    reveal(window);
                }
                return;
            }
            Err(problem) => Some(problem),
        };
        if let Some(window) = &window {
            reveal(window);
            let _ = window.emit(CAPTURE_EVENT, Captured { problem });
        }
    });
}

/// 快捷键：窗口在前面就收回托盘，否则呼出。
fn toggle(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MAIN_WINDOW) else {
            return;
        };
        let state = handle.state::<DesktopState>();
        let in_front = window.is_visible().unwrap_or(false)
            && window.is_focused().unwrap_or(false)
            && !window.is_minimized().unwrap_or(false);
        if in_front && state.tray_ready.load(Ordering::Acquire) {
            let _ = window.hide();
        } else {
            summon(&handle, true);
        }
    });
}

pub fn hide(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    // 没有托盘就没有地方把窗口找回来，只最小化。
    if app.state::<DesktopState>().tray_ready.load(Ordering::Acquire) {
        let _ = window.hide();
    } else {
        let _ = window.minimize();
    }
}

pub fn quit(app: &AppHandle) {
    app.state::<DesktopState>()
        .quitting
        .store(true, Ordering::Release);
    app.exit(0);
}

fn layout_size(layout: Layout) -> LogicalSize<f64> {
    match layout {
        Layout::Wide => LogicalSize::new(980.0, 640.0),
        Layout::Compact => LogicalSize::new(460.0, 720.0),
    }
}

/// 两种版式就是两种窗口大小：宽的时候界面排成左右两栏，窄的时候上下叠放。
pub fn apply_layout(window: &WebviewWindow, layout: Layout) -> tauri::Result<()> {
    if window.is_maximized().unwrap_or(false) {
        window.unmaximize()?;
    }
    window.set_size(layout_size(layout))
}

fn create_tray(app: &AppHandle, name: &str) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, SHOW_MENU_ID, format!("显示 {name}"), true, None::<&str>)?;
    let capture_item = MenuItem::with_id(app, CAPTURE_MENU_ID, "截图识字", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, QUIT_MENU_ID, format!("退出 {name}"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &capture_item, &quit_item])?;
    let icon = app
        .default_window_icon()
        .ok_or_else(|| tauri::Error::AssetNotFound("托盘图标".into()))?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon.clone())
        .tooltip(name)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            SHOW_MENU_ID => summon(app, false),
            CAPTURE_MENU_ID => capture(app, CaptureFrom::Tray),
            QUIT_MENU_ID => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                summon(tray.app_handle(), false);
            }
        })
        .build(app)?;
    Ok(())
}

/// 启动时调用一次。返回要让作者看到的问题（托盘建不了、快捷键注册不了），没有就是空的。
pub fn initialize(app: &AppHandle, settings: &Settings) -> Vec<String> {
    let mut problems = Vec::new();
    let name = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "TransDesk".into());

    let shortcuts = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            let Some(state) = app.try_state::<DesktopState>() else {
                return;
            };
            let pressed_action = [Action::Summon, Action::Capture]
                .into_iter()
                .find(|action| state.binding(*action).active_id.load(Ordering::Acquire) == shortcut.id());
            let Some(action) = pressed_action else {
                return;
            };
            let pressed = &state.binding(action).pressed;
            match event.state() {
                ShortcutState::Released => pressed.store(false, Ordering::Release),
                ShortcutState::Pressed => {
                    // 按住不放会连续触发，只认第一下。
                    if !pressed.swap(true, Ordering::AcqRel) {
                        match action {
                            Action::Summon => toggle(app),
                            Action::Capture => capture(app, CaptureFrom::Hotkey),
                        }
                    }
                }
            }
        })
        .build();
    let shortcuts_ready = match app.plugin(shortcuts) {
        Ok(()) => true,
        Err(error) => {
            problems.push(format!("全局快捷键用不了：{error}"));
            false
        }
    };

    let tray_ready = match create_tray(app, &name) {
        Ok(()) => true,
        Err(error) => {
            problems.push(format!("托盘图标建不了，关窗口会直接最小化：{error}"));
            false
        }
    };

    app.manage(DesktopState {
        summon: Binding::default(),
        capture: Binding::default(),
        capturing: AtomicBool::new(false),
        paste_on_summon: AtomicBool::new(settings.paste_on_summon),
        tray_ready: AtomicBool::new(tray_ready),
        quitting: AtomicBool::new(false),
    });

    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let handle = app.clone();
        window.on_window_event(move |event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = handle.state::<DesktopState>();
                // 关窗口是收到托盘；真正退出走托盘菜单。
                if !state.quitting.load(Ordering::Acquire) {
                    api.prevent_close();
                    hide(&handle);
                }
            }
        });
        if settings.layout != Layout::Wide {
            let _ = apply_layout(&window, settings.layout);
            let _ = window.center();
        }
        let _ = window.show();
        let _ = window.set_focus();
    }

    if shortcuts_ready {
        problems.extend(apply_hotkeys(app, settings));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_hotkey_and_what_the_settings_panel_writes_both_parse() {
        for value in ["Ctrl+Alt+X", "Ctrl+Shift+1", "Alt+F2", "Ctrl+Alt+Space"] {
            assert!(parse_hotkey(value).is_ok(), "{value} 应该能用");
        }
        assert_eq!(parse_hotkey("Ctrl+Alt+X"), parse_hotkey("control+alt+x"));
    }

    #[test]
    fn nonsense_and_modifier_only_hotkeys_are_rejected() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("Ctrl+Alt").is_err());
        assert!(parse_hotkey("Ctrl+Alt+NoSuchKey").is_err());
    }

    #[test]
    fn the_two_layouts_fall_on_either_side_of_the_two_column_threshold() {
        // 界面在窗口宽度到 760 时排成左右两栏（src/styles.css 里的容器查询）。
        assert!(layout_size(Layout::Wide).width >= 760.0);
        assert!(layout_size(Layout::Compact).width < 760.0);
    }
}
