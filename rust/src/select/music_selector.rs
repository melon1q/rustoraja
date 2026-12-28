use std::path::{Path, PathBuf};
use std::sync::Arc;

use log::info;

use super::bar::{Bar, BarKind, DirectoryBar, GradeBar, SongBar};
use super::bar_manager::{BarEnvironment, RivalSelection, Target};
use super::select_input::SelectInput;
use super::selection_graph_loader::SelectionGraphLoader;
use super::selection_images::SelectionImages;
use super::{BarList, BarManager, BarSorter, ChartReplicationMode};
use crate::bms::model::Mode;
use crate::graphics::Color;
use crate::input::keyboard::keyboard_shortcut::MASK_CTRL;
use crate::input::keyboard::{ControlKey, KeyboardShortcut};
use crate::ir::ranking_data::{RankingState, RankingTarget};
use crate::ir::{RankingData, SharedRanking};
use crate::main_context::Request;
use crate::main_state::{Screen, SelectView, StateMut};
use crate::message_queue::MessageScope;
use crate::pattern::{ConvertSetting, KeyModeConvert};
use crate::play::{ScoringInfo, SecondaryScoringRule};
use crate::select::bar::DirectoryKind;
use crate::skin::SkinType;
use crate::skin::property::Event;
use crate::skin::skin_property::*;
use crate::song::SongData;
use crate::system_sound_manager::SoundType;
use crate::{
    BmsPlayerMode, Config, CourseData, CourseDataConstraint, MainContext, MainStateType,
    PlayConfig, PlaySide, PlayerConfig, PlayerInformation, ReplayData, ScoreData,
    ScoreDataProperty, bms_player_mode,
};

/// 保存できるリプレイの数
pub const REPLAYS: usize = 4;
/// LR2スキンのパネル数(1 - 7)
pub const PANELS: i32 = 7;

/// 楽曲が選択されてからbmsを読み込むまでの時間(ms)
const NOTES_GRAPH_DELAY: i64 = 350;
/// 楽曲が選択されてからランキングを取得するまでの時間(ms)
const RANKING_DELAY: i64 = 5000;
/// ランキングを取得し直すまでの時間(ms)
const RANKING_RELOAD: i64 = 10 * 60 * 1000;
/// ライバルのスコアの、1P と 2P の乱数の種を分ける値
const SEED_UNIT: i64 = 65536 * 256;

/// 選曲BGMと、選択中の曲のプレビュー再生
pub trait SelectionPreview {
    /// 選曲画面に入る。`music` は選曲BGM
    fn enter(&mut self, config: &Config, music: Option<&Path>);

    /// 選択中の曲が変わったか、毎フレーム呼ぶ。曲でなければ `None`
    fn selection_changed(&mut self, config: &Config, song: Option<&Arc<SongData>>);

    /// 選曲画面を離れる。次に [`Self::enter`] を呼ぶまで再生しない
    fn leave(&mut self);
}

/// 選択中のバーに対する操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicSelectCommand {
    ResetReplay,
    NextReplay,
    PreviousReplay,
    /// 譜面のMD5ハッシュをクリップボードにコピーする
    CopyMd5Hash,
    /// 譜面のSHA256ハッシュをクリップボードにコピーする
    CopySha256Hash,
    /// 選択中の未所持楽曲を外部ダウンローダーへ要求する。ダウンローダーを使えなければ配布サイトを開く
    DownloadSong,
    /// 同一フォルダにある譜面を全て表示する．コースの場合は構成譜面を全て表示する
    ShowSongsOnSameFolder,
}

/// 選曲部分。楽曲一覧とカーソルが指す楽曲のステータスを表示し、選択した楽曲を曲決定部分に渡す。
pub struct MusicSelector {
    pub bars: BarManager,
    pub(super) input: SelectInput,
    play_side: PlaySide,
    selected_replay: Option<usize>,
    pub preview: Option<Box<dyn SelectionPreview>>,
    images: Option<SelectionImages>,
    /// 画像を読み始めたときの、バーの一覧と選択位置
    image_selection: Option<(u64, usize)>,
    graph_loader: Option<SelectionGraphLoader>,
    shows_note_graph: bool,
    scoring_context: u64,
    rival: Option<RivalSelection>,
    score: ScoreDataProperty,
    /// `score` に設定した、自分とライバルのスコア
    shown_scores: [Option<Arc<ScoreData>>; 2],
    ranking: Option<SharedRanking>,
    /// このフレームで表示する `ranking` の内容
    ranking_view: Option<Arc<RankingData>>,
    /// 選曲バーが止まってから、ランキングを取得するまでの時間(ms)
    ranking_delay: Option<i64>,
    /// ランキング表示位置
    ranking_offset: usize,
    panel: i32,
    /// クリック(LR2スキンの BUTTON 1 - 7)で開いたパネル。0 なら開いていない。
    /// キー操作で開くパネルと違い、閉じる操作をするまで開いたままになる。
    click_panel: i32,
    play: Option<BmsPlayerMode>,
    played_song: Option<Arc<SongData>>,
    played_course: Option<Arc<CourseData>>,
}

