//! 界面能调用的全部命令。

use serde::Serialize;
use serde_json::Value;
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::{
    desktop,
    error::AppError,
    parse::{self, Entry, SpanExplanation},
    prompts,
    providers::{self, decisions, ModelInfo},
    secrets,
    settings::{self, Layout, Profile, Settings},
    AppState,
};

fn message(error: AppError) -> String {
    error.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    settings: Value,
    /// 还没有设置文件，界面要填上默认的服务列表。
    first_run: bool,
    /// 启动时要让作者看到的问题。
    notice: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    notice: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum StreamEvent {
    Delta { text: String },
}

#[derive(Serialize)]
pub struct TranslateDone {
    text: String,
    truncated: bool,
}

#[derive(Serialize)]
pub struct ModelListing {
    scope: String,
    models: Vec<ModelInfo>,
}

#[tauri::command]
pub async fn load_settings(state: State<'_, AppState>) -> Result<Bootstrap, String> {
    let settings = state.settings()?;
    let startup = state.startup.lock().map_err(|_| "启动状态不可用")?;
    Ok(Bootstrap {
        first_run: startup.first_run && settings.profiles.is_empty(),
        notice: startup.notice.clone(),
        settings: settings::view(&settings, &state.service),
    })
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<SaveResult, String> {
    let next = settings::sanitize(settings);
    let previous = state.settings()?;
    settings::save(&state.config_dir, &next).map_err(message)?;
    // 删掉的服务，存着的密钥一起清掉。
    for profile in &previous.profiles {
        if !next.profiles.iter().any(|kept| kept.id == profile.id) {
            let _ = secrets::delete(&state.service, &profile.id);
        }
    }
    *state.settings.lock().map_err(|_| "设置状态不可用")? = next.clone();
    if let Ok(mut startup) = state.startup.lock() {
        startup.first_run = false;
        startup.notice = None;
    }
    desktop::set_paste_on_summon(&app, next.paste_on_summon);
    Ok(SaveResult {
        notice: desktop::apply_hotkey(&app, &next.hotkey).err(),
    })
}

#[tauri::command]
pub async fn set_profile_key(
    state: State<'_, AppState>,
    profile_id: String,
    key: String,
) -> Result<(), String> {
    secrets::set(&state.service, &profile_id, &key).map_err(message)
}

#[tauri::command]
pub async fn delete_profile_key(state: State<'_, AppState>, profile_id: String) -> Result<(), String> {
    secrets::delete(&state.service, &profile_id).map_err(message)
}

#[tauri::command]
pub async fn list_models(state: State<'_, AppState>, profile: Profile) -> Result<ModelListing, String> {
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    let models = providers::list_models(&state.http, &connection)
        .await
        .map_err(message)?;
    Ok(ModelListing {
        scope: providers::scope(&connection),
        models,
    })
}

/// 这个服务现在连的是哪个账号，不联网。界面据此判断本机存着的模型列表还能不能用。
#[tauri::command]
pub async fn model_scope(state: State<'_, AppState>, profile: Profile) -> Result<String, String> {
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    Ok(providers::scope(&connection))
}

#[tauri::command]
pub async fn translate(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    text: String,
    target: String,
    on_event: Channel<StreamEvent>,
) -> Result<TranslateDone, String> {
    let mut request = state.begin(&id);
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    let prompt = prompts::translate(&text, &target);
    let outcome = providers::stream_text(
        &state.http,
        &connection,
        &prompt,
        |piece| {
            let _ = on_event.send(StreamEvent::Delta {
                text: piece.to_owned(),
            });
        },
        &mut request.cancel,
    )
    .await
    .map_err(message)?;
    Ok(TranslateDone {
        text: outcome.text,
        truncated: outcome.truncated,
    })
}

#[tauri::command]
pub async fn lookup(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    term: String,
    target: String,
) -> Result<Entry, String> {
    let mut request = state.begin(&id);
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    let prompt = prompts::lookup(&term, &target);
    let outcome = providers::stream_text(&state.http, &connection, &prompt, |_| {}, &mut request.cancel)
        .await
        .map_err(message)?;
    parse::entry(&outcome.text, &term, outcome.truncated).map_err(message)
}

#[tauri::command]
pub async fn explain(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    text: String,
    start: usize,
    end: usize,
    translation: String,
) -> Result<SpanExplanation, String> {
    let mut request = state.begin(&id);
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    let (prompt, selected) = prompts::explain(&text, start, end, &translation).map_err(message)?;
    let outcome = providers::stream_text(&state.http, &connection, &prompt, |_| {}, &mut request.cancel)
        .await
        .map_err(message)?;
    parse::explanation(&outcome.text, &selected, &translation, outcome.truncated).map_err(message)
}

/// 问决策模型这段输入是词条还是整段。profile 是借密钥用的那个 OpenAI 或 Google 服务。
#[tauri::command]
pub async fn decide_mode(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    text: String,
) -> Result<decisions::Decision, String> {
    let mut request = state.begin(&id);
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    decisions::decide(&state.http, &connection, &text, &mut request.cancel)
        .await
        .map_err(message)
}

#[tauri::command]
pub fn cancel_request(state: State<'_, AppState>, id: String) {
    state.cancel(&id);
}

#[tauri::command]
pub fn hide_window(app: AppHandle) {
    desktop::hide(&app);
}

#[tauri::command]
pub fn set_layout(app: AppHandle, layout: Layout) -> Result<(), String> {
    let window = app
        .get_webview_window(desktop::MAIN_WINDOW)
        .ok_or("找不到主窗口")?;
    desktop::apply_layout(&window, layout).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    app.clipboard()
        .write_text(text)
        .map_err(|error| format!("没能写进剪贴板：{error}"))
}
