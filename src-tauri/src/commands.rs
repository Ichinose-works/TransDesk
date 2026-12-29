//! 界面能调用的全部命令。

use std::{fs, io::Cursor};

use image::{
    imageops::{self, FilterType},
    ImageFormat, RgbImage,
};
use serde::Serialize;
use serde_json::Value;
use tauri::{
    async_runtime::spawn_blocking,
    image::Image,
    ipc::{Channel, InvokeBody, Request, Response},
    AppHandle, Manager, State,
};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::{
    desktop, erase,
    error::AppError,
    inpaint, ocr,
    parse::{self, Entry, SpanExplanation},
    prompts,
    providers::{self, decisions, ollama, redraw, ModelInfo},
    secrets,
    settings::{self, Layout, Profile, Settings},
    ActiveRequest, AppState, Layer,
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
    stream_translation(&state, &id, &profile, prompts::translate(&text, &target), on_event).await
}

/// 图上的文字一小段一小段地翻。流回来的文字带着标号，由界面拆开。
#[tauri::command]
pub async fn translate_pieces(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    pieces: Vec<String>,
    only: Vec<usize>,
    target: String,
    on_event: Channel<StreamEvent>,
) -> Result<TranslateDone, String> {
    stream_translation(&state, &id, &profile, prompts::translate_pieces(&pieces, &only, &target), on_event).await
}

