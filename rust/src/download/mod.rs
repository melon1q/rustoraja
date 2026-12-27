//! 外部ダウンローダーによる楽曲のダウンロード

mod download_request;
mod downloaded_chart_validator;
pub mod downloader_error;
mod song_download_service;

use std::path::Path;

use log::warn;

pub use download_request::DownloadRequest;
pub use downloader_error::DownloaderError;
pub use song_download_service::{Event, SongDownloadService, SubmitResult};

use crate::java_path;
use crate::tool::{Tool, tool_registry};

/// `root` が tools の場合に、直下の有効なダウンローダーを列挙する
pub fn discover(root: &Path) -> Vec<Tool> {
    let base = java_path::normalize(&java_path::absolute(root));
    let parent = base
        .parent()
        .filter(|_| base.ends_with(tool_registry::DIRECTORY));
    let Some(parent) = parent else {
        return Vec::new();
    };
    let entries = tool_registry::discover(parent).unwrap_or_else(|error| {
        warn!("ダウンローダーの一覧を取得できません: {error}");
        Vec::new()
    });
    let tools = entries.into_iter().filter_map(|entry| entry.tool.ok());
    tools
        .filter(|tool| {
            tool.lifecycle == tool_registry::Lifecycle::Persistent
                && tool.supports("song.download", 1)
        })
        .collect()
}

/// ダウンローダーを ID で探す
pub fn find(root: &Path, id: &str) -> Option<Tool> {
    discover(root).into_iter().find(|tool| tool.id == id)
}
