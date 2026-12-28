//! Background work with an IR: reviews, favorites, startup and rivals.

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use beatoraja::ir::review_editor::ReviewEditor;
use beatoraja::ir::{
    IrConnection, IrError, IrFavoriteSync, IrFavoriteUpdate, IrPlayerData, IrReview, IrReviewState,
    IrReviewSync, IrScoreData, IrScoreSync, IrStartup, IrStatus, RankingDataCache,
};
use beatoraja::rival_data_accessor::{RivalDataAccessor, RivalSync};
use beatoraja::song::SongData;
use beatoraja::{CourseData, IrConfig, PlayerInformation, ScoreData, ScoreDatabaseAccessor};
use common::{FakeIr, Gate};

const WAIT: Duration = Duration::from_secs(10);

fn hash(digit: &str) -> String {
    digit.repeat(64)
}

fn status(slot: usize, connection: Arc<dyn IrConnection>) -> IrStatus {
    IrStatus {
        slot,
        name: format!("ir{slot}"),
        connection,
        player: IrPlayerData::default(),
    }
}

fn configs() -> [IrConfig; 2] {
    let mut secondary = IrConfig::new("secondary");
    secondary.sync_review_level = true;
    secondary.sync_favorite = true;
    [IrConfig::new("primary"), secondary]
}

#[test]
fn reviews_are_sent_in_order_without_a_retry() {
    let (gate, entered, release) = Gate::new();
    let (sent, reviews) = channel();
    let (sent, first) = (Mutex::new(sent), AtomicBool::new(true));
    let caller = thread::current().id();
    let ir = Arc::new(FakeIr {
        set_review: Some(Box::new(move |review| {
            assert_ne!(thread::current().id(), caller);
            sent.lock().unwrap().send(review).unwrap();
            if first.swap(false, Ordering::SeqCst) {
                gate.pass();
                return Err(IrError::OutcomeUnknown("fixture timeout".into()));
            }
            Ok(None)
        })),
        ..FakeIr::default()
    });
    let mut configs = configs();
    let primary = status(0, ir.clone());
    assert!(IrReviewSync::for_primary(&configs, std::slice::from_ref(&primary)).is_none());
    configs[0].sync_review_level = true;
    // A failed primary login never falls back
    let secondary = status(1, Arc::new(FakeIr::default()));
    assert!(IrReviewSync::for_primary(&configs, std::slice::from_ref(&secondary)).is_none());

    let sync = IrReviewSync::for_primary(&configs, &[secondary, primary]).unwrap();
    let (a, b) = (hash("a"), hash("b"));
    let next = |reviews: &Receiver<IrReview>| {
        let review = reviews.recv_timeout(WAIT).unwrap();
        (
            review.sha256().to_owned(),
            review.level().unwrap(),
            review.ln_mode().unwrap(),
        )
    };
    sync.offer_level(&a.to_uppercase(), 1.0, 0);
    entered.recv_timeout(WAIT).unwrap();
    assert_eq!(next(&reviews), (a.clone(), 1.0, 0));
    sync.offer_level(&a, 2.0, 0);
    sync.offer_level(&b, 4.5, 0);
    sync.offer_level(&a, 6.0, 2);
    sync.offer_level(&a, 0.0, 0);
    assert!(reviews.try_recv().is_err(), "no parallel request");
    release.send(()).unwrap();
    assert_eq!(next(&reviews), (a.clone(), 0.0, 0));
    assert_eq!(next(&reviews), (b, 4.5, 0));
    assert_eq!(next(&reviews), (a.clone(), 6.0, 2));
    sync.close();
    sync.offer_level(&a, 10.0, 0);
    assert!(reviews.recv_timeout(Duration::from_millis(100)).is_err());
}