impl MusicSelector {
    /// `bars` は [`BarManager::init`] を済ませておく
    pub fn new(main: &MainContext, bars: BarManager) -> Self {
        let scores = main.library.with(&main.player);
        Self {
            bars,
            input: SelectInput::new(&main.config),
            play_side: PlaySide::P1,
            selected_replay: Some(0),
            preview: None,
            images: None,
            image_selection: None,
            graph_loader: None,
            shows_note_graph: false,
            scoring_context: scores.scores().selection_context(),
            rival: None,
            score: ScoreDataProperty::new(),
            shown_scores: [None, None],
            ranking: None,
            ranking_view: None,
            ranking_delay: None,
            ranking_offset: 0,
            panel: 0,
            click_panel: 0,
            play: None,
            played_song: None,
            played_course: None,
        }
    }

    pub fn selected_play_side(&self, main: &MainContext) -> PlaySide {
        if main.player.is_independent_play_sides() {
            self.play_side
        } else {
            PlaySide::P1
        }
    }

    pub fn selected(&self) -> Option<&Arc<Bar>> {
        self.bars.selected()
    }

    /// 選択中の曲。ファイルが無くてもよい
    fn selected_song(&self) -> Option<Arc<SongData>> {
        Some(self.selected()?.song()?.song())
    }

    pub fn click_panel(&self) -> i32 {
        self.click_panel
    }

    /// 選択しているバーと、裏で読んだスコアを `score` に反映する
    fn refresh_scores(&mut self) {
        let selected = self.bars.selected();
        let scores = [
            selected.and_then(|bar| bar.score()),
            selected.and_then(|bar| bar.rival_score()),
        ];
        let is_same = |(a, b): (&Option<Arc<ScoreData>>, &Option<Arc<ScoreData>>)| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !scores.iter().zip(&self.shown_scores).all(is_same) {
            let [score, rival] = &scores;
            self.score.set_scores(score.as_deref(), rival.as_deref());
            self.shown_scores = scores;
        }
    }

    fn refresh_ranking(&mut self) {
        self.ranking_view = self.ranking.as_ref().map(SharedRanking::get);
    }

    /// 取得したものとは別のランキングを表示する(スキンプレビュー用)
    pub(crate) fn show_ranking(&mut self, ranking: Option<Arc<RankingData>>) {
        self.ranking_view = ranking;
    }

    /// フォルダを開いて、表示するバーを更新する。表示するバーがなければ `false`
    pub fn update_bar(&mut self, main: &mut MainContext, target: Target) -> bool {
        let mut environment = BarEnvironment {
            library: &main.library,
            config: &main.config,
            player: &mut main.player,
            rival: self.rival.as_ref(),
        };
        let is_opened = self.bars.update(&mut environment, target);
        self.selected_bar_moved(main);
        is_opened
    }

    /// 開いているフォルダを閉じる。最上位なら並べ替える
    pub fn close_folder(&mut self, main: &mut MainContext) {
        match self.bars.parent() {
            Some(parent) => {
                self.update_bar(main, parent);
                main.play(SoundType::FolderClose);
            }
            None => self.run_event(main, "sort", 0, 0),
        }
    }

    pub fn move_cursor(&mut self, forward: bool) {
        self.bars.move_selection(forward);
        self.refresh_scores();
    }

    /// スキンのイベントを実行する
    pub(super) fn run_event(&mut self, main: &mut MainContext, name: &str, arg1: i32, arg2: i32) {
        let event = Event::from_name(name).expect("イベントの名前は定数");
        event.exec(&mut StateMut { main, screen: self }, arg1, arg2);
    }

    /// マウスで選んだバーを開くか、プレイする
    pub fn open(&mut self, main: &mut MainContext, bar: &Arc<Bar>) {
        if bar.directory().is_some() {
            if self.update_bar(main, Target::Directory(bar.clone())) {
                main.play(SoundType::FolderOpen);
            }
            self.execute(main, MusicSelectCommand::ResetReplay);
        } else {
            self.play = Some(BmsPlayerMode::PLAY);
        }
    }

    pub fn execute(&mut self, main: &mut MainContext, command: MusicSelectCommand) {
        use MusicSelectCommand::*;
        let Some(selected) = self.selected().cloned() else {
            if command == ResetReplay {
                self.selected_replay = None;
            }
            return;
        };
        match command {
            ResetReplay => {
                self.selected_replay = (0..REPLAYS).find(|&i| selected.has_replay(i));
            }
            NextReplay | PreviousReplay => {
                // 何も選んでいなければ -1 から数える
                let current = self.selected_replay.map_or(-1, |index| index as i32);
                let count = REPLAYS as i32;
                let sign = if command == NextReplay { 1 } else { -1 };
                let next = (1..count)
                    .map(|i| (current + sign * i).rem_euclid(count) as usize)
                    .find(|&index| selected.has_replay(index));
                if next.is_some() {
                    self.selected_replay = next;
                    main.play(SoundType::OptionChange);
                }
            }
            CopyMd5Hash | CopySha256Hash => {
                let Some(song) = selected.song().map(SongBar::song) else {
                    return;
                };
                let (name, hash) = if command == CopyMd5Hash {
                    ("MD5", song.md5.as_str())
                } else {
                    ("SHA256", song.sha256())
                };
                if !hash.is_empty() {
                    main.request(Request::CopyText {
                        text: hash.into(),
                        message: format!("{name} hash copied : {hash}"),
                    });
                }
            }
            DownloadSong => {
                let Some(song) = selected.song().map(SongBar::song) else {
                    return;
                };
                let mut directories = self.bars.directories().iter();
                let table = directories.find_map(|bar| bar.directory()?.table());
                let url = table.map(|table| table.contents().url.clone());
                if !main.request_song_download(&song, url.as_deref()) {
                    self.run_event(main, "open_download_site", 0, 0);
                }
            }
            ShowSongsOnSameFolder => self.show_songs_on_same_folder(main, &selected),
        }
    }

