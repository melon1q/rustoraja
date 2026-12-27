use super::audio_effect::{self, AudioEffect};
use super::{EffectSettings, EffectTarget, EffectType};

/// FX スロット 1 つ分の実行状態。ミキサースレッドからのみ使う。
///
/// - ON/OFF・種類・対象の切り替えは [`EffectSlot::FADE_SECONDS`] のクロスフェードで行う。
///   種類や対象を変えるときは一度フェードアウトしてから切り替え、フェードインする
/// - パラメータは [`EffectSlot::PARAM_SMOOTH_SECONDS`] の時定数で追従させる
/// - 停止中(フェード 0)は何もしないので、バッファはビット単位でそのまま
/// - エフェクト本体とそのバッファは、その種類が最初に選ばれたとき・サンプルレートが変わったときに
///   確保する
pub struct EffectSlot {
    channels: usize,
    effects: [Option<Box<dyn AudioEffect>>; EffectType::ALL.len()],
    dry: Vec<f32>,
    sample_rate: u32,
    /// 使用中のエフェクト。停止中は `None`
    effect_type: EffectType,
    target: EffectTarget,
    fade: f64,
    fade_target: f64,
    param: [f64; EffectSettings::PARAMS],
    param_target: [f64; EffectSettings::PARAMS],
}

impl EffectSlot {
    pub const FADE_SECONDS: f64 = 0.02;
    pub const PARAM_SMOOTH_SECONDS: f64 = 0.05;
    pub const CHUNK_FRAMES: usize = 32;

    pub fn new(channels: usize) -> Self {
        Self {
            channels,
            effects: Default::default(),
            dry: vec![0.0; Self::CHUNK_FRAMES * channels],
            sample_rate: 0,
            effect_type: EffectType::None,
            target: EffectTarget::Master,
            fade: 0.0,
            fade_target: 0.0,
            param: [0.0; EffectSettings::PARAMS],
            param_target: [0.0; EffectSettings::PARAMS],
        }
    }

    /// ブロックの先頭で呼び、設定を取り込む。種類・対象の切り替えはフェードが 0 のときだけ行う。
    pub fn update(&mut self, settings: &EffectSettings, slot: usize, sample_rate: u32) {
        let active = settings.is_active(slot);
        let want_type = settings.effect_type(slot);
        let want_target = settings.target(slot);
        self.param_target = std::array::from_fn(|param| {
            f64::from(settings.param(slot, param)) / f64::from(EffectSettings::PARAM_MAX)
        });

        if sample_rate != self.sample_rate {
            // ストリーム再オープン時: バッファを作り直し、新しいレートでフェードインし直す
            self.sample_rate = sample_rate;
            self.effects = Default::default();
            self.effect_type = EffectType::None;
            self.fade = 0.0;
        }
        if self.fade == 0.0 && (want_type != self.effect_type || want_target != self.target) {
            self.effect_type = if active { want_type } else { EffectType::None };
            self.target = want_target;
            let effect = &mut self.effects[self.effect_type as usize];
            if effect.is_none() {
                *effect = audio_effect::create(self.effect_type, sample_rate, self.channels);
            }
            if let Some(effect) = effect {
                effect.reset();
                self.param = self.param_target;
            }
        }
        let wanted = active && want_type == self.effect_type && want_target == self.target;
        self.fade_target = if wanted { 1.0 } else { 0.0 };
    }

    /// 処理が必要か(鳴っている、またはフェード中)
    pub fn is_running(&self) -> bool {
        self.effect_type != EffectType::None && (self.fade > 0.0 || self.fade_target > 0.0)
    }

    pub fn target(&self) -> EffectTarget {
        self.target
    }

    pub fn fade(&self) -> f64 {
        self.fade
    }

    pub fn effect_type(&self) -> EffectType {
        self.effect_type
    }

