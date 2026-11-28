//! Client-side encrypted key file, experimental NIP-49 profile.
use crate::AuthError;
use nostr::{
    nips::nip49::{EncryptedSecretKey, KeySecurity},
    prelude::*,
};
use std::{
    io::{Read, Write},
    path::Path,
};
const LOG_N: u8 = 16;
fn password_ok(p: &str) -> bool {
    p.chars().count() >= 16 && p.len() <= 256 && !p.chars().any(char::is_control)
}
/// Create an encrypted backup without overwriting an existing file.
pub fn create_client_vault(path: &Path, password: &str) -> Result<Keys, AuthError> {
    if !password_ok(password) {
        return Err(AuthError::Invalid);
    }
    let keys = Keys::generate();
    let encrypted =
        EncryptedSecretKey::new(keys.secret_key(), password, LOG_N, KeySecurity::Unknown)
            .map_err(|_| AuthError::Invalid)?;
    let value = encrypted.to_bech32().map_err(|_| AuthError::Invalid)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut f = tempfile::NamedTempFile::new_in(parent).map_err(|_| AuthError::Invalid)?;
    f.write_all(value.as_bytes())
        .map_err(|_| AuthError::Invalid)?;
    f.as_file().sync_all().map_err(|_| AuthError::Invalid)?;
    f.persist_noclobber(path).map_err(|_| AuthError::Invalid)?;
    Ok(keys)
}
pub fn unlock_client_vault(path: &Path, password: &str) -> Result<Keys, AuthError> {
    if !password_ok(password) {
        return Err(AuthError::Invalid);
    }
    let m = std::fs::symlink_metadata(path).map_err(|_| AuthError::Invalid)?;
    if !m.file_type().is_file() || m.len() > 512 {
        return Err(AuthError::Invalid);
    }
    let mut encoded = String::new();
    std::fs::File::open(path)
        .map_err(|_| AuthError::Invalid)?
        .take(513)
        .read_to_string(&mut encoded)
        .map_err(|_| AuthError::Invalid)?;
    if encoded.len() > 512 || !encoded.starts_with("ncryptsec1") {
        return Err(AuthError::Invalid);
    }
    let encrypted = EncryptedSecretKey::from_bech32(&encoded).map_err(|_| AuthError::Invalid)?;
    if encrypted.log_n() != LOG_N
        || encrypted.to_bech32().map_err(|_| AuthError::Invalid)? != encoded
    {
        return Err(AuthError::Invalid);
    }
    let key = encrypted
        .decrypt_with_max_log_n(password, LOG_N)
        .map_err(|_| AuthError::Invalid)?;
    Ok(Keys::new(key))
}