    fn show_songs_on_same_folder(&mut self, main: &mut MainContext, selected: &Arc<Bar>) {
        let directory: DirectoryBar = match &selected.kind {
            BarKind::Song(song) if song.exists_song() && !self.is_same_folder_open() => {
                let song = song.song();
                DirectoryKind::SameFolder {
                    title: song.full_title(),
                    crc: song.folder.clone(),
                }
                .into()
            }
            BarKind::Grade(grade) => {
                let songs = grade.songs().iter().flatten();
                let bars = songs.map(|song| SongBar::new(song.clone()).into());
                DirectoryBar::container(selected.title(), bars.collect())
            }
            _ => return,
        };
        self.update_bar(main, Target::Directory(directory.into()));
        main.play(SoundType::FolderOpen);
    }

    fn is_same_folder_open(&self) -> bool {
        let last = self.bars.directories().last();
        last.and_then(|bar| bar.directory())
            .is_some_and(|bar| matches!(bar.kind, DirectoryKind::SameFolder { .. }))
    }

    /// 選択中のバーが変わったとき
    pub fn selected_bar_moved(&mut self, main: &mut MainContext) {
        self.graph_loader = None;
        self.refresh_scores();
        self.execute(main, MusicSelectCommand::ResetReplay);
        self.show_selected_images(main);
        main.timer.start(TIMER_SONGBAR_CHANGE);
        self.update_preview(main);
        self.shows_note_graph = false;

        let target = self.ranking_target(main);
        self.ranking = target.as_ref().and_then(|target| match target {
            Selection::Song(song) => main.rankings.song(song, main.player.lnmode).cloned(),
            Selection::Course(course) => main.rankings.course(course, main.player.lnmode).cloned(),
        });
        self.refresh_ranking();
        self.ranking_delay = target.is_some().then(|| {
            let updated = self.ranking_view.as_ref();
            let wait = updated.map_or(0, |ranking| {
                (RANKING_RELOAD - (main.now - ranking.last_update_time)).max(0)
            });
            wait + RANKING_DELAY
        });
    }

    /// ランキングを表示できるバーなら、その曲かコース
    fn ranking_target(&self, main: &MainContext) -> Option<Selection> {
        if main.ir.is_empty() {
            return None;
        }
        match &self.selected()?.kind {
            BarKind::Song(bar) if bar.exists_song() => Some(Selection::Song(bar.song())),
            BarKind::Grade(bar) if bar.exists_all_songs() => {
                Some(Selection::Course(bar.course.clone()))
            }
            _ => None,
        }
    }

    fn load_ranking(&mut self, main: &mut MainContext) {
        let Some(target) = self.ranking_target(main) else {
            return;
        };
        let lnmode = main.player.lnmode;
        let (cached, request) = match &target {
            Selection::Song(song) => (
                main.rankings.song(song, lnmode).cloned(),
                RankingTarget::song(song),
            ),
            Selection::Course(course) => (
                main.rankings.course(course, lnmode).cloned(),
                RankingTarget::course(course, lnmode),
            ),
        };
        let ranking = cached.unwrap_or_else(|| {
            let ranking = SharedRanking::default();
            match &target {
                Selection::Song(song) => main.rankings.put_song(song, lnmode, ranking.clone()),
                Selection::Course(course) => {
                    main.rankings.put_course(course, lnmode, ranking.clone());
                }
            }
            ranking
        });
        let local = self.score_data().cloned();
        ranking.load(&main.ir[0], &main.rivals, request, local);
        self.ranking = Some(ranking);
    }

    fn update_preview(&mut self, main: &MainContext) {
        let song = self.play.is_none().then(|| self.selected_song()).flatten();
        if let Some(preview) = &mut self.preview {
            preview.selection_changed(&main.config, song.as_ref());
        }
    }

    fn show_selected_images(&self, main: &mut MainContext) {
        if self.images.is_none() {
            return;
        }
        let song = self.selected().and_then(|bar| bar.song());
        main.resource.bms.set_banner(song.and_then(SongBar::banner));
        main.resource
            .bms
            .set_stagefile(song.and_then(SongBar::stagefile));
    }

    fn update_images(&mut self, main: &mut MainContext) {
        let Some(images) = &self.images else { return };
        if self.bars.bars().is_empty() {
            return;
        }
        let selection = Some((self.bars.revision(), self.bars.selected_index()));
        if self.image_selection != selection {
            self.image_selection = selection;
            images.request(self.bars.bars(), self.bars.selected_index());
        }
        if images.take_change() {
            self.show_selected_images(main);
        }
    }

    /// 選択中のモードの、選曲画面の入力の設定
    fn bind_input(&self, main: &mut MainContext) {
        let side = self.selected_play_side(main);
        let bindings = main.player.music_select_input_config(side).clone();
        main.input.bindings = Some(Arc::new(bindings));
    }

    fn uses_side_selection_input(main: &MainContext) -> bool {
        main.player.is_independent_play_sides() && main.player.musicselectinput == 0
    }

