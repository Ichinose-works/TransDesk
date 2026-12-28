mod capture;
mod commands;
mod desktop;
mod error;
#[cfg(test)]
mod live_tests;
mod ocr;
mod parse;
mod prompts;
mod providers;
mod secrets;
mod settings;
mod sse;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use image::RgbImage;
use reqwest::Client;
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
    /// 正在识字的那张图。只放在内存里，界面关掉识字面板就丢掉。
    picture: Mutex<Option<Arc<RgbImage>>>,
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

    fn set_picture(&self, picture: Option<RgbImage>) {
        if let Ok(mut current) = self.picture.lock() {
            *current = picture.map(Arc::new);
        }
    }

    fn picture(&self) -> Result<Arc<RgbImage>, String> {
        let current = self.picture.lock().ok().and_then(|picture| picture.clone());
        current.ok_or_else(|| "图片已经不在了，重新截图或打开一次。".to_owned())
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
                picture: Mutex::new(None),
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
            commands::delete_profile_key,
            commands::list_models,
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
            commands::rotate_image,
            commands::image_preview,
            commands::recognize_image,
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
            picture: Mutex::new(None),
        }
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
