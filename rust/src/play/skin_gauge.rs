use crate::graphics::Rectangle;
use crate::java_random::JavaRandom;
use crate::main_state::{StateMut, StateRef};
use crate::play::GrooveGauge;
use crate::skin::object::{Animation, Canvas, Digits, Placement, SkinObject, placed};

/// ゲージの種類ごとの画像の数
const IMAGES_PER_TYPE: usize = 6;

/// アニメーションの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GaugeAnimation {
    /// ランダム
    Random,
    /// 増加
    Increase,
    /// 減少
    Decrease,
    /// 点滅
    Flickering,
}

impl GaugeAnimation {
    pub const ALL: [Self; 4] = [
        Self::Random,
        Self::Increase,
        Self::Decrease,
        Self::Flickering,
    ];

    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(id).ok()?).copied()
    }
}

/// 表示するゲージ
#[derive(Debug, Clone, Copy, Default)]
struct Shown {
    value: f32,
    gauge_type: usize,
    max: f32,
    border: f32,
}

/// ゲージオブジェクト
pub struct SkinGauge {
    placement: Placement,
    /// 一枚の画像につき、ゲージの種類とボーダーの上下ごとの36個
    images: Animation<Digits>,
    /// 知らない種類なら何も描かない
    animation_type: Option<GaugeAnimation>,
    /// アニメーションする範囲
    animation_range: i32,
    /// アニメーション間隔(ms)
    duration: i64,
    /// ゲージの粒の数
    parts: i32,
    /// リザルト用 ゲージが0から最終値まで増える演出の開始時間(ms)
    pub start_time: i64,
    /// リザルト用 ゲージが0から最終値まで増える演出の終了時間(ms)
    pub end_time: i64,
    /// 表示するゲージのプレイヤー側 0:1P 1:2P。BATTLE 以外では 2P も 1P のゲージを表示する
    pub player: usize,
    /// 譜面オプションによるプレイモード変更時にボーダーが丁度割り切れるゲージ粒数になっているかがチェック済みか
    is_mode_checked: bool,
    random: JavaRandom,
    animation: i32,
    next_animation_time: i64,
    shown: Shown,
    current: Option<Digits>,
}

impl SkinGauge {
    pub fn new(
        images: Animation<Digits>,
        parts: i32,
        animation_type: i32,
        animation_range: i32,
        duration: i32,
    ) -> Self {
        Self {
            placement: Placement::default(),
            images,
            animation_type: GaugeAnimation::from_id(animation_type),
            animation_range,
            duration: duration.into(),
            parts,
            start_time: 0,
            end_time: 500,
            player: 0,
            is_mode_checked: false,
            random: JavaRandom::from_entropy(),
            animation: 0,
            next_animation_time: 0,
            shown: Shown::default(),
            current: None,
        }
    }

    fn animate(&mut self, time: i64) {
        let range = self.animation_range;
        if self.animation_type == Some(GaugeAnimation::Flickering) {
            self.animation = time.checked_rem(self.duration).unwrap_or(0) as i32;
            return;
        }
        if self.next_animation_time >= time {
            return;
        }
        self.next_animation_time = time + self.duration;
        let steps = (range + 1).max(1);
        self.animation = match self.animation_type {
            Some(GaugeAnimation::Random) => {
                (self.random.next_double() * f64::from(range + 1)) as i32
            }
            Some(GaugeAnimation::Increase) => (self.animation + range) % steps,
            Some(GaugeAnimation::Decrease) => (self.animation + 1) % steps,
            _ => 0,
        };
    }

    /// ボーダーが丁度割り切れるゲージ粒数に変更
    fn check_mode(&mut self, state: StateRef, gauge: &GrooveGauge) {
        if std::mem::replace(&mut self.is_mode_checked, true) {
            return;
        }
        let resource = &state.main.resource;
        let mode = resource.model.as_ref().map(|model| model.mode());
        if resource.original_mode == mode || self.parts <= 0 {
            return;
        }
        let elements = gauge.gauges().iter().map(|gauge| gauge.property());
        let parts = elements.filter_map(|element| {
            let mut parts = (self.parts..).take_while(|parts| *parts as f32 <= element.max);
            parts.find(|parts| element.border % (element.max / *parts as f32) == 0.0)
        });
        self.parts = parts.max().unwrap_or(0).max(self.parts);
    }

    fn find_shown(&mut self, time: i64, state: StateRef) -> Option<Shown> {
        let result = state.screen.result();
        let play = state.screen.play().and_then(|play| play.parts());
        let gauge = match (result, play) {
            (Some(result), _) => result.display_gauge(state.main)?,
            (None, Some(play)) => play.gauge(self.player),
            (None, None) => return None,
        };
        self.animate(time);
        self.check_mode(state, gauge);
        let gauge_type = match result {
            Some(result) => usize::try_from(result.gauge_type()).ok()?,
            None => gauge.gauge_type(),
        };
        let element = gauge.gauges().get(gauge_type)?.property();
        let mut value = gauge.value();
        if let Some(result) = result {
            value = result.final_gauge_value(state.main);
            if time < self.start_time {
                value = element.min;
            } else if time < self.end_time {
                let rate = element.max * (time - self.start_time) as f32
                    / (self.end_time - self.start_time) as f32;
                value = value.min(rate.max(element.min));
            }
        }
        Some(Shown {
            value,
            gauge_type,
            max: element.max,
            border: element.border,
        })
    }
}

impl SkinObject for SkinGauge {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        let shown = self.find_shown(time, state);
        self.current = self.images.frame(time, state).cloned();
        self.placement.is_visible &= shown.is_some() && self.current.is_some();
        self.shown = shown.unwrap_or_default();
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, _state: &mut StateMut) {
        let (Some(images), Some(animation_type)) = (&self.current, self.animation_type) else {
            return;
        };
        let Shown {
            value,
            gauge_type,
            max,
            border,
        } = self.shown;
        let row = if gauge_type >= GrooveGauge::CLASS {
            gauge_type - 3
        } else {
            gauge_type
        };
        let lit = if value > 0.0 {
            ((value * self.parts as f32 / max) as i32).max(1)
        } else {
            0
        };
        let (region, color) = (self.placement.region, self.placement.color);
        for part in 1..=self.parts {
            let is_below_border = part as f32 * max / (self.parts as f32) < border;
            let area = Rectangle {
                x: region.x + region.width * (part - 1) as f32 / self.parts as f32,
                width: region.width / self.parts as f32,
                ..region
            };
            let mut draw = |kind: usize, color| {
                let index = row * IMAGES_PER_TYPE + kind + usize::from(is_below_border);
                if let Some(Some(image)) = images.get(index) {
                    self.placement.draw_plain(canvas, image, area, color);
                }
            };
            if animation_type != GaugeAnimation::Flickering {
                let kind = if lit == part {
                    4
                } else if lit - self.animation > part {
                    0
                } else {
                    2
                };
                draw(kind, color);
                continue;
            }
            draw(if lit >= part { 0 } else { 2 }, color);
            if part == lit {
                let half = self.duration as f32 / 2.0 - 1.0;
                let animation = i64::from(self.animation);
                let alpha = if animation < self.duration / 2 {
                    animation as f32 / half
                } else {
                    (self.duration - 1 - animation) as f32 / half
                };
                let mut glow = color;
                glow.a *= alpha;
                draw(4, glow);
            }
        }
    }
}
