use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::preview_canvas::PreviewCanvas;
use super::preview_demo::{self, PreviewDemo};
use super::silent_audio::SilentAudio;
use super::{PreviewClock, PreviewSandbox, preview_guard, supports};
use crate::graphics::{Color, Pixmap, Rectangle, Texture};
use crate::main_context::MainContextParts;
use crate::main_state::{StateMut, StateRef};
use crate::play::bga::BgaProcessor;
use crate::skin::object::{Canvas, Paint, Placement, SkinOffset};
use crate::skin::text::Fonts;
use crate::skin::{self, Skin, SkinConfig, SkinHeader, SkinType};
use crate::system_sound_manager::SystemSoundManager;
use crate::timer_manager::Clock;
use crate::{BmsResource, MainContext, PlayerResource, TimerManager, Validatable};

/// シークで時計を進めるときの1フレームの長さ(ms)。台本・判定はこの間隔で進む
const SEEK_FRAME: i64 = 16;

type SharedClock = Arc<Mutex<PreviewClock<Box<dyn Fn() -> i64 + Send>>>>;

/// スキンプレビュー1回分の環境
///
/// デモ画面に、本体と共有しないタイマー・曲とスコア・スキンの位置の調整・隔離環境を与える。
/// スキンの読み込みと描画は [`preview_guard`] の中で行うので、音・保存・IR 送信などは実行されず、
/// Lua の io の書き込みは [`PreviewSandbox`] に入る。
///
/// タイマーはプレビュー専用の時計で動くので、一時停止すると止まり、シークすると進む
pub struct PreviewContext {
    main: MainContext,
    demo: Box<dyn PreviewDemo>,
    skin: Skin,
    sandbox: Arc<PreviewSandbox>,
    clock: SharedClock,
    kind: SkinType,
    /// 状態の表示の帯に使う、1ピクセルの白い画像
    blank: Texture,
}

/// 再生の状態。同じスキンを読み直すときに引き継ぐ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    scenario: usize,
    time: i64,
    is_paused: bool,
}

fn lock(clock: &SharedClock) -> MutexGuard<'_, PreviewClock<Box<dyn Fn() -> i64 + Send>>> {
    clock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 本体の設定と曲のデータベースだけを使う、独立した環境
fn isolated(outer: &MainContext, clock: &SharedClock, fonts: Fonts) -> MainContext {
    let audio = Arc::new(SilentAudio);
    let movies = outer.resource.bms.movie_loader().clone();
    let bga = BgaProcessor::new(&outer.config, Some(movies));
    let bms = BmsResource::new(audio.clone(), bga);
    let mut main = MainContext::new(MainContextParts {
        config: outer.config.clone(),
        player: outer.player.clone(),
        resource: PlayerResource::new(bms, &outer.player),
        library: outer.library.clone(),
        ir: Vec::new(),
        rivals: outer.rivals.clone(),
        audio,
        sounds: SystemSoundManager::new("", ""),
        now: outer.now,
    });
    let clock = clock.clone();
    main.timer = TimerManager::with_clock(move || lock(&clock).now());
    main.boot_time = outer.boot_time;
    main.targets.clone_from(&outer.targets);
    main.fonts = fonts;
    main
}

/// スキンの設定にある位置の調整を反映する。Lua のスキンは読み込み中にも値を読む
fn set_offsets(main: &mut MainContext, header: &SkinHeader, config: &SkinConfig) {
    for custom in &header.offsets {
        let mut saved = config.properties.offset.iter();
        let saved = saved.rfind(|saved| saved.name.as_deref() == Some(&custom.name));
        let index = usize::try_from(custom.id).ok();
        if let Some(saved) = saved
            && let Some(offset) = index.and_then(|index| main.offsets.get_mut(index))
        {
            *offset = SkinOffset {
                x: saved.x as f32,
                y: saved.y as f32,
                w: saved.w as f32,
                h: saved.h as f32,
                r: saved.r as f32,
                a: saved.a as f32,
            };
        }
    }
}

