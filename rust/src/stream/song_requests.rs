use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use crate::graphics::Color;
use crate::main_state::Screen;
use crate::message_queue::MessageScope;
use crate::select::MusicSelector;
use crate::select::bar::{Bar, DirectoryBar};
use crate::select::bar_manager::Target;
use crate::song::SongData;
use crate::{MainContext, MainStateType};

const PIPE: &str = r"\\.\pipe\beatoraja";
const COMMAND: &str = "!!req ";
const MESSAGE_TIME: i64 = 3000;
const TITLE: &str = "Stream Request";

/// パイプで受け取った `!!req (sha256)` の譜面を、選曲画面のフォルダに並べる
pub struct SongRequests {
    received: Receiver<String>,
    notifies: bool,
    max_length: usize,
    /// 表示中のリクエスト
    songs: Vec<SongData>,
    /// まだ表示していないリクエストの sha256。届いた順に並ぶ / Pending requests in arrival order
    pending: Vec<String>,
}

impl SongRequests {
    /// パイプが開けなければ、何も届かない
    pub fn open(main: &MainContext) -> Self {
        let (sender, received) = channel();
        match File::open(PIPE) {
            Ok(pipe) => listen(pipe, sender),
            Err(error) => log::warn!("リクエスト用のパイプを開けません : {error}"),
        }
        Self::new(main, received)
    }

    /// `source` から読む
    pub fn with_source(main: &MainContext, source: impl Read + Send + 'static) -> Self {
        let (sender, received) = channel();
        listen(source, sender);
        Self::new(main, received)
    }

    fn new(main: &MainContext, received: Receiver<String>) -> Self {
        Self {
            received,
            notifies: main.player.notify_request,
            max_length: main.player.max_request_count.max(0) as usize,
            songs: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn is_requested(&self, sha256: &str) -> bool {
        self.songs.iter().any(|song| song.sha256() == sha256)
    }

    fn notify(&self, main: &MainContext, sha256: &str, is_requested: bool) {
        let songs = main.database().songs_by_hashes(&[sha256]);
        let (text, color) = match songs.first() {
            // すでに追加済みなら「追加」とは知らせない / An existing request is not announced as added
            Some(song) if is_requested => {
                let title = song.full_title();
                (format!("{title} はリクエスト済です"), Color::ORANGE)
            }
            Some(song) => {
                let title = song.full_title();
                (format!("リクエスト追加: {title}"), Color::LIME)
            }
            None => {
                let text = "リクエストされた譜面を所持していません";
                (text.to_owned(), Color::ORANGE)
            }
        };
        main.show_message(text, MESSAGE_TIME, color, MessageScope::Everywhere);
    }

    /// 届いたリクエストを知らせ、選曲画面なら表示する。フレームごとに呼ぶ
    pub fn update(
        &mut self,
        main: &mut MainContext,
        selector: &mut MusicSelector,
        current: MainStateType,
    ) {
        while let Ok(sha256) = self.received.try_recv() {
            let is_requested = self.pending.contains(&sha256) || self.is_requested(&sha256);
            if self.notifies {
                self.notify(main, &sha256, is_requested);
            }
            self.pending.push(sha256);
        }
        // 選曲画面でないなら更新しない
        if self.pending.is_empty() || current != selector.kind() {
            return;
        }
        // 溜まってるぶんを届いた順に取得する。上限を超えたら古いものから外す。
        // Pending requests are taken in arrival order; past the limit the oldest are dropped.
        for sha256 in std::mem::take(&mut self.pending) {
            if self.is_requested(&sha256) {
                continue;
            }
            let songs = main.database().songs_by_hashes(&[&sha256]);
            self.songs.extend(songs.into_iter().next());
            if self.songs.len() > self.max_length {
                self.songs.remove(0);
            }
        }
        if !self.songs.is_empty() {
            let mut bar = DirectoryBar::hash(TITLE, self.songs.clone());
            bar.is_sortable = false;
            let bar: Arc<Bar> = bar.into();
            selector.bars.set_append_directory(TITLE, bar);
            selector.update_bar(main, Target::Current);
        }
    }
}

/// 別のスレッドで読む。何も送られてこないパイプの読み込みは中断できない。
/// A read from a silent pipe cannot be interrupted.
fn listen(source: impl Read + Send + 'static, sender: Sender<String>) {
    let read = move || {
        for line in BufReader::new(source).lines() {
            let line = match line {
                Ok(line) => line,
                Err(error) => {
                    log::warn!("リクエスト用のパイプを読めなくなりました : {error}");
                    return;
                }
            };
            log::info!("受信:{line}");
            let mut parts = line.split(COMMAND).skip(1);
            let request = parts
                .next()
                .filter(|sha256| sha256.encode_utf16().count() == 64);
            if let (Some(sha256), None) = (request, parts.next())
                && sender.send(sha256.into()).is_err()
            {
                return;
            }
        }
    };
    let thread = thread::Builder::new()
        .name("stream-pipe".into())
        .spawn(read);
    if let Err(error) = thread {
        log::warn!("リクエストを受け取れません : {error}");
    }
}