fn reactions(state: &Arc<AtomicI32>, gate: Option<Gate>) -> FakeIr {
    let (shown, changed) = (state.clone(), state.clone());
    let gate = Mutex::new(gate);
    FakeIr {
        review: Some(Box::new(move |(sha256, ln_mode)| {
            let favorite = shown.load(Ordering::SeqCst);
            Ok(Some(IrReviewState::new(&sha256, ln_mode, favorite)?))
        })),
        set_review: Some(Box::new(move |review| {
            if let Some(gate) = gate.lock().unwrap().take() {
                gate.pass();
            }
            let update = review.favorite().unwrap();
            let state = changed.load(Ordering::SeqCst) & !update.flag();
            let state = state | if update.selected() { update.flag() } else { 0 };
            changed.store(state, Ordering::SeqCst);
            let ln_mode = review.ln_mode().unwrap();
            Ok(Some(IrReviewState::new(review.sha256(), ln_mode, state)?))
        })),
        ..FakeIr::default()
    }
}

fn update(flag: i32, selected: bool) -> IrFavoriteUpdate {
    IrFavoriteUpdate::new(flag, selected).unwrap()
}

#[test]
fn favorites_are_confirmed_by_the_ir() {
    let state = Arc::new(AtomicI32::new(128));
    let ir = Arc::new(reactions(&state, None));
    let mut configs = configs();
    let primary = status(0, ir.clone());
    assert!(IrFavoriteSync::for_primary(&configs, std::slice::from_ref(&primary), None).is_none());
    configs[0].sync_favorite = true;
    let secondary = status(1, ir.clone());
    assert!(IrFavoriteSync::for_primary(&configs, &[secondary], None).is_none());

    let sha256 = hash("a");
    let sync = IrFavoriteSync::new(ir.clone(), None, "account".into(), Duration::ZERO);
    let get = |answer: beatoraja::ir::Answer| answer.recv_timeout(WAIT).unwrap();
    let update_now = |flag, selected| get(sync.update(&sha256, 0, update(flag, selected)).unwrap());
    let query = |force| get(sync.query(&sha256, 0, force).unwrap()).unwrap();
    assert!(update_now(1, true).is_err(), "not looked up yet");
    assert_eq!(query(false).favorite(), 128);
    query(false);
    assert_eq!(ir.count("review"), 1);
    for flag in [1, 2, 4, 8, 16, 32] {
        update_now(flag, true).unwrap();
    }
    assert_eq!(
        (state.load(Ordering::SeqCst), ir.count("set_review")),
        (191, 6)
    );
    update_now(1, false).unwrap();
    assert_eq!(state.load(Ordering::SeqCst), 190);
    state.store(16, Ordering::SeqCst);
    assert_eq!(query(true).favorite(), 16);
    assert_eq!(ir.count("review"), 2);
    assert!(sync.query("bad", 0, false).is_err());
}

#[test]
fn an_uncertain_favorite_must_be_looked_up_again() {
    let ir = FakeIr {
        set_review: Some(Box::new(|_| Err(IrError::OutcomeUnknown("timeout".into())))),
        ..reactions(&Arc::default(), None)
    };
    let ir = Arc::new(ir);
    let sync = IrFavoriteSync::new(ir.clone(), None, "account".into(), Duration::ZERO);
    let sha256 = hash("a");
    let query = sync.query(&sha256, 0, true).unwrap();
    query.recv_timeout(WAIT).unwrap().unwrap();
    for flag in [1, 2] {
        let answer = sync.update(&sha256, 0, update(flag, true)).unwrap();
        assert!(answer.recv_timeout(WAIT).unwrap().is_err());
    }
    assert_eq!(ir.count("set_review"), 1);
}

