//! Ollama 自己的接口。
//!
//! 它的 OpenAI 兼容接口也能用，但那边设不了上下文长度：显存不到 24 GB 时默认只有 4096，
//! 原文和译文共用，几千字的原文译到一半就断。这里按原文长短来定，思考强度也照模型实际支持的给。

use std::time::Duration;

use reqwest::{Client, RequestBuilder};
use serde::Serialize;
use serde_json::{json, Value};

use super::{failure, require_model, Connection, ModelInfo, Step};
use crate::{
    error::{AppError, AppResult},
    prompts::Prompt,
    settings::Effort,
    sse::SseEvent,
};

/// 至少给这么多。日常长短的内容都落在这一档，不会因为换档反复重新加载模型。
const MIN_CONTEXT: u64 = 8192;
const MIN_OUTPUT: u64 = 2048;
/// 模型会先想一阵再答的时候，另外留给思考的。
const THINKING_ROOM: u64 = 8192;

#[derive(Debug, Serialize)]
pub struct Status {
    version: String,
    models: Vec<Installed>,
    loaded: Vec<Loaded>,
}

#[derive(Debug, Serialize)]
struct Installed {
    name: String,
    /// 文件大小，字节。
    size: u64,
}

#[derive(Debug, Serialize)]
struct Loaded {
    name: String,
    size: u64,
    /// 放在显存里的部分。比 size 小，说明有一部分在内存里跑，会慢。
    vram: u64,
    context: u64,
}

/// 地址里多写了接口路径也认。
pub fn root(base_url: &str) -> &str {
    let trimmed = base_url.trim_end_matches('/');
    ["/v1", "/api"]
        .iter()
        .find_map(|suffix| trimmed.strip_suffix(suffix))
        .unwrap_or(trimmed)
}

fn authorized(request: RequestBuilder, connection: &Connection) -> RequestBuilder {
    // 本机服务不设密钥；放在反向代理后面的才可能要。
    match &connection.key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

async fn ask(request: RequestBuilder, connection: &Connection) -> AppResult<Value> {
    let response = authorized(request, connection)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|error| {
            if error.is_connect() {
                AppError::Input("连不上 Ollama。确认它已经启动，再检查接口地址。".into())
            } else {
                error.into()
            }
        })?;
    if !response.status().is_success() {
        return Err(failure(response).await);
    }
    Ok(response.json().await?)
}

async fn tags(http: &Client, connection: &Connection) -> AppResult<Value> {
    ask(http.get(format!("{}/api/tags", connection.base_url)), connection).await
}

async fn running(http: &Client, connection: &Connection) -> AppResult<Value> {
    ask(http.get(format!("{}/api/ps", connection.base_url)), connection).await
}

pub async fn list_models(http: &Client, connection: &Connection) -> AppResult<Vec<ModelInfo>> {
    let tags = tags(http, connection).await?;
    let models = items(&tags).map(|model| ModelInfo {
        id: text(model, "name"),
        text: completes(model),
        ..ModelInfo::default()
    });
    Ok(models.collect())
}

pub async fn status(http: &Client, connection: &Connection) -> AppResult<Status> {
    let version = ask(http.get(format!("{}/api/version", connection.base_url)), connection);
    let (version, tags, running) = tokio::try_join!(version, tags(http, connection), running(http, connection))?;
    Ok(Status {
        version: text(&version, "version"),
        models: installed(&tags),
        loaded: items(&running)
            .map(|model| Loaded {
                name: text(model, "name"),
                size: number(model, "size"),
                vram: number(model, "size_vram"),
                context: number(model, "context_length"),
            })
            .collect(),
    })
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.get("models").and_then(Value::as_array).into_iter().flatten()
}

fn text(value: &Value, field: &str) -> String {
    value.get(field).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn number(value: &Value, field: &str) -> u64 {
    value.get(field).and_then(Value::as_u64).unwrap_or_default()
}

/// 能不能生成文字。旧版本的 Ollama 不说明能力，那就是不知道。
fn completes(model: &Value) -> Option<bool> {
    let abilities = model.get("capabilities").and_then(Value::as_array)?;
    Some(abilities.iter().any(|ability| ability == "completion"))
}

/// 只留能生成文字的模型，不知道的也留着。
fn installed(tags: &Value) -> Vec<Installed> {
    items(tags)
        .filter(|model| completes(model) != Some(false))
        .map(|model| Installed { name: text(model, "name"), size: number(model, "size") })
        .collect()
}

pub async fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    let model = require_model(connection)?;
    let show = http.post(format!("{}/api/show", connection.base_url)).json(&json!({ "model": model }));
    let show = ask(show, connection).await.map_err(|error| match error {
        AppError::ModelHttp { status: 404, .. } => AppError::Input(format!(
            "Ollama 里没有 {model} 这个模型。在终端运行 ollama pull {model} 下载，或者到设置里换一个。"
        )),
        other => other,
    })?;
    // 看不到正在运行的模型也不要紧，顶多重新加载一次。
    let running = running(http, connection).await.unwrap_or(Value::Null);
    let request = http
        .post(format!("{}/api/chat", connection.base_url))
        .json(&body(connection, prompt, &show, &running)?);
    Ok(authorized(request, connection))
}

