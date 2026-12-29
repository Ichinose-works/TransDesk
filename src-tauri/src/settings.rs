//! 设置存在应用配置目录下的 settings.json 里。密钥不在这里，见 secrets.rs。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{error::AppResult, secrets};

pub const FILE_NAME: &str = "settings.json";
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+X";
pub const DEFAULT_OCR_HOTKEY: &str = "Ctrl+Alt+Shift+X";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Openai,
    Google,
    Anthropic,
    /// Ollama 自己的接口，本机或局域网里的都行。
    Ollama,
    /// OpenAI 兼容接口：LM Studio 和各种中转服务。
    Compatible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// 不传这个参数，跟随模型自己的默认。
    #[default]
    Default,
    None,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// 左右两栏。
    #[default]
    Wide,
    /// 上下叠放。
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    pub effort: Effort,
    /// 只对 OpenAI 和 Anthropic 有用：请求 Fast。型号有没有 Fast 由界面核对。
    pub fast: bool,
    /// 可选：一个含 base_url 和 api_key 的 JSON 文件。填了就从它读地址和密钥。
    pub connection_file: String,
    /// 只对 Ollama 有用：用完以后模型在显存里留多久，如 30m、-1（一直留着）。空着跟随 Ollama 的设置。
    pub keep_alive: String,
    /// 只对 Ollama 有用：上下文长度。0 是按原文长短自动定。
    pub context: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DecisionSettings {
    pub enabled: bool,
    pub profile_id: Option<String>,
}

/// 用云端的图像模型把整张图重画一遍。没选服务就是不用。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RedrawSettings {
    pub profile_id: Option<String>,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub profiles: Vec<Profile>,
    pub active_profile_id: String,
    pub target: String,
    pub auto_explain: bool,
    /// 三个来源各有一个开关：粘贴或放进图片、呼出时带入、截图。关着的只填进原文框，不请求模型。
    pub translate_on_paste: bool,
    pub translate_on_summon: bool,
    pub translate_on_capture: bool,
    pub paste_on_summon: bool,
    pub hotkey: String,
    pub layout: Layout,
    pub decision: DecisionSettings,
    pub ocr_hotkey: String,
    /// 识字结果里，把因为排版折开的行接成段。
    pub ocr_merge_lines: bool,
    /// 原文来自图片时，结果显示成换好文字的图，而不是一段文字。
    pub picture_view: bool,
    pub redraw: RedrawSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // 第一次运行时的服务列表由界面填（预填值只在界面那边维护一份）。
            profiles: Vec::new(),
            active_profile_id: String::new(),
            target: "auto".into(),
            auto_explain: false,
            translate_on_paste: false,
            translate_on_summon: true,
            translate_on_capture: true,
            paste_on_summon: true,
            hotkey: DEFAULT_HOTKEY.into(),
            layout: Layout::Wide,
            decision: DecisionSettings::default(),
            ocr_hotkey: DEFAULT_OCR_HOTKEY.into(),
            ocr_merge_lines: true,
            picture_view: false,
            redraw: RedrawSettings::default(),
        }
    }
}

pub struct Loaded {
    pub settings: Settings,
    pub first_run: bool,
    /// 配置文件读不出来时，要让作者知道的话。
    pub problem: Option<String>,
}

pub fn load(directory: &Path) -> Loaded {
    let path = directory.join(FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                settings: Settings::default(),
                first_run: true,
                problem: None,
            }
        }
        Err(error) => {
            return Loaded {
                settings: Settings::default(),
                first_run: false,
                problem: Some(format!("读不了设置文件，这次先用默认设置：{error}")),
            }
        }
    };
    match serde_json::from_str::<Settings>(raw.trim_start_matches('\u{feff}')) {
        Ok(settings) => Loaded {
            settings: sanitize(settings),
            first_run: false,
            problem: None,
        },
        Err(error) => {
            // 留一份原文件，免得下次保存把读不懂的内容直接盖掉。
            let kept = directory.join("settings.unreadable.json");
            let _ = fs::copy(&path, &kept);
            Loaded {
                settings: Settings::default(),
                first_run: true,
                problem: Some(format!(
                    "设置文件看不懂，这次先用默认设置，原文件另存为 {}：{error}",
                    kept.display()
                )),
            }
        }
    }
}

/// 先写临时文件再改名，写到一半断电也不会留下半个设置文件。
pub fn save(directory: &Path, settings: &Settings) -> AppResult<()> {
    fs::create_dir_all(directory)?;
    let path = directory.join(FILE_NAME);
    let temporary: PathBuf = directory.join(format!("{FILE_NAME}.tmp"));
    fs::write(&temporary, serde_json::to_vec_pretty(settings)?)?;
    fs::rename(&temporary, &path)?;
    Ok(())
}

/// 把界面或文件里来的设置收拾成后端可以放心用的样子。
pub fn sanitize(mut settings: Settings) -> Settings {
    let mut seen = HashSet::new();
    settings.profiles.retain_mut(|profile| {
        profile.id = profile.id.trim().to_owned();
        profile.name = profile.name.trim().to_owned();
        profile.base_url = profile.base_url.trim().trim_end_matches('/').to_owned();
        profile.model = profile.model.trim().to_owned();
        profile.connection_file = profile.connection_file.trim().to_owned();
        profile.keep_alive = profile.keep_alive.trim().to_owned();
        !profile.id.is_empty() && seen.insert(profile.id.clone())
    });
    if !matches!(settings.target.as_str(), "auto" | "zh" | "en" | "ja") {
        settings.target = "auto".into();
    }
    if !seen.contains(&settings.active_profile_id) {
        settings.active_profile_id = settings
            .profiles
            .first()
            .map(|profile| profile.id.clone())
            .unwrap_or_default();
    }
    // 决策模型和图像模型都只有 OpenAI 和 Google 有。
    for chosen in [&mut settings.decision.profile_id, &mut settings.redraw.profile_id] {
        let usable = chosen.as_ref().is_some_and(|id| {
            settings.profiles.iter().any(|profile| {
                &profile.id == id && matches!(profile.provider, Provider::Openai | Provider::Google)
            })
        });
        if !usable {
            *chosen = None;
        }
    }
    settings.redraw.model = settings.redraw.model.trim().to_owned();
    for (hotkey, default) in [
        (&mut settings.hotkey, DEFAULT_HOTKEY),
        (&mut settings.ocr_hotkey, DEFAULT_OCR_HOTKEY),
    ] {
        *hotkey = hotkey.trim().to_owned();
        if hotkey.is_empty() {
            *hotkey = default.into();
        }
    }
    settings
}

