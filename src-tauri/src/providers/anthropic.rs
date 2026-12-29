//! Anthropic 的 Messages 接口。Rust 没有官方 SDK，所以直接发 HTTP。

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::{require_key, require_model, Connection, Step};
use crate::{error::AppResult, prompts::Prompt, settings::Effort, sse::SseEvent};

pub const VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// 思考和正文共用这个额度。
const MAX_TOKENS: u32 = 32_000;

/// 这些模型的安全分类器偶尔会误拒正常内容，官方建议默认打开服务端回退：
/// 被拒时由服务端换一个模型在同一次请求里接着答。
const FALLBACK_MODELS: [&str; 5] = [
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
];

/// 只有直连 Anthropic 官方接口时才带回退参数，中转服务不一定认。
pub fn uses_fallback(connection: &Connection) -> bool {
    connection.base_url.starts_with("https://api.anthropic.com")
        && FALLBACK_MODELS.contains(&connection.model.as_str())
}

pub fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    let key = require_key(connection)?;
    let mut request = http
        .post(format!("{}/messages", connection.base_url))
        .header("x-api-key", key)
        .header("anthropic-version", VERSION);
    if uses_fallback(connection) {
        request = request.header("anthropic-beta", FALLBACK_BETA);
    }
    Ok(request.json(&body(connection, prompt)?))
}

pub fn body(connection: &Connection, prompt: &Prompt) -> AppResult<Value> {
    // 这一版接口不接受 temperature 之类的采样参数；思考由模型自己决定，只用 effort 调深浅。
    let mut body = json!({
        "model": require_model(connection)?,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "system": prompt.system,
        "messages": [{ "role": "user", "content": prompt.user }],
    });
    // 新模型的思考关不掉，所以“关闭或最低”在这里取 low。
    let effort = match connection.effort {
        Effort::Default => None,
        Effort::None | Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
    };
    if let Some(effort) = effort {
        body["output_config"] = json!({ "effort": effort });
    }
    if uses_fallback(connection) {
        body["fallbacks"] = json!("default");
    }
    // 回退到没有 Fast 的模型时，服务端会自己按普通速度跑。
    if connection.fast {
        body["speed"] = json!("fast");
    }
    Ok(body)
}

pub fn decode(event: &SseEvent) -> Vec<Step> {
    let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
        return Vec::new();
    };
    match value.get("type").and_then(Value::as_str).unwrap_or_default() {
        "content_block_delta" => {
            if value.pointer("/delta/type").and_then(Value::as_str) != Some("text_delta") {
                return Vec::new();
            }
            match value.pointer("/delta/text").and_then(Value::as_str) {
                Some(text) if !text.is_empty() => vec![Step::Text(text.to_owned())],
                _ => Vec::new(),
            }
        }
        "message_delta" => match value.pointer("/delta/stop_reason").and_then(Value::as_str) {
            None => Vec::new(),
            Some("max_tokens") => vec![Step::Truncated],
            // 回退之后还是 refusal，说明换了模型也被拒。已经流出来的半截要作废。
            Some("refusal") => {
                let category = value
                    .pointer("/delta/stop_details/category")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                vec![Step::Refused(category.to_owned())]
            }
            Some(_) => vec![Step::Done],
        },
        "error" => {
            let message = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            vec![Step::Failed(message.to_owned())]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{connection, event, prompt};
    use super::*;
    use crate::settings::Provider;

    #[test]
    fn body_has_no_sampling_parameters_and_sets_effort() {
        let conn = connection(Provider::Anthropic, "claude-opus-5-5", Effort::Low);
        let body = body(&conn, &prompt(true)).unwrap();
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["max_tokens"], 32_000);
        assert_eq!(body["stream"], true);
        assert_eq!(body["system"], "SYSTEM");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "USER");
        assert_eq!(body["output_config"]["effort"], "low");
        for banned in ["temperature", "top_p", "top_k", "thinking"] {
            assert!(body.get(banned).is_none(), "{banned} 不该出现");
        }
    }

    #[test]
    fn fallback_is_on_for_the_models_that_need_it_on_the_official_endpoint() {
        let conn = connection(Provider::Anthropic, "claude-opus-5-5", Effort::Default);
        assert!(uses_fallback(&conn));
        let body = body(&conn, &prompt(false)).unwrap();
        assert_eq!(body["fallbacks"], "default");
        assert!(body.get("output_config").is_none());

        let haiku = connection(Provider::Anthropic, "claude-haiku-5-5", Effort::Default);
        assert!(!uses_fallback(&haiku));
        assert!(super::body(&haiku, &prompt(false)).unwrap().get("fallbacks").is_none());

        let mut relay = connection(Provider::Anthropic, "claude-opus-5-5", Effort::Default);
        relay.base_url = "https://relay.example.com/v1".into();
        assert!(!uses_fallback(&relay));
    }

    #[test]
    fn decodes_text_and_ignores_thinking_and_other_events() {
        let text = event(r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"你好"}}"#);
        assert_eq!(decode(&text), [Step::Text("你好".into())]);
        let thinking = event(r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"..."}}"#);
        assert!(decode(&thinking).is_empty());
        let fallback = event(r#"{"type":"content_block_start","index":0,"content_block":{"type":"fallback","from":{"model":"a"},"to":{"model":"b"}}}"#);
        assert!(decode(&fallback).is_empty());
        assert!(decode(&event(r#"{"type":"ping"}"#)).is_empty());
        assert!(decode(&event(r#"{"type":"message_stop"}"#)).is_empty());
    }

    #[test]
    fn decodes_stop_reasons_and_errors() {
        let end = event(r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#);
        assert_eq!(decode(&end), [Step::Done]);
        let cut = event(r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#);
        assert_eq!(decode(&cut), [Step::Truncated]);
        let refusal = event(r#"{"type":"message_delta","delta":{"stop_reason":"refusal","stop_details":{"category":"cyber"}}}"#);
        assert_eq!(decode(&refusal), [Step::Refused("cyber".into())]);
        let bare = event(r#"{"type":"message_delta","delta":{"stop_reason":"refusal","stop_details":null}}"#);
        assert_eq!(decode(&bare), [Step::Refused(String::new())]);
        let error = event(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#);
        assert_eq!(decode(&error), [Step::Failed("Overloaded".into())]);
    }
}
