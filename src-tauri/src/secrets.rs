//! 每条服务只存一把密钥，和它适用的接口、地址一起写进 Windows 凭据库。
//! 旧版只按服务 id 找密钥，不能把新格式放在旧版会直接当成密码发送的位置。

use serde::{Deserialize, Serialize};

use crate::{
    error::{AppError, AppResult},
    settings::{Profile, Provider},
};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyTarget {
    provider: Provider,
    base_url: String,
}

impl KeyTarget {
    fn for_profile(profile: &Profile) -> Self {
        Self {
            provider: profile.provider,
            base_url: profile.base_url.trim().trim_end_matches('/').to_owned(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SavedKey {
    target: KeyTarget,
    key: String,
}

impl SavedKey {
    fn for_profile(self, profile: &Profile) -> Option<String> {
        (profile.connection_file.trim().is_empty()
            && self.target == KeyTarget::for_profile(profile))
        .then_some(self.key)
    }
}

fn entry(service: &str, id: &str) -> AppResult<keyring::Entry> {
    Ok(keyring::Entry::new(&format!("{service}.bound"), id)?)
}

fn legacy(service: &str, id: &str) -> AppResult<keyring::Entry> {
    Ok(keyring::Entry::new(service, id)?)
}

fn read(entry: &keyring::Entry) -> AppResult<Option<String>> {
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Secret(error)),
    }
}

fn saved(service: &str, id: &str) -> AppResult<Option<SavedKey>> {
    read(&entry(service, id)?)?
        .map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|_| AppError::Input("存的密钥无法读取，请重新填写。".into()))
        })
        .transpose()
}

/// 给界面看绑定到哪里。旧版没有记录地址，只有用户明确确认后才能绑定。
pub fn target(service: &str, id: &str) -> AppResult<serde_json::Value> {
    if let Some(saved) = saved(service, id)? {
        return Ok(serde_json::to_value(saved.target)?);
    }
    Ok(if read(&legacy(service, id)?)?.is_some() {
        serde_json::json!("legacy")
    } else {
        serde_json::Value::Null
    })
}

pub fn get(service: &str, profile: &Profile) -> AppResult<Option<String>> {
    Ok(saved(service, &profile.id)?.and_then(|saved| saved.for_profile(profile)))
}

pub fn set(service: &str, profile: &Profile, secret: &str) -> AppResult<KeyTarget> {
    let secret = secret.trim();
    if secret.is_empty() {
        return Err(AppError::Input("密钥是空的。".into()));
    }
    let target = KeyTarget::for_profile(profile);
    if !profile.connection_file.trim().is_empty()
        || !reqwest::Url::parse(&target.base_url)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
    {
        return Err(AppError::Input("请先填好接口地址，再保存密钥。".into()));
    }
    let saved = SavedKey {
        target,
        key: secret.to_owned(),
    };
    entry(service, &profile.id)?.set_password(&serde_json::to_string(&saved)?)?;
    remove(&legacy(service, &profile.id)?)?;
    Ok(saved.target)
}

pub fn bind_legacy(service: &str, profile: &Profile) -> AppResult<KeyTarget> {
    let key = read(&legacy(service, &profile.id)?)?
        .ok_or_else(|| AppError::Input("找不到旧版密钥，请重新填写。".into()))?;
    set(service, profile, &key)
}

fn remove(entry: &keyring::Entry) -> AppResult<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Secret(error)),
    }
}

pub fn delete(service: &str, profile_id: &str) -> AppResult<()> {
    remove(&legacy(service, profile_id)?)?;
    remove(&entry(service, profile_id)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "用独立的临时 Windows 凭据验证升级和换地址"]
    fn isolated_keyring_binding() {
        use crate::providers::resolve;
        let dir = tempfile::tempdir().unwrap();
        let service = format!(
            "com.transdesk.test.{}",
            dir.path().file_name().unwrap().to_string_lossy()
        );
        let profile = Profile {
            id: "fixture".into(),
            provider: Provider::Openai,
            base_url: "https://one.example/v1".into(),
            ..Profile::default()
        };

        struct Cleanup<'a>(&'a str, &'a str);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                delete(self.0, self.1).unwrap();
            }
        }
        let _cleanup = Cleanup(&service, &profile.id);
        legacy(&service, &profile.id)
            .unwrap()
            .set_password("fixture-only")
            .unwrap();
        assert_eq!(target(&service, &profile.id).unwrap(), "legacy");
        assert!(resolve(&profile, &service).unwrap().key.is_none());
        bind_legacy(&service, &profile).unwrap();
        assert!(read(&legacy(&service, &profile.id).unwrap())
            .unwrap()
            .is_none());
        assert_eq!(
            target(&service, &profile.id).unwrap(),
            serde_json::json!({
                "provider": "openai", "baseUrl": "https://one.example/v1"
            })
        );
        let local = Profile {
            provider: Provider::Ollama,
            base_url: "http://127.0.0.1:11434".into(),
            ..profile.clone()
        };
        assert!(resolve(&local, &service).unwrap().key.is_none());
        assert!(resolve(&profile, &service).unwrap().key.is_some());
        set(&service, &local, "replacement").unwrap();
        assert!(resolve(&profile, &service).unwrap().key.is_none());
        assert!(resolve(&local, &service).unwrap().key.is_some());
        delete(&service, &profile.id).unwrap();
        assert!(resolve(&local, &service).unwrap().key.is_none());
    }

    #[test]
    fn saved_key_requires_the_same_provider_and_entire_address() {
        let profile = Profile {
            provider: Provider::Openai,
            base_url: " https://one.example/v1/ ".into(),
            ..Profile::default()
        };
        let saved = || SavedKey {
            target: KeyTarget::for_profile(&profile),
            key: "fixture".into(),
        };
        let mut other = profile.clone();
        other.base_url = "https://one.example/v1".into();
        other.model = "another".into();
        assert_eq!(saved().for_profile(&other).as_deref(), Some("fixture"));
        for url in [
            "http://one.example/v1",
            "https://two.example/v1",
            "https://one.example:8000/v1",
            "https://one.example/v2",
        ] {
            other.base_url = url.into();
            assert!(saved().for_profile(&other).is_none());
        }
        for provider in [
            Provider::Ollama,
            Provider::Compatible,
            Provider::Anthropic,
            Provider::Google,
        ] {
            other = Profile {
                provider,
                ..profile.clone()
            };
            assert!(saved().for_profile(&other).is_none());
        }
        other = Profile {
            connection_file: "file.json".into(),
            ..profile.clone()
        };
        assert!(saved().for_profile(&other).is_none());
    }
}
