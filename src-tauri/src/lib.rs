mod capture;
mod commands;
mod desktop;
mod erase;
mod error;
mod inpaint;
mod label;
#[cfg(test)]
mod live_tests;
mod ocr;
mod parse;
mod prompts;
mod providers;
mod secrets;
mod settings;
mod sse;
mod toast;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use image::RgbImage;
use reqwest::Client;
use serde::Deserialize;
use tauri::Manager;
use tokio::sync::watch;

use settings::Settings;

pub struct Startup {
    first_run: bool,
    notice: Option<String>,
}

pub struct AppState {
    http: Client,
    config_dir: PathBuf,
    /// 凭据库里的服务名，就是应用标识。开发版和正式版因此各存各的密钥。
    service: String,
    settings: Mutex<Settings>,
    startup: Mutex<Startup>,
    /// 正在进行的请求，按界面给的 id 记着，用来取消。
    active: Mutex<HashMap<String, watch::Sender<bool>>>,
    ocr: Arc<ocr::Reader>,
    /// 只放在内存里，原文框里不再是它的文字时就丢掉。
    picture: Mutex<Picture>,
    /// 下载来的模型放在这里。
    models: PathBuf,
}

/// 正在识字的那张图。解码和旋转都要花时间，做完时用户可能已经换了一张，或者不要了，
/// 所以动手前先领一个号，交回来时号变了就作废。
#[derive(Default)]
struct Picture {
    ticket: u64,
    image: Option<Arc<RgbImage>>,
    /// 同一张图擦掉了文字的样子。
    cleaned: Option<Arc<RgbImage>>,
}

/// 界面可以要的两种图。
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    Original,
    Cleaned,
}

/// 一次正在进行的请求。用完自动从登记表里划掉。
pub struct ActiveRequest<'a> {
    state: &'a AppState,
    id: String,
    pub cancel: watch::Receiver<bool>,
}

impl Drop for ActiveRequest<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.state.active.lock() {
            active.remove(&self.id);
        }
    }
}

impl AppState {
    fn settings(&self) -> Result<Settings, String> {
        self.settings
            .lock()
            .map(|settings| settings.clone())
            .map_err(|_| "设置状态不可用，重启 TransDesk 再试。".to_owned())
    }

