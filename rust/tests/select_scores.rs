//! Scores shown while selecting follow the scoring rule that a play of the chart would use.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use beatoraja::bms::model::{BmsModel, ChartInformation, Mode, PathChartSource, decoder_for};
use beatoraja::pattern::KeyModeConvert;
use beatoraja::play::{GrooveGauge, SecondaryScoringRule};
use beatoraja::play_data_accessor::{ScoreAttempt, ScoreOutcome};
use beatoraja::select::PrimaryScoreDataCache;
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{SongData, SongDatabaseAccessor, SqliteSongDatabaseAccessor};
use beatoraja::{ClearType, Config, PlayDataAccessor, PlayerConfig, ScoreData};

struct Library {
    root: tempfile::TempDir,
    data: PlayDataAccessor,
    player: PlayerConfig,
    cache: PrimaryScoreDataCache,
}

fn decode(path: &Path, lntype: i32, randoms: Option<Vec<i32>>) -> BmsModel {
    let info = ChartInformation::new(PathChartSource::new(path), lntype, randoms);
    let mut decoder = decoder_for(&path.to_string_lossy()).unwrap();
    decoder.decode(&info).unwrap()
}

fn song(model: &BmsModel) -> SongData {
    SongData::from_model(model.clone(), false)
}

impl Library {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("test")).unwrap();
        let mut config = Config::default();
        config.playerpath = root.path().display().to_string();
        config.playername = "test".into();
        let mut player = PlayerConfig::default();
        player.gauge = GrooveGauge::NORMAL as i32;
        Self {
            data: PlayDataAccessor::new(&config),
            player,
            cache: PrimaryScoreDataCache::default(),
            root,
        }
    }

    fn write(&self, name: &str, body: &str) -> std::path::PathBuf {
        let header = "#PLAYER 1\n#BPM 120\n#RANK 2\n#TOTAL 400\n#WAV01 a.wav\n";
        let path = self.root.path().join(format!("{name}.bme"));
        fs::write(&path, format!("#TITLE {name}\n{header}{body}\n")).unwrap();
        path
    }

    fn chart(&self, name: &str, lane: &str) -> BmsModel {
        let body = format!("#001{lane}:01\n#002{lane}:01");
        decode(&self.write(name, &body), 0, None)
    }

    fn rule(&mut self, rule: SecondaryScoringRule) {
        self.player.set_primary_scoring_rule(Mode::Beat7K, rule);
    }

    fn gauge(&mut self, gauge: usize) {
        self.player.gauge = gauge as i32;
    }

    fn standard(
        &self,
        model: &BmsModel,
        judges: [i32; 2],
        clear: ClearType,
        notes: i32,
        lnmode: i32,
    ) {
        let mut score = ScoreData::new(model.mode());
        score.sha256.clone_from(&model.sha256);
        score.notes = notes;
        score.passnotes = notes;
        score.early[..2].copy_from_slice(&judges);
        score.clear = clear.id();
        score.minbp = 0;
        score.gauge = GrooveGauge::NORMAL as i32;
        let saved = self
            .data
            .write_score_data(Some(&mut score), model, lnmode, true);
        assert!(saved);
    }

    fn attempt(
        &self,
        rule: SecondaryScoringRule,
        model: &BmsModel,
        judges: [i32; 2],
        clear: ClearType,
        native: [i32; 2],
    ) {
        let mut judge_counts = [0; 12];
        judge_counts[0] = judges[0];
        judge_counts[2] = judges[1];
        let attempt = ScoreAttempt {
            sha256: model.sha256.clone(),
            mode: 0,
            outcome: ScoreOutcome::Finished,
            notes: 2,
            passed: 2,
            combo: 1,
            minbp: 0,
            clear,
            gauge: GrooveGauge::NORMAL as i32,
            gauge_value: 90.0,
            judge_counts,
            native_score: native[0],
            native_max_score: native[1],
            metadata: None,
        };
        self.data.write_rule_attempt(rule, &attempt, true);
    }

    fn read(&self, song: &SongData, lnmode: i32) -> Option<(i32, i32)> {
        let scores = self.cache.with(&self.data, &self.player);
        let score = scores.read_score(song, lnmode)?;
        Some((score.exscore(), score.clear))
    }

    fn info(&self, song: &SongData) -> (i32, i32) {
        let scores = self.cache.with(&self.data, &self.player);
        let info = scores.scoring_info(song, 0).unwrap();
        (info.notes, info.maximum_score)
    }
}

