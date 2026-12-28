//! 密钥只放在 Windows 凭据库里，按“应用标识 + 服务 id”存取。
//! 开发版和正式版的应用标识不同，所以两边的密钥互不相干。

use crate::error::{AppError, AppResult};

fn entry(service: &str, profile_id: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(service, profile_id).map_err(AppError::from)
}

pub fn set(service: &str, profile_id: &str, secret: &str) -> AppResult<()> {
    let secret = secret.trim();
    if secret.is_empty() {
        return Err(AppError::Input("密钥是空的。".into()));
    }
    entry(service, profile_id)?.set_password(secret)?;
    Ok(())
}

pub fn get(service: &str, profile_id: &str) -> AppResult<Option<String>> {
    match entry(service, profile_id)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::Secret(error)),
    }
}

pub fn exists(service: &str, profile_id: &str) -> bool {
    get(service, profile_id).ok().flatten().is_some()
}

pub fn delete(service: &str, profile_id: &str) -> AppResult<()> {
    match entry(service, profile_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::Secret(error)),
    }
}