    fn rebind_side_input(&mut self, main: &mut MainContext) {
        self.bind_input(main);
        main.input.reset();
        self.input.bar_scroll.reset();
    }

    /// パネルをクリック操作で開く。別のパネルが開いていれば切り替える
    pub fn open_panel(&mut self, main: &mut MainContext, panel: i32) {
        if !(1..=PANELS).contains(&panel) || self.click_panel == panel {
            return;
        }
        self.click_panel = panel;
        self.set_panel(main, panel);
        main.play(SoundType::OptionOpen);
    }

    /// クリック操作で開いたパネルを閉じる
    pub fn close_panel(&mut self, main: &mut MainContext) {
        if self.click_panel == 0 {
            return;
        }
        self.click_panel = 0;
        self.set_panel(main, 0);
        main.play(SoundType::OptionClose);
    }

    /// キー操作でパネルを開くとき、クリックで開いたパネルを音を鳴らさずに解除する
    pub(super) fn release_click_panel(&mut self) {
        self.click_panel = 0;
    }

    pub fn set_panel(&mut self, main: &mut MainContext, panel: i32) {
        if self.panel != panel {
            if self.panel != 0 {
                main.timer.start(TIMER_PANEL1_OFF + self.panel - 1);
                main.timer.stop(TIMER_PANEL1_ON + self.panel - 1);
            }
            if panel != 0 {
                main.timer.start(TIMER_PANEL1_ON + panel - 1);
                main.timer.stop(TIMER_PANEL1_OFF + panel - 1);
            }
        }
        self.panel = panel;
    }

    /// 選択中の曲、コースかフォルダのプレイを始める
    fn start_play(&mut self, main: &mut MainContext, mode: BmsPlayerMode) {
        use bms_player_mode::Mode::{Autoplay, Practice};
        let Some(selected) = self.selected().cloned() else {
            return;
        };
        let course_mode = if mode.mode == Practice {
            BmsPlayerMode::PLAY
        } else {
            mode
        };
        match &selected.kind {
            BarKind::Song(song) => {
                if song.exists_song() {
                    self.read_chart(main, song.song(), &selected, mode);
                } else {
                    self.execute(main, MusicSelectCommand::DownloadSong);
                }
            }
            BarKind::Executable(bar) => self.read_chart(main, bar.song(true), &selected, mode),
            BarKind::Grade(grade) => {
                if !grade.exists_all_songs() {
                    info!("段位の楽曲が揃っていません");
                } else if !self.read_course(main, course_mode, grade) {
                    show_failure(
                        main,
                        "Failed to loading Course : Some of songs not found",
                        "段位の楽曲が揃っていません",
                    );
                }
            }
            BarKind::RandomCourse(_) => self.read_random_course(main, course_mode, &selected),
            BarKind::Directory(directory) if mode.mode == Autoplay => {
                let children = directory.children(&main.library.with(&main.player));
                let songs = children.iter().filter_map(|bar| bar.song());
                let paths = songs.filter_map(|bar| bar.song().path().map(PathBuf::from));
                let paths: Vec<_> = paths.collect();
                if !paths.is_empty() {
                    main.resource.clear();
                    main.resource.play_side = self.selected_play_side(main);
                    main.resource.set_auto_play_songs(paths, false);
                    let (resource, environment) = main.resource_environment();
                    if resource.next_song(environment) {
                        main.request(Request::ChangeState(MainStateType::Decide));
                    }
                }
            }
            BarKind::Directory(_) => {}
        }
    }

    fn read_chart(
        &mut self,
        main: &mut MainContext,
        song: Arc<SongData>,
        bar: &Bar,
        mode: BmsPlayerMode,
    ) {
        main.resource.clear();
        main.resource.play_side = self.selected_play_side(main);
        let (resource, environment) = main.resource_environment();
        let path = song.path().unwrap_or_default().to_owned();
        if !resource.set_bms_file(environment, Path::new(&path), mode) {
            let message = "Failed to loading BMS : Song not found, or Song has error";
            main.show_message(message, 1200, Color::RED, MessageScope::MusicSelect);
            return;
        }
        // TODO 表名、フォルダ名をPlayerResource上でも重複実施している
        self.set_table_names(main);
        let lnmode = main.player.lnmode;
        if !main.ir.is_empty() && self.ranking.is_none() {
            let ranking = SharedRanking::default();
            main.rankings.put_song(&song, lnmode, ranking.clone());
            self.ranking = Some(ranking);
        }
        main.resource.ranking = self.ranking.clone();
        let rival = bar.rival_score();
        main.resource.rival_score = rival.as_deref().cloned();

        let replication = ChartReplicationMode::from_name(&main.player.chart_replication_mode);
        let read_replay = || {
            let model = main.resource.model.as_ref()?;
            let scores = &main.library.play_data;
            scores.read_replay_data(model, lnmode, mode.id as usize)
        };
        main.resource.chart_option = match replication {
            // TODO 通常オプションもここに入れて渡す？
            ChartReplicationMode::None => None,
            ChartReplicationMode::RivalChart => rival.map(|rival| ReplayData {
                randomoptionseed: rival.seed % SEED_UNIT,
                randomoption2seed: rival.seed / SEED_UNIT,
                ..rival_option(&rival)
            }),
            ChartReplicationMode::RivalOption => rival.map(|rival| rival_option(&rival)),
            ChartReplicationMode::ReplayChart => read_replay().map(|replay| ReplayData {
                randomoptionseed: replay.randomoptionseed,
                randomoption2seed: replay.randomoption2seed,
                rand: replay.rand.clone(),
                ..replay_option(&replay)
            }),
            ChartReplicationMode::ReplayOption => {
                read_replay().map(|replay| replay_option(&replay))
            }
        };
        self.played_song = Some(song);
        main.request(Request::ChangeState(MainStateType::Decide));
    }

