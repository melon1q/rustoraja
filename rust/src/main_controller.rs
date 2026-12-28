use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::Utc;

use crate::decide::MusicDecide;
use crate::download::Event;
use crate::external::desktop_actions;
use crate::external::discord_presence::{Activity, DiscordPresence};
use crate::external::obs::ObsController;
use crate::graphics::Color;
use crate::input::keyboard::KeyboardShortcut;
use crate::ir::review_editor::ReviewEditor;
use crate::ir::{IrFavoriteSync, IrReviewSync};
use crate::main_context::{Request, SkinState};
use crate::main_state::{Screen, StateRef};
use crate::message_queue::{Message, MessageScope};
use crate::play::BmsPlayer;
use crate::result::{CourseResult, MusicResult};
use crate::select::bar::Bar;
use crate::select::bar_manager::Target;
use crate::select::{BarManager, MusicSelector, PreviewMusicProcessor};
use crate::skin::SkinType;
use crate::song::song_update_task::Phase;
use crate::song::{ResourceBackfill, SongUpdateQueue, SongUpdateTask};
use crate::stream::SongRequests;
use crate::{BmsPlayerMode, MainContext, MainStateType, Mode};

/// 進み具合のメッセージを書き換える間隔(ms)
const PROGRESS_INTERVAL: i64 = 200;
const DOWNLOAD_STATUS_INTERVAL: i64 = 1000;

/// 画面、スキン、ウィンドウを持つ側。画面の進行は [`MainController`] が決める
pub trait Host {
    /// 画面のスキンを読み込み、[`MainContext::skin`] を設定する
    fn load_skin(&mut self, main: &mut MainContext, screen: &mut dyn Screen, kind: SkinType);

    /// 画面を描き、マウスの操作をスキンに渡す
    fn draw(&mut self, _main: &mut MainContext, _screen: &mut dyn Screen) {}

    /// 画面の上に出した設定画面が、操作を受け取っているか
    fn is_blocking_input(&self) -> bool {
        false
    }

    /// 譜面の「ここが好き」を選ぶ画面を出す
    fn open_review(&mut self, _main: &mut MainContext, _editor: ReviewEditor) {}

    /// ウィンドウ、クリップボード、終了など、アプリ全体の要求
    fn handle(&mut self, main: &mut MainContext, request: Request);
}

/// 起動のしかた
#[derive(Debug, Clone, Default)]
pub struct Launch {
    /// すぐにプレイする譜面。プレイを終えたら終了する
    pub chart: Option<(PathBuf, BmsPlayerMode)>,
    /// 楽曲を更新済みか。まだなら、設定に従って更新する
    pub is_song_updated: bool,
    /// ランチャーで中断した楽曲更新を続ける。中身は [`SongUpdateTask::rebuild_time`]
    pub continued_song_update: Option<Option<i64>>,
}

/// 進み具合を表示するメッセージ
struct ProgressMessage<T> {
    message: Message,
    of: T,
    time: i64,
}

/// アプリケーションのルートクラス。画面を切り替え、裏で進む処理の結果を反映する
pub struct MainController<H> {
    pub main: MainContext,
    pub host: H,
    pub selector: MusicSelector,
    decide: MusicDecide,
    player: BmsPlayer,
    result: MusicResult,
    course_result: CourseResult,
    /// キーコンフィグとスキンの設定の画面。なければ選曲画面に戻る
    pub config_screens: Vec<Box<dyn Screen>>,
    current: Option<MainStateType>,
    is_single_play: bool,
    /// DECIDE/PLAY の間、楽曲データベースへの書き込みを止める
    song_writes_held: Arc<AtomicBool>,
    song_updates: Arc<SongUpdateQueue>,
    /// 楽曲か難易度表が変わり、選曲バーが古くなった
    are_bars_outdated: Arc<AtomicBool>,
    needs_backfill: Arc<AtomicBool>,
    backfill: Option<ResourceBackfill>,
    table_update: Option<JoinHandle<()>>,
    song_message: Option<ProgressMessage<Arc<SongUpdateTask>>>,
    resource_message: Option<ProgressMessage<()>>,
    download_message: Option<ProgressMessage<String>>,
    downloaded_folders: VecDeque<String>,
    requests: Option<SongRequests>,
    obs: Option<ObsController>,
    discord: Option<DiscordPresence>,
    review_sync: Option<IrReviewSync>,
    pub favorite_sync: Option<Arc<IrFavoriteSync>>,
}