fn body(connection: &Connection, prompt: &Prompt, show: &Value, running: &Value) -> AppResult<Value> {
    let model = require_model(connection)?;
    let settings = thinking_settings(show);
    let think = think(connection.effort, &settings);
    let will_think = match &think {
        Some(value) => *value != json!(false),
        None => settings.iter().any(|value| *value != json!(false)),
    };
    let needed = tokens(&prompt.system)
        + tokens(&prompt.user)
        + MIN_OUTPUT.max(tokens(&prompt.user) * 3 / 2)
        + if will_think { THINKING_ROOM } else { 0 };

    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": prompt.system },
            { "role": "user", "content": prompt.user },
        ],
        "stream": true,
        "options": { "num_ctx": context(connection, needed, show, running) },
        // 装不下时宁可报错或停下，也不要悄悄丢掉原文的开头。
        "truncate": false,
        "shift": false,
    });
    if let Some(think) = think {
        body["think"] = think;
    }
    if prompt.json {
        body["format"] = json!("json");
    }
    if !connection.keep_alive.is_empty() {
        // 纯数字要按数字发，-1 是一直留着。
        body["keep_alive"] = match connection.keep_alive.parse::<i64>() {
            Ok(seconds) => json!(seconds),
            Err(_) => json!(connection.keep_alive),
        };
    }
    Ok(body)
}

/// 这个模型认哪些思考设置：开关是 true 和 false，分档的是名字。不会思考的模型是空的。
fn thinking_settings(show: &Value) -> Vec<Value> {
    if let Some(values) = show.pointer("/thinking/values").and_then(Value::as_array) {
        return values.clone();
    }
    // 旧版本的 Ollama 只说会不会思考。
    let thinks = show
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|abilities| abilities.iter().any(|ability| ability == "thinking"));
    if thinks { vec![json!(false), json!(true)] } else { Vec::new() }
}

fn think(effort: Effort, settings: &[Value]) -> Option<Value> {
    const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let wanted = match effort {
        Effort::Default => return None,
        // 关不掉的模型收到 false 会用最低一档。
        Effort::None => return (!settings.is_empty()).then(|| json!(false)),
        Effort::Low => 1,
        Effort::Medium => 2,
        Effort::High => 3,
    };
    let offered = |level: &&&str| settings.iter().any(|value| value == **level);
    // 没有正好这一档就取低一点的，再没有才往高取。
    let lower = LEVELS[..=wanted].iter().rev().find(offered);
    let level = lower.or_else(|| LEVELS[wanted..].iter().find(offered));
    match level {
        Some(level) => Some(json!(level)),
        None => settings.contains(&json!(true)).then(|| json!(true)),
    }
}

/// 粗略估计有多少词元，宁多勿少：拉丁字母三个算一个，其他文字一个字算一个。
fn tokens(text: &str) -> u64 {
    let (mut wide, mut narrow) = (0, 0);
    for c in text.chars() {
        if c as u32 >= 0x0250 {
            wide += 1;
        } else {
            narrow += 1;
        }
    }
    wide + narrow / 3
}

fn context(connection: &Connection, needed: u64, show: &Value, running: &Value) -> u64 {
    // 字段名带着架构，例如 qwen35.context_length。
    let limit = show
        .get("model_info")
        .and_then(Value::as_object)
        .and_then(|info| info.iter().find(|(name, _)| name.ends_with(".context_length")))
        .and_then(|(_, value)| value.as_u64())
        .unwrap_or(u64::MAX);
    if connection.context > 0 {
        return u64::from(connection.context).min(limit);
    }
    let full_name = if connection.model.contains(':') {
        connection.model.clone()
    } else {
        format!("{}:latest", connection.model)
    };
    let loaded = items(running)
        .find(|model| text(model, "name").eq_ignore_ascii_case(&full_name))
        .map(|model| number(model, "context_length"))
        .filter(|loaded| *loaded >= needed);
    // 换一个大小就要重新加载模型，已经加载的够用就沿用。
    loaded.unwrap_or_else(|| needed.max(MIN_CONTEXT).next_power_of_two().min(limit))
}