    /// 設定にある難易度表から開いた曲なら、表とレベルの名前を使う
    fn set_table_names(&self, main: &mut MainContext) {
        if self.is_same_folder_open() {
            return;
        }
        let mut is_table = false;
        for bar in self.bars.directories() {
            let Some(directory) = bar.directory() else {
                continue;
            };
            if let Some(table) = directory.table()
                && main.config.table_url.contains(&table.contents().url)
            {
                is_table = true;
                main.resource.set_table_name(bar.title());
            }
            if is_table && matches!(directory.kind, DirectoryKind::Hash { .. }) {
                main.resource.set_table_level(bar.title());
                break;
            }
        }
    }

    fn read_random_course(&mut self, main: &mut MainContext, mode: BmsPlayerMode, bar: &Arc<Bar>) {
        const MESSAGE: &str = "Failed to loading Random Course : Some of songs not found";
        const LOG: &str = "ランダムコースの楽曲が揃っていません";
        let Some(random) = bar.random_course() else {
            return;
        };
        if !random.exists_all_songs() {
            info!("{LOG}");
            return;
        }
        let (library, player) = (&main.library, &main.player);
        random.update_course(|course| {
            course.draw_songs(&mut main.random, |sql| library.with(player).query(sql));
        });
        let course: Arc<Bar> = GradeBar::new(random.course().create_course_data()).into();
        let grade = course.grade().expect("コースのバー");
        if !grade.exists_all_songs() || !self.read_course(main, mode, grade) {
            show_failure(main, MESSAGE, LOG);
            return;
        }
        self.bars.add_random_course(course.clone());
        self.update_bar(main, Target::Current);
        self.bars.select(&course);
        self.refresh_scores();
    }

    fn read_course(
        &mut self,
        main: &mut MainContext,
        mode: BmsPlayerMode,
        grade: &GradeBar,
    ) -> bool {
        use bms_player_mode::Mode::{Autoplay, Play};
        main.resource.clear();
        main.resource.play_side = self.selected_play_side(main);
        let songs: Vec<&SongData> = grade.songs().iter().flatten().collect();
        let files = songs
            .iter()
            .map(|song| PathBuf::from(song.path().unwrap_or_default()));
        let files: Vec<_> = files.collect();
        let (resource, environment) = main.resource_environment();
        if !resource.set_course_files(environment, &files) {
            return false;
        }
        let player = &mut main.player;
        let options = |player: &PlayerConfig| {
            let double_option = player.doubleoption();
            (player.random, player.random2, double_option, player.lnmode)
        };
        let original = options(player);
        if matches!(mode.mode, Play | Autoplay) {
            for constraint in &grade.course.constraint {
                apply_constraint(player, *constraint);
            }
        }
        // The first chart is decoded again with the course options. It may no longer be readable.
        let (resource, environment) = main.resource_environment();
        if !resource.set_bms_file(environment, &files[0], mode) {
            let (random, random2, double_option, lnmode) = original;
            main.player.random = random;
            main.player.random2 = random2;
            main.player.set_doubleoption(double_option);
            main.player.lnmode = lnmode;
            main.resource.clear();
            return false;
        }
        let mut course = CourseData::clone(&grade.course);
        let models = main.resource.course_models.iter().flatten().flatten();
        course.set_models(models.map(|model| (**model).clone()).collect());
        let course = Arc::new(course);
        main.resource.course = Some(course.clone());
        self.played_course = Some(course);

        let lnmode = main.player.lnmode;
        let mut ranking = main.rankings.song(songs[0], lnmode).cloned();
        if !main.ir.is_empty() {
            if self.ranking.is_none() {
                let ranking = SharedRanking::default();
                main.rankings
                    .put_course(&grade.course, lnmode, ranking.clone());
                self.ranking = Some(ranking);
            }
            if ranking.is_none() {
                let new = SharedRanking::default();
                main.rankings.put_song(songs[0], lnmode, new.clone());
                ranking = Some(new);
            }
        }
        main.resource.ranking = ranking;
        main.resource.rival_score = None;
        main.resource.chart_option = None;
        main.request(Request::ChangeState(MainStateType::Decide));
        true
    }

    /// 選択中のバーの、プレイ設定を持つモード。モードの違う曲を含むコースなら `None`
    fn setting(&self, player: &PlayerConfig) -> Option<PlaySetting> {
        let find = |id: i32| PlaySetting::of(player, id);
        match self.selected().map(|bar| &bar.kind) {
            Some(BarKind::Song(bar)) if bar.exists_song() => Some(find(bar.song().mode)),
            Some(BarKind::Grade(grade)) if grade.exists_all_songs() => {
                let mut settings = grade.songs().iter().flatten().map(|song| find(song.mode));
                let first = settings.next()?;
                settings.all(|setting| setting == first).then_some(first)
            }
            _ => Some(find(player.mode().unwrap_or(Mode::Beat7K).id())),
        }
    }