/// プレイできない譜面なら、その理由
fn unplayable_reason(main: &MainContext) -> Option<String> {
    let resource = &main.resource;
    let Some(model) = &resource.model else {
        return Some("譜面ファイルを読み込めませんでした".into());
    };
    let mode = model.mode();
    if SkinType::play_skin_type(mode, false).is_none() {
        let name = mode.name();
        return Some(format!("この譜面のキーモードには対応していません : {name}"));
    }
    let is_replay = { resource.play_mode }.is_some_and(|mode| mode.mode == Mode::Replay);
    if is_replay
        && resource.course_models.is_some()
        && !resource.course_replays.is_empty()
        && resource.current_course_replay().is_none()
    {
        return Some("コースリプレイはここまでです".into());
    }
    None
}

fn song_update_text(task: &SongUpdateTask) -> String {
    let progress = task.progress();
    let state = match progress.phase {
        Phase::Queued | Phase::Scanning => format!("  scanning {}", progress.found),
        Phase::Updating | Phase::Waiting => {
            let percent = (progress.ratio().unwrap_or(0.0).max(0.0) * 100.0) as i32;
            format!("  {} / {} ({percent}%)", progress.processed, progress.total)
        }
        Phase::Finishing | Phase::Ended => "  finishing".to_owned(),
    };
    format!("updating folder : {}{state}", task.path().unwrap_or("ALL"))
}

impl<H: Host> MainController<H> {
    pub fn new(main: MainContext, host: H, bars: BarManager, launch: &Launch) -> Self {
        let are_bars_outdated = Arc::new(AtomicBool::new(false));
        let needs_backfill = Arc::new(AtomicBool::new(true));
        let flags = (are_bars_outdated.clone(), needs_backfill.clone());
        let song_updates = SongUpdateQueue::new(move |_, is_completed| {
            flags.0.store(true, Ordering::Release);
            if is_completed {
                flags.1.store(true, Ordering::Release);
            }
        });
        let configs = &main.player.irconfig;
        let database = main.library.database.clone();
        let obs = { main.config.use_obs_ws }.then(|| {
            let obs = ObsController::start(&main.config);
            obs.inspect_err(|error| log::warn!("OBS: could not initialize connection : {error}"))
        });
        let discord = { main.config.use_discord_rpc }.then(DiscordPresence::start);
        let mut selector = MusicSelector::new(&main, bars);
        match PreviewMusicProcessor::new(main.audio.clone()) {
            Ok(preview) => selector.preview = Some(Box::new(preview)),
            Err(error) => log::warn!("プレビューを再生できません : {error}"),
        }
        let mut controller = Self {
            review_sync: IrReviewSync::for_primary(configs, &main.ir),
            favorite_sync: IrFavoriteSync::for_primary(configs, &main.ir, Some(database))
                .map(Arc::new),
            selector,
            decide: MusicDecide::new(),
            player: BmsPlayer::new(),
            result: MusicResult::new(),
            course_result: CourseResult::new(),
            config_screens: Vec::new(),
            current: None,
            is_single_play: launch.chart.is_some(),
            song_writes_held: Arc::default(),
            song_updates: Arc::new(song_updates),
            are_bars_outdated,
            needs_backfill,
            backfill: None,
            table_update: None,
            song_message: None,
            resource_message: None,
            download_message: None,
            downloaded_folders: VecDeque::new(),
            requests: main
                .player
                .enable_request
                .then(|| SongRequests::open(&main)),
            obs: obs.and_then(Result::ok),
            discord: discord.and_then(Result::ok),
            main,
            host,
        };
        if !launch.is_song_updated && controller.main.config.updatesong {
            controller.request_song_update(None, None);
        }
        if let Some(rebuild_time) = launch.continued_song_update {
            controller.request_song_update(None, rebuild_time);
        }
        controller.start(launch);
        controller
    }