    pub fn process(&mut self, buf: &mut [f32], frames: usize) {
        if !self.is_running() {
            return;
        }
        let Some(effect) = &mut self.effects[self.effect_type as usize] else {
            return;
        };
        let chunk_frames = Self::CHUNK_FRAMES as f64;
        let sample_rate = f64::from(self.sample_rate);
        let fade_step = chunk_frames / (Self::FADE_SECONDS * sample_rate);
        let smooth = 1.0 - (-chunk_frames / (Self::PARAM_SMOOTH_SECONDS * sample_rate)).exp();
        let used = &mut buf[..frames * self.channels];
        for chunk in used.chunks_mut(Self::CHUNK_FRAMES * self.channels) {
            for (param, &target) in self.param.iter_mut().zip(&self.param_target) {
                let diff = target - *param;
                *param = if diff.abs() < 1e-4 {
                    target
                } else {
                    *param + diff * smooth
                };
            }
            effect.set_params(self.param[0], self.param[1]);

            let from = self.fade;
            let to = if self.fade_target > from {
                self.fade_target.min(from + fade_step)
            } else {
                self.fade_target.max(from - fade_step)
            };
            if from == 1.0 && to == 1.0 {
                effect.process(chunk);
            } else {
                let dry = &mut self.dry[..chunk.len()];
                dry.copy_from_slice(chunk);
                effect.process(chunk);
                let chunk_frames = (chunk.len() / self.channels) as f64;
                let wet_frames = chunk.chunks_exact_mut(self.channels);
                for (n, (wet, dry)) in wet_frames.zip(dry.chunks_exact(self.channels)).enumerate() {
                    let fade = (from + (to - from) * (n + 1) as f64 / chunk_frames) as f32;
                    for (wet, &dry) in wet.iter_mut().zip(dry) {
                        *wet = dry + (*wet - dry) * fade;
                    }
                }
            }
            self.fade = to;
            if to == 0.0 {
                // フェードアウト完了。残りはドライのまま
                effect.reset();
                break;
            }
        }
    }
}

/// `EffectTest.java` のうち、[`EffectSlot`] 単体の部分の移植
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::test_signal::{bits, noise, sine};

    const RATE: u32 = 48000;
    const BLOCK: usize = 512;

    fn settings(effect: EffectType, target: EffectTarget, params: &[i32]) -> EffectSettings {
        EffectSettings::new(&[true], &[effect as i32], &[target as i32], params)
    }

    fn run(slot: &mut EffectSlot, settings: &EffectSettings, input: &[f32]) -> Vec<f32> {
        let mut buf = input.to_vec();
        slot.update(settings, 0, RATE);
        slot.process(&mut buf, BLOCK);
        buf
    }

    #[test]
    fn fades_in_and_out_and_returns_to_bypass() {
        let mut slot = EffectSlot::new(2);
        let on = settings(EffectType::Chorus, EffectTarget::Master, &[]);
        let input = noise(5, BLOCK * 2);
        run(&mut slot, &on, &input);
        assert!(slot.is_running() && slot.fade() > 0.0 && slot.fade() < 1.0);
        run(&mut slot, &on, &input);
        assert_eq!(slot.fade(), 1.0, "fully on after the fade");
        run(&mut slot, &EffectSettings::NONE, &input);
        run(&mut slot, &EffectSettings::NONE, &input);
        assert_eq!(slot.fade(), 0.0, "fully off after the fade");
        let output = run(&mut slot, &EffectSettings::NONE, &input);
        assert!(!slot.is_running());
        assert_eq!(bits(&input), bits(&output), "bypass after disable");
    }

    #[test]
    fn type_change_crosses_zero() {
        let mut slot = EffectSlot::new(2);
        let reverb = settings(EffectType::Reverb, EffectTarget::Master, &[]);
        let delay = settings(EffectType::Delay, EffectTarget::Key, &[]);
        let input = noise(6, BLOCK * 2);
        for _ in 0..10 {
            run(&mut slot, &reverb, &input);
        }
        assert_eq!((slot.effect_type(), slot.fade()), (EffectType::Reverb, 1.0));
        let mut saw_zero = false;
        for _ in 0..10 {
            run(&mut slot, &delay, &input);
            if slot.effect_type() == EffectType::Reverb {
                assert_eq!(
                    slot.target(),
                    EffectTarget::Master,
                    "old target while fading"
                );
            }
            saw_zero |= slot.fade() == 0.0;
        }
        assert!(saw_zero);
        assert_eq!((slot.effect_type(), slot.fade()), (EffectType::Delay, 1.0));
        assert_eq!(slot.target(), EffectTarget::Key);
    }

    #[test]
    fn parameter_change_is_smoothed() {
        // LPF のカットオフを最小→最大に飛ばしても、1 ブロック内の出力の跳びが小さい
        let mut slot = EffectSlot::new(2);
        let low = settings(EffectType::Lowpass, EffectTarget::Master, &[0, 0]);
        let high = settings(EffectType::Lowpass, EffectTarget::Master, &[100, 0]);
        let tone = sine(3000.0, 0.5, BLOCK, RATE);
        for _ in 0..20 {
            run(&mut slot, &low, &tone);
        }
        let output = run(&mut slot, &high, &tone);
        let first_chunk = &output[..EffectSlot::CHUNK_FRAMES * 2];
        assert!(first_chunk.iter().all(|v| v.abs() < 0.1));
    }
}
