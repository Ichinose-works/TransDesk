//! 连真实模型服务的测试，平时不跑。要跑的时候给一个连接文件（含 base_url 和 api_key 的 JSON）：
//!
//! ```text
//! $env:TRANSDESK_LIVE_CONNECTION_FILE = "$env:LOCALAPPDATA\LocalModel\client.json"
//! $env:TRANSDESK_LIVE_MODEL = "qwen3.5:4b"   # 可选
//! cargo test --manifest-path src-tauri/Cargo.toml -- --ignored --nocapture live_
//! ```
//!
//! 要测 Ollama 自己的接口，就不给连接文件，改成 `$env:TRANSDESK_LIVE_OLLAMA = "http://127.0.0.1:11434"`。
//!
//! 走的是和应用一样的路：读连接文件、拼请求、读流、解析结果。密钥不会打印出来。

use reqwest::Client;
use tokio::sync::watch;

use crate::{
    parse, prompts,
    providers::{self, Connection},
    settings::{Effort, Profile, Provider},
};

const SOURCE: &str = "The board voted to table the proposal until the new figures come in.";

fn connection() -> Connection {
    let ollama = std::env::var("TRANSDESK_LIVE_OLLAMA").ok();
    let file = match ollama {
        Some(_) => String::new(),
        None => std::env::var("TRANSDESK_LIVE_CONNECTION_FILE")
            .expect("先设置 TRANSDESK_LIVE_CONNECTION_FILE 或 TRANSDESK_LIVE_OLLAMA"),
    };
    let profile = Profile {
        id: "live-test".into(),
        name: "live".into(),
        provider: if ollama.is_some() { Provider::Ollama } else { Provider::Compatible },
        base_url: ollama.unwrap_or_default(),
        model: std::env::var("TRANSDESK_LIVE_MODEL").unwrap_or_else(|_| "qwen3.5:4b".into()),
        effort: Effort::None,
        connection_file: file,
        ..Profile::default()
    };
    providers::resolve(&profile, "transdesk-live-test").expect("连接文件读不出来")
}

async fn ask(connection: &Connection, prompt: &prompts::Prompt) -> (providers::Outcome, usize) {
    let (_keep, mut cancel) = watch::channel(false);
    let mut pieces = 0;
    let outcome = providers::stream_text(&Client::new(), connection, prompt, |_| pieces += 1, &mut cancel)
        .await
        .expect("请求失败");
    (outcome, pieces)
}

#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_lists_models_and_finds_the_one_under_test() {
    let connection = connection();
    let models = providers::list_models(&Client::new(), &connection)
        .await
        .expect("拿不到模型列表");
    println!("模型列表：{models:?}");
    assert!(models.iter().any(|model| model.id == connection.model), "列表里没有 {}", connection.model);
}

#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_translation_streams_in_pieces() {
    let connection = connection();
    let (outcome, pieces) = ask(&connection, &prompts::translate(SOURCE, "auto")).await;
    println!("译文（分 {pieces} 块到达）：{}", outcome.text);
    assert!(pieces > 1, "应该是分块流出来的");
    assert!(!outcome.truncated);
    assert!(
        outcome.text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "英文原文按自动方向应该译成中文"
    );
    assert!(!outcome.text.contains("<text>"), "译文里不该带着标签");
}

/// 译图靠标号把译文放回原位，漏了标号就放不回去。
#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_picture_text_comes_back_with_its_numbers() {
    let connection = connection();
    let pieces = ["Incoming shipments", "Export list", "Every crate that arrives at the north dock is listed here."];
    let pieces = pieces.map(str::to_owned);
    let (outcome, _) = ask(&connection, &prompts::translate_pieces(&pieces, &[0, 1, 2], "auto")).await;
    println!("{}", outcome.text);
    let lines: Vec<&str> = outcome.text.lines().filter(|line| !line.trim().is_empty()).collect();
    assert_eq!(lines.len(), 3);
    for (index, line) in lines.iter().enumerate() {
        assert!(line.starts_with(&format!("⟦{}⟧", index + 1)), "{line}");
        assert!(!line.contains(&pieces[index]), "译文里不该还有原文：{line}");
    }
}

/// 兼容接口的默认上下文装不下这么长的原文，译到一半就断。
#[tokio::test]
#[ignore = "要连真实的模型服务，而且要跑一两分钟"]
async fn live_a_long_text_is_translated_to_the_end() {
    let connection = connection();
    let source: Vec<String> = (1..=120)
        .map(|n| format!("第{n}段。港口办公室在一个安静的早晨登记了编号为{}的货物，值班员记下了天气和船员的状况。", 1000 + n))
        .collect();
    let (outcome, _) = ask(&connection, &prompts::translate(&source.join("\n"), "en")).await;
    println!("原文 {} 字，译文结尾：{}", source.join("\n").chars().count(), outcome.text.lines().last().unwrap());
    assert!(!outcome.truncated);
    assert!(outcome.text.contains("1001") && outcome.text.contains("1120"), "开头和结尾都要在");
}

#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_lookup_returns_an_entry_with_several_senses() {
    let connection = connection();
    let (outcome, _) = ask(&connection, &prompts::lookup("table", "auto")).await;
    let entry = parse::entry(&outcome.text, "table", outcome.truncated).expect("词条解析失败");
    println!("{}", serde_json::to_string_pretty(&entry).unwrap());
    assert!(entry.senses.len() >= 2, "table 至少该有两个义项");
    assert!(entry.senses.iter().any(|sense| sense.example.is_some()), "至少有一个例句");
}

#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_explanation_reads_the_span_in_context() {
    let connection = connection();
    let translation = "董事会投票决定搁置这项提案，等新的数据出来再说。";
    let start = SOURCE.find("table").unwrap();
    let (prompt, selected) = prompts::explain(SOURCE, start, start + 5, translation).unwrap();
    let (outcome, _) = ask(&connection, &prompt).await;
    let found = parse::explanation(&outcome.text, &selected, translation, outcome.truncated)
        .expect("解释解析失败");
    println!("{}", serde_json::to_string_pretty(&found).unwrap());
    assert_eq!(found.selected, "table");
    assert!(!found.meaning.is_empty());
}

#[tokio::test]
#[ignore = "要连真实的模型服务"]
async fn live_cancel_stops_a_request_in_flight() {
    let connection = connection();
    let (stop, mut cancel) = watch::channel(false);
    let prompt = prompts::translate(&SOURCE.repeat(40), "auto");
    let client = Client::new();
    let request = providers::stream_text(&client, &connection, &prompt, |_| {}, &mut cancel);
    let trigger = async {
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        stop.send(true).unwrap();
    };
    let (result, ()) = tokio::join!(request, trigger);
    assert!(matches!(result, Err(crate::error::AppError::Cancelled)), "取消后应该立刻收尾");
}