    fn start(&mut self, launch: &Launch) {
        self.start_backfill();
        let state = match &launch.chart {
            Some((path, mode)) => {
                let (resource, environment) = self.main.resource_environment();
                if resource.set_bms_file(environment, path, *mode) {
                    MainStateType::Play
                } else {
                    self.main.request(Request::Exit);
                    MainStateType::Config
                }
            }
            None => MainStateType::MusicSelect,
        };
        self.change_state(state);
        let main = &mut self.main;
        let rivals = 1..=main.rivals.rivals().len();
        main.targets.clone_from(&main.player.targetlist);
        main.targets
            .extend(rivals.map(|index| format!("RIVAL_{index}")));
        if !main.ir.is_empty() {
            let text = format!("{} IR Connection Succeed", main.ir.len());
            main.show_message(text, 5000, Color::GREEN, MessageScope::MusicSelect);
        }
        self.process_requests();
    }

    /// 起動に使う `SongRequests` を差し替える
    pub fn set_song_requests(&mut self, requests: SongRequests) {
        self.requests = Some(requests);
    }

    pub fn current_kind(&self) -> Option<MainStateType> {
        self.current
    }

    /// 表示中の画面と、全ての画面が共有するもの
    pub fn current(&mut self) -> Option<(&mut MainContext, &mut dyn Screen)> {
        let (main, screen, _) = self.parts()?;
        Some((main, screen))
    }

    fn parts(&mut self) -> Option<(&mut MainContext, &mut dyn Screen, &mut H)> {
        let screen = match self.current? {
            MainStateType::MusicSelect => &mut self.selector as &mut dyn Screen,
            MainStateType::Decide => &mut self.decide,
            MainStateType::Play => &mut self.player,
            MainStateType::Result => &mut self.result,
            MainStateType::CourseResult => &mut self.course_result,
            kind => {
                let mut screens = self.config_screens.iter_mut();
                &mut **screens.find(|screen| screen.kind() == kind)?
            }
        };
        Some((&mut self.main, screen, &mut self.host))
    }

    /// PLAY に遷移できない場合は、その理由を表示して選曲画面に戻す
    fn playable_state(&mut self, state: MainStateType) -> MainStateType {
        if state != MainStateType::Play {
            return state;
        }
        let Some(problem) = unplayable_reason(&self.main) else {
            return state;
        };
        log::warn!("選曲画面に戻ります : {problem}");
        let scope = MessageScope::Everywhere;
        self.main.show_message(problem, 5000, Color::RED, scope);
        self.main.player.gauge = self.main.resource.original_gauge_option;
        MainStateType::MusicSelect
    }

    pub fn change_state(&mut self, state: MainStateType) {
        let state = self.playable_state(state);
        let is_held = matches!(state, MainStateType::Decide | MainStateType::Play);
        self.song_writes_held.store(is_held, Ordering::Release);
        if state == MainStateType::MusicSelect && self.is_single_play {
            self.main.request(Request::Exit);
        }
        let is_missing = matches!(state, MainStateType::Config | MainStateType::SkinConfig)
            && !{ &self.config_screens }
                .iter()
                .any(|screen| screen.kind() == state);
        if is_missing {
            log::warn!("{} の画面はありません", state.name());
            return;
        }
        // プレイは毎回新しく始める
        if self.current == Some(state) && state != MainStateType::Play {
            return;
        }
        if let Some((main, screen, _)) = self.parts() {
            screen.shutdown(main);
        }
        self.main.skin = SkinState::default();
        if state == MainStateType::Play {
            self.player = BmsPlayer::new();
        }
        self.current = Some(state);
        let Some((main, screen, host)) = self.parts() else {
            return;
        };
        screen.create(main);
        if let Some(kind) = screen.skin_type(main) {
            host.load_skin(main, screen, kind);
        }
        main.timer.restart();
        screen.prepare(main);
        let activity = Activity::of(StateRef { main, screen });
        if let Some(obs) = &self.obs {
            obs.state_changed(state);
        }
        if let (Some(discord), Some(activity)) = (&self.discord, activity) {
            discord.update(activity);
        }
    }

