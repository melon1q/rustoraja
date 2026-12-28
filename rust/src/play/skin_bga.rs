use super::skin_practice::SkinPractice;
use crate::graphics::TextureRegion;
use crate::main_state::{PlayState, StateMut, StateRef};
use crate::skin::object::{Canvas, Paint, Placement, SkinObject, StretchType, nudged, placed};
use crate::skin::skin_property::TIMER_PLAY;
use crate::{Config, bms_player_mode};

/// BGAオブジェクト
pub struct SkinBga {
    placement: Placement,
    fallback_practice: SkinPractice,
}

impl SkinBga {
    pub fn new(bga_expand: i32) -> Self {
        let mut placement = Placement::default();
        placement.stretch = match bga_expand {
            Config::BGAEXPAND_KEEP_ASPECT_RATIO => StretchType::KeepAspectRatioFitInner,
            Config::BGAEXPAND_OFF => StretchType::KeepAspectRatioNoExpanding,
            _ => StretchType::Stretch,
        };
        Self {
            placement,
            fallback_practice: SkinPractice::new(0),
        }
    }
}

fn is_practice(state: StateRef) -> bool {
    let mode = state.main.resource.play_mode;
    mode.is_some_and(|mode| mode.mode == bms_player_mode::Mode::Practice)
}

impl SkinObject for SkinBga {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        let Some(play) = state.screen.play().filter(|_| self.placement.is_visible) else {
            self.placement.is_visible = false;
            return;
        };
        let is_waiting = matches!(
            play.state(),
            PlayState::Preload | PlayState::Practice | PlayState::Ready
        );
        let time_in_chart = if is_waiting {
            -1
        } else {
            state.main.timer.elapsed(TIMER_PLAY).unwrap_or(0)
        };
        state.main.resource.bms.bga().prepare_bga(time_in_chart);
        if is_practice(state) {
            let region = self.placement.region;
            self.fallback_practice.prepare_fallback(time, region);
        }
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        if is_practice(state.as_ref()) {
            let skin = state.main.skin.play.as_ref();
            if !skin.is_some_and(|skin| skin.has_practice) {
                self.fallback_practice.draw(canvas, state);
            }
            return;
        }
        let frames = state.main.resource.bms.bga().frames();
        for frame in frames {
            let (mut area, mut image) = (
                self.placement.region,
                TextureRegion::from(frame.texture.clone()),
            );
            if !frame.fills {
                self.placement.stretch.apply(&mut area, &mut image);
            }
            let paint = Paint {
                shader: frame.shader,
                ..self.placement.paint()
            };
            canvas.draw(&image, nudged(area), None, &paint);
        }
    }
}