    pub fn rival_selection(&self) -> Option<&RivalSelection> {
        self.rival.as_ref()
    }

    /// ライバルのスコアと比べられるバーか。スコア計算が標準でなければ比べられない
    pub fn can_compare_rival_with(&self, main: &MainContext, bar: &Bar) -> bool {
        let source = main.library.with(&main.player);
        bar.song().is_none_or(|song| {
            source
                .scores()
                .uses_standard_rule(&song.song(), main.player.lnmode)
        })
    }

    pub fn set_sort(&self, main: &mut MainContext, sort: usize) {
        main.player.set_sort(sort as i32);
        let name = BarSorter::DEFAULT[sort].name();
        main.player.set_sortid(Some(name));
    }
}

enum Selection {
    Song(Arc<SongData>),
    Course(Arc<CourseData>),
}

/// プレイ設定を持つモードと、BATTLE の 2P を分けるか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlaySetting {
    mode: Mode,
    is_battle: bool,
}

impl PlaySetting {
    fn of(player: &PlayerConfig, mode_id: i32) -> Self {
        let mode = Mode::ALL.into_iter().find(|mode| mode.id() == mode_id);
        if player.key_mode_convert() == KeyModeConvert::Battle
            && let Some(target) = mode.and_then(|mode| KeyModeConvert::Battle.target(mode))
        {
            return Self {
                mode: target,
                is_battle: true,
            };
        }
        // 設定を持たないモードは 7KEYS の設定を使う
        let mode = mode.filter(|mode| *mode != Mode::Popn5K);
        Self {
            mode: mode.unwrap_or(Mode::Beat7K),
            is_battle: false,
        }
    }
}

fn show_failure(main: &MainContext, message: &str, log: &str) {
    main.show_message(message, 1200, Color::RED, MessageScope::MusicSelect);
    info!("{log}");
}

/// ライバルの配置のオプション
fn rival_option(rival: &ScoreData) -> ReplayData {
    ReplayData {
        randomoption: rival.option % 10,
        randomoption2: rival.option / 10 % 10,
        doubleoption: rival.option / 100,
        ..Default::default()
    }
}

/// リプレイの配置のオプション
fn replay_option(replay: &ReplayData) -> ReplayData {
    let mut option = ReplayData {
        randomoption: replay.randomoption,
        randomoption2: replay.randomoption2,
        doubleoption: replay.doubleoption,
        ..Default::default()
    };
    ConvertSetting::from_replay(replay, ConvertSetting::default()).write_to(&mut option);
    option
}

/// コースの制限に合わせて、譜面のオプションを変える
fn apply_constraint(player: &mut PlayerConfig, constraint: CourseDataConstraint) {
    match constraint {
        CourseDataConstraint::Class | CourseDataConstraint::Mirror => {
            let is_mirror = constraint == CourseDataConstraint::Mirror && player.random == 1;
            let option = i32::from(is_mirror);
            player.random = option;
            player.random2 = option;
            player.set_doubleoption(option);
        }
        CourseDataConstraint::Random => {
            if player.random > 5 {
                player.random = 0;
            }
            if player.random2 > 5 {
                player.random2 = 0;
            }
        }
        CourseDataConstraint::Ln => player.lnmode = 0,
        CourseDataConstraint::Cn => player.lnmode = 1,
        CourseDataConstraint::Hcn => player.lnmode = 2,
        _ => {}
    }
}

impl Screen for MusicSelector {
    fn kind(&self) -> MainStateType {
        MainStateType::MusicSelect
    }

    fn skin_type(&self, _main: &MainContext) -> Option<SkinType> {
        Some(SkinType::MusicSelect)
    }

    fn score(&self) -> &ScoreDataProperty {
        &self.score
    }

    fn score_data(&self) -> Option<&ScoreData> {
        self.shown_scores[0].as_deref()
    }

    fn rival_score_data(&self) -> Option<&ScoreData> {
        self.shown_scores[1].as_deref()
    }

    fn panel_state(&self) -> i32 {
        self.panel
    }

    fn toggle_panel(&mut self, main: &mut MainContext, panel: i32) {
        if self.click_panel == panel {
            self.close_panel(main);
        } else {
            self.open_panel(main, panel);
        }
    }

    fn select(&self) -> Option<&dyn SelectView> {
        Some(self)
    }

    fn select_mut(&mut self) -> Option<&mut dyn SelectView> {
        Some(self)
    }

    fn create(&mut self, main: &mut MainContext) {
        self.bars.resume_loading();
        self.images = Some(SelectionImages::start(&main.config));
        main.sounds.shuffle(&mut main.random, &*main.audio);
        self.play = None;
        self.shows_note_graph = false;

        // 読めなかったときは前の値を残す。 / Keep the old value if unreadable.
        if let Some(data) = main.library.play_data.read_player_data() {
            main.resource.player_data = data;
        }
        let song = self.played_song.take();
        let course = self.played_course.take();
        let course = course
            .iter()
            .flat_map(|course| course.songs.iter().flatten());
        for song in song.as_deref().into_iter().chain(course) {
            main.library.scores.refresh_plan(song.sha256());
            let source = main.library.with(&main.player);
            source.scores().update(song, main.player.lnmode);
        }

        if Self::uses_side_selection_input(main) {
            self.rebind_side_input(main);
        } else {
            self.bind_input(main);
        }
        self.update_bar(main, Target::Current);
    }