#[test]
fn waiting_favorites_of_a_flag_are_merged() {
    let (gate, entered, release) = Gate::new();
    let state = Arc::default();
    let ir = Arc::new(reactions(&state, Some(gate)));
    let sync = IrFavoriteSync::new(ir.clone(), None, "account".into(), Duration::ZERO);
    let sha256 = hash("a");
    let query = sync.query(&sha256, 0, true).unwrap();
    query.recv_timeout(WAIT).unwrap().unwrap();
    let send = |flag, selected| sync.update(&sha256, 0, update(flag, selected)).unwrap();
    let first = send(1, true);
    entered.recv_timeout(WAIT).unwrap();
    let answers = [first, send(2, true), send(2, false), send(4, true)];
    release.send(()).unwrap();
    for answer in answers {
        answer.recv_timeout(WAIT).unwrap().unwrap();
    }
    assert_eq!(
        (ir.count("set_review"), state.load(Ordering::SeqCst)),
        (3, 5)
    );
}

fn answered(editor: &mut ReviewEditor) {
    let start = std::time::Instant::now();
    while !editor.can_refresh() {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(1));
        editor.update();
    }
}

fn song() -> SongData {
    let mut song = SongData::default();
    song.set_sha256(hash("a"));
    song.title = "反応テスト".into();
    song
}

/// `Lwjgl3FavoriteReviewTest.java`
#[test]
fn reactions_change_only_after_the_ir_has_answered() {
    let mut offline = ReviewEditor::new(&song(), 2, None, true);
    assert_eq!(offline.title, "反応テスト  [HCN]");
    assert!(offline.status.starts_with("Primary IR"));
    assert!(!offline.can_change() && !offline.can_refresh());
    offline.toggle(0);
    offline.refresh();
    assert!(!offline.is_selected(0) && !offline.can_refresh());

    // An unknown flag is kept, too.
    let state = Arc::new(AtomicI32::new(32 | 64));
    let (gate, entered, release) = Gate::new();
    let ir = Arc::new(reactions(&state, Some(gate)));
    let sync = IrFavoriteSync::new(ir.clone(), None, "account".into(), Duration::ZERO);
    let sync = Arc::new(sync);
    let mut editor = ReviewEditor::new(&song(), 2, Some(sync.clone()), false);
    assert!(!editor.can_change() && !editor.can_refresh());
    assert_eq!(editor.status, "取得中…");
    editor.toggle(0);
    assert!(!editor.is_selected(0), "not looked up yet");
    answered(&mut editor);
    assert!(editor.can_change() && editor.is_selected(5) && !editor.is_selected(0));

    editor.toggle(0);
    entered.recv_timeout(WAIT).unwrap();
    editor.update();
    assert_eq!(editor.status, "送信中…");
    assert!(editor.is_selected(0) && !editor.can_change());
    editor.toggle(0);
    editor.refresh();
    release.send(()).unwrap();
    answered(&mut editor);
    assert!(editor.is_selected(0) && editor.can_change());
    assert_eq!(
        (state.load(Ordering::SeqCst), ir.count("set_review")),
        (97, 1)
    );
    editor.toggle(0);
    answered(&mut editor);
    assert!(!editor.is_selected(0) && editor.is_selected(5));
    assert_eq!(
        (state.load(Ordering::SeqCst), ir.count("set_review")),
        (96, 2)
    );

    // A closed panel leaves the requests of the next one alone.
    assert_eq!(ir.count("review"), 1);
    drop(editor);
    let mut editor = ReviewEditor::new(&song(), 2, Some(sync.clone()), false);
    answered(&mut editor);
    assert_eq!(ir.count("review"), 1, "a recent answer is used again");
    drop(editor);
    state.store(1, Ordering::SeqCst);
    let mut editor = ReviewEditor::new(&song(), 2, Some(sync.clone()), true);
    answered(&mut editor);
    assert!(editor.is_selected(0) && !editor.is_selected(5));
    assert_eq!(ir.count("review"), 2);
    sync.close();
    editor.toggle(1);
    answered(&mut editor);
    assert!(!editor.can_change());
}

