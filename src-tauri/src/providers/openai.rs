//! OpenAI 自家的 Responses 接口。

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::{require_key, require_model, Connection, Step};
use crate::{error::AppResult, prompts::Prompt, settings::Effort, sse::SseEvent};

pub fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    let key = require_key(connection)?;
    Ok(http
        .post(format!("{}/responses", connection.base_url))
        .bearer_auth(key)
        .json(&body(connection, prompt)?))
}

pub fn body(connection: &Connection, prompt: &Prompt) -> AppResult<Value> {
    let mut body = json!({
        "model": require_model(connection)?,
        "instructions": prompt.system,
        "input": prompt.user,
        "stream": true,
        // 翻译的内容不留在 OpenAI 那边。
        "store": false,
    });
    // 当前的主力模型不接受 none，所以“关闭或最低”在这里取 minimal。
    let effort = match connection.effort {
        Effort::Default => None,
        Effort::None => Some("minimal"),
        Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
    };
    if let Some(effort) = effort {
        body["reasoning"] = json!({ "effort": effort });
    }
    if connection.fast {
        body["service_tier"] = json!("fast");
    }
    Ok(body)
}

pub fn decode(event: &SseEvent) -> Vec<Step> {
    let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
        return Vec::new();
    };
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .or(event.event.as_deref())
        .unwrap_or_default();
    let text = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match kind {
        "response.output_text.delta" => match text("/delta") {
            delta if delta.is_empty() => Vec::new(),
            delta => vec![Step::Text(delta)],
        },
        "response.refusal.done" => vec![Step::Refused(text("/refusal"))],
        "response.completed" => vec![Step::Done],
        "response.incomplete" => match text("/response/incomplete_details/reason").as_str() {
            "max_output_tokens" => vec![Step::Truncated],
            reason => vec![Step::Refused(reason.to_owned())],
        },
        "response.failed" => vec![Step::Failed(text("/response/error/message"))],
        "error" => {
            let message = match text("/message") {
                message if message.is_empty() => text("/error/message"),
                message => message,
            };
            vec![Step::Failed(message)]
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
    fn body_carries_instructions_input_and_effort() {
        let conn = connection(Provider::Openai, "gpt-6.2-astra", Effort::Low);
        let body = body(&conn, &prompt(false)).unwrap();
        assert_eq!(body["model"], "gpt-6.2-astra");
        assert_eq!(body["instructions"], "SYSTEM");
        assert_eq!(body["input"], "USER");
        assert_eq!(body["stream"], true);
        assert_eq!(body["store"], false);
        assert_eq!(body["reasoning"]["effort"], "low");
    }

    #[test]
    fn default_effort_sends_no_reasoning_and_none_becomes_minimal() {
        let conn = connection(Provider::Openai, "m", Effort::Default);
        assert!(body(&conn, &prompt(false)).unwrap().get("reasoning").is_none());
        let conn = connection(Provider::Openai, "m", Effort::None);
        assert_eq!(body(&conn, &prompt(false)).unwrap()["reasoning"]["effort"], "minimal");
    }

    #[test]
    fn fast_is_sent_only_when_asked_for() {
        let mut conn = connection(Provider::Openai, "m", Effort::Default);
        assert!(body(&conn, &prompt(false)).unwrap().get("service_tier").is_none());
        conn.fast = true;
        assert_eq!(body(&conn, &prompt(false)).unwrap()["service_tier"], "fast");
    }

    #[test]
    fn missing_model_or_key_is_reported_before_sending() {
        let mut conn = connection(Provider::Openai, "", Effort::Default);
        assert!(body(&conn, &prompt(false)).unwrap_err().to_string().contains("模型名"));
        conn.model = "m".into();
        conn.key = None;
        let error = request(&Client::new(), &conn, &prompt(false)).unwrap_err();
        assert!(error.to_string().contains("密钥"));
    }

    #[test]
    fn decodes_text_and_completion() {
        let delta = event(r#"{"type":"response.output_text.delta","delta":"你好"}"#);
        assert_eq!(decode(&delta), [Step::Text("你好".into())]);
        assert_eq!(decode(&event(r#"{"type":"response.completed","response":{}}"#)), [Step::Done]);
        assert!(decode(&event(r#"{"type":"response.created","response":{}}"#)).is_empty());
        assert!(decode(&event("[DONE]")).is_empty());
    }

    #[test]
    fn decodes_failures_refusals_and_truncation() {
        let failed = event(r#"{"type":"response.failed","response":{"error":{"message":"boom"}}}"#);
        assert_eq!(decode(&failed), [Step::Failed("boom".into())]);
        let error = event(r#"{"type":"error","message":"rate limited"}"#);
        assert_eq!(decode(&error), [Step::Failed("rate limited".into())]);
        let refusal = event(r#"{"type":"response.refusal.done","refusal":"cannot help"}"#);
        assert_eq!(decode(&refusal), [Step::Refused("cannot help".into())]);
        let cut = event(r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}"#);
        assert_eq!(decode(&cut), [Step::Truncated]);
        let filtered = event(r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":"content_filter"}}}"#);
        assert_eq!(decode(&filtered), [Step::Refused("content_filter".into())]);
    }
}
