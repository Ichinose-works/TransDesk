//! 界面能调用的全部命令。

use std::io::Cursor;

use image::{
    imageops::{self, FilterType},
    ImageFormat, RgbImage,
};
use serde::Serialize;
use serde_json::Value;
use tauri::{
    async_runtime::spawn_blocking,
    ipc::{Channel, InvokeBody, Request, Response},
    AppHandle, Manager, State,
};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::{
    desktop,
    error::AppError,
    ocr,
    parse::{self, Entry, SpanExplanation},
    prompts,
    providers::{self, decisions, ollama, ModelInfo},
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
    let problems = desktop::apply_hotkeys(&app, &next);
    Ok(SaveResult {
        notice: (!problems.is_empty()).then(|| problems.join(" ")),
    })
}

#[tauri::command]
pub async fn set_profile_key(
    state: State<'_, AppState>,
    profile: Profile,
    key: String,
) -> Result<secrets::KeyTarget, String> {
    secrets::set(&state.service, &profile, &key).map_err(message)
}

#[tauri::command]
pub async fn bind_legacy_key(
    state: State<'_, AppState>,
    profile: Profile,
) -> Result<secrets::KeyTarget, String> {
    secrets::bind_legacy(&state.service, &profile).map_err(message)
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

/// 看看 Ollama 开着没有、装了哪些模型、哪个正占着显存。
#[tauri::command]
pub async fn ollama_status(state: State<'_, AppState>, profile: Profile) -> Result<ollama::Status, String> {
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    ollama::status(&state.http, &connection).await.map_err(message)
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

/// 从主窗口里点的截图。截好以后经 transdesk-capture 事件通知界面。
#[tauri::command]
pub fn start_capture(app: AppHandle) {
    desktop::capture(&app, desktop::CaptureFrom::Window);
}

/// 打开一张图片，请求体就是文件内容。图片留在后端，等 recognize_image 来读。
#[tauri::command]
pub async fn open_image(state: State<'_, AppState>, request: Request<'_>) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("没有收到图片内容。".into());
    };
    let bytes = bytes.clone();
    let ticket = state.next_picture();
    let picture = in_background(move || ocr::decode_image(&bytes)).await?;
    state.set_picture(ticket, Some(picture));
    Ok(())
}

/// 剪贴板里的图。界面收到 transdesk-clipboard-image 以后来取。
#[tauri::command]
pub async fn open_clipboard_image(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let ticket = state.next_picture();
    let picture = in_background(move || {
        let image = app.clipboard().read_image().ok();
        image
            .and_then(|image| ocr::from_rgba(image.width(), image.height(), image.rgba().to_vec()))
            .ok_or_else(|| AppError::Input("剪贴板里的图片读不出来，重新复制一次。".into()))
    })
    .await?;
    state.set_picture(ticket, Some(picture));
    Ok(())
}

/// 顺时针转 90 度。
#[tauri::command]
pub async fn rotate_image(state: State<'_, AppState>) -> Result<(), String> {
    let picture = state.picture()?;
    let ticket = state.next_picture();
    let turned = in_background(move || Ok(imageops::rotate90(&*picture))).await?;
    state.set_picture(ticket, Some(turned));
    Ok(())
}

/// 给界面看的图，PNG 格式。
#[tauri::command]
pub async fn image_preview(state: State<'_, AppState>) -> Result<Response, String> {
    let picture = state.picture()?;
    in_background(move || preview(&picture)).await.map(Response::new)
}

#[tauri::command]
pub async fn recognize_image(state: State<'_, AppState>, id: String) -> Result<ocr::Reading, String> {
    let request = state.begin(&id);
    let picture = state.picture()?;
    let (reader, cancel) = (state.ocr.clone(), request.cancel.clone());
    in_background(move || reader.engine()?.read(&picture, &|| *cancel.borrow())).await
}

#[tauri::command]
pub fn close_image(state: State<'_, AppState>) {
    state.set_picture(state.next_picture(), None);
}

/// 图片处理都是算力活，放到别的线程上做，不占住处理命令的线程。
async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, String> {
    spawn_blocking(work)
        .await
        .map_err(|_| "处理图片时出错，换一张图再试。".to_owned())?
        .map_err(message)
}

/// 预览最多这么多像素，再大界面上也看不出区别。
const PREVIEW_PIXELS: f64 = 8_000_000.0;

fn preview(picture: &RgbImage) -> Result<Vec<u8>, AppError> {
    let pixels = f64::from(picture.width()) * f64::from(picture.height());
    let scale = (PREVIEW_PIXELS / pixels).sqrt();
    let smaller;
    let shown = if scale < 1.0 {
        let side = |value: u32| ((f64::from(value) * scale) as u32).max(1);
        smaller = imageops::resize(picture, side(picture.width()), side(picture.height()), FilterType::Triangle);
        &smaller
    } else {
        picture
    };
    let mut png = Cursor::new(Vec::new());
    shown.write_to(&mut png, ImageFormat::Png).map_err(ocr::failed)?;
    Ok(png.into_inner())
}
