//! 五种模型接口。每种接口各管两件事：请求怎么拼、流式事件怎么读。
//! 发请求、读流、取消、出错这些共同的部分都在这个文件里。

pub mod anthropic;
pub mod compat;
pub mod decisions;
pub mod google;
pub mod ollama;
pub mod openai;
pub mod redraw;

use std::{fs, time::Duration};

use reqwest::{Client, RequestBuilder};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::{
    error::{AppError, AppResult},
    prompts::Prompt,
    secrets,
    settings::{Effort, Profile, Provider},
    sse::{SseEvent, SseParser},
};

/// 一次请求要用到的连接信息，密钥已经取好。
#[derive(Debug, Clone)]
pub struct Connection {
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    pub effort: Effort,
    /// 只有 OpenAI 和 Anthropic 用得上，见 Profile。
    pub fast: bool,
    pub key: Option<String>,
    /// 下面两项只有 Ollama 用得上，见 Profile。
    pub keep_alive: String,
    pub context: u32,
}

#[derive(Debug)]
pub struct Outcome {
    pub text: String,
    /// 模型输出到了长度上限。
    pub truncated: bool,
}

/// 从一个流式事件里读出来的东西。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Text(String),
    Done,
    Truncated,
    /// 模型或服务拒绝回答，带着原因（可能为空）。
    Refused(String),
    Failed(String),
}

/// 把界面给的服务设置变成可以发请求的连接：地址收拾干净，密钥从凭据库或连接文件里取。
pub fn resolve(profile: &Profile, service: &str) -> AppResult<Connection> {
    let (base_url, key) = if profile.connection_file.trim().is_empty() {
        (
            profile.base_url.clone(),
            secrets::get(service, profile)?,
        )
    } else {
        read_connection_file(&profile.connection_file)?
    };
    let base_url = base_url.trim().trim_end_matches('/').to_owned();
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err(AppError::Input(
            "接口地址要以 http:// 或 https:// 开头。".into(),
        ));
    }
    let base_url = match profile.provider {
        Provider::Ollama => ollama::root(&base_url).to_owned(),
        _ => base_url,
    };
    let model = profile.model.trim().to_owned();
    Ok(Connection {
        provider: profile.provider,
        base_url,
        model,
        effort: profile.effort,
        fast: profile.fast,
        key: key
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        keep_alive: profile.keep_alive.clone(),
        context: profile.context,
    })
}

/// 连接文件是一个 JSON，里面有 base_url 和 api_key。文件内容不进任何出错信息。
fn read_connection_file(path: &str) -> AppResult<(String, Option<String>)> {
    let path = expand_env(path.trim());
    let raw = fs::read_to_string(&path)
        .map_err(|error| AppError::Input(format!("读不了连接文件 {path}：{error}")))?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| AppError::Input(format!("连接文件 {path} 不是合法的 JSON。")))?;
    let field = |names: [&str; 2]| {
        names
            .iter()
            .find_map(|name| value.get(*name).and_then(Value::as_str))
            .map(str::to_owned)
    };
    let base_url = field(["base_url", "baseUrl"])
        .ok_or_else(|| AppError::Input(format!("连接文件 {path} 里没有 base_url。")))?;
    Ok((base_url, field(["api_key", "apiKey"])))
}