    fn prepare(&mut self, main: &mut MainContext) {
        if let Some(preview) = &mut self.preview {
            preview.enter(&main.config, main.sounds.sound(SoundType::Select));
        }
    }

    fn render(&mut self, main: &mut MainContext) {
        let context = main.library.with(&main.player);
        let context = context.scores().selection_context();
        if context != self.scoring_context {
            self.scoring_context = context;
            self.update_bar(main, Target::Current);
        }
        let mut environment = BarEnvironment {
            library: &main.library,
            config: &main.config,
            player: &mut main.player,
            rival: self.rival.as_ref(),
        };
        if self.bars.update_ir_tables(&mut environment) {
            self.selected_bar_moved(main);
        }
        self.update_images(main);
        self.refresh_scores();
        let now = main.timer.now_time();
        if now > main.skin.input {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        main.timer.switch(TIMER_SONGBAR_CHANGE, true);

        // draw song information
        let current = self.selected().cloned();
        if let Some(loader) = &mut self.graph_loader {
            if self.play.is_some() || !loader.is_for(current.as_ref()) {
                self.graph_loader = None;
                self.shows_note_graph = false;
            } else {
                loader.update();
            }
        }
        main.resource.song = self.selected_song();
        let grade = current.as_ref().and_then(|bar| bar.grade());
        main.resource.course = grade.map(|grade| grade.course.clone());
        self.update_preview(main);

        // read bms information
        let changed = main.timer.get(TIMER_SONGBAR_CHANGE).unwrap_or(0) / 1000;
        if now > changed + NOTES_GRAPH_DELAY && !self.shows_note_graph && self.play.is_none() {
            self.graph_loader = current.and_then(|bar| SelectionGraphLoader::start(bar, main));
            self.shows_note_graph = true;
        }
        // get ir ranking
        if self
            .ranking_delay
            .is_some_and(|delay| now > changed + delay)
        {
            self.ranking_delay = None;
            if self.play.is_none() {
                self.load_ranking(main);
            }
        }
        self.refresh_ranking();
        let state = self.ranking_view.as_ref().map(|ranking| ranking.state);
        for (timer, expected) in [
            (TIMER_IR_CONNECT_BEGIN, RankingState::Access),
            (TIMER_IR_CONNECT_SUCCESS, RankingState::Finish),
            (TIMER_IR_CONNECT_FAIL, RankingState::Fail),
        ] {
            main.timer.switch(timer, state == Some(expected));
        }

        if let Some(mode) = self.play {
            self.start_play(main, mode);
            self.play = None;
        }
    }

    fn input(&mut self, main: &mut MainContext) {
        let is_editing_text = main.skin.is_editing_text;
        if main.player.is_independent_play_sides()
            && !is_editing_text
            && main.input.shortcuts.take(KeyboardShortcut::SwitchPlaySide)
        {
            self.play_side = self.selected_play_side(main).other();
            if Self::uses_side_selection_input(main) {
                self.rebind_side_input(main);
                return;
            }
        }
        if !is_editing_text
            && (main.input.shortcuts.take(KeyboardShortcut::KeyConfig)
                || main
                    .input
                    .take_control_press_with(ControlKey::Num(6), MASK_CTRL))
        {
            main.request(Request::ChangeState(MainStateType::Config));
            return;
        }
        let shortcuts = &mut main.input.shortcuts;
        if shortcuts.take(KeyboardShortcut::OpenSkinConfiguration) {
            main.request(Request::ChangeState(MainStateType::SkinConfig));
            return;
        }
        SelectInput::update(self, main);
    }

    /// パネルの外をクリックしたら閉じる。パネル内の画像の上なら閉じない
    fn mouse_pressed_outside(
        &mut self,
        main: &mut MainContext,
        button: i32,
        is_on_timer: &dyn Fn(i32) -> bool,
    ) {
        if self.click_panel == 0 {
            return;
        }
        if button != 0 || !is_on_timer(TIMER_PANEL1_ON + self.click_panel - 1) {
            self.close_panel(main);
        }
    }

    fn shutdown(&mut self, _main: &mut MainContext) {
        if let Some(preview) = &mut self.preview {
            preview.leave();
        }
        self.bars.suspend_loading();
        self.graph_loader = None;
        self.images = None;
        self.image_selection = None;
    }
}

impl SelectView for MusicSelector {
    fn selected_bar(&self) -> Option<&Arc<Bar>> {
        self.selected()
    }

    fn bar_list(&self) -> BarList<'_> {
        BarList {
            bars: &self.bars,
            scroll: &self.input.bar_scroll,
        }
    }

    fn click_panel(&self) -> i32 {
        Self::click_panel(self)
    }

    fn open_bar(&mut self, main: &mut MainContext, bar: &Arc<Bar>) {
        self.open(main, bar);
    }

    fn close_folder(&mut self, main: &mut MainContext) {
        Self::close_folder(self, main);
    }

    fn can_compare_rival_with(&self, main: &MainContext, bar: &Bar) -> bool {
        Self::can_compare_rival_with(self, main, bar)
    }

    fn directory_text(&self) -> &str {
        self.bars.directory_text()
    }

    fn selected_position(&self) -> f32 {
        self.bars.selected_position()
    }

    fn move_to_position(&mut self, main: &mut MainContext, position: f32) {
        self.bars.set_selected_position(position);
        self.selected_bar_moved(main);
    }