    /// 1 フレーム進める。`now` は現在の時刻(ミリ秒)
    pub fn frame(&mut self, now: i64) {
        let is_new = now > self.main.now;
        self.main.now = now;
        self.main.timer.update();
        if let Some((main, screen, _)) = self.parts() {
            screen.render(main);
        }
        if { &mut self.main.input.shortcuts }.take(KeyboardShortcut::OpenReviewReactions) {
            self.main.request(Request::OpenReviewReactions);
        }
        self.process_requests();
        // 設定画面を閉じるフレームの操作も、画面に渡さない
        let was_blocking = self.host.is_blocking_input();
        if let Some((main, screen, host)) = self.parts() {
            host.draw(main, screen);
        }
        self.process_downloads();
        if is_new {
            if !was_blocking
                && !self.host.is_blocking_input()
                && let Some((main, screen, _)) = self.parts()
            {
                screen.input(main);
            }
            self.process_requests();
            self.update_background_work();
        }
    }

    fn process_requests(&mut self) {
        loop {
            let requests = self.main.take_requests();
            if requests.is_empty() {
                return;
            }
            for request in requests {
                self.process(request);
            }
        }
    }

    fn process(&mut self, request: Request) {
        match request {
            Request::ChangeState(state) => self.change_state(state),
            Request::UpdateSong(path) => self.update_song(&path.to_string_lossy()),
            Request::UpdateTable(bar) => self.update_table(bar),
            Request::OpenUri(uri) => {
                open(move || desktop_actions::open_uri(&uri));
            }
            Request::OpenPath(path) => {
                open(move || desktop_actions::open_path(&path));
            }
            Request::PlayEnded => {
                if let Some(obs) = &self.obs {
                    obs.play_ended();
                }
            }
            Request::ReplaySaved => {
                if let Some(obs) = &self.obs {
                    obs.keep_recording(false);
                }
            }
            Request::SyncReviewLevel {
                sha256,
                level,
                lnmode,
            } => {
                if let Some(sync) = &self.review_sync {
                    sync.offer_level(&sha256, level, lnmode);
                }
            }
            Request::OpenReviewReactions => self.open_review(),
            request => self.host.handle(&mut self.main, request),
        }
    }

    fn open_review(&mut self) {
        if self.host.is_blocking_input() || self.main.skin.is_editing_text {
            return;
        }
        let sync = self.favorite_sync.clone();
        if let Some((main, screen, host)) = self.parts()
            && let Some(editor) = ReviewEditor::open(main, screen, sync)
        {
            host.open_review(main, editor);
        }
    }

    /// スクリーンショットを撮った。録画を残す
    pub fn screenshot_taken(&self) {
        if let Some(obs) = &self.obs {
            obs.keep_recording(true);
        }
    }

    fn update_background_work(&mut self) {
        let update = self.table_update.take_if(|update| update.is_finished());
        if update.is_some() {
            self.are_bars_outdated.store(true, Ordering::Release);
        }
        let kind = self.current;
        if kind == Some(MainStateType::MusicSelect)
            && self.are_bars_outdated.swap(false, Ordering::AcqRel)
        {
            self.selector.update_bar(&mut self.main, Target::Current);
        }
        if self.needs_backfill.load(Ordering::Acquire) {
            self.start_backfill();
        }
        if let (Some(requests), Some(kind)) = (&mut self.requests, kind) {
            requests.update(&mut self.main, &mut self.selector, kind);
        }
        self.update_song_message();
        self.update_resource_message();
        while let Some(folder) = self.downloaded_folders.pop_front() {
            self.update_song(&folder);
        }
    }

    /// 差分だけを更新する
    pub fn update_song(&mut self, path: &str) {
        self.request_song_update(Some(path.into()), None);
    }