#[test]
fn unconfirmed_reactions_cannot_be_changed() {
    let is_failing = Arc::new(AtomicBool::new(false));
    let fails = is_failing.clone();
    let ir = Arc::new(FakeIr {
        review: Some(Box::new(move |(sha256, ln_mode)| {
            if fails.load(Ordering::SeqCst) {
                return Err(IrError::failed("fixture lookup failure"));
            }
            Ok(Some(IrReviewState::new(&sha256, ln_mode, 4)?))
        })),
        set_review: Some(Box::new(|_| Err(IrError::OutcomeUnknown("timeout".into())))),
        ..FakeIr::default()
    });
    let sync = IrFavoriteSync::new(ir.clone(), None, "account".into(), Duration::ZERO);
    let mut editor = ReviewEditor::new(&song(), 0, Some(Arc::new(sync)), false);
    answered(&mut editor);
    editor.toggle(0);
    answered(&mut editor);
    assert!(editor.is_selected(0) && !editor.can_change());
    assert!(editor.status.ends_with("\ntimeout"), "{}", editor.status);
    editor.refresh();
    answered(&mut editor);
    assert!(!editor.is_selected(0) && editor.is_selected(2) && editor.can_change());
    is_failing.store(true, Ordering::SeqCst);
    editor.refresh();
    answered(&mut editor);
    assert!(!editor.can_change());
    assert!(editor.status.ends_with("\nfixture lookup failure"));
    editor.toggle(0);
    assert_eq!(ir.count("set_review"), 1);

    // A chart that cannot have a review
    let sync = IrFavoriteSync::new(ir, None, "account".into(), Duration::ZERO);
    let editor = ReviewEditor::new(&song(), 3, Some(Arc::new(sync)), false);
    assert!(!editor.can_change() && editor.can_refresh());
}

#[test]
fn startup_uses_one_connection_for_an_ir() {
    let mut configs = [
        IrConfig::new("good"),
        IrConfig::new("no account"),
        IrConfig::new("rejected"),
        IrConfig::new("missing"),
    ];
    for index in [0, 2, 3] {
        configs[index].set_userid("user");
        configs[index].set_password("password");
    }
    let opened = Arc::new(Mutex::new(Vec::new()));
    let connections = opened.clone();
    let startup = IrStartup::with_connections(&configs, move |name| {
        connections.lock().unwrap().push(name.to_owned());
        let name = name.to_owned();
        let login = match name.as_str() {
            "missing" => return None,
            "good" => Ok(IrPlayerData::default()),
            _ => Err(IrError::failed("rejected")),
        };
        let illegal = if name == "no account" {
            Err(IrError::failed("broken"))
        } else {
            Ok(vec![name.clone()])
        };
        Some(Arc::new(FakeIr {
            login: Some(Box::new(move |account| {
                assert_eq!(account.id.as_deref(), Some("user"));
                login.clone()
            })),
            illegal_songs: Some(Box::new(move |()| illegal.clone())),
            ..FakeIr::default()
        }))
    });
    let mut illegal = Vec::new();
    assert!(startup.collect_illegal_songs(|songs| illegal.extend(songs)));
    assert_eq!(illegal, ["good", "rejected"]);
    let logged_in = startup.login();
    assert_eq!(logged_in.len(), 1);
    assert_eq!((logged_in[0].slot, logged_in[0].name.as_str()), (0, "good"));
    assert!(startup.login().is_empty(), "accounts are used once");
    let mut opened = opened.lock().unwrap().clone();
    opened.sort();
    // An IR that could not be opened is tried again
    assert_eq!(
        opened,
        ["good", "missing", "missing", "no account", "rejected"]
    );
    startup.close();
    assert!(startup.collect_illegal_songs(|_| ()));
}

fn save_rival(directory: &Path, file: &str, name: &str, revision: i64, perfect: i32) {
    let database = ScoreDatabaseAccessor::new(&directory.join(file));
    database.create_table();
    database.set_information(&PlayerInformation {
        id: Some(name.into()),
        name: Some(name.into()),
        sync_revision: revision,
        ..PlayerInformation::default()
    });
    let mut score = ScoreData::default();
    score.sha256 = hash("b");
    score.notes = 500;
    score.early[0] = perfect;
    assert!(database.set_score_data(&[score]));
}

