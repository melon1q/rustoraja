use std::sync::Arc;

use super::preview_demo::PreviewDemo;
use super::preview_fixtures::{self as fixtures, PLAY_DATE};
use crate::ir::RankingData;
use crate::java_hash::hash_str;
use crate::main_state::Screen;
use crate::select::bar::{Bar, BarKind, DirectoryBar, DirectoryKind, GradeBar, SongBar};
use crate::select::{BarManager, MusicSelector};
use crate::skin::skin_property::*;
use crate::song::{FolderData, SongData};
use crate::{ClearType, CourseData, CourseDataConstraint, MainContext, TrophyData};

/// 入力受付開始から最初にカーソルを動かすまで(ms)
const FIRST_MOVE: i64 = 2500;
/// カーソルを動かす間隔(ms)
const MOVE_INTERVAL: i64 = 1800;
/// カーソルを動かす回数
const MOVES: i64 = 4;
/// 最後のカーソル移動からパネルを開くまで(ms)
const PANEL_DELAY: i64 = 2500;
/// パネルを開いている時間(ms)
const PANEL_HOLD: i64 = 3000;
/// パネルを閉じてから Timer=0 に戻るまで(ms)
const END_DELAY: i64 = 1500;
/// カーソル移動から、IR に接続し始めるまでと、読み込みが終わるまで(ms)
const IR_ACCESS: i64 = 400;
const IR_FINISH: i64 = 1200;

/// 選曲画面のデモ。固定の曲リストを表示し、カーソル移動 → IR ランキングの読み込み →
/// オプションパネルの開閉の順に進める
pub(super) struct SelectDemo {
    screen: MusicSelector,
    parent: Arc<Bar>,
    /// 曲リストと、それぞれの IR ランキング
    bars: Vec<(Arc<Bar>, Option<Arc<RankingData>>)>,
    /// 実行済みのカーソル移動の回数
    moved: i64,
}

fn total_notes(songs: &[Option<SongData>]) -> i32 {
    songs.iter().flatten().map(|song| song.notes).sum()
}

fn ranking(bar: &Bar) -> Option<Arc<RankingData>> {
    let score = bar.score();
    let ranking = match &bar.kind {
        BarKind::Song(bar) if bar.exists_song() => {
            let song = bar.song();
            let seed = i64::from(hash_str(song.sha256()));
            fixtures::ranking(song.sha256(), song.notes, score.as_deref(), 40, seed)
        }
        BarKind::Grade(bar) => {
            let notes = total_notes(bar.songs());
            fixtures::ranking("course", notes, score.as_deref(), 25, 7)
        }
        _ => return None,
    };
    Some(Arc::new(ranking))
}

fn course_bar() -> Arc<Bar> {
    let stage = |i: i64| {
        let title = format!("Skin Preview Stage {}", i + 1);
        Some(fixtures::select_chart(&title, "[ANOTHER]", 101 + i, 4, 12))
    };
    let trophy = |(name, missrate, scorerate): (&str, f32, f32)| {
        Some(TrophyData {
            name: Some(name.into()),
            missrate,
            scorerate,
        })
    };
    let trophies = [
        ("bronzemedal", 7.5, 55.0),
        ("silvermedal", 5.0, 70.0),
        ("goldmedal", 2.5, 85.0),
    ];
    let course = CourseData {
        name: "Skin Preview Course".into(),
        songs: (0..4).map(stage).collect(),
        constraint: vec![CourseDataConstraint::Class],
        trophy: trophies.into_iter().map(trophy).collect(),
        ..CourseData::default()
    };
    let notes = total_notes(&course.songs);
    let bar: Arc<Bar> = GradeBar::new(course).into();
    let score = fixtures::score_of("course", notes, 0.78, ClearType::Normal);
    bar.set_score(Some(score));
    bar
}

fn folder_bar() -> Arc<Bar> {
    let folder = DirectoryBar::from(DirectoryKind::Folder {
        folder: Some(FolderData {
            title: "Skin Preview Folder".into(),
            adddate: PLAY_DATE as i32,
            ..FolderData::default()
        }),
        crc: "preview".into(),
    });
    folder.set_lamps([3, 2, 1, 1, 4, 6, 5, 3, 2, 1, 0]);
    folder.into()
}