    fn request_song_update(&self, path: Option<String>, rebuild_time: Option<i64>) {
        let held = self.song_writes_held.clone();
        let roots = self.main.config.bmsroot.clone();
        let is_held = move || held.load(Ordering::Acquire);
        let task = SongUpdateTask::new(path, roots, rebuild_time, is_held);
        let library = self.main.library.clone();
        self.song_updates.request(Arc::new(task), move |task| {
            library
                .database
                .update(task, library.information.as_deref())
        });
    }

    /// 譜面が使うファイルの有無を、裏で調べる。前の処理が終わっていなければ、終わった後に始める
    fn start_backfill(&mut self) {
        if !self.main.config.updatesong {
            self.needs_backfill.store(false, Ordering::Release);
            return;
        }
        if { &self.backfill }
            .as_ref()
            .is_some_and(|backfill| !backfill.is_finished())
        {
            return;
        }
        self.needs_backfill.store(false, Ordering::Release);
        let (held, updates) = (self.song_writes_held.clone(), self.song_updates.clone());
        let is_paused = move || held.load(Ordering::Acquire) || updates.current().is_some();
        let messages = self.main.messages.clone();
        let notify = move |text: &str| {
            let now = Utc::now().timestamp_millis();
            messages.add(now, text, 5000, Color::CYAN, MessageScope::MusicSelect);
        };
        let database = self.main.library.database.clone();
        let backfill = ResourceBackfill::start(database, is_paused, Some(Box::new(notify)));
        self.backfill = Some(backfill);
    }

    fn show_progress(&self, text: String) -> Message {
        let scope = MessageScope::MusicSelect;
        let messages = &self.main.messages;
        messages.add_until_stopped(self.main.now, text, Color::CYAN, scope)
    }

    fn update_song_message(&mut self) {
        let task = self.song_updates.current();
        let previous = self.song_message.take_if(|message| {
            !task
                .as_ref()
                .is_some_and(|task| Arc::ptr_eq(task, &message.of))
        });
        if let Some(previous) = previous {
            previous.message.stop();
        }
        let now = self.main.now;
        let Some(task) = task.filter(|_| self.current == Some(MainStateType::MusicSelect)) else {
            return;
        };
        match &mut self.song_message {
            Some(message) if now - message.time >= PROGRESS_INTERVAL => {
                message.message.set_text(song_update_text(&task));
                message.time = now;
            }
            Some(_) => {}
            None => {
                self.song_message = Some(ProgressMessage {
                    message: self.show_progress(song_update_text(&task)),
                    of: task,
                    time: now,
                });
            }
        }
    }

    fn update_resource_message(&mut self) {
        let backfill = { &self.backfill }.as_ref();
        let backfill = backfill.filter(|_| self.song_updates.current().is_none());
        let Some(progress) = backfill.and_then(ResourceBackfill::progress) else {
            if let Some(message) = self.resource_message.take() {
                message.message.stop();
            }
            return;
        };
        let now = self.main.now;
        let is_recent = |message: &ProgressMessage<()>| now - message.time < PROGRESS_INTERVAL;
        if self.current != Some(MainStateType::MusicSelect)
            || self.resource_message.as_ref().is_some_and(is_recent)
        {
            return;
        }
        let (processed, total) = (progress.processed, progress.total);
        let percent = processed * 100 / total.max(1);
        let text = format!("checking song files : {processed} / {total} ({percent}%)");
        match &mut self.resource_message {
            Some(message) => {
                message.message.set_text(text);
                message.time = now;
            }
            None => {
                self.resource_message = Some(ProgressMessage {
                    message: self.show_progress(text),
                    of: (),
                    time: now,
                });
            }
        }
    }

