//! 把模型回的 JSON 收拾成界面要的形状。模型偶尔会多包一层代码块、少给几项，
//! 这里尽量宽容；实在没有可用内容才算失败。

use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub term: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phonetic: Option<String>,
    pub senses: Vec<Sense>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collocations: Vec<Collocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sense {
    pub pos: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub gloss: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<Example>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Example {
    pub source: String,
    pub translation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Collocation {
    pub phrase: String,
    pub gloss: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanExplanation {
    pub selected: String,
    pub meaning: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub note: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<String>,
    /// 译文里对应的那一小段。只有确实原样出现在译文里才保留。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_term: Option<String>,
}

const MAX_COLLOCATIONS: usize = 8;
const MAX_ELSEWHERE: usize = 5;

fn unusable(truncated: bool) -> AppError {
    AppError::Model(if truncated {
        "模型输出到了长度上限，结果没有写完。".into()
    } else {
        "模型回的内容不是约定的格式，再试一次，或者换一个模型。".into()
    })
}

/// 从模型的回答里取出那个 JSON 对象。外面包着代码块、前后有多余的话都不要紧。
pub fn object(raw: &str, truncated: bool) -> AppResult<Value> {
    let text = without_thinking(raw);
    let start = text.find('{').ok_or_else(|| unusable(truncated))?;
    let end = text.rfind('}').ok_or_else(|| unusable(truncated))?;
    if end < start {
        return Err(unusable(truncated));
    }
    serde_json::from_str(&text[start..=end]).map_err(|_| unusable(truncated))
}

/// 有些本地模型会把思考过程写在 <think> 标签里，先去掉。
fn without_thinking(raw: &str) -> &str {
    match raw.rfind("</think>") {
        Some(at) => &raw[at + "</think>".len()..],
        None => raw,
    }
}

fn text(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match value.get(*key) {
        Some(Value::String(content)) => {
            let trimmed = content.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    })
}

fn list<'a>(value: &'a Value, keys: &[&str]) -> &'a [Value] {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_array))
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn example(value: &Value) -> Option<Example> {
    match value.get("example")? {
        Value::String(sentence) if !sentence.trim().is_empty() => Some(Example {
            source: sentence.trim().to_owned(),
            translation: String::new(),
        }),
        item @ Value::Object(_) => Some(Example {
            source: text(item, &["source", "sentence", "text"])?,
            translation: text(item, &["translation", "target"]).unwrap_or_default(),
        }),
        _ => None,
    }
}

pub fn entry(raw: &str, asked: &str, truncated: bool) -> AppResult<Entry> {
    let value = object(raw, truncated)?;
    let senses: Vec<Sense> = list(&value, &["senses", "meanings", "definitions"])
        .iter()
        .filter_map(|item| {
            Some(Sense {
                gloss: text(item, &["gloss", "meaning", "definition"])?,
                pos: text(item, &["pos", "partOfSpeech", "part_of_speech"]).unwrap_or_default(),
                label: text(item, &["label", "tag"]),
                example: example(item),
            })
        })
        .collect();
    if senses.is_empty() {
        return Err(AppError::Model(
            "模型没有给出可用的义项，再试一次，或者换一个模型。".into(),
        ));
    }
    let collocations = list(&value, &["collocations", "phrases"])
        .iter()
        .filter_map(|item| {
            Some(Collocation {
                phrase: text(item, &["phrase", "collocation"])?,
                gloss: text(item, &["gloss", "meaning", "translation"])?,
            })
        })
        .take(MAX_COLLOCATIONS)
        .collect();
    Ok(Entry {
        term: text(&value, &["term", "headword", "word"]).unwrap_or_else(|| asked.trim().to_owned()),
        phonetic: text(&value, &["phonetic", "pronunciation", "ipa"]),
        senses,
        collocations,
        note: text(&value, &["note", "usage"]),
    })
}

pub fn explanation(
    raw: &str,
    selected: &str,
    translation: &str,
    truncated: bool,
) -> AppResult<SpanExplanation> {
    let value = object(raw, truncated)?;
    let meaning = text(&value, &["meaning", "gloss"]).ok_or_else(|| {
        AppError::Model("模型没有说出这一段的意思，再试一次，或者换一个模型。".into())
    })?;
    let elsewhere: Vec<String> = list(&value, &["elsewhere", "otherMeanings", "other_meanings"])
        .iter()
        .filter_map(|item| item.as_str().map(str::trim))
        .filter(|item| !item.is_empty() && *item != meaning)
        .map(str::to_owned)
        .take(MAX_ELSEWHERE)
        .collect();
    Ok(SpanExplanation {
        selected: selected.to_owned(),
        role: text(&value, &["role", "pos"]),
        note: text(&value, &["note", "why", "explanation"]).unwrap_or_default(),
        elsewhere,
        target: text(&value, &["target"]).filter(|piece| translation.contains(piece.as_str())),
        entry_term: text(&value, &["entryTerm", "entry_term", "lemma"]).and_then(|term| headword(&term)),
        meaning,
    })
}

/// 模型有时在词条名后面带上标注，像“table (v.)”“table（动词）”。跳去查词条时只要词本身。
/// 只去掉末尾的括号；词条中间的括号是词条的一部分，像“take (sth) for granted”。
fn headword(term: &str) -> Option<String> {
    const PAIRS: [(char, char); 4] = [('(', ')'), ('（', '）'), ('[', ']'), ('【', '】')];
    let mut bare = term.trim();
    while let Some(&(open, _)) = PAIRS.iter().find(|(_, close)| bare.ends_with(*close)) {
        match bare.rfind(open) {
            Some(at) => bare = bare[..at].trim_end(),
            None => break,
        }
    }
    let bare = bare.trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
    (!bare.is_empty()).then(|| bare.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = r#"```json
{"term": "table", "phonetic": "/ˈteɪbl/",
 "senses": [
   {"pos": "n.", "label": "", "gloss": "桌子；餐桌", "example": {"source": "Put it on the table.", "translation": "把它放在桌上。"}},
   {"pos": "v.", "label": "美", "gloss": "搁置（议案）", "example": {"source": "They tabled the motion.", "translation": "他们搁置了这项动议。"}},
   {"pos": "v.", "gloss": ""}
 ],
 "collocations": [{"phrase": "on the table", "gloss": "摆在桌面上；有待讨论"}, {"phrase": "", "gloss": "x"}],
 "note": "英美用法相反。"}
```"#;

    #[test]
    fn entry_survives_a_code_fence_and_drops_empty_items() {
        let entry = entry(ENTRY, "table", false).unwrap();
        assert_eq!(entry.term, "table");
        assert_eq!(entry.phonetic.as_deref(), Some("/ˈteɪbl/"));
        assert_eq!(entry.senses.len(), 2, "没有释义的义项不要");
        assert_eq!(entry.senses[0].label, None, "空标注当作没有");
        assert_eq!(entry.senses[1].label.as_deref(), Some("美"));
        assert_eq!(entry.senses[1].example.as_ref().unwrap().translation, "他们搁置了这项动议。");
        assert_eq!(entry.collocations.len(), 1);
        assert_eq!(entry.note.as_deref(), Some("英美用法相反。"));
    }

    #[test]
    fn entry_serializes_in_the_shape_the_ui_reads() {
        let value = serde_json::to_value(entry(ENTRY, "table", false).unwrap()).unwrap();
        assert_eq!(value["senses"][0]["example"]["source"], "Put it on the table.");
        assert!(value["senses"][0].get("label").is_none());
        assert_eq!(value["collocations"][0]["phrase"], "on the table");
    }

    #[test]
    fn entry_without_senses_is_an_error() {
        let error = entry(r#"{"term": "x", "senses": []}"#, "x", false).unwrap_err();
        assert!(error.to_string().contains("义项"));
    }

    #[test]
    fn missing_term_falls_back_to_what_was_asked() {
        let entry = entry(r#"{"senses": [{"gloss": "你好"}]}"#, " hello ", false).unwrap();
        assert_eq!(entry.term, "hello");
        assert_eq!(entry.senses[0].pos, "");
    }

    #[test]
    fn prose_instead_of_json_reports_the_format_and_truncation_reports_length() {
        let error = object("Sure! Here is the entry you asked for.", false).unwrap_err();
        assert!(error.to_string().contains("格式"));
        let error = object(r#"{"term": "table", "senses": [{"gl"#, true).unwrap_err();
        assert!(error.to_string().contains("长度上限"));
    }

    #[test]
    fn thinking_written_into_the_answer_is_ignored() {
        let raw = "<think>maybe {\"a\": 1}?</think>\n{\"meaning\": \"搁置\"}";
        assert_eq!(object(raw, false).unwrap()["meaning"], "搁置");
    }

    #[test]
    fn explanation_keeps_the_target_only_when_it_is_in_the_translation() {
        let raw = r#"{"meaning": "搁置", "role": "动词，美式用法", "note": "后面接提案。",
                      "elsewhere": ["桌子", "搁置", "", "表格"], "target": "搁置", "entryTerm": "table"}"#;
        let found = explanation(raw, "table", "我们应该搁置这项提案。", false).unwrap();
        assert_eq!(found.selected, "table");
        assert_eq!(found.target.as_deref(), Some("搁置"));
        assert_eq!(found.elsewhere, ["桌子", "表格"], "和本义相同的、空的不要");
        assert_eq!(found.entry_term.as_deref(), Some("table"));

        let lost = explanation(raw, "table", "我们应该暂缓讨论这项提案。", false).unwrap();
        assert_eq!(lost.target, None);
    }

    #[test]
    fn explanation_entry_term_drops_the_annotations() {
        let term = |raw: &str| {
            let json = serde_json::json!({ "meaning": "搁置", "entryTerm": raw }).to_string();
            explanation(&json, "table", "", false).unwrap().entry_term
        };
        assert_eq!(term("table (v.)").as_deref(), Some("table"));
        assert_eq!(term("break the ice（习语）").as_deref(), Some("break the ice"));
        assert_eq!(term("\"table\" (as a verb)").as_deref(), Some("table"));
        assert_eq!(term("table (v.) [美]").as_deref(), Some("table"));
        assert_eq!(term("take (sth) for granted").as_deref(), Some("take (sth) for granted"));
        assert_eq!(term("(be) fond of").as_deref(), Some("(be) fond of"));
        assert_eq!(term("(v.)"), None);
    }

    #[test]
    fn explanation_serializes_in_the_shape_the_ui_reads() {
        let raw = r#"{"meaning": "搁置", "entryTerm": "table"}"#;
        let value = serde_json::to_value(explanation(raw, "table", "", false).unwrap()).unwrap();
        assert_eq!(value["entryTerm"], "table");
        assert_eq!(value["note"], "");
        assert!(value.get("elsewhere").is_none());
    }

    #[test]
    fn explanation_without_a_meaning_is_an_error() {
        assert!(explanation(r#"{"note": "..."}"#, "x", "", false).is_err());
    }
}