/// 表示する曲リスト。カーソル移動で、譜面・コース・新曲(未プレイ)・フォルダの順に止まる
fn create_bars(main: &MainContext) -> Vec<Arc<Bar>> {
    let chart = |subtitle, seed, difficulty, level| {
        fixtures::select_chart("Skin Preview", subtitle, seed, difficulty, level)
    };
    let played = |song: SongData, seed, skill, clear| -> Arc<Bar> {
        let score = fixtures::select_score(&song, &main.player, seed, skill, clear);
        let bar: Arc<Bar> = SongBar::new(song).into();
        bar.set_score(score);
        bar
    };
    let mut long_notes = fixtures::select_chart("Preview Long Notes", "[ANOTHER]", 6, 4, 11);
    long_notes.feature = SongData::FEATURE_LONGNOTE | SongData::FEATURE_CHARGENOTE;
    long_notes.adddate = (main.now / 1000) as i32; // 新曲
    let mut mines = fixtures::select_chart("Preview Mines", "[HYPER]", 7, 3, 10);
    mines.feature = SongData::FEATURE_MINENOTE;
    let mut random = fixtures::select_chart("Preview Random", "[NORMAL]", 8, 2, 8);
    random.feature = SongData::FEATURE_RANDOM;
    let mut missing = SongData::default();
    missing.title = "Missing Chart".into();
    missing.subtitle = "(not owned)".into();
    missing.set_sha256(format!("{:064x}", 9));

    vec![
        played(chart("[ANOTHER]", 1, 4, 12), 21, 0.85, ClearType::Hard),
        played(chart("[HYPER]", 2, 3, 9), 22, 0.9, ClearType::ExHard),
        course_bar(),
        SongBar::new(long_notes).into(),
        folder_bar(),
        SongBar::new(missing).into(),
        played(mines, 23, 0.7, ClearType::Easy),
        played(chart("[NORMAL]", 3, 2, 5), 24, 0.97, ClearType::FullCombo),
        played(chart("[BEGINNER]", 4, 1, 2), 25, 0.99, ClearType::Perfect),
        played(chart("[LEGGENDARIA]", 5, 5, 12), 26, 0.4, ClearType::Failed),
        played(random, 27, 0.6, ClearType::AssistEasy),
        DirectoryBar::container("LAMP UPDATE", Vec::new()).into(),
    ]
}

impl SelectDemo {
    pub fn new(main: &mut MainContext) -> Self {
        let bars = create_bars(main);
        let mut demo = Self {
            screen: MusicSelector::new(main, BarManager::new()),
            parent: DirectoryBar::container("Skin Preview", Vec::new()).into(),
            bars: { bars.into_iter() }
                .map(|bar| {
                    let ranking = ranking(&bar);
                    (bar, ranking)
                })
                .collect(),
            moved: 0,
        };
        demo.rewind(main);
        demo
    }

    /// 選んでいるバーの曲かコースを、スキンに見せる
    fn show_selected(&self, main: &mut MainContext) {
        let selected = self.screen.selected();
        let song = selected.and_then(|bar| bar.song());
        let grade = selected.and_then(|bar| bar.grade());
        main.resource.song = song.map(SongBar::song);
        main.resource.course = grade.map(|grade| grade.course.clone());
    }
}

impl PreviewDemo for SelectDemo {
    fn screen(&mut self) -> &mut dyn Screen {
        &mut self.screen
    }

    fn advance(&mut self, main: &mut MainContext) -> bool {
        let (now, input) = (main.timer.now_time(), main.skin.input);
        let move_time = |i| input + FIRST_MOVE + MOVE_INTERVAL * i;
        let panel_open = move_time(MOVES - 1) + PANEL_DELAY;
        let panel_close = panel_open + PANEL_HOLD;
        if now > panel_close + END_DELAY {
            return true;
        }
        if now > input {
            main.timer.switch(TIMER_STARTINPUT, true);
        }
        main.timer.switch(TIMER_SONGBAR_CHANGE, true);
        while self.moved < MOVES && now > move_time(self.moved) {
            self.screen.move_cursor(true);
            self.screen.selected_bar_moved(main);
            self.moved += 1;
        }
        let is_panel_open = now > panel_open && now <= panel_close;
        self.screen.set_panel(main, i32::from(is_panel_open));
        self.show_selected(main);

        // カーソル移動の後、接続中 → 読み込み完了
        let selected = self.screen.bars.selected_index();
        let ranking = self
            .bars
            .get(selected)
            .and_then(|(_, ranking)| ranking.clone());
        let elapsed = main.timer.elapsed(TIMER_SONGBAR_CHANGE).unwrap_or(0);
        let is_connecting = ranking.is_some() && (IR_ACCESS..IR_FINISH).contains(&elapsed);
        let ranking = ranking.filter(|_| elapsed >= IR_FINISH);
        let timers = [
            (TIMER_IR_CONNECT_BEGIN, is_connecting),
            (TIMER_IR_CONNECT_SUCCESS, ranking.is_some()),
            (TIMER_IR_CONNECT_FAIL, false),
        ];
        for (timer, is_on) in timers {
            main.timer.switch(timer, is_on);
        }
        self.screen.show_ranking(ranking);
        false
    }

    /// カーソルを先頭に戻し、パネルを閉じる
    fn rewind(&mut self, main: &mut MainContext) {
        self.moved = 0;
        self.screen.set_panel(main, 0);
        let bars = self.bars.iter().map(|(bar, _)| bar.clone()).collect();
        self.screen
            .bars
            .set_bars(Some(self.parent.clone()), bars, 0);
        self.screen.selected_bar_moved(main);
        self.show_selected(main);
    }
}
