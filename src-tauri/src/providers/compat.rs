//! OpenAI 兼容的 Chat Completions 接口：Ollama、LM Studio 和各种中转服务。

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::{require_model, Connection, Step};
use crate::{error::AppResult, prompts::Prompt, settings::Effort, sse::SseEvent};

pub fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    let request = http
        .post(format!("{}/chat/completions", connection.base_url))
        .json(&body(connection, prompt)?);
    // 本机服务常常不设密钥，有才带。
    Ok(match &connection.key {
        Some(key) => request.bearer_auth(key),
        None => request,
    })
}

pub fn body(connection: &Connection, prompt: &Prompt) -> AppResult<Value> {
    let mut body = json!({
        "model": require_model(connection)?,
        "messages": [
            { "role": "system", "content": prompt.system },
            { "role": "user", "content": prompt.user },
        ],
        "stream": true,
    });
    let effort = match connection.effort {
        Effort::Default => None,
        Effort::None => Some("none"),
        Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
    };
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    if prompt.json {
        // 小模型靠这个才能稳定地回出合法的 JSON。
        body["response_format"] = json!({ "type": "json_object" });
    }
    Ok(body)
}

pub fn decode(event: &SseEvent) -> Vec<Step> {
    let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
        // 包括结尾的 [DONE]。
        return Vec::new();
    };
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .unwrap_or("未知错误");
        return vec![Step::Failed(message.to_owned())];
    }
    let mut steps = Vec::new();
    let Some(choice) = value.pointer("/choices/0") else {
        return steps;
    };
    // 思考内容在 reasoning 字段里，不算正文，这里只取 content。
    if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
        if !text.is_empty() {
            steps.push(Step::Text(text.to_owned()));
        }
    }
    match choice.get("finish_reason").and_then(Value::as_str) {
        Some("length") => steps.push(Step::Truncated),
        Some("content_filter") => steps.push(Step::Refused("内容过滤".into())),
        Some(_) => steps.push(Step::Done),
        None => {}
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::super::testing::{connection, event, prompt};
    use super::*;
    use crate::settings::Provider;

    #[test]
    fn body_matches_what_ollama_expects() {
        let conn = connection(Provider::Compatible, "qwen3.5:4b", Effort::None);
        let body = body(&conn, &prompt(false)).unwrap();
        assert_eq!(body["model"], "qwen3.5:4b");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "SYSTEM");
        assert_eq!(body["messages"][1]["content"], "USER");
        assert_eq!(body["reasoning_effort"], "none");
        assert_eq!(body["stream"], true);
        assert!(body.get("response_format").is_none());
    }

    #[test]
    fn json_prompts_turn_on_json_mode_and_default_effort_is_left_out() {
        let conn = connection(Provider::Compatible, "m", Effort::Default);
        let body = body(&conn, &prompt(true)).unwrap();
        assert_eq!(body["response_format"]["type"], "json_object");
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn a_local_service_without_key_still_gets_a_request() {
        let mut conn = connection(Provider::Compatible, "m", Effort::Default);
        conn.key = None;
        assert!(request(&Client::new(), &conn, &prompt(false)).is_ok());
    }

    #[test]
    fn decodes_content_and_ignores_reasoning() {
        let content = event(r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":"搁置"},"finish_reason":null}]}"#);
        assert_eq!(decode(&content), [Step::Text("搁置".into())]);
        let thinking = event(r#"{"choices":[{"index":0,"delta":{"content":"","reasoning":"hmm"},"finish_reason":null}]}"#);
        assert!(decode(&thinking).is_empty());
        assert!(decode(&event("[DONE]")).is_empty());
    }

    #[test]
    fn decodes_finish_reasons_and_errors() {
        let stop = event(r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#);
        assert_eq!(decode(&stop), [Step::Done]);
        let length = event(r#"{"choices":[{"delta":{"content":"半"},"finish_reason":"length"}]}"#);
        assert_eq!(decode(&length), [Step::Text("半".into()), Step::Truncated]);
        let error = event(r#"{"error":{"message":"model not found"}}"#);
        assert_eq!(decode(&error), [Step::Failed("model not found".into())]);
        let usage_only = event(r#"{"choices":[],"usage":{"total_tokens":3}}"#);
        assert!(decode(&usage_only).is_empty());
    }
}