/// 给界面看的设置：只告诉界面密钥适用的接口和地址，密钥本身不出后端。
pub fn view(settings: &Settings, service: &str) -> Value {
    let mut value = serde_json::to_value(settings).unwrap_or(Value::Null);
    if let Some(items) = value.get_mut("profiles").and_then(Value::as_array_mut) {
        for (item, profile) in items.iter_mut().zip(&settings.profiles) {
            item["keyTarget"] = secrets::target(service, &profile.id).unwrap_or(Value::Null);
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, provider: Provider) -> Profile {
        Profile {
            id: id.into(),
            name: id.into(),
            provider,
            ..Profile::default()
        }
    }

    #[test]
    fn defaults_follow_the_decided_behaviour() {
        let settings = Settings::default();
        assert!(!settings.auto_explain, "划选直接解释默认关");
        assert!(!settings.translate_on_paste, "粘贴后直接翻译默认关");
        assert!(settings.paste_on_summon);
        assert!(settings.translate_on_summon && settings.translate_on_capture);
        assert_eq!(settings.ocr_hotkey, "Ctrl+Alt+Shift+X");
        assert_eq!(settings.hotkey, "Ctrl+Alt+X");
        assert_eq!(settings.layout, Layout::Wide);
        assert!(!settings.decision.enabled);
        assert_eq!(settings.redraw.profile_id, None, "没有选过服务，就不会把图片发出去");
    }

    #[test]
    fn missing_file_is_a_first_run_and_saved_settings_come_back() {
        let directory = tempfile::tempdir().unwrap();
        let first = load(directory.path());
        assert!(first.first_run);
        assert!(first.problem.is_none());

        let mut settings = Settings::default();
        settings.profiles = vec![profile("ollama", Provider::Compatible)];
        settings.active_profile_id = "ollama".into();
        settings.layout = Layout::Compact;
        save(directory.path(), &settings).unwrap();

        let second = load(directory.path());
        assert!(!second.first_run);
        assert_eq!(second.settings, settings);
    }

    #[test]
    fn frontend_shape_is_accepted_and_unknown_fields_are_ignored() {
        let raw = r#"{
            "profiles": [{"id": "a", "name": "A", "provider": "anthropic", "baseUrl": "https://api.anthropic.com/v1/",
                          "model": " claude-opus-5-5 ", "effort": "low", "connectionFile": "", "hasKey": true}],
            "activeProfileId": "a", "target": "zh", "translateOnPaste": true, "layout": "compact",
            "decision": {"enabled": true, "profileId": "a"},
            "redraw": {"profileId": "a", "model": " some-model "}
        }"#;
        let settings = sanitize(serde_json::from_str(raw).unwrap());
        let only = &settings.profiles[0];
        assert_eq!(only.provider, Provider::Anthropic);
        assert_eq!(only.base_url, "https://api.anthropic.com/v1");
        assert_eq!(only.model, "claude-opus-5-5");
        assert_eq!(only.effort, Effort::Low);
        assert!(settings.translate_on_paste);
        assert_eq!(settings.layout, Layout::Compact);
        // Anthropic 没有决策模型，所以这个选择作废。
        assert!(settings.decision.enabled);
        assert_eq!(settings.decision.profile_id, None);
        assert_eq!((settings.redraw.profile_id, settings.redraw.model.as_str()), (None, "some-model"));
    }

    #[test]
    fn sanitize_drops_duplicates_and_repairs_the_active_profile() {
        let mut settings = Settings::default();
        settings.profiles = vec![
            profile("a", Provider::Openai),
            profile("a", Provider::Google),
            profile("  ", Provider::Google),
            profile("b", Provider::Google),
        ];
        settings.active_profile_id = "gone".into();
        settings.target = "klingon".into();
        settings.hotkey = "  ".into();
        settings.decision.profile_id = Some("b".into());
        let settings = sanitize(settings);
        let ids: Vec<&str> = settings.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(settings.active_profile_id, "a");
        assert_eq!(settings.target, "auto");
        assert_eq!(settings.hotkey, DEFAULT_HOTKEY);
        assert_eq!(settings.decision.profile_id.as_deref(), Some("b"));
    }

    #[test]
    fn unreadable_file_is_kept_aside_instead_of_overwritten() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(FILE_NAME), "{ not json").unwrap();
        let loaded = load(directory.path());
        assert!(loaded.problem.is_some());
        assert!(directory.path().join("settings.unreadable.json").exists());
    }

    #[test]
    fn saved_file_never_contains_key_status() {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.profiles = vec![profile("a", Provider::Openai)];
        save(directory.path(), &settings).unwrap();
        let raw = fs::read_to_string(directory.path().join(FILE_NAME)).unwrap();
        assert!(!raw.contains("keyTarget"));
    }
}