impl PreviewContext {
    /// 種類に合ったデモ画面を作り、スキンを読み込んで Timer=0 から始める。読み込めなければ `None`
    ///
    /// `fonts`: 前のプレビューで読み込んだフォント
    pub fn load(
        outer: &MainContext,
        kind: SkinType,
        header: &SkinHeader,
        config: &SkinConfig,
        fonts: Fonts,
    ) -> Option<Self> {
        let mut config = config.clone();
        if !config.validate() {
            return None;
        }
        let source: Clock = outer.timer.clock().clone();
        let clock = PreviewClock::new(Box::new(move || source()) as Box<dyn Fn() -> i64 + Send>);
        let clock = Arc::new(Mutex::new(clock));
        let sandbox = Arc::new(PreviewSandbox::default());
        preview_guard::call(sandbox.clone(), || {
            let mut main = isolated(outer, &clock, fonts);
            set_offsets(&mut main, header, &config);
            let mut demo = preview_demo::create(&mut main, kind);
            let path = Path::new(config.path.as_deref()?);
            let state = StateRef {
                main: &main,
                screen: demo.screen(),
            };
            let mut skin = skin::load(path, kind, &config.properties, state)?;
            skin.state.credit = Some((skin.header.name.clone(), skin.header.author.clone()));
            main.skin = skin.state.clone();
            // レーンや判定はスキンが要る。スキンの値を読む前に用意する
            demo.rewind(&mut main);
            skin.prepare(&mut StateMut {
                main: &mut main,
                screen: demo.screen(),
            });
            let blank = Pixmap::from_rgba(1, 1, vec![255; 4])?;
            let mut context = Self {
                main,
                demo,
                skin,
                sandbox: sandbox.clone(),
                clock: clock.clone(),
                kind,
                blank: Texture::new(blank),
            };
            context.restart();
            Some(context)
        })
    }

    /// プレビューを終え、次に使えるフォントを返す
    pub fn into_fonts(self) -> Fonts {
        self.main.fonts
    }

    /// 操作できるか。デモ画面のない種類は動かない
    pub fn is_playable(&self) -> bool {
        supports(self.kind)
    }

    /// Timer=0 からやり直す
    fn restart(&mut self) {
        self.main.timer.restart();
        self.skin.reset_timers(&mut StateMut {
            main: &mut self.main,
            screen: self.demo.screen(),
        });
        self.demo.rewind(&mut self.main);
    }

    /// タイマーと台本を1フレーム分進める
    fn advance(&mut self) {
        self.main.timer.update();
        if self.demo.advance(&mut self.main) {
            self.restart();
        }
        // デモから本体への要求はない。スキンが何か頼んでいても使わない
        self.main.take_requests();
    }

    fn guarded<T>(&mut self, action: impl FnOnce(&mut Self) -> T) -> T {
        preview_guard::call(self.sandbox.clone(), || action(self))
    }