async fn stream_translation(
    state: &AppState,
    id: &str,
    profile: &Profile,
    prompt: prompts::Prompt,
    on_event: Channel<StreamEvent>,
) -> Result<TranslateDone, String> {
    let mut request = state.begin(id);
    let connection = providers::resolve(profile, &state.service).map_err(message)?;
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
    let bytes = body(&request)?;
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
    in_background(move || png_within(&picture, PREVIEW_PIXELS, 1.0)).await.map(Response::new)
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

#[derive(Serialize)]
pub struct Cleaned {
    /// 原图的大小，spots 里的坐标按它算。
    width: u32,
    height: u32,
    spots: Vec<erase::Spot>,
}

/// 擦掉这些地方的原文，并量出重写译文要用的颜色和大小。擦好的图用 image_layer 来取。
#[tauri::command]
pub async fn clean_image(state: State<'_, AppState>, id: String, areas: Vec<ocr::Area>) -> Result<Cleaned, String> {
    let request = state.begin(&id);
    let (ticket, picture) = state.layer(Layer::Original)?;
    let cancel = request.cancel.clone();
    let (width, height) = picture.dimensions();
    let erased = in_background(move || erase::erase(&picture, &areas, &|| *cancel.borrow())).await?;
    keep_cleaned(&state, &request, ticket, erased.image)?;
    Ok(Cleaned { width, height, spots: erased.spots })
}

/// 用补图模型重画这些地方的背景，画好的图仍用 image_layer 来取。边画边报告画了几分之几。
#[tauri::command]
pub async fn inpaint_image(
    state: State<'_, AppState>,
    id: String,
    areas: Vec<ocr::Area>,
    on_progress: Channel<f32>,
) -> Result<(), String> {
    let request = state.begin(&id);
    let (ticket, cleaned) = state.layer(Layer::Cleaned)?;
    let (cancel, models) = (request.cancel.clone(), state.models.clone());
    let painted = in_background(move || {
        let quads: Vec<ocr::Quad> = areas.into_iter().flat_map(|area| area.quads).collect();
        let report = |part| {
            let _ = on_progress.send(part);
        };
        inpaint::inpaint(&models, &cleaned, &quads, &report, &|| *cancel.borrow())
    })
    .await?;
    keep_cleaned(&state, &request, ticket, painted)
}

/// 同一张图也可能换一种分段重新擦。取消了的那次即使刚好做完，也不能盖住新的。
fn keep_cleaned(state: &AppState, request: &ActiveRequest, ticket: u64, image: RgbImage) -> Result<(), String> {
    if *request.cancel.borrow() {
        return Err(message(AppError::Cancelled));
    }
    state.set_cleaned(ticket, image);
    Ok(())
}

/// 画布最多能有这么多像素、边长这么大，超过才缩小。一般的截图和照片都是原样。
const CANVAS_PIXELS: f64 = 60_000_000.0;
const CANVAS_SIDE: f64 = 16_000.0;

/// 拼译图用的两层：原图，和擦掉文字的图。都是 PNG，一样大。
#[tauri::command]
pub async fn image_layer(state: State<'_, AppState>, layer: Layer) -> Result<Response, String> {
    let (_, picture) = state.layer(layer)?;
    in_background(move || {
        let side = f64::from(picture.width().max(picture.height()));
        png_within(&picture, CANVAS_PIXELS, CANVAS_SIDE / side)
    })
    .await
    .map(Response::new)
}

/// 把整张图连同译文发给云端的图像模型重画。返回和原图一样大的 PNG。
#[tauri::command]
pub async fn redraw_image(
    state: State<'_, AppState>,
    id: String,
    profile: Profile,
    replacements: Vec<redraw::Replacement>,
) -> Result<Response, String> {
    let mut request = state.begin(&id);
    let connection = providers::resolve(&profile, &state.service).map_err(message)?;
    let picture = state.picture()?;
    let drawn = redraw::redraw(&state.http, &connection, &picture, &replacements, &mut request.cancel)
        .await
        .map_err(message)?;
    in_background(move || png_within(&drawn, f64::INFINITY, 1.0)).await.map(Response::new)
}

fn body(request: &Request<'_>) -> Result<Vec<u8>, String> {
    match request.body() {
        InvokeBody::Raw(bytes) => Ok(bytes.clone()),
        InvokeBody::Json(_) => Err("没有收到图片内容。".into()),
    }
}

/// 把译图放进剪贴板，请求体是 PNG。
#[tauri::command]
pub async fn copy_image(app: AppHandle, request: Request<'_>) -> Result<(), String> {
    let bytes = body(&request)?;
    in_background(move || {
        let picture = image::DynamicImage::ImageRgb8(ocr::decode_image(&bytes)?).into_rgba8();
        let (width, height) = picture.dimensions();
        app.clipboard()
            .write_image(&Image::new_owned(picture.into_raw(), width, height))
            .map_err(|error| AppError::Input(format!("没能写进剪贴板：{error}")))
    })
    .await
}

/// 让用户选个地方存译图，请求体是 PNG。返回存了没有。
#[tauri::command]
pub async fn save_image(app: AppHandle, request: Request<'_>) -> Result<bool, String> {
    let bytes = body(&request)?;
    let mut dialog = rfd::AsyncFileDialog::new().add_filter("PNG 图片", &["png"]).set_file_name("译图.png");
    if let Some(window) = app.get_webview_window(desktop::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    let Some(file) = dialog.save_file().await else {
        return Ok(false);
    };
    in_background(move || Ok(fs::write(file.path(), bytes)?)).await?;
    Ok(true)
}

#[derive(Serialize)]
pub struct InpainterStatus {
    ready: bool,
    /// 要下载多少字节。
    size: u64,
}

#[tauri::command]
pub async fn inpainter_status(state: State<'_, AppState>) -> Result<InpainterStatus, String> {
    Ok(InpainterStatus {
        ready: inpaint::is_ready(&state.models),
        size: inpaint::BYTES,
    })
}

/// 下载补图模型，边下边报告收到了多少字节。
#[tauri::command]
pub async fn download_inpainter(
    state: State<'_, AppState>,
    id: String,
    on_progress: Channel<u64>,
) -> Result<(), String> {
    let mut request = state.begin(&id);
    let report = |received| {
        let _ = on_progress.send(received);
    };
    inpaint::download(&state.models, report, &mut request.cancel).await.map_err(message)
}

#[tauri::command]
pub async fn remove_inpainter(state: State<'_, AppState>) -> Result<(), String> {
    inpaint::remove(&state.models).map_err(message)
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

/// 转成 PNG。像素多于 pixels 就缩小，长宽最多是原来的 most 倍。
fn png_within(picture: &RgbImage, pixels: f64, most: f64) -> Result<Vec<u8>, AppError> {
    let count = f64::from(picture.width()) * f64::from(picture.height());
    let scale = (pixels / count).sqrt().min(most);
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
