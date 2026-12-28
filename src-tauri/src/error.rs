use thiserror::Error;

/// 后端所有会让作者看到的失败。文字直接显示在界面上，所以写成能看懂的中文。
#[derive(Debug, Error)]
pub enum AppError {
    #[error("读写本机文件失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("{}", describe_network(.0))]
    Http(reqwest::Error),
    #[error("Windows 凭据库出错：{0}")]
    Secret(#[from] keyring::Error),
    #[error("数据格式不对：{0}")]
    Json(#[from] serde_json::Error),
    #[error("已取消")]
    Cancelled,
    #[error("{}", describe_status(*.status, .detail))]
    ModelHttp { status: u16, detail: String },
    /// 设置或输入本身有问题，改了就能好。
    #[error("{0}")]
    Input(String),
    /// 本机识字没做成。
    #[error("{0}")]
    Ocr(String),
    /// 模型答了，但答得没法用。
    #[error("{0}")]
    Model(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl From<reqwest::Error> for AppError {
    fn from(error: reqwest::Error) -> Self {
        // 地址里不放密钥，但出错信息里也不必带上完整地址。
        Self::Http(error.without_url())
    }
}

fn describe_network(error: &reqwest::Error) -> String {
    if error.is_connect() {
        "连不上模型服务，检查接口地址和网络。".into()
    } else if error.is_timeout() {
        "模型服务太久没有回应。".into()
    } else {
        format!("网络请求失败：{error}")
    }
}

fn describe_status(status: u16, detail: &str) -> String {
    // Google 的密钥不对时回的是 400，说明里会提到 API key。
    let about_key = status == 400 && detail.to_ascii_lowercase().contains("api key");
    let too_long = status == 400 && detail.contains("context size");
    let lead = match status {
        _ if too_long => "原文太长，超过了这次能用的上下文长度",
        _ if about_key => "模型服务不认这把密钥，或者这把密钥没有权限",
        401 | 403 => "模型服务不认这把密钥，或者这把密钥没有权限",
        404 => "接口地址或模型名不对",
        429 => "模型服务限流，或者额度用完了",
        500..=599 => "模型服务暂时不可用",
        _ => "模型服务拒绝了这次请求",
    };
    if detail.is_empty() {
        format!("{lead}（HTTP {status}）。")
    } else {
        format!("{lead}（HTTP {status}）：{detail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_messages_name_the_likely_cause() {
        let unauthorized = AppError::ModelHttp {
            status: 401,
            detail: "invalid api key".into(),
        };
        assert_eq!(
            unauthorized.to_string(),
            "模型服务不认这把密钥，或者这把密钥没有权限（HTTP 401）：invalid api key"
        );
        let missing = AppError::ModelHttp {
            status: 404,
            detail: String::new(),
        };
        assert_eq!(missing.to_string(), "接口地址或模型名不对（HTTP 404）。");
        let google_key = AppError::ModelHttp {
            status: 400,
            detail: "API key not valid. Please pass a valid API key.".into(),
        };
        assert!(google_key.to_string().starts_with("模型服务不认这把密钥"));
        let too_long = AppError::ModelHttp {
            status: 400,
            detail: "request (5513 tokens) exceeds the available context size (4096 tokens)".into(),
        };
        assert!(too_long.to_string().starts_with("原文太长"));
        let bad_request = AppError::ModelHttp {
            status: 400,
            detail: "Unknown field".into(),
        };
        assert!(bad_request.to_string().starts_with("模型服务拒绝了这次请求"));
    }
}
