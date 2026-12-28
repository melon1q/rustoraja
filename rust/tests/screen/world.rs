use std::fs;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use beatoraja::audio::{AudioBus, AudioDriver, KeySound, SoundFile};
use beatoraja::bms::model::BmsModel;
use beatoraja::main_context::{MainContext, MainContextParts, Request};
use beatoraja::main_state::Screen;
use beatoraja::play::bga::BgaProcessor;
use beatoraja::select::bar::SongLibrary;
use beatoraja::song::sqlite_song_database_accessor::ArchiveOptions;
use beatoraja::song::{
    SongDatabaseAccessor, SongResource, SongUpdateTask, SqliteSongDatabaseAccessor,
};
use beatoraja::system_sound_manager::SystemSoundManager;
use beatoraja::{
    BmsResource, Config, MainStateType, PlayDataAccessor, PlayerConfig, PlayerResource,
    RivalDataAccessor, TimerManager,
};

/// Records what was played.
#[derive(Default)]
pub struct SilentAudio(pub Mutex<Vec<String>>);

impl AudioDriver for SilentAudio {
    fn play_file(&self, file: &SoundFile, _: f32, _: bool) {
        self.0.lock().unwrap().push(format!("{file:?}"));
    }
    fn set_file_volume(&self, _: &SoundFile, _: f32) {}
    fn is_file_playing(&self, _: &SoundFile) -> bool {
        false
    }
    fn stop_file(&self, _: &SoundFile) {}
    fn dispose_file(&self, _: &SoundFile) {}
    fn set_model(&self, _: &BmsModel, _: &SongResource, _: f32) {}
    fn set_additional_key_sound(&self, _: usize, _: bool, _: Option<&str>) {}
    fn abort(&self) {}
    fn progress(&self) -> f32 {
        1.0
    }
    fn play_sound(&self, _: KeySound, _: f32, _: i32, _: AudioBus) {}
    fn play_judge(&self, _: usize, _: bool) {}
    fn stop_sound(&self, _: KeySound) {}
    fn stop_all(&self) {}
    fn set_sound_volume(&self, _: KeySound, _: f32) {}
    fn set_global_pitch(&self, _: f32) {}
    fn global_pitch(&self) -> f32 {
        1.0
    }
    fn dispose_old(&self) {}
    fn dispose(&self) {}
}

pub struct World {
    pub main: MainContext,
    _root: tempfile::TempDir,
    clock: Arc<AtomicI64>,
}

impl World {
    /// A library with two songs: "one" with two charts and "two" with a 14 key chart.
    pub fn new() -> Self {
        Self::with_header("")
    }

    /// `header` is added to every chart.
    pub fn with_header(header: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = |name: &str| root.path().join(name).display().to_string();
        let songs = [
            ("one/a.bme", "one", 3, 11),
            ("one/b.bme", "one", 5, 12),
            ("two/c.bms", "two", 7, 21),
        ];
        for (file, title, level, lane) in songs {
            let file = root.path().join("songs").join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let player = if lane == 21 { 3 } else { 1 };
            let text = format!(
                "#PLAYER {player}\n#TITLE {title}\n#BPM 120\n#PLAYLEVEL {level}\n#RANK 2\n#TOTAL 300\n#WAV01 a.wav\n#001{lane}:01010101\n#00118:0100\n#00219:01\n{header}"
            );
            fs::write(file, text).unwrap();
        }
        let mut config = Config::default();
        config.playerpath = path("player");
        config.playername = "test".into();
        config.tablepath = path("table");
        fs::create_dir_all(root.path().join("player/test")).unwrap();
        let reviews = root.path().join("reviews.db");
        let database = SqliteSongDatabaseAccessor::new(
            &root.path().join("songs.db"),
            Some(&reviews),
            ArchiveOptions::default(),
        );
        let task = SongUpdateTask::new(None, vec![path("songs")], None, || false);
        assert!(database.update(&task, None));

        let player = PlayerConfig::default();
        let audio = Arc::new(SilentAudio::default());
        let bms = BmsResource::new(audio.clone(), BgaProcessor::new(&config, None));
        let mut main = MainContext::new(MainContextParts {
            resource: PlayerResource::new(bms, &player),
            library: SongLibrary {
                database: Arc::new(database),
                information: None,
                information_path: None,
                play_data: Arc::new(PlayDataAccessor::new(&config)),
                scores: Arc::default(),
            },
            ir: Vec::new(),
            rivals: Arc::new(RivalDataAccessor::new(root.path().join("rival"))),
            audio,
            sounds: SystemSoundManager::new("", ""),
            now: 1_700_000_000_000,
            config,
            player,
        });
        let clock = Arc::new(AtomicI64::new(0));
        let shared = clock.clone();
        main.timer = TimerManager::with_clock(move || shared.load(Ordering::Relaxed));
        main.config_directory = root.path().into();
        Self {
            main,
            _root: root,
            clock,
        }
    }

    pub fn into_parts(self) -> (MainContext, tempfile::TempDir, Arc<AtomicI64>) {
        (self.main, self._root, self.clock)
    }

    /// Enters a screen the way the main loop does.
    pub fn enter(&mut self, screen: &mut dyn Screen) {
        self.main.timer.restart();
        screen.create(&mut self.main);
        screen.prepare(&mut self.main);
    }

    /// Moves the clock.
    pub fn advance(&mut self, ms: i64) {
        self.main.now += ms;
        self.clock.fetch_add(ms * 1_000_000, Ordering::Relaxed);
        self.main.timer.update();
    }

    /// Runs one frame `ms` after the last one.
    pub fn frame(&mut self, screen: &mut dyn Screen, ms: i64) {
        self.advance(ms);
        screen.render(&mut self.main);
        screen.input(&mut self.main);
    }

    /// The last requested screen.
    pub fn next_state(&mut self) -> Option<MainStateType> {
        let requests = self.main.take_requests();
        requests
            .into_iter()
            .rev()
            .find_map(|request| match request {
                Request::ChangeState(state) => Some(state),
                _ => None,
            })
    }
}

pub fn wait(description: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "{description}");
        std::thread::sleep(Duration::from_millis(2));
    }
}