#[test]
fn lamps_follow_the_effective_rule() {
    use SecondaryScoringRule::{Angolmois, Bemuse, Lr2, Pulsus};
    let mut library = Library::new();
    let path = library.write("song", "#00119:01\n#00219:01");
    let model = decode(&path, 0, None);
    let song = song(&model);
    library.standard(&model, [0, 2], ClearType::Easy, 2, 0);
    library.attempt(Lr2, &model, [2, 0], ClearType::Perfect, [-1, -1]);

    let standard = Some((2, ClearType::Easy.id()));
    assert_eq!(library.read(&song, 0), standard);
    library.rule(Lr2);
    let native = Some((4, ClearType::Perfect.id()));
    assert_eq!(library.read(&song, 0), native);
    let context = |library: &Library| {
        let scores = library.cache.with(&library.data, &library.player);
        scores.selection_context()
    };
    let before = context(&library);
    library
        .player
        .set_key_mode_convert(KeyModeConvert::SevenToNine);
    library.player.set_seven_to_nine_pattern(1);
    assert_ne!(context(&library), before);
    assert_eq!(library.read(&song, 0), standard, "a converted chart");
    library.player.set_key_mode_convert(KeyModeConvert::Off);
    library.cache.clear();
    let scores = library.cache.with(&library.data, &library.player);
    for _ in 0..2 {
        let mut read = Vec::new();
        let collect = |_: &SongData, score: Option<&ScoreData>| read.push(score.unwrap().exscore());
        scores.read_scores(collect, std::slice::from_ref(&song), 0);
        assert_eq!(read, [4]);
        assert!(scores.contains(&song, 0));
    }
    library.gauge(GrooveGauge::EXHARD);
    assert_eq!(library.read(&song, 0), standard, "an unsupported gauge");
    library.gauge(GrooveGauge::NORMAL);
    library.rule(Bemuse);
    assert_eq!(library.read(&song, 0), standard, "a rule for timing only");
    library.rule(Pulsus);
    assert_eq!(library.read(&song, 0), None, "never played with this rule");

    let hold = decode(&library.write("hold", "#00159:0101\n#00219:01"), 0, None);
    let hold = self::song(&hold);
    assert_eq!(library.read(&hold, 0), None);
    assert_eq!(library.info(&hold), (3, 6));
    library.rule(Angolmois);
    assert_eq!(library.info(&hold), (2, 750));
    library.gauge(GrooveGauge::EXHARD);
    assert_eq!(library.info(&hold), (2, 4));
}

fn find(library: &Library, songs: &SqliteSongDatabaseAccessor, condition: &str) -> Vec<String> {
    let scores = library.cache.with(&library.data, &library.player);
    let found = scores.query_songs(songs, condition, None);
    found.iter().map(|song| song.sha256().to_owned()).collect()
}

fn database(library: &Library, models: &[&BmsModel]) -> SqliteSongDatabaseAccessor {
    let path = library.root.path().join("song.db");
    let songs = SqliteSongDatabaseAccessor::new(&path, None, ArchiveOptions::default());
    let mut rows: Vec<_> = models.iter().map(|model| song(model)).collect();
    songs.set_songs(&mut rows);
    songs
}