    fn begin(&self, id: &str) -> ActiveRequest<'_> {
        let (sender, cancel) = watch::channel(false);
        if let Ok(mut active) = self.active.lock() {
            active.insert(id.to_owned(), sender);
        }
        ActiveRequest {
            state: self,
            id: id.to_owned(),
            cancel,
        }
    }

    /// 准备换一张图。之前领的号都作废。
    fn next_picture(&self) -> u64 {
        self.picture.lock().map_or(0, |mut picture| {
            picture.ticket += 1;
            picture.ticket
        })
    }

    fn set_picture(&self, ticket: u64, image: Option<RgbImage>) {
        if let Ok(mut picture) = self.picture.lock() {
            if picture.ticket == ticket {
                picture.image = image.map(Arc::new);
                picture.cleaned = None;
            }
        }
    }

    fn picture(&self) -> Result<Arc<RgbImage>, String> {
        self.layer(Layer::Original).map(|(_, image)| image)
    }

    /// 连同这张图的号一起给，处理完要交回来时用。
    fn layer(&self, layer: Layer) -> Result<(u64, Arc<RgbImage>), String> {
        let current = self.picture.lock().ok().and_then(|picture| {
            let image = match layer {
                Layer::Original => &picture.image,
                Layer::Cleaned => &picture.cleaned,
            };
            Some((picture.ticket, image.clone()?))
        });
        current.ok_or_else(|| "图片已经不在了，重新截图或打开一次。".to_owned())
    }

    /// 擦字和补图都要花时间，做完时图已经换了就作废。
    fn set_cleaned(&self, ticket: u64, image: RgbImage) {
        if let Ok(mut picture) = self.picture.lock() {
            if picture.ticket == ticket && picture.image.is_some() {
                picture.cleaned = Some(Arc::new(image));
            }
        }
    }

    fn cancel(&self, id: &str) {
        if let Ok(active) = self.active.lock() {
            if let Some(sender) = active.get(id) {
                let _ = sender.send(true);
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // 已经开着的时候再启动一次，只是把原来的窗口叫出来。
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            desktop::summon(app, false);
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let service = app.config().identifier.clone();
            let loaded = settings::load(&config_dir);
            let http = Client::builder()
                .connect_timeout(Duration::from_secs(15))
                // 本地模型第一次加载可能要等很久才出第一个字。
                .read_timeout(Duration::from_secs(300))
                .redirect(reqwest::redirect::Policy::none())
                .build()?;

            // 先把状态放好，再建托盘、显示窗口，界面一来问设置就有得答。
            app.manage(AppState {
                http,
                config_dir,
                service,
                settings: Mutex::new(loaded.settings.clone()),
                startup: Mutex::new(Startup {
                    first_run: loaded.first_run,
                    notice: None,
                }),
                active: Mutex::new(HashMap::new()),
                ocr: Arc::new(ocr::Reader::new(app.path().resource_dir()?.join("ocr"))),
                picture: Mutex::default(),
                models: app.path().app_local_data_dir()?.join("models"),
            });

            let mut problems: Vec<String> = loaded.problem.into_iter().collect();
            problems.extend(desktop::initialize(app.handle(), &loaded.settings));
            if !problems.is_empty() {
                if let Ok(mut startup) = app.state::<AppState>().startup.lock() {
                    startup.notice = Some(problems.join(" "));
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_settings,
            commands::save_settings,
            commands::set_profile_key,
            commands::bind_legacy_key,
            commands::delete_profile_key,
            commands::list_models,
            commands::model_scope,
            commands::ollama_status,
            commands::translate,
            commands::lookup,
            commands::explain,
            commands::decide_mode,
            commands::cancel_request,
            commands::hide_window,
            commands::set_layout,
            commands::copy_text,
            commands::start_capture,
            commands::open_image,
            commands::open_clipboard_image,
            commands::rotate_image,
            commands::image_preview,
            commands::recognize_image,
            commands::translate_pieces,
            commands::clean_image,
            commands::inpaint_image,
            commands::image_layer,
            commands::redraw_image,
            commands::copy_image,
            commands::save_image,
            commands::inpainter_status,
            commands::download_inpainter,
            commands::remove_inpainter,
            commands::close_image,
        ])
        .run(tauri::generate_context!())
        .expect("TransDesk 启动失败");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> AppState {
        AppState {
            http: Client::new(),
            config_dir: PathBuf::new(),
            service: "transdesk-test".into(),
            settings: Mutex::new(Settings::default()),
            startup: Mutex::new(Startup {
                first_run: true,
                notice: None,
            }),
            active: Mutex::new(HashMap::new()),
            ocr: Arc::new(ocr::Reader::new(PathBuf::new())),
            picture: Mutex::default(),
            models: PathBuf::new(),
        }
    }

    #[test]
    fn a_picture_that_arrives_late_does_not_replace_the_newer_one() {
        let state = state();
        let slow = state.next_picture();
        let quick = state.next_picture();
        state.set_picture(quick, Some(RgbImage::new(2, 2)));
        state.set_picture(slow, Some(RgbImage::new(9, 9)));
        assert_eq!(state.picture().unwrap().dimensions(), (2, 2));

        // 不要了以后才解码完的，也不能再放回来占内存。
        let late = state.next_picture();
        state.set_picture(state.next_picture(), None);
        state.set_picture(late, Some(RgbImage::new(9, 9)));
        assert!(state.picture().is_err());
    }

    #[test]
    fn a_cleaned_picture_belongs_to_the_picture_it_was_made_from() {
        let state = state();
        state.set_picture(state.next_picture(), Some(RgbImage::new(2, 2)));
        let (ticket, _) = state.layer(Layer::Original).unwrap();
        state.set_cleaned(ticket, RgbImage::new(2, 2));
        assert!(state.layer(Layer::Cleaned).is_ok());

        // 换了一张：旧的擦字结果丢掉，还没做完的交回来也不收。
        state.set_picture(state.next_picture(), Some(RgbImage::new(3, 3)));
        assert!(state.layer(Layer::Cleaned).is_err());
        state.set_cleaned(ticket, RgbImage::new(2, 2));
        assert!(state.layer(Layer::Cleaned).is_err());
    }

    #[test]
    fn cancelling_reaches_the_request_with_that_id_only() {
        let state = state();
        let first = state.begin("a");
        let second = state.begin("b");
        state.cancel("a");
        state.cancel("no-such-request");
        assert!(*first.cancel.borrow());
        assert!(!*second.cancel.borrow());
    }

    #[test]
    fn a_finished_request_is_forgotten() {
        let state = state();
        {
            let _request = state.begin("a");
            assert_eq!(state.active.lock().unwrap().len(), 1);
        }
        assert!(state.active.lock().unwrap().is_empty());
    }
}