    /// Timer=0 からの経過時間(ms)
    pub fn time(&self) -> i64 {
        self.main.timer.now_time()
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.clock).is_paused()
    }

    /// 一時停止する・再開する。止めている間もスキンは描く(時間が進まない)
    pub fn set_paused(&mut self, is_paused: bool) {
        lock(&self.clock).set_paused(is_paused);
        self.main.timer.update();
    }

    /// Timer=0 から、台本も最初からやり直す
    pub fn rewind(&mut self) {
        self.guarded(Self::restart);
    }

    /// 前後に移動する。進めるときは [`SEEK_FRAME`] ごとに台本・判定を進め(描画はしない)、
    /// 戻すときは Timer=0 からやり直して目的の時刻まで進める。一巡したときは最初に戻る
    pub fn seek(&mut self, millis: i64) {
        self.guarded(|context| {
            context.main.timer.update();
            let target = (context.time() + millis).max(0);
            if millis < 0 {
                context.restart();
            }
            let mut remaining = target - context.time();
            while remaining > 0 {
                let step = remaining.min(SEEK_FRAME);
                lock(&context.clock).skip(step * 1_000_000);
                remaining -= step;
                context.advance();
            }
        });
    }

    /// 選べるシナリオの名前。なければ空
    pub fn scenarios(&self) -> &'static [&'static str] {
        self.demo.scenarios()
    }

    pub fn scenario(&self) -> usize {
        self.demo.scenario()
    }

    /// シナリオを切り替えて、最初からやり直す
    pub fn set_scenario(&mut self, index: usize) {
        if index < self.scenarios().len() {
            self.guarded(|context| {
                context.demo.set_scenario(&mut context.main, index);
                context.restart();
            });
        }
    }

    pub fn playback(&self) -> Playback {
        Playback {
            scenario: self.scenario(),
            time: self.time(),
            is_paused: self.is_paused(),
        }
    }

    /// 前のプレビューの続きから見せる
    pub fn resume(&mut self, playback: Playback) {
        if !self.is_playable() {
            return;
        }
        if playback.scenario != 0 {
            self.set_scenario(playback.scenario);
        }
        self.seek(playback.time);
        self.set_paused(playback.is_paused);
    }

    /// 音・保存など、止めた処理とスキンが書いたファイル
    pub fn sandbox(&self) -> &PreviewSandbox {
        &self.sandbox
    }

    /// スキンに見せている状態
    pub fn state(&mut self) -> StateRef<'_> {
        StateRef {
            main: &self.main,
            screen: self.demo.screen(),
        }
    }

    /// 1フレーム分進めて、範囲の中に描く。`hints` があれば、状態と操作方法も描く
    pub fn draw(
        &mut self,
        outer: &MainContext,
        canvas: &mut dyn Canvas,
        placement: &Placement,
        hints: Option<&str>,
    ) {
        self.main.now = outer.now;
        self.main.fps = outer.fps;
        self.main.refresh_rate = outer.refresh_rate;
        let size = (self.skin.width, self.skin.height);
        self.guarded(|context| {
            context.advance();
            if size.0 <= 0.0 || size.1 <= 0.0 || !canvas.push_clip(placement.region) {
                return;
            }
            let mut inner = PreviewCanvas::new(canvas, placement, size);
            context.draw_skin(&mut inner);
            if let Some(hints) = hints {
                context.draw_overlay(&mut inner, size, hints);
            }
            canvas.pop_clip();
        });
    }

    fn draw_skin(&mut self, canvas: &mut PreviewCanvas) {
        let screen = self.demo.screen();
        let main = &mut self.main;
        let transform = self.skin.transform(StateRef { main, screen });
        let mut state = StateMut { main, screen };
        self.skin.update_custom_objects(&mut state);
        canvas.with_transform(transform, |canvas| self.skin.draw(canvas, &mut state));
    }

    /// 状態の表示(スキンの座標で、下端に半透明の帯)
    fn draw_overlay(&self, canvas: &mut dyn Canvas, (width, height): (f32, f32), hints: &str) {
        let size = (height as i32 / 30).max(10);
        let unit = size as f32;
        let line_height = unit * 1.4;
        let bar_height = line_height * 2.0 + unit * 0.6;
        let shade = Paint::new(Color::new(0.0, 0.0, 0.0, 0.65));
        canvas.draw_texture(
            &self.blank,
            Rectangle::new(0.0, 0.0, width, bar_height),
            &shade,
        );
        let path = &self.main.config.systemfontpath;
        let Some(font) = self.main.fonts.system(path, size) else {
            return;
        };
        let (x, y) = (unit * 0.6, bar_height - unit * 0.4);
        font.draw(canvas, &self.status(), (x, y), Color::WHITE);
        let gray = Color::new(0.75, 0.75, 0.75, 1.0);
        font.draw(canvas, hints, (x, y - line_height), gray);
    }

    /// 再生の状態、時刻とシナリオ
    pub fn status(&self) -> String {
        let time = self.time().max(0);
        let mut text = format!(
            "{}   {}:{:02}.{}",
            if self.is_paused() {
                "PAUSED"
            } else {
                "PLAYING"
            },
            time / 60000,
            time / 1000 % 60,
            time / 100 % 10
        );
        let (scenario, names) = (self.scenario(), self.scenarios());
        if let Some(name) = names.get(scenario) {
            text += &format!("   [{}/{}] {name}", scenario + 1, names.len());
        }
        text
    }
}