#[test]
fn queries_use_the_scores_of_the_effective_rule() {
    use SecondaryScoringRule::{Angolmois, Lr2};
    let mut library = Library::new();
    let a = library.chart("native", "19");
    let b = library.chart("standard", "11");
    let c = library.chart("unplayed-native", "19");
    let d = library.chart("unplayed-everywhere", "19");
    let songs = database(&library, &[&a, &b, &c, &d]);
    library.standard(&a, [0, 0], ClearType::Failed, 2, 0);
    library.standard(&b, [1, 1], ClearType::Hard, 2, 0);
    library.standard(&c, [2, 0], ClearType::Normal, 2, 0);
    library.rule(Lr2);
    library.attempt(Lr2, &a, [0, 2], ClearType::Normal, [-1, -1]);

    let set = |library: &Library, condition: &str| -> BTreeSet<String> {
        find(library, &songs, condition).into_iter().collect()
    };
    let hashes = |models: &[&BmsModel]| -> BTreeSet<String> {
        models.iter().map(|model| model.sha256.clone()).collect()
    };
    assert_eq!(set(&library, "score.clear = 5"), hashes(&[&a]));
    let updated = format!(
        "song.sha256 = '{}' AND scorelog.score > scorelog.oldscore",
        a.sha256
    );
    assert_eq!(set(&library, &updated), hashes(&[&a]));
    assert_eq!(set(&library, "score.sha256 IS NULL"), hashes(&[&c, &d]));
    let top = "score.sha256 IS NOT NULL ORDER BY score.rule_score DESC LIMIT 1";
    assert_eq!(find(&library, &songs, top), [b.sha256.as_str()]);

    library.rule(Angolmois);
    library.attempt(Angolmois, &a, [0, 0], ClearType::Normal, [900, 1000]);
    let rank = "score.rule_score * 100.0 / NULLIF(score.rule_max_score, 0) >= 88.88";
    assert_eq!(set(&library, rank), hashes(&[&a]));
    library.gauge(GrooveGauge::EXHARD);
    assert_eq!(set(&library, "score.clear = 5"), hashes(&[&c]));

    let ln = library.chart("ln-mode", "59");
    songs.set_songs(&mut [song(&ln)]);
    library.standard(&ln, [1, 0], ClearType::Easy, 2, 0);
    library.standard(&ln, [1, 0], ClearType::Hard, 1, 1);
    library.rule(Lr2);
    library.gauge(GrooveGauge::NORMAL);
    let condition = format!("song.sha256 = '{}' AND score.clear = 6", ln.sha256);
    library.player.lnmode = 1;
    assert_eq!(set(&library, &condition), hashes(&[&ln]));
    library.player.lnmode = 0;
    assert!(set(&library, &condition).is_empty());
}

#[test]
fn random_branches_decide_the_ln_mode() {
    use SecondaryScoringRule::{Beatoraja, Lr2};
    let mut library = Library::new();
    let body =
        "#RANDOM 2\n#IF 1\n#00159:0101\n#ENDIF\n#IF 2\n#00119:01\n#ENDIF\n#ENDRANDOM\n#00219:01";
    let path = library.write("branch", body);
    let hold = decode(&path, 1, Some(vec![1]));
    let taps = decode(&path, 1, Some(vec![2]));
    library.standard(&taps, [1, 0], ClearType::Easy, 2, 1);
    library.standard(&hold, [3, 0], ClearType::Hard, 3, 1);
    library.attempt(Lr2, &taps, [0, 2], ClearType::Normal, [-1, -1]);
    library.rule(Lr2);
    library.player.lnmode = 1;
    for (branch, planned, expected) in [
        (1, &taps, ClearType::Normal.id()),
        (2, &hold, ClearType::Hard.id()),
    ] {
        let indexed = decode(&path, 0, Some(vec![branch]));
        let songs = database(&library, &[&indexed]);
        let song = song(&indexed);
        library.cache.refresh_plan(song.sha256());
        library.cache.adopt(song.sha256(), planned);
        library.cache.clear();
        let clear = |library: &Library, lnmode| library.read(&song, lnmode).unwrap().1;
        assert_eq!(clear(&library, 1), expected);
        library.cache.clear();
        let scores = library.cache.with(&library.data, &library.player);
        let mut read = Vec::new();
        let collect = |_: &SongData, score: Option<&ScoreData>| read.push(score.unwrap().clear);
        scores.read_scores(collect, std::slice::from_ref(&song), 1);
        assert_eq!(read, [expected]);
        for table in ["score", "scorelog"] {
            let sha256 = song.sha256();
            let condition = format!("song.sha256 = '{sha256}' AND {table}.clear = {expected}");
            assert_eq!(find(&library, &songs, &condition).len(), 1, "{condition}");
        }
        if branch == 2 {
            assert_eq!(clear(&library, 0), ClearType::Normal.id());
            assert_eq!(clear(&library, 1), ClearType::Hard.id());
            library.player.longnote_mode = 1;
            library.player.longnote_rate = 1.0;
            assert_eq!(clear(&library, 1), ClearType::Normal.id());
            library.rule(Beatoraja);
            assert_eq!(clear(&library, 1), ClearType::Easy.id());
        }
    }
}
