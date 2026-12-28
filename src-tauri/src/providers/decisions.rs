//! 决策模型：OpenAI 和 Google 各有一个专门做判断的接口，给它一段输入和几个选项，
//! 它回一个选择和把握。这里只用它问一件事：这段输入是词条还是整段。

use std::time::Duration;

use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::{cancelled, failure, require_key, Connection};
use crate::{
    error::{AppError, AppResult},
    settings::Provider,
};

pub const OPENAI_MODEL: &str = "gpt-6-luna";
pub const GOOGLE_MODEL: &str = "gemini-decision-1";

const QUESTION: &str = "input_kind";
const ENTRY: &str = "dictionary_entry";
const PASSAGE: &str = "running_text";
const OTHER: &str = "other";

const INSTRUCTIONS: &str = "The input is text a user pasted into a translation tool. Decide how the tool should handle it: look it up like a dictionary headword, or translate it as running text.";
const ENTRY_HINT: &str = "A single word, a set phrase, an idiom, a proverb, a collocation, a phrasal verb or an abbreviation: something a dictionary lists as a headword and explains with several senses.";
const PASSAGE_HINT: &str = "A sentence, a clause, a question, a command, a sign, a title, a headline or any other running text that is understood by reading it as a whole and should simply be translated.";
const OTHER_HINT: &str = "Neither of the above, for example code, a URL, a number or random characters.";

/// 判断慢了就不等了，界面会改按规则来。
const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    /// entry、translate 或 other。
    pub choice: &'static str,
    pub confidence: f64,
    pub model: &'static str,
}

pub fn openai_body(text: &str) -> Value {
    json!({
        "model": OPENAI_MODEL,
        "input": text,
        "questions": [{
            "type": "choice",
            "name": QUESTION,
            "instructions": INSTRUCTIONS,
            "choices": [
                { "value": ENTRY, "description": ENTRY_HINT },
                { "value": PASSAGE, "description": PASSAGE_HINT },
                { "value": OTHER, "description": OTHER_HINT },
            ],
        }],
    })
}

pub fn google_body(text: &str) -> Value {
    json!({
        "model": GOOGLE_MODEL,
        "input": text,
        "questions": {
            QUESTION: {
                "type": "choice",
                "instructions": INSTRUCTIONS,
                "criteria": { ENTRY: ENTRY_HINT, PASSAGE: PASSAGE_HINT, OTHER: OTHER_HINT },
            },
        },
    })
}

/// 两家的回答形状不同：OpenAI 的 answers 是数组，Google 的是按问题名索引的对象。
/// 这里两种都认，免得哪家改了外层形状就整个用不了。
pub fn parse(value: &Value) -> AppResult<(&'static str, f64)> {
    let blocked = ["/prompt_feedback/block_reason", "/promptFeedback/blockReason"]
        .iter()
        .find_map(|pointer| value.pointer(pointer).and_then(Value::as_str));
    if let Some(reason) = blocked {
        return Err(AppError::Model(format!("决策模型没有回答：{reason}")));
    }
    let answer = match value.get("answers") {
        Some(Value::Array(items)) => items
            .iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some(QUESTION))
            .or_else(|| items.first()),
        Some(Value::Object(map)) => map.get(QUESTION).or_else(|| map.values().next()),
        _ => None,
    }
    .ok_or_else(|| AppError::Model("决策模型的回答里没有答案。".into()))?;

    if answer.get("type").and_then(Value::as_str) == Some("refusal") {
        return Err(AppError::Model("决策模型拒绝回答。".into()));
    }
    let picked = answer
        .get("choice")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Model("决策模型的回答里没有选择。".into()))?;
    let choice = match picked {
        ENTRY => "entry",
        PASSAGE => "translate",
        OTHER => "other",
        unknown => {
            return Err(AppError::Model(format!(
                "决策模型选了一个没给过的选项：{unknown}"
            )))
        }
    };
    let confidence = answer
        .get("confidence")
        .and_then(Value::as_f64)
        .or_else(|| probability(answer.get("probabilities")?, picked))
        .ok_or_else(|| AppError::Model("决策模型的回答里没有把握。".into()))?;
    Ok((choice, confidence.clamp(0.0, 1.0)))
}

fn probability(probabilities: &Value, picked: &str) -> Option<f64> {
    match probabilities {
        Value::Object(map) => map.get(picked).and_then(Value::as_f64),
        Value::Array(items) => items
            .iter()
            .find(|item| item.get("value").and_then(Value::as_str) == Some(picked))
            .and_then(|item| item.get("probability").and_then(Value::as_f64)),
        _ => None,
    }
}