fn rival_scores(accessor: &RivalDataAccessor) -> Vec<(String, i32)> {
    let mut song = SongData::default();
    song.set_sha256(hash("b"));
    let rivals = accessor.rivals();
    let score = |rival: &beatoraja::rival_data_accessor::Rival| {
        let name = rival.information.name.clone().unwrap();
        (name, rival.read_score(&song, 0).unwrap().exscore())
    };
    let mut scores: Vec<_> = rivals.iter().map(score).collect();
    scores.sort();
    scores
}

#[test]
fn rivals_are_kept_when_the_ir_fails() {
    let root = tempfile::tempdir().unwrap();
    save_rival(root.path(), "ir042.db", "Cached", 12, 400);
    save_rival(root.path(), "local.db", "Local", -1, 500);
    let sync = |ir: FakeIr, import_rivals| RivalSync {
        ir: status(0, Arc::new(ir)),
        import_rivals,
        import_scores: None,
    };
    let offline = [("Cached".to_owned(), 800), ("Local".to_owned(), 1000)];
    for sync in [
        None,
        Some(sync(FakeIr::default(), true)),
        Some(sync(FakeIr::default(), false)),
    ] {
        let accessor = RivalDataAccessor::new(root.path());
        accessor.update_now(sync.as_ref());
        assert_eq!(rival_scores(&accessor), offline);
    }

    let revisions = Arc::new(Mutex::new(Vec::new()));
    let seen = revisions.clone();
    let ir = FakeIr {
        rivals: Some(Box::new(|()| {
            Ok(vec![IrPlayerData {
                id: Some("42".into()),
                name: Some("Synced".into()),
                rank: None,
            }])
        })),
        scores_since: Some(Box::new(move |(player, revision)| {
            assert_eq!(player.unwrap().id.as_deref(), Some("42"));
            seen.lock().unwrap().push(revision);
            let score = IrScoreData {
                sha256: hash("b"),
                epg: revision as i32,
                notes: 500,
                ..IrScoreData::default()
            };
            Ok(IrScoreSync {
                scores: vec![score],
                score_revision: revision + 1,
                has_more: revision < 14,
            })
        })),
        ..FakeIr::default()
    };
    let accessor = RivalDataAccessor::new(root.path());
    accessor.update_now(Some(&sync(ir, true)));
    assert_eq!(*revisions.lock().unwrap(), [12, 13, 14]);
    let expected = [("Local".to_owned(), 1000), ("Synced".to_owned(), 28)];
    assert_eq!(rival_scores(&accessor), expected);
    let saved = ScoreDatabaseAccessor::new(&root.path().join("ir042.db"));
    assert_eq!(saved.information().unwrap().sync_revision, 15);
}

#[test]
fn rankings_are_kept_by_chart_and_ln_mode() {
    let mut song = SongData::default();
    song.set_sha256(hash("a"));
    let mut undefined_ln = song.clone();
    undefined_ln.feature |= SongData::FEATURE_UNDEFINEDLN;
    let mut cache = RankingDataCache::default();
    cache.put_song(&song, 0, 1);
    cache.put_song(&undefined_ln, 1, 2);
    assert_eq!(cache.song(&song, 2), Some(&1));
    assert_eq!(cache.song(&undefined_ln, 1), Some(&2));
    assert_eq!(cache.song(&undefined_ln, 0), None);
    let course = |song: &SongData| CourseData {
        songs: vec![Some(song.clone()); 2],
        ..CourseData::default()
    };
    cache.put_course(&course(&undefined_ln), 0, 3);
    assert_eq!(cache.course(&course(&undefined_ln), 0), Some(&3));
    assert_eq!(cache.course(&course(&undefined_ln), 1), None);
    cache.put_course(&course(&SongData::default()), 0, 4);
    assert_eq!(cache.course(&course(&SongData::default()), 0), None);
}
