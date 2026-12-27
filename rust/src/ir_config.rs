use std::fmt;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use log::warn;
use serde::{Deserialize, Serialize};

use crate::Validatable;
use crate::ir::ir_connection_manager;

/// IR の設定。ID とパスワードは暗号化した形で保存する
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IrConfig {
    pub irname: String,
    userid: String,
    cuserid: String,
    password: String,
    cpassword: String,
    /// IR 送信。[`IrConfig::SEND_ALWAYS`] など
    pub irsend: i32,
    /// IR からスコアを取り込むか
    pub importscore: bool,
    pub sync_review_level: bool,
    pub sync_favorite: bool,
    /// IR のライバルを取り込むか
    pub importrival: bool,
}

impl Default for IrConfig {
    fn default() -> Self {
        Self {
            irname: String::new(),
            userid: String::new(),
            cuserid: String::new(),
            password: String::new(),
            cpassword: String::new(),
            irsend: Self::SEND_ALWAYS,
            importscore: false,
            sync_review_level: false,
            sync_favorite: false,
            importrival: true,
        }
    }
}

/// パスワードをログに残さない
impl fmt::Debug for IrConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IrConfig")
            .field("irname", &self.irname)
            .field("irsend", &self.irsend)
            .finish_non_exhaustive()
    }
}

impl IrConfig {
    pub const SEND_ALWAYS: i32 = 0;
    pub const SEND_COMPLETE_SONG: i32 = 1;
    pub const SEND_UPDATE_SCORE: i32 = 2;

    pub fn new(irname: &str) -> Self {
        Self {
            irname: irname.into(),
            ..Self::default()
        }
    }

    pub fn userid(&self) -> String {
        read(&self.userid, &self.cuserid)
    }

    pub fn set_userid(&mut self, userid: &str) {
        userid.clone_into(&mut self.userid);
        if userid.is_empty() {
            self.cuserid.clear();
        }
        self.validate();
    }

    pub fn password(&self) -> String {
        read(&self.password, &self.cpassword)
    }

    pub fn set_password(&mut self, password: &str) {
        password.clone_into(&mut self.password);
        if password.is_empty() {
            self.cpassword.clear();
        }
        self.validate();
    }
}

impl Validatable for IrConfig {
    fn validate(&mut self) -> bool {
        if self.irname.is_empty() || !ir_connection_manager::is_available(&self.irname) {
            return false;
        }
        self.irsend = self
            .irsend
            .clamp(Self::SEND_ALWAYS, Self::SEND_UPDATE_SCORE);
        for (plain, encrypted) in [
            (&mut self.userid, &mut self.cuserid),
            (&mut self.password, &mut self.cpassword),
        ] {
            if !plain.is_empty() {
                *encrypted = encrypt(plain);
                plain.clear();
            }
        }
        true
    }
}

const KEY: &[u8; 16] = b"0123456789abcdef";
const BLOCK: usize = 16;

fn read(plain: &str, encrypted: &str) -> String {
    if encrypted.is_empty() {
        return plain.into();
    }
    decrypt(encrypted).unwrap_or_else(|| {
        warn!("IR の設定を復号できませんでした");
        plain.into()
    })
}

/// AES/ECB/PKCS5Padding を Base64 にしたもの
fn encrypt(source: &str) -> String {
    let cipher = Aes128::new(KEY.into());
    let padding = BLOCK - source.len() % BLOCK;
    let mut bytes = source.as_bytes().to_vec();
    bytes.resize(source.len() + padding, padding as u8);
    for block in bytes.as_chunks_mut::<BLOCK>().0 {
        cipher.encrypt_block(block.into());
    }
    STANDARD.encode(bytes)
}

fn decrypt(encrypted: &str) -> Option<String> {
    let cipher = Aes128::new(KEY.into());
    let mut bytes = STANDARD.decode(encrypted).ok()?;
    if bytes.len() % BLOCK != 0 {
        return None;
    }
    for block in bytes.as_chunks_mut::<BLOCK>().0 {
        cipher.decrypt_block(block.into());
    }
    let padding = usize::from(*bytes.last()?);
    let length = bytes.len().checked_sub(padding)?;
    let valid = (1..=BLOCK).contains(&padding)
        && bytes[length..]
            .iter()
            .all(|&byte| usize::from(byte) == padding);
    if !valid {
        return None;
    }
    bytes.truncate(length);
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypts_like_java() {
        // Cipher.getInstance("AES") で作った値
        assert_eq!(encrypt("player"), "NGZcErrFMuD47ohZgTQxBw==");
        assert_eq!(
            encrypt("0123456789abcdef"),
            "cnJ+iB7c/QEApxhoeQm1ZTdyIuBhqSTFkc2cJ+oWPtQ="
        );
        for text in ["", "a", "パスワード", "0123456789abcdef"] {
            assert_eq!(decrypt(&encrypt(text)).as_deref(), Some(text));
        }
        assert_eq!(decrypt("AAAA"), None);
        assert_eq!(decrypt("not base64"), None);
    }
}