pub fn decode(event: &SseEvent) -> Vec<Step> {
    let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
        return Vec::new();
    };
    if let Some(message) = value.get("error").and_then(Value::as_str) {
        return vec![Step::Failed(message.to_owned())];
    }
    let mut steps = Vec::new();
    // 思考内容在 message.thinking 里，不算正文。
    if let Some(text) = value.pointer("/message/content").and_then(Value::as_str) {
        if !text.is_empty() {
            steps.push(Step::Text(text.to_owned()));
        }
    }
    if value.get("done").and_then(Value::as_bool) == Some(true) {
        steps.push(match value.get("done_reason").and_then(Value::as_str) {
            Some("length") => Step::Truncated,
            _ => Step::Done,
        });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        providers::testing::{connection, event, prompt},
        settings::Provider,
    };

    fn ollama(effort: Effort) -> Connection {
        connection(Provider::Ollama, "qwen3.5:9b", effort)
    }

    fn show(thinking: Value) -> Value {
        json!({ "thinking": { "values": thinking }, "model_info": { "qwen35.context_length": 262144 } })
    }

    fn long_prompt(characters: usize) -> Prompt {
        Prompt { system: String::new(), user: "字".repeat(characters), json: false }
    }

    #[test]
    fn the_request_is_streamed_and_never_drops_the_source_silently() {
        let body = body(&ollama(Effort::None), &prompt(true), &show(json!([false, true])), &Value::Null).unwrap();
        assert_eq!(body["model"], "qwen3.5:9b");
        assert_eq!(body["stream"], true);
        assert_eq!(body["think"], false);
        assert_eq!(body["format"], "json");
        assert_eq!(body["truncate"], false);
        assert_eq!(body["shift"], false);
        assert!(body.get("keep_alive").is_none());
    }

    #[test]
    fn effort_maps_to_what_the_model_offers() {
        let levels = [json!(false), json!("off"), json!("low"), json!("high"), json!("xhigh")];
        assert_eq!(think(Effort::Default, &levels), None);
        assert_eq!(think(Effort::None, &levels), Some(json!(false)));
        assert_eq!(think(Effort::Medium, &levels), Some(json!("low")));
        assert_eq!(think(Effort::High, &levels), Some(json!("high")));
        assert_eq!(think(Effort::Low, &[json!("medium"), json!("high")]), Some(json!("medium")));
        assert_eq!(think(Effort::High, &[json!(false), json!(true)]), Some(json!(true)));
        // 不会思考的模型收到这个参数会报错。
        assert_eq!(think(Effort::High, &[json!(false)]), None);
        assert_eq!(think(Effort::High, &thinking_settings(&json!({ "capabilities": ["completion"] }))), None);
    }

    #[test]
    fn the_context_grows_with_the_source_and_reuses_a_loaded_model() {
        let quiet = show(json!([false, true]));
        let size = |characters, connection: &Connection, running: &Value| {
            body(connection, &long_prompt(characters), &quiet, running).unwrap()["options"]["num_ctx"].clone()
        };
        let quick = ollama(Effort::None);
        assert_eq!(size(10, &quick, &Value::Null), 8192);
        assert_eq!(size(8000, &quick, &Value::Null), 32768);
        assert_eq!(size(10, &ollama(Effort::Default), &Value::Null), 16384);

        let running = json!({ "models": [{ "name": "qwen3.5:9b", "context_length": 12000 }] });
        assert_eq!(size(10, &quick, &running), 12000);
        assert_eq!(size(8000, &quick, &running), 32768);

        let chosen = Connection { context: 4096, ..ollama(Effort::None) };
        assert_eq!(size(8000, &chosen, &running), 4096);
        assert_eq!(size(500_000, &quick, &Value::Null), 262144);
    }

    #[test]
    fn keep_alive_is_a_number_when_it_looks_like_one() {
        let kept = |value: &str| {
            let connection = Connection { keep_alive: value.into(), ..ollama(Effort::None) };
            body(&connection, &prompt(false), &show(json!([])), &Value::Null).unwrap()["keep_alive"].clone()
        };
        assert_eq!(kept("-1"), json!(-1));
        assert_eq!(kept("30m"), json!("30m"));
    }

    #[test]
    fn stream_lines_become_text_and_an_ending() {
        let read = |data: &str| decode(&event(data));
        assert_eq!(read(r#"{"message":{"content":"你好"},"done":false}"#), [Step::Text("你好".into())]);
        assert_eq!(read(r#"{"message":{"content":"","thinking":"hm"},"done":false}"#), []);
        assert_eq!(read(r#"{"message":{"content":""},"done":true,"done_reason":"stop"}"#), [Step::Done]);
        assert_eq!(read(r#"{"message":{"content":""},"done":true,"done_reason":"length"}"#), [Step::Truncated]);
        assert_eq!(read(r#"{"error":"out of memory"}"#), [Step::Failed("out of memory".into())]);
    }

    #[test]
    fn addresses_with_an_api_path_are_accepted() {
        for address in ["http://127.0.0.1:11434", "http://127.0.0.1:11434/v1", "http://127.0.0.1:11434/api/"] {
            assert_eq!(root(address), "http://127.0.0.1:11434");
        }
    }

    #[test]
    fn embedding_models_are_left_out_of_the_list() {
        let tags = json!({ "models": [
            { "name": "qwen3.5:9b", "size": 6, "capabilities": ["completion", "vision"] },
            { "name": "embed:latest", "size": 1, "capabilities": ["embedding"] },
            { "name": "from-an-old-server:latest", "size": 2 },
        ] });
        let names: Vec<String> = installed(&tags).into_iter().map(|model| model.name).collect();
        assert_eq!(names, ["qwen3.5:9b", "from-an-old-server:latest"]);
    }
}