    /// 難易度表を裏で読み直す
    fn update_table(&mut self, bar: Arc<Bar>) {
        let is_updating = { &self.table_update }.as_ref();
        if is_updating.is_some_and(|update| !update.is_finished()) {
            log::warn!("難易度表更新中のため、更新要求は取り消されました");
            return;
        }
        let table = bar.directory().and_then(|directory| directory.table());
        let Some(name) = table.map(|table| table.accessor.name().to_owned()) else {
            return;
        };
        let message = self.show_progress(format!("updating table : {name}"));
        let (library, player) = (self.main.library.clone(), self.main.player.clone());
        let directory = self.main.config.tablepath.clone();
        let update = thread::Builder::new()
            .name("table-update".into())
            .spawn(move || {
                let table = bar.directory().and_then(|directory| directory.table());
                if let Some(table) = table
                    && let Some(mut data) = table.accessor.read()
                {
                    crate::table_data_accessor::TableDataAccessor::new(directory).write(&mut data);
                    table.set_table(&library.with(&player), data);
                }
                message.stop();
            });
        match update {
            Ok(update) => self.table_update = Some(update),
            Err(error) => log::warn!("難易度表更新失敗 : {error}"),
        }
    }

    fn add_downloaded_folders(&mut self, folders: Vec<String>) {
        for folder in folders {
            if !self.downloaded_folders.contains(&folder) {
                self.downloaded_folders.push_back(folder);
            }
        }
    }

    fn process_downloads(&mut self) {
        let Some(download) = &self.main.download else {
            return;
        };
        let (events, status) = (download.drain_events(), download.status_text());
        for event in events {
            let (text, duration, color) = match event {
                Event::Completed { request, folders } => {
                    self.add_downloaded_folders(folders);
                    let text = format!("download completed: {}", request.display_name());
                    (text, 5000, Color::LIME)
                }
                Event::LibraryAdded { folders } => {
                    let count = folders.len();
                    self.add_downloaded_folders(folders);
                    let text = format!("songs added by downloader: {count} folder(s)");
                    (text, 5000, Color::LIME)
                }
                Event::Failed { request, error } => {
                    let name = request.display_name();
                    (
                        format!("download failed: {name} : {error}"),
                        8000,
                        Color::RED,
                    )
                }
                Event::Disabled { message } => (message, 8000, Color::RED),
            };
            let scope = MessageScope::MusicSelect;
            self.main.show_message(text, duration, color, scope);
        }
        let now = self.main.now;
        let previous = self.download_message.take_if(|message| {
            status.as_ref().is_none_or(|status| {
                *status != message.of && now - message.time >= DOWNLOAD_STATUS_INTERVAL
            })
        });
        if let Some(previous) = previous {
            previous.message.stop();
        }
        if let (Some(status), None) = (status, &self.download_message) {
            let scope = MessageScope::MusicSelect;
            let messages = &self.main.messages;
            self.download_message = Some(ProgressMessage {
                message: messages.add_until_stopped(now, status.clone(), Color::LIME, scope),
                of: status,
                time: now,
            });
        }
    }

    pub fn is_updating_songs(&self) -> bool {
        self.song_updates.is_busy()
    }

    /// 設定を保存する。プレイヤーの設定を保存できなければ `false`
    pub fn save_config(&mut self) -> bool {
        self.main.save_config()
    }

    /// 裏の処理を止め、設定を保存する
    pub fn close(&mut self) {
        if let Some(backfill) = &self.backfill {
            backfill.shutdown();
        }
        self.song_writes_held.store(false, Ordering::Release);
        self.song_updates.cancel_all();
        if let Some((main, screen, _)) = self.parts() {
            screen.shutdown(main);
        }
        self.current = None;
        // プレビューを作る外部ツールも終了する
        self.selector.preview = None;
        if let Some(sync) = self.favorite_sync.take() {
            sync.close();
        }
        if let Some(mut obs) = self.obs.take() {
            obs.close();
        }
        if let Some(sync) = self.review_sync.take() {
            sync.close();
        }
        self.save_config();
        self.main.rivals.close();
        self.main.resource.clear();
        if let Some(download) = self.main.download.take() {
            download.close();
        }
        if !self.song_updates.await_idle(Duration::from_secs(10)) {
            log::warn!("楽曲更新の中断を待たずに終了します");
        }
        log::info!("全リソース破棄完了");
    }
}

/// 外部のプログラムを待つ間、画面を止めない
fn open(action: impl FnOnce() -> bool + Send + 'static) {
    thread::spawn(action);
}