    fn ranking(&self) -> Option<&RankingData> {
        self.ranking_view.as_deref()
    }

    fn ranking_offset(&self) -> usize {
        self.ranking_offset
    }

    fn ranking_position(&self) -> f32 {
        self.ranking_offset as f32 / ranking_maximum(self.ranking()) as f32
    }

    fn set_ranking_position(&mut self, position: f32) {
        if (0.0..1.0).contains(&position) {
            self.ranking_offset = (ranking_maximum(self.ranking()) as f32 * position) as usize;
        }
    }

    fn ranking_duration(&self) -> Option<i64> {
        self.ranking_delay
    }

    fn selected_replay(&self) -> Option<usize> {
        self.selected_replay
    }

    fn rival(&self) -> Option<&PlayerInformation> {
        self.rival.as_ref().map(|rival| &rival.rival().information)
    }

    fn can_compare_rival(&self, main: &MainContext) -> bool {
        self.selected()
            .is_none_or(|bar| self.can_compare_rival_with(main, bar))
    }

    fn set_rival(&mut self, main: &mut MainContext, rival: Option<usize>) {
        let rivals = main.rivals.rivals();
        self.rival = rival
            .filter(|&index| index < rivals.len())
            .map(|index| RivalSelection { rivals, index });
        self.update_bar(main, Target::Current);
        let name = self.rival().and_then(|rival| rival.name.as_deref());
        info!("Rival変更:{}", name.unwrap_or("なし"));
    }

    fn rival_index(&self) -> Option<usize> {
        self.rival.as_ref().map(|rival| rival.index)
    }

    fn has_constraint(&self, constraint: CourseDataConstraint) -> bool {
        self.selected().is_some_and(|bar| match &bar.kind {
            BarKind::Grade(bar) => bar.course.constraint.contains(&constraint),
            BarKind::RandomCourse(bar) => bar.course().constraint.contains(&constraint),
            _ => false,
        })
    }

    fn scoring_info(&self, main: &MainContext) -> Option<ScoringInfo> {
        let song = self.selected_song()?;
        let source = main.library.with(&main.player);
        source.scores().scoring_info(&song, main.player.lnmode)
    }

    fn primary_scoring_rule(
        &self,
        main: &MainContext,
        is_configured: bool,
    ) -> Option<SecondaryScoringRule> {
        match &self.selected()?.kind {
            BarKind::Song(bar) if bar.exists_song() => {
                let song = bar.song();
                if !is_configured {
                    let source = main.library.with(&main.player);
                    let scores = source.scores();
                    return Some(scores.effective_rule(&song, main.player.lnmode));
                }
                let mode = Mode::ALL.into_iter().find(|mode| mode.id() == song.mode);
                let rule = mode.map(|mode| main.player.primary_scoring_rule(mode));
                Some(rule.unwrap_or(SecondaryScoringRule::Beatoraja))
            }
            // Courses use beatoraja; non-playable selections have no scoring rule.
            BarKind::Grade(_) | BarKind::RandomCourse(_) => Some(SecondaryScoringRule::Beatoraja),
            _ => None,
        }
    }

    fn play_config<'a>(&self, player: &'a PlayerConfig, side: usize) -> Option<&'a PlayConfig> {
        let setting = self.setting(player)?;
        let config = player.play_config(setting.mode);
        Some(if setting.is_battle && side == 1 {
            config.battle_2p_playconfig()
        } else {
            &config.playconfig
        })
    }

    fn play_config_mut<'a>(
        &self,
        player: &'a mut PlayerConfig,
        side: usize,
    ) -> Option<&'a mut PlayConfig> {
        let setting = self.setting(player)?;
        let config = player.play_config_mut(setting.mode);
        Some(if setting.is_battle && side == 1 {
            config.battle_2p_playconfig_mut()
        } else {
            &mut config.playconfig
        })
    }

    fn update_bars(&mut self, main: &mut MainContext) {
        self.update_bar(main, Target::Current);
    }

    fn select_song(&mut self, main: &mut MainContext, mode: BmsPlayerMode) {
        self.play = Some(mode);
        self.update_preview(main);
    }

    fn search(&mut self, main: &mut MainContext, text: &str) {
        if crate::java_text::is_blank(text) {
            return;
        }
        let search = DirectoryBar::search(text);
        let source = main.library.with(&main.player);
        if search.children(&source).is_empty() {
            return;
        }
        let search: Arc<Bar> = search.into();
        self.bars
            .add_search(search.clone(), main.config.max_search_bar_count as usize);
        self.update_bar(main, Target::Top);
        self.bars.select(&search);
        self.refresh_scores();
    }

    fn update_local_table(&mut self, main: &mut MainContext) -> bool {
        let selected = self.selected().cloned();
        let mut environment = BarEnvironment {
            library: &main.library,
            config: &main.config,
            player: &mut main.player,
            rival: self.rival.as_ref(),
        };
        let update = self
            .bars
            .update_local_table(&mut environment, selected.as_ref());
        let Some(update) = update else { return false };
        main.show_message(
            update.message(),
            2000,
            Color::WHITE,
            MessageScope::MusicSelect,
        );
        true
    }
}

fn ranking_maximum(ranking: Option<&RankingData>) -> usize {
    ranking.map_or(1, |ranking| ranking.total_player().max(1))
}
