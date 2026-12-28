use std::rc::Rc;
use std::sync::OnceLock;

use crate::graphics::{Pixmap, Texture, TextureRegion};
use crate::main_state::StateRef;
use crate::play::bga::Movie;
use crate::skin::property::TimerProperty;

/// タイマーに合わせて順に切り替わるもの
#[derive(Clone)]
pub struct Animation<T> {
    pub frames: Rc<[T]>,
    /// 無ければ画面の時間に合わせる
    timer: Option<TimerProperty>,
    /// 一巡する時間(ミリ秒)。0 なら切り替わらない
    cycle: i32,
}

/// 一枚の画像。読めなかった画像は `None`
pub type Frame = Option<TextureRegion>;

impl<T> Animation<T> {
    pub fn new(frames: Vec<T>, timer: Option<TimerProperty>, cycle: i32) -> Self {
        Self {
            frames: frames.into(),
            timer,
            cycle,
        }
    }

    pub fn index(&self, time: i64, state: StateRef) -> usize {
        if self.cycle == 0 || self.frames.is_empty() {
            return 0;
        }
        let time = match &self.timer {
            Some(timer) => match timer.millis(state) {
                Some(start) => time - start,
                None => return 0,
            },
            None => time,
        };
        if time < 0 {
            return 0;
        }
        let length = self.frames.len() as i64;
        let index = (time * length / i64::from(self.cycle)) % length;
        usize::try_from(index).unwrap_or(0)
    }

    pub fn frame(&self, time: i64, state: StateRef) -> Option<&T> {
        self.frames.get(self.index(time, state))
    }
}

impl Animation<Frame> {
    pub fn is_valid(&self) -> bool {
        self.frames.iter().any(Option::is_some)
    }
}

/// 数字の画像。0 から 9 と、空白、符号など
pub type Digits = Rc<[Frame]>;

impl Animation<Digits> {
    pub fn is_valid(&self) -> bool {
        { self.frames.iter() }.any(|digits| digits.iter().any(Option::is_some))
    }
}

/// 画面が決める画像
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    Stagefile,
    Backbmp,
    Banner,
    Black,
    White,
    /// 知らない番号。何も描かない
    Unknown,
}

impl Reference {
    pub fn from_id(id: i32) -> Self {
        match id {
            100 => Self::Stagefile,
            101 => Self::Backbmp,
            102 => Self::Banner,
            110 => Self::Black,
            111 => Self::White,
            _ => Self::Unknown,
        }
    }

    pub fn image(self, state: StateRef) -> Frame {
        let bms = &state.main.resource.bms;
        match self {
            Self::Stagefile => bms.stagefile().cloned(),
            Self::Backbmp => bms.backbmp.clone(),
            Self::Banner => bms.banner().cloned(),
            Self::Black => Some(plain(0)),
            Self::White => Some(plain(1)),
            Self::Unknown => None,
        }
    }
}

/// 黒と白の画素
fn plain(x: i32) -> TextureRegion {
    static TEXTURE: OnceLock<Texture> = OnceLock::new();
    let texture = TEXTURE.get_or_init(|| {
        let pixels = vec![0, 0, 0, 255, 255, 255, 255, 255];
        let pixmap = Pixmap::from_rgba(2, 1, pixels);
        Texture::new(pixmap.unwrap_or_else(|| Pixmap::new(2, 1)))
    });
    TextureRegion::new(texture.clone(), x, 0, 1, 1)
}

/// スキンのソースイメージ
pub enum SkinSource {
    Images(Animation<Frame>),
    Reference(Reference),
    Movie(SourceMovie),
}

/// 繰り返し再生する動画
pub struct SourceMovie {
    movie: Box<dyn Movie>,
    /// 最後に描いた時間。再生を始めるまでは `None`
    last_time: Option<i64>,
}

impl SourceMovie {
    pub fn new(movie: Box<dyn Movie>) -> Self {
        Self {
            movie,
            last_time: None,
        }
    }

    fn frame(&mut self, time: i64) -> Frame {
        // スキンプレビューでは時間が戻る。動画は戻せないので、最初から再生し直す
        if self.last_time.is_none_or(|last| time < last) {
            self.movie.play(time, true);
        }
        self.last_time = Some(time);
        self.movie.frame(time).map(TextureRegion::from)
    }
}

impl From<TextureRegion> for SkinSource {
    fn from(image: TextureRegion) -> Self {
        Self::Images(Animation::new(vec![Some(image)], None, 0))
    }
}

impl SkinSource {
    pub fn images(images: Vec<Frame>, timer: Option<TimerProperty>, cycle: i32) -> Self {
        Self::Images(Animation::new(images, timer, cycle))
    }

    /// 描けるものが一つでもあるか
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Images(images) => images.is_valid(),
            Self::Reference(_) | Self::Movie(_) => true,
        }
    }

    pub fn is_movie(&self) -> bool {
        matches!(self, Self::Movie(_))
    }

    pub fn image(&mut self, time: i64, state: StateRef) -> Frame {
        match self {
            Self::Images(images) => images.frame(time, state)?.clone(),
            Self::Reference(reference) => reference.image(state),
            Self::Movie(movie) => movie.frame(time),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::graphics::Texture;

    struct Recorder(Arc<Mutex<Vec<i64>>>);

    impl Movie for Recorder {
        fn frame(&mut self, _: i64) -> Option<Texture> {
            None
        }

        fn play(&mut self, time: i64, _: bool) {
            self.0.lock().unwrap().push(time);
        }

        fn stop(&mut self) {}
    }

    #[test]
    fn movies_start_again_when_time_goes_back() {
        let started = Arc::new(Mutex::new(Vec::new()));
        let mut movie = SourceMovie::new(Box::new(Recorder(started.clone())));
        for time in [100, 200, 200, 5000, 0, 16, 16, 900, 400, 500] {
            movie.frame(time);
        }
        assert_eq!(*started.lock().unwrap(), [100, 0, 400]);
    }
}
