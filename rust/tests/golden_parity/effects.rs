use beatoraja::audio::audio_effect::{self, AudioEffect};
use beatoraja::audio::{EffectSettings, EffectSlot, EffectType, effect_parameters};

use super::{LIBM_TOLERANCE, Line, b, join, near_bits64s, replay, samples};

/// Slots are tested with the settings of this slot.
const SLOT: usize = 1;

fn effect_type(line: &Line, index: usize) -> EffectType {
    EffectType::ALL[line.arg::<usize>(index)]
}

fn settings(line: &Line) -> EffectSettings {
    let (types, targets, params) = (line.list(1), line.list(2), line.list(3));
    EffectSettings::new(&line.flags(0), &types, &targets, &params)
}

#[test]
fn effects() {
    let mut noise = Vec::new();
    let mut position = 0;
    let mut channels = 1;
    let mut effect: Box<dyn AudioEffect> =
        audio_effect::create(EffectType::Distortion, 48000, 1).unwrap();
    let mut slot = EffectSlot::new(1);
    let mut slot_settings = EffectSettings::NONE;
    let read_noise = |noise: &[f32], position: &mut usize, length: usize| -> Vec<f32> {
        let start = *position;
        *position += length;
        (start..*position).map(|i| noise[i % noise.len()]).collect()
    };
    replay("effects", include_str!("../golden/effects.txt"), |line| {
        Some(match line.name {
            "names" => {
                let effect = effect_type(line, 0);
                let names = [0, 1].map(|param| effect_parameters::name(effect, param));
                names.join(" ")
            }
            "format" => {
                let (effect, value) = (effect_type(line, 0), line.arg(1));
                let texts = [0, 1].map(|param| effect_parameters::format(effect, param, value));
                texts.join(" ")
            }
            "parameters" => {
                let (effect, p) = (effect_type(line, 0), line.f64(1));
                let values = [
                    effect_parameters::reverb_room_size(p),
                    effect_parameters::delay_ms(p),
                    effect_parameters::delay_feedback(p),
                    effect_parameters::cutoff_hz(effect, p),
                    effect_parameters::resonance_q(p),
                    effect_parameters::modulation_rate_hz(effect, p),
                    effect_parameters::drive_db(p),
                ];
                near_bits64s(&line.expected, &values, LIBM_TOLERANCE)
            }
            "settings" => {
                let s = settings(line);
                let slots: String = (0..EffectSettings::SLOTS)
                    .map(|slot| {
                        let (effect, target) = (s.effect_type(slot) as i32, s.target(slot) as i32);
                        let (p0, p1) = (s.param(slot, 0), s.param(slot, 1));
                        let (enabled, active) = (b(s.is_enabled(slot)), b(s.is_active(slot)));
                        format!("{enabled},{effect},{target},{p0},{p1},{active};")
                    })
                    .collect();
                format!("{slots} {}", b(s.is_any_active()))
            }
            "effect" => {
                let mut buf = read_noise(&noise, &mut position, line.arg::<usize>(0) * channels);
                effect.set_params(line.f64(1), line.f64(2));
                effect.process(&mut buf);
                samples(&line.expected, &buf[line.arg::<usize>(3)..])
            }
            "slot" => {
                let mut buf = read_noise(&noise, &mut position, line.arg(2));
                slot.update(&slot_settings, SLOT, line.arg(0));
                let state = [
                    slot.effect_type() as i32,
                    slot.target() as i32,
                    slot.is_running().into(),
                ];
                slot.process(&mut buf, line.arg(1));
                let java: Vec<_> = line.expected.split(' ').collect();
                format!(
                    "{} {} {} {}",
                    join(state, |v| v.to_string()),
                    b(slot.is_running()),
                    near_bits64s(java[2], &[slot.fade()], LIBM_TOLERANCE),
                    samples(java[3], &buf)
                )
            }
            name => {
                match name {
                    "noise" => noise = line.f32s(0),
                    "effect_new" => {
                        channels = line.arg(2);
                        position = 0;
                        effect = audio_effect::create(effect_type(line, 0), line.arg(1), channels)
                            .unwrap();
                    }
                    "effect_reset" => effect.reset(),
                    "slot_new" => {
                        slot = EffectSlot::new(line.arg(0));
                        slot_settings = EffectSettings::NONE;
                        position = 0;
                    }
                    "slot_settings" => slot_settings = settings(line),
                    _ => panic!("unknown line {name}"),
                }
                return None;
            }
        })
    });
}
