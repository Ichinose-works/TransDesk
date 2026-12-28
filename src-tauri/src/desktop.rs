//! 桌面上的那些事：托盘、全局快捷键、呼出时带入剪贴板、两种窗口版式。

use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Mutex,
};

use serde::Serialize;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalSize, Manager, WebviewWindow, WindowEvent,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};

use crate::settings::{Layout, Settings};

pub const MAIN_WINDOW: &str = "main";
const SUMMON_EVENT: &str = "transdesk-summon";
const TRAY_ID: &str = "transdesk-tray";
const SHOW_MENU_ID: &str = "transdesk-show";
const QUIT_MENU_ID: &str = "transdesk-quit";

pub struct DesktopState {
    /// 现在注册着的全局快捷键。
    binding: Mutex<Option<Shortcut>>,
    // 快捷键的回调跑在主线程上，而注册快捷键要等主线程，
    // 所以回调里只读下面这些原子量，不碰上面那把锁。
    active_id: AtomicU32,
    pressed: AtomicBool,
    paste_on_summon: AtomicBool,
    tray_ready: AtomicBool,
    quitting: AtomicBool,
}

#[derive(Clone, Serialize)]
struct Summon {
    /// 呼出时带进来的剪贴板文字；没有就是 null。
    text: Option<String>,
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

/// 换成新的全局快捷键。新的注册不了时，原来那个继续有效。
pub fn apply_hotkey(app: &AppHandle, value: &str) -> Result<(), String> {
    let state = app.state::<DesktopState>();
    let next = parse_hotkey(value)?;
    let mut binding = state
        .binding
        .lock()
        .map_err(|_| "快捷键状态不可用，重启 TransDesk 再试。".to_owned())?;
    if *binding == Some(next) {
        return Ok(());
    }
    // 插件给的出错信息是一串内部结构，对作者没有用，不往界面上放。
    app.global_shortcut().register(next).map_err(|_| {
        format!("快捷键 {value} 注册不了，多半被别的程序占着。换一个组合；或者等那个程序放开以后，在设置里把它重按一遍。")
    })?;
    if let Some(previous) = binding.take() {
        let _ = app.global_shortcut().unregister(previous);
    }
    *binding = Some(next);
    state.active_id.store(next.id(), Ordering::Release);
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
        // 窗口和里面的内容一直留着，这里只是把它显示出来。
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit(SUMMON_EVENT, Summon { text });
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
    let quit_item = MenuItem::with_id(app, QUIT_MENU_ID, format!("退出 {name}"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit_item])?;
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
            match event.state() {
                ShortcutState::Released => state.pressed.store(false, Ordering::Release),
                ShortcutState::Pressed => {
                    // 按住不放会连续触发，只认第一下。
                    if state.active_id.load(Ordering::Acquire) == shortcut.id()
                        && !state.pressed.swap(true, Ordering::AcqRel)
                    {
                        toggle(app);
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
        binding: Mutex::new(None),
        active_id: AtomicU32::new(0),
        pressed: AtomicBool::new(false),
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
        if let Err(problem) = apply_hotkey(app, &settings.hotkey) {
            problems.push(problem);
        }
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
