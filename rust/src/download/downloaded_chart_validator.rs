//! `download` の応答で返された譜面ファイルを検証し、楽曲データベースを更新すべきフォルダを求める。
//!
//! - 楽曲ルート配下にある通常ファイルで、拡張子が譜面ファイルのものだけを対象にする
//! - 本体が計算したハッシュが要求と一致するファイルが1つ以上なければ拒否する

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use log::warn;
use md5::Md5;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::downloader_error::HOST_REJECTED;
use super::{DownloadRequest, DownloaderError};
use crate::bms::model::to_hex;

const CHART_EXTENSIONS: [&str; 5] = [".bms", ".bme", ".bml", ".pms", ".bmson"];
const MAX_FILES: usize = 10_000;
const MAX_CHART_BYTES: u64 = 64 << 20;

struct Root {
    configured: PathBuf,
    real: PathBuf,
}

fn rejected(message: &str) -> DownloaderError {
    DownloaderError::new(HOST_REJECTED, message)
}

/// 更新するフォルダを、楽曲ルートの設定と同じ表記(相対ルートなら相対パス)で返す
pub(super) fn validate(
    result: &Value,
    bmsroot: &[String],
    request: &DownloadRequest,
) -> Result<Vec<String>, DownloaderError> {
    let files = result.get("files").and_then(Value::as_array);
    let files = files.ok_or_else(|| rejected("応答に files がありません"))?;
    if files.len() > MAX_FILES {
        return Err(rejected("files の数が多すぎます"));
    }
    let roots = real_roots(bmsroot);
    if roots.is_empty() {
        return Err(rejected("楽曲ルートフォルダが登録されていません"));
    }
    let (mut folders, mut matched) = (Vec::new(), false);
    for (folder, file) in accept_files(files, &roots) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
        matched = matched || matches_hash(&file, request).unwrap_or(false);
    }
    if matched {
        Ok(folders)
    } else {
        Err(rejected("要求した譜面が見つかりません"))
    }
}

/// `library/added` 通知の `files` から、楽曲データベースへ登録するフォルダを求める。
/// [`validate`] と同じ条件でファイルを選ぶが、要求がないためハッシュは照合しない
pub(super) fn added_folders(params: &Value, bmsroot: &[String]) -> Vec<String> {
    let files = params.get("files").and_then(Value::as_array);
    let Some(files) = files.filter(|files| files.len() <= MAX_FILES) else {
        warn!("library/added の files が不正なため無視します");
        return Vec::new();
    };
    let mut folders = Vec::new();
    for (folder, _) in accept_files(files, &real_roots(bmsroot)) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// 受け付けたファイルの、設定と同じ表記のフォルダと実パス
fn accept_files(files: &[Value], roots: &[Root]) -> Vec<(String, PathBuf)> {
    let accept = |file: &Value| {
        let result = accept_file(file, roots);
        result
            .inspect_err(|reason| {
                warn!("ダウンローダーが返したファイルを登録しません: {file} : {reason}");
            })
            .ok()
    };
    files.iter().filter_map(accept).collect()
}

fn accept_file(file: &Value, roots: &[Root]) -> Result<(String, PathBuf), &'static str> {
    let file = file.as_str();
    let file = file.filter(|file| !file.is_empty() && !file.contains('\0'));
    let path = Path::new(file.ok_or("パスが文字列ではありません")?);
    if !path.is_absolute() {
        return Err("絶対パスではありません");
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    if !CHART_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(extension))
    {
        return Err("譜面ファイルではありません");
    }
    if !path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err("通常のファイルではありません");
    }
    let real = path.canonicalize().map_err(|_| "実パスを取得できません")?;
    let folder = real.parent().unwrap_or(&real);
    let folder = roots.iter().find_map(|root| {
        let relative = folder.strip_prefix(&root.real).ok()?;
        let folder = root.configured.join(relative);
        // 楽曲ルートの直下では末尾の区切り文字を付けない
        Some(folder.components().collect::<PathBuf>())
    });
    let folder = folder.ok_or("楽曲ルートの外にあります")?;
    Ok((folder.to_string_lossy().into_owned(), real))
}

/// 存在しないルートは対象外
fn real_roots(bmsroot: &[String]) -> Vec<Root> {
    let roots = bmsroot.iter().filter(|root| !root.trim().is_empty());
    let root = |root: &String| {
        let configured = PathBuf::from(root);
        let real = configured.canonicalize().ok()?;
        Some(Root { configured, real })
    };
    roots.filter_map(root).collect()
}

fn matches_hash(file: &Path, request: &DownloadRequest) -> io::Result<bool> {
    let file = File::open(file)?;
    if file.metadata()?.len() > MAX_CHART_BYTES {
        return Ok(false);
    }
    let mut file = file.take(MAX_CHART_BYTES);
    Ok(if let Some(sha256) = request.sha256() {
        let mut digest = Sha256::new();
        io::copy(&mut file, &mut digest)?;
        to_hex(&digest.finalize()) == sha256
    } else {
        let mut digest = Md5::new();
        io::copy(&mut file, &mut digest)?;
        request.md5() == Some(&to_hex(&digest.finalize()))
    })
}