pub async fn decide(
    http: &Client,
    connection: &Connection,
    text: &str,
    cancel: &mut watch::Receiver<bool>,
) -> AppResult<Decision> {
    let key = require_key(connection)?;
    let url = format!("{}/decisions", connection.base_url);
    let (request, model) = match connection.provider {
        Provider::Openai => (
            http.post(url).bearer_auth(key).json(&openai_body(text)),
            OPENAI_MODEL,
        ),
        Provider::Google => (
            http.post(url)
                .header("x-goog-api-key", key)
                .json(&google_body(text)),
            GOOGLE_MODEL,
        ),
        _ => {
            return Err(AppError::Input(
                "只有 OpenAI 和 Google 的服务有决策模型。".into(),
            ))
        }
    };
    let ask = async {
        let response = request.timeout(TIMEOUT).send().await?;
        if !response.status().is_success() {
            return Err(failure(response).await);
        }
        let value: Value = response.json().await?;
        parse(&value)
    };
    let (choice, confidence) = tokio::select! {
        result = ask => result?,
        _ = cancelled(cancel) => return Err(AppError::Cancelled),
    };
    Ok(Decision {
        choice,
        confidence,
        model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_request_asks_one_choice_question_with_named_options() {
        let body = openai_body("Mind the gap");
        assert_eq!(body["model"], "gpt-6-luna");
        assert_eq!(body["input"], "Mind the gap");
        let question = &body["questions"][0];
        assert_eq!(question["type"], "choice");
        assert_eq!(question["name"], "input_kind");
        let values: Vec<&str> = question["choices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|choice| choice["value"].as_str().unwrap())
            .collect();
        assert_eq!(values, ["dictionary_entry", "running_text", "other"]);
    }

    #[test]
    fn google_request_keys_the_question_and_its_criteria() {
        let body = google_body("once in a blue moon");
        assert_eq!(body["model"], "gemini-decision-1");
        let question = &body["questions"]["input_kind"];
        assert_eq!(question["type"], "choice");
        assert!(question["instructions"].as_str().unwrap().contains("translation tool"));
        assert_eq!(question["criteria"].as_object().unwrap().len(), 3);
        assert!(question["criteria"]["running_text"].is_string());
    }

    #[test]
    fn reads_an_openai_answer() {
        let value = json!({"answers": [{
            "type": "choice", "name": "input_kind", "choice": "dictionary_entry", "confidence": 0.93,
            "probabilities": [{"value": "dictionary_entry", "probability": 0.93}, {"value": "running_text", "probability": 0.06}]
        }]});
        assert_eq!(parse(&value).unwrap(), ("entry", 0.93));
    }

    #[test]
    fn reads_a_google_answer() {
        let value = json!({"answers": {"input_kind": {
            "type": "choice", "choice": "running_text", "confidence": 0.81,
            "probabilities": {"dictionary_entry": 0.15, "running_text": 0.81, "other": 0.04}
        }}});
        assert_eq!(parse(&value).unwrap(), ("translate", 0.81));
    }

    #[test]
    fn falls_back_to_the_probability_of_the_chosen_option() {
        let list = json!({"answers": [{"name": "input_kind", "choice": "other",
            "probabilities": [{"value": "other", "probability": 0.7}]}]});
        assert_eq!(parse(&list).unwrap(), ("other", 0.7));
        let map = json!({"answers": {"input_kind": {"choice": "dictionary_entry",
            "probabilities": {"dictionary_entry": 0.55}}}});
        assert_eq!(parse(&map).unwrap(), ("entry", 0.55));
    }

    #[test]
    fn refusals_blocks_and_surprises_are_errors() {
        let refusal = json!({"answers": [{"type": "refusal", "name": "input_kind"}]});
        assert!(parse(&refusal).unwrap_err().to_string().contains("拒绝"));
        let blocked = json!({"answers": {}, "prompt_feedback": {"block_reason": "SAFETY"}});
        assert!(parse(&blocked).unwrap_err().to_string().contains("SAFETY"));
        let unknown = json!({"answers": [{"name": "input_kind", "choice": "poem", "confidence": 0.9}]});
        assert!(parse(&unknown).unwrap_err().to_string().contains("poem"));
        assert!(parse(&json!({"answers": []})).is_err());
        assert!(parse(&json!({})).is_err());
    }
}