/// 把路径里 %LOCALAPPDATA% 这样的写法换成环境变量的值；认不出的原样留着。
pub fn expand_env(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => {
                out.push_str(&rest[..start]);
                out.push_str(&value);
            }
            _ => out.push_str(&rest[..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn require_key(connection: &Connection) -> AppResult<&str> {
    connection
        .key
        .as_deref()
        .ok_or_else(|| AppError::Input("这个服务还没有填密钥，到设置里填上再试。".into()))
}

pub(crate) fn require_model(connection: &Connection) -> AppResult<&str> {
    if connection.model.is_empty() {
        return Err(AppError::Input(
            "这个服务还没有填模型名，在窗口上方的“模型”里选一个。".into(),
        ));
    }
    Ok(&connection.model)
}

/// 等到这次请求被取消。发送端没了（请求已经收尾）就一直等下去。
pub(crate) async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// 从出错的响应体里取出一句能看的话，最多 300 个字。
pub(crate) fn error_detail(body: &str) -> String {
    let message = serde_json::from_str::<Value>(body).ok().and_then(|value| {
        let error = value.get("error").unwrap_or(&value);
        error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .map(str::to_owned)
    });
    let detail = message.unwrap_or_else(|| body.trim().to_owned());
    let mut short: String = detail.chars().take(300).collect();
    if detail.chars().count() > 300 {
        short.push('…');
    }
    short
}

pub(crate) async fn failure(response: reqwest::Response) -> AppError {
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    AppError::ModelHttp {
        status,
        detail: error_detail(&body),
    }
}

async fn request(http: &Client, connection: &Connection, prompt: &Prompt) -> AppResult<RequestBuilder> {
    match connection.provider {
        Provider::Openai => openai::request(http, connection, prompt),
        Provider::Google => google::request(http, connection, prompt),
        Provider::Anthropic => anthropic::request(http, connection, prompt),
        Provider::Ollama => ollama::request(http, connection, prompt).await,
        Provider::Compatible => compat::request(http, connection, prompt),
    }
}

fn decode(provider: Provider, event: &SseEvent) -> Vec<Step> {
    match provider {
        Provider::Openai => openai::decode(event),
        Provider::Google => google::decode(event),
        Provider::Anthropic => anthropic::decode(event),
        Provider::Ollama => ollama::decode(event),
        Provider::Compatible => compat::decode(event),
    }
}

/// 把一批流式事件的结果并进这次请求的状态里。
#[derive(Default)]
struct Progress {
    text: String,
    truncated: bool,
    refused: Option<String>,
}

impl Progress {
    fn apply(&mut self, steps: Vec<Step>, on_text: &mut impl FnMut(&str)) -> AppResult<()> {
        for step in steps {
            match step {
                Step::Text(piece) => {
                    on_text(&piece);
                    self.text.push_str(&piece);
                }
                Step::Done => {}
                Step::Truncated => self.truncated = true,
                Step::Refused(reason) => self.refused = Some(reason),
                Step::Failed(message) => {
                    return Err(AppError::Model(format!("模型服务中途报错：{message}")))
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> AppResult<Outcome> {
        if let Some(reason) = self.refused {
            return Err(AppError::Model(if reason.is_empty() {
                "模型拒绝了这次请求。".into()
            } else {
                format!("模型拒绝了这次请求：{reason}")
            }));
        }
        if self.text.trim().is_empty() {
            return Err(AppError::Model(if self.truncated {
                "模型把输出额度都用在思考上了，没有写出内容。把思考强度调低再试。".into()
            } else {
                "模型没有返回内容。".into()
            }));
        }
        Ok(Outcome {
            text: self.text,
            truncated: self.truncated,
        })
    }
}

/// 向模型发一次请求，边收边把文字交给 on_text，最后返回完整的文字。
pub async fn stream_text(
    http: &Client,
    connection: &Connection,
    prompt: &Prompt,
    mut on_text: impl FnMut(&str),
    cancel: &mut watch::Receiver<bool>,
) -> AppResult<Outcome> {
    let send = async {
        let response = request(http, connection, prompt).await?.send().await?;
        // Claude 的 Fast 限额和普通的分开算。用完或太忙时改按普通速度再发一次，译文不至于出不来。
        // OpenAI 的两种共用限额，太忙时由服务端自己退回普通速度。
        let fast = connection.fast && connection.provider == Provider::Anthropic;
        if fast && matches!(response.status().as_u16(), 429 | 529) {
            let standard = Connection { fast: false, ..connection.clone() };
            return Ok(request(http, &standard, prompt).await?.send().await?);
        }
        AppResult::Ok(response)
    };
    let mut response = tokio::select! {
        response = send => response?,
        _ = cancelled(cancel) => return Err(AppError::Cancelled),
    };
    if !response.status().is_success() {
        return Err(failure(response).await);
    }

    let mut parser = match connection.provider {
        Provider::Ollama => SseParser::lines(),
        _ => SseParser::default(),
    };
    let mut progress = Progress::default();
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk?,
            _ = cancelled(cancel) => return Err(AppError::Cancelled),
        };
        let Some(chunk) = chunk else { break };
        for event in parser.push(&chunk) {
            progress.apply(decode(connection.provider, &event), &mut on_text)?;
        }
    }
    if let Some(event) = parser.finish() {
        progress.apply(decode(connection.provider, &event), &mut on_text)?;
    }
    progress.finish()
}

/// 服务列出来的一个模型。只照搬接口说了的，没说的留空，怎么筛由界面定。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ModelInfo {
    pub id: String,
    /// 给人看的名字。
    pub name: Option<String>,
    /// 能不能生成文字。
    pub text: Option<bool>,
    /// 服务已经宣布要停用。
    pub deprecated: bool,
    /// 停用的日期，如 2027-01-14。
    pub retires: Option<String>,
    /// 发布时间，Unix 秒。
    pub created: Option<i64>,
}

/// 这份连接是谁的：接口、地址、密钥有一样不同，结果就不同。界面用它区分各账号的模型列表。
/// 密钥只参与散列，推不回去。
pub fn scope(connection: &Connection) -> String {
    let parts = (connection.provider, &connection.base_url, &connection.key);
    let digest = Sha256::digest(serde_json::to_vec(&parts).unwrap_or_default());
    digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

/// 向服务要一份可用模型的列表。
pub async fn list_models(http: &Client, connection: &Connection) -> AppResult<Vec<ModelInfo>> {
    let url = format!("{}/models", connection.base_url);
    let request = match connection.provider {
        Provider::Openai => http.get(&url).bearer_auth(require_key(connection)?),
        Provider::Ollama => return ollama::list_models(http, connection).await,
        Provider::Compatible => match &connection.key {
            Some(key) => http.get(&url).bearer_auth(key),
            None => http.get(&url),
        },
        Provider::Google => http
            .get(&url)
            .query(&[("pageSize", "1000")])
            .header("x-goog-api-key", require_key(connection)?),
        Provider::Anthropic => http
            .get(&url)
            .query(&[("limit", "1000")])
            .header("x-api-key", require_key(connection)?)
            .header("anthropic-version", anthropic::VERSION),
    };
    let response = request.timeout(Duration::from_secs(20)).send().await?;
    if !response.status().is_success() {
        return Err(failure(response).await);
    }
    let value: Value = response.json().await?;
    read_models(connection.provider, &value)
}

fn read_models(provider: Provider, value: &Value) -> AppResult<Vec<ModelInfo>> {
    let list = if provider == Provider::Google { "models" } else { "data" };
    let items = value
        .get(list)
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::Model("服务返回的不是模型列表，检查接口类型和地址。".into()))?;
    Ok(items.iter().filter_map(|item| read_model(provider, item)).collect())
}

fn read_model(provider: Provider, item: &Value) -> Option<ModelInfo> {
    let text = |field: &str| {
        item.get(field)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    Some(match provider {
        Provider::Google => ModelInfo {
            id: text("name")?.trim_start_matches("models/").to_owned(),
            name: text("displayName"),
            text: item
                .get("supportedGenerationMethods")
                .and_then(Value::as_array)
                .map(|methods| methods.iter().any(|method| method == "generateContent")),
            ..ModelInfo::default()
        },
        Provider::Anthropic => ModelInfo {
            id: text("id")?,
            name: text("display_name"),
            text: Some(true),
            deprecated: text("lifecycle").is_some_and(|stage| stage != "active"),
            retires: text("retires_at").map(|time| time.chars().take(10).collect()),
            ..ModelInfo::default()
        },
        Provider::Openai => ModelInfo {
            id: text("id")?,
            deprecated: text("shutdown_date").is_some(),
            retires: text("shutdown_date"),
            created: item.get("created").and_then(Value::as_i64),
            ..ModelInfo::default()
        },
        // Ollama 不走这里，见 ollama::list_models。
        Provider::Compatible | Provider::Ollama => ModelInfo {
            id: text("id")?,
            ..ModelInfo::default()
        },
    })
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub fn connection(provider: Provider, model: &str, effort: Effort) -> Connection {
        let base_url = match provider {
            Provider::Openai => "https://api.openai.com/v1",
            Provider::Google => "https://generativelanguage.googleapis.com/v1beta",
            Provider::Anthropic => "https://api.anthropic.com/v1",
            Provider::Ollama => "http://127.0.0.1:11434",
            Provider::Compatible => "http://127.0.0.1:11434/v1",
        };
        Connection {
            provider,
            base_url: base_url.into(),
            model: model.into(),
            effort,
            fast: false,
            key: Some("test-key".into()),
            keep_alive: String::new(),
            context: 0,
        }
    }

    pub fn prompt(json: bool) -> Prompt {
        Prompt {
            system: "SYSTEM".into(),
            user: "USER".into(),
            json,
        }
    }

    pub fn event(data: &str) -> SseEvent {
        SseEvent {
            event: None,
            data: data.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    #[test]
    fn env_variables_in_paths_are_expanded() {
        std::env::set_var("TRANSDESK_TEST_DIR", r"C:\Data");
        assert_eq!(
            expand_env(r"%TRANSDESK_TEST_DIR%\LocalModel\client.json"),
            r"C:\Data\LocalModel\client.json"
        );
        assert_eq!(expand_env(r"C:\plain\path.json"), r"C:\plain\path.json");
        assert_eq!(
            expand_env(r"%TRANSDESK_NO_SUCH_VAR%\x"),
            r"%TRANSDESK_NO_SUCH_VAR%\x"
        );
        assert_eq!(expand_env("50% done"), "50% done");
    }

    #[test]
    fn connection_file_supplies_address_and_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("client.json");
        fs::write(
            &path,
            "\u{feff}{\"base_url\": \"http://192.0.2.10:11434/v1/\", \"api_key\": \" secret \"}",
        )
        .unwrap();
        let profile = Profile {
            id: "ollama".into(),
            provider: Provider::Compatible,
            base_url: "http://ignored".into(),
            model: " qwen3.5:4b ".into(),
            connection_file: path.to_string_lossy().into_owned(),
            ..Profile::default()
        };
        let connection = resolve(&profile, "transdesk-test").unwrap();
        assert_eq!(connection.base_url, "http://192.0.2.10:11434/v1");
        assert_eq!(connection.key.as_deref(), Some("secret"));
        assert_eq!(connection.model, "qwen3.5:4b");
    }

    #[test]
    fn connection_file_errors_never_quote_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("client.json");
        fs::write(&path, "{\"api_key\": \"super-secret\"").unwrap();
        let profile = Profile {
            connection_file: path.to_string_lossy().into_owned(),
            ..Profile::default()
        };
        let message = resolve(&profile, "transdesk-test").unwrap_err().to_string();
        assert!(message.contains("不是合法的 JSON"));
        assert!(!message.contains("super-secret"));
    }

    #[test]
    fn address_must_be_http() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("client.json");
        fs::write(&path, "{\"base_url\": \"ftp://example\"}").unwrap();
        let profile = Profile {
            connection_file: path.to_string_lossy().into_owned(),
            ..Profile::default()
        };
        assert!(resolve(&profile, "transdesk-test").is_err());
    }

    #[test]
    fn error_detail_prefers_the_service_message() {
        assert_eq!(
            error_detail(r#"{"error": {"message": "model not found", "type": "x"}}"#),
            "model not found"
        );
        assert_eq!(error_detail(r#"{"error": "unauthorized"}"#), "unauthorized");
        assert_eq!(error_detail("  plain text  "), "plain text");
        assert_eq!(error_detail(&"长".repeat(400)).chars().count(), 301);
    }

    #[test]
    fn progress_reports_refusals_and_empty_answers() {
        let mut sink = |_: &str| {};
        let mut refused = Progress::default();
        refused
            .apply(vec![Step::Text("partial".into()), Step::Refused("cyber".into())], &mut sink)
            .unwrap();
        assert!(refused.finish().unwrap_err().to_string().contains("cyber"));

        let mut empty = Progress::default();
        empty.apply(vec![Step::Truncated, Step::Done], &mut sink).unwrap();
        assert!(empty.finish().unwrap_err().to_string().contains("思考强度"));

        let mut failed = Progress::default();
        assert!(failed.apply(vec![Step::Failed("overloaded".into())], &mut sink).is_err());
    }

    #[test]
    fn progress_collects_text_and_remembers_truncation() {
        let mut seen = String::new();
        let mut progress = Progress::default();
        progress
            .apply(
                vec![Step::Text("你".into()), Step::Text("好".into()), Step::Truncated],
                &mut |piece: &str| seen.push_str(piece),
            )
            .unwrap();
        let outcome = progress.finish().unwrap();
        assert_eq!((outcome.text.as_str(), outcome.truncated), ("你好", true));
        assert_eq!(seen, "你好");
    }

    #[tokio::test]
    async fn claude_retries_at_standard_speed_when_fast_is_used_up() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut connection = testing::connection(Provider::Anthropic, "claude-opus-5-5", Effort::Low);
        connection.base_url = format!("http://{}", listener.local_addr().unwrap());
        connection.fast = true;
        let server = std::thread::spawn(move || {
            ["429 Too Many Requests", "200 OK"].map(|status| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let reply = r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"你好"}}"#;
                write!(stream, "HTTP/1.1 {status}\r\nconnection: close\r\n\r\n{reply}\n\n").unwrap();
                serde_json::from_slice::<Value>(&body).unwrap()["speed"].clone()
            })
        });

        let http = Client::builder().no_proxy().build().unwrap();
        let (_keep, mut cancel) = watch::channel(false);
        let outcome = stream_text(&http, &connection, &testing::prompt(false), |_| {}, &mut cancel)
            .await
            .unwrap();
        assert_eq!(outcome.text, "你好");
        assert_eq!(server.join().unwrap(), [json!("fast"), Value::Null]);
    }

    #[test]
    fn model_lists_keep_what_each_service_says() {
        let read = |provider, value| read_models(provider, &value).unwrap();

        let openai = read(
            Provider::Openai,
            json!({"data": [
                {"id": "gpt-b", "created": 20, "shutdown_date": null},
                {"id": "gpt-a", "created": 10, "shutdown_date": "2027-01-14"}
            ]}),
        );
        assert_eq!((openai[0].id.as_str(), openai[0].created, openai[0].deprecated), ("gpt-b", Some(20), false));
        assert_eq!(openai[0].text, None, "OpenAI 不说明模型能做什么");
        assert!(openai[1].deprecated);
        assert_eq!(openai[1].retires.as_deref(), Some("2027-01-14"));

        let google = read(
            Provider::Google,
            json!({"models": [
                {"name": "models/gemini-x", "displayName": "Gemini X", "supportedGenerationMethods": ["generateContent"]},
                {"name": "models/embed-y", "supportedGenerationMethods": ["embedContent"]},
                {"name": "models/gemini-z"}
            ]}),
        );
        assert_eq!((google[0].id.as_str(), google[0].name.as_deref()), ("gemini-x", Some("Gemini X")));
        assert_eq!([google[0].text, google[1].text, google[2].text], [Some(true), Some(false), None]);

        let anthropic = read(
            Provider::Anthropic,
            json!({"data": [
                {"id": "claude-b", "display_name": "Claude B", "lifecycle": "active", "retires_at": null},
                {"id": "claude-a", "lifecycle": "deprecated", "retires_at": "2027-01-22T00:00:00Z"}
            ]}),
        );
        assert_eq!((anthropic[0].id.as_str(), anthropic[0].deprecated), ("claude-b", false));
        assert_eq!((anthropic[1].deprecated, anthropic[1].retires.as_deref()), (true, Some("2027-01-22")));
    }

    #[test]
    fn a_reply_that_is_not_a_list_is_an_error() {
        assert!(read_models(Provider::Compatible, &json!({"data": []})).unwrap().is_empty());
        assert!(read_models(Provider::Compatible, &json!({"status": "ok"})).is_err());
    }

    #[test]
    fn scope_changes_with_the_account_but_not_with_the_model() {
        let one = testing::connection(Provider::Compatible, "a", Effort::Low);
        let same = testing::connection(Provider::Compatible, "b", Effort::High);
        assert_eq!(scope(&one), scope(&same));
        let mut other = one.clone();
        other.key = Some("other-key".into());
        assert_ne!(scope(&one), scope(&other));
        other.key = None;
        assert_ne!(scope(&one), scope(&other));
        let mut moved = one.clone();
        moved.base_url = "http://192.0.2.10/v1".into();
        assert_ne!(scope(&one), scope(&moved));
    }
}
