//! Google Gemini 的 generateContent 接口（流式）。

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::{require_key, require_model, Connection, Step};
use crate::{error::AppResult, prompts::Prompt, settings::Effort, sse::SseEvent};

pub fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    let key = require_key(connection)?;
    Ok(http
        .post(url(connection)?)
        // 密钥放在请求头里，不放进地址。
        .header("x-goog-api-key", key)
        .json(&body(connection, prompt)))
}

pub fn url(connection: &Connection) -> AppResult<String> {
    let model = require_model(connection)?.trim_start_matches("models/");
    Ok(format!(
        "{}/models/{model}:streamGenerateContent?alt=sse",
        connection.base_url
    ))
}

pub fn body(connection: &Connection, prompt: &Prompt) -> Value {
    let mut config = json!({});
    // Gemini 4 不接受 minimal，low 是各个模型都认的最低一档。
    let level = match connection.effort {
        Effort::Default => None,
        Effort::None | Effort::Low => Some("LOW"),
        Effort::Medium => Some("MEDIUM"),
        Effort::High => Some("HIGH"),
    };
    if let Some(level) = level {
        config["thinkingConfig"] = json!({ "thinkingLevel": level });
    }
    if prompt.json {
        config["responseMimeType"] = json!("application/json");
    }
    json!({
        "systemInstruction": { "parts": [{ "text": prompt.system }] },
        "contents": [{ "role": "user", "parts": [{ "text": prompt.user }] }],
        "generationConfig": config,
    })
}

pub fn decode(event: &SseEvent) -> Vec<Step> {
    let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
        return Vec::new();
    };
    if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
        return vec![Step::Failed(message.to_owned())];
    }
    let mut steps = Vec::new();
    if let Some(reason) = value.pointer("/promptFeedback/blockReason").and_then(Value::as_str) {
        steps.push(Step::Refused(reason.to_owned()));
    }
    let Some(candidate) = value.pointer("/candidates/0") else {
        return steps;
    };
    if let Some(parts) = candidate.pointer("/content/parts").and_then(Value::as_array) {
        for part in parts {
            // 思考摘要不算正文。
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                if !text.is_empty() {
                    steps.push(Step::Text(text.to_owned()));
                }
            }
        }
    }
    match candidate.get("finishReason").and_then(Value::as_str) {
        None | Some("FINISH_REASON_UNSPECIFIED") => {}
        Some("STOP") => steps.push(Step::Done),
        Some("MAX_TOKENS") => steps.push(Step::Truncated),
        Some(other) => steps.push(Step::Refused(other.to_owned())),
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::super::testing::{connection, event, prompt};
    use super::*;
    use crate::settings::Provider;

    #[test]
    fn url_names_the_model_and_asks_for_sse() {
        let conn = connection(Provider::Google, "models/gemini-4-hydrogen", Effort::Default);
        assert_eq!(
            url(&conn).unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-4-hydrogen:streamGenerateContent?alt=sse"
        );
        assert!(!url(&conn).unwrap().contains("key="));
    }

    #[test]
    fn body_carries_system_user_and_thinking_level() {
        let conn = connection(Provider::Google, "gemini-4-hydrogen", Effort::None);
        let body = body(&conn, &prompt(true));
        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "SYSTEM");
        assert_eq!(body["contents"][0]["parts"][0]["text"], "USER");
        assert_eq!(body["generationConfig"]["thinkingConfig"]["thinkingLevel"], "LOW");
        assert_eq!(body["generationConfig"]["responseMimeType"], "application/json");

        let conn = connection(Provider::Google, "gemini-4-hydrogen", Effort::Default);
        let body = super::body(&conn, &prompt(false));
        assert!(body["generationConfig"].get("thinkingConfig").is_none());
        assert!(body["generationConfig"].get("responseMimeType").is_none());
    }

    #[test]
    fn decodes_text_and_skips_thoughts() {
        let chunk = event(
            r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"想一想","thought":true},{"text":"你好"}]}}]}"#,
        );
        assert_eq!(decode(&chunk), [Step::Text("你好".into())]);
    }

    #[test]
    fn decodes_finish_reasons_blocks_and_errors() {
        let stop = event(r#"{"candidates":[{"content":{"parts":[{"text":"。"}]},"finishReason":"STOP"}]}"#);
        assert_eq!(decode(&stop), [Step::Text("。".into()), Step::Done]);
        let cut = event(r#"{"candidates":[{"finishReason":"MAX_TOKENS"}]}"#);
        assert_eq!(decode(&cut), [Step::Truncated]);
        let safety = event(r#"{"candidates":[{"finishReason":"SAFETY"}]}"#);
        assert_eq!(decode(&safety), [Step::Refused("SAFETY".into())]);
        let blocked = event(r#"{"promptFeedback":{"blockReason":"PROHIBITED_CONTENT"}}"#);
        assert_eq!(decode(&blocked), [Step::Refused("PROHIBITED_CONTENT".into())]);
        let error = event(r#"{"error":{"code":429,"message":"quota exceeded"}}"#);
        assert_eq!(decode(&error), [Step::Failed("quota exceeded".into())]);
    }
}
