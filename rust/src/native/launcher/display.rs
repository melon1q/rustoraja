use beatoraja::audio::effect_parameters;
use beatoraja::audio::equalizer_control::STEP_DB;
use beatoraja::audio::{EffectSettings, EffectType, EqualizerSettings};
use beatoraja::audio_config::FrequencyType;
use beatoraja::config::DisplayMode;
use beatoraja::launcher::{find_monitor, resolutions, startup_monitor};
use beatoraja::{AudioConfig, Config, PlayerConfig};

use super::Launcher;
use super::ui::Ui;

const DISPLAY_MODES: [(DisplayMode, &str); 3] = [
    (DisplayMode::Fullscreen, "FULLSCREEN"),
    (DisplayMode::Borderless, "BORDERLESS"),
    (DisplayMode::Window, "WINDOW"),
];
const EFFECTS: [&str; 8] = [
    "NONE",
    "REVERB",
    "DELAY",
    "LOWPASS",
    "HIGHPASS",
    "FLANGER",
    "CHORUS",
    "DISTORTION",
];

impl Launcher {
    pub(super) fn video_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Video");
        let is_changed = ui.choice("Display Mode", &mut self.config.displaymode, &DISPLAY_MODES);
        self.monitor_choice(ui, is_changed);
        ui.toggle("Vsync", &mut self.config.vsync);
        ui.toggle(
            "Note Position Smoothing",
            &mut self.config.note_position_smoothing,
        );
        ui.tip("Uses VSync or a stable frame rate near the FPS limit.");
        let range = Config::MAX_FPS_MIN..=Config::MAX_FPS_MAX;
        ui.int("Max FPS", &mut self.config.max_frame_per_second, range, 1);
        ui.tip("0 does not limit the frame rate.");
        ui.heading("BGA");
        ui.index("BGA", &mut self.config.bga, &["On", "Auto", "Off"]);
        let modes = ["Full", "Keep Aspect Ratio", "Off"];
        ui.index("BGA Expand", &mut self.config.bga_expand, &modes);
        let range = PlayerConfig::MISS_LAYER_DURATION_MIN..=PlayerConfig::MISS_LAYER_DURATION_MAX;
        let duration = &mut self.player.misslayer_duration;
        ui.int("Miss Layer duration (ms)", duration, range, 1);
    }

    fn monitor_choice(&mut self, ui: &mut Ui<'_, '_>, mut is_changed: bool) {
        let mut names = vec!["Automatic".to_owned()];
        for (index, monitor) in self.monitors.iter().enumerate() {
            let primary = if monitor.is_primary { ", Primary" } else { "" };
            let (width, height) = (monitor.width, monitor.height);
            let (number, name) = (index + 1, &monitor.name);
            names.push(format!("{number}: {name} ({width}x{height}{primary})"));
        }
        let requested = self.config.startup_monitor.as_ref();
        let current = match requested {
            None => 0,
            Some(monitor) => find_monitor(requested, &self.monitors).map_or_else(
                || {
                    names.push(format!("{} (Disconnected / ambiguous)", monitor.name));
                    names.len() - 1
                },
                |index| index + 1,
            ),
        };
        if let Some(index) = ui.select("Startup Monitor", Some(current), &names) {
            let monitor = index
                .checked_sub(1)
                .and_then(|index| self.monitors.get(index));
            self.config.startup_monitor = monitor.map(|monitor| monitor.selection());
            is_changed = true;
        }

        let config = &mut self.config;
        let monitor = startup_monitor(config.startup_monitor.as_ref(), &self.monitors);
        let monitor = monitor.map(|index| &self.monitors[index]);
        let mut sizes = resolutions(config.displaymode, monitor, config.resolution);
        let current = config.resolution;
        // The monitor or display mode was changed to one without the old resolution.
        if is_changed && !sizes.contains(&current) {
            config.resolution = sizes[sizes.len() - 1];
        } else if !sizes.contains(&current) {
            sizes.push(current);
        }
        let mut names: Vec<_> = sizes.iter().map(ToString::to_string).collect();
        let mut selected = sizes.iter().position(|size| *size == config.resolution);
        if !config.use_resolution {
            // The window was resized during a game and opens with that size.
            let (width, height) = (config.window_width, config.window_height);
            names.push(format!("Last window size ({width} x {height})"));
            selected = Some(sizes.len());
        }
        if let Some(index) = ui.select("Resolution", selected, &names)
            && let Some(size) = sizes.get(index)
        {
            config.resolution = *size;
            config.use_resolution = true;
        }
    }

    pub(super) fn audio_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Audio");
        let audio = &mut self.config.audio;
        let mut names = vec!["System default".to_owned()];
        names.extend(self.audio_devices.iter().cloned());
        let device = audio.driver_name.as_deref().filter(|name| !name.is_empty());
        let current = match device {
            None => 0,
            Some(device) => { names.iter().skip(1) }
                .position(|name| name == device)
                .map_or_else(
                    || {
                        names.push(format!("{device} (Not found)"));
                        names.len() - 1
                    },
                    |index| index + 1,
                ),
        };
        if let Some(index) = ui.select("Audio Output", Some(current), &names) {
            audio.driver_name = index.checked_sub(1).map(|_| names[index].clone());
        }
        let range = AudioConfig::DEVICE_BUFFER_SIZE_MIN..=AudioConfig::DEVICE_BUFFER_SIZE_MAX;
        ui.int(
            "Audio buffer (frames)",
            &mut audio.device_buffer_size,
            range,
            1,
        );
        ui.tip("Rounded up to a power of two from 64 on");
        let sources = &mut audio.device_simultaneous_sources;
        let range = AudioConfig::DEVICE_SIMULTANEOUS_SOURCES_MIN
            ..=AudioConfig::DEVICE_SIMULTANEOUS_SOURCES_MAX;
        ui.int("Simultaneous Audio Sources", sources, range, 1);
        let mut rates = vec![0, 44100, 48000, 96000];
        if !rates.contains(&audio.sample_rate) {
            rates.push(audio.sample_rate);
        }
        let rates = rates.into_iter().map(|rate| match rate {
            0 => (0, "Default".to_owned()),
            rate => (rate, format!("{rate} Hz")),
        });
        let rates: Vec<_> = rates.collect();
        let rates: Vec<_> = rates.iter().map(|(rate, name)| (*rate, &**name)).collect();
        ui.choice("Audio Sample Rate", &mut audio.sample_rate, &rates);
        for (label, volume) in [
            ("System Volume", &mut audio.systemvolume),
            ("Key Volume", &mut audio.keyvolume),
            ("BG Volume", &mut audio.bgvolume),
        ] {
            let shown = format!("{:.0} %", *volume * 100.0);
            if let Some(value) = ui.slider(label, *volume, 0.0..=1.0, 0.01, &shown) {
                *volume = value;
            }
        }
        let options = [
            (FrequencyType::Unprocessed, "UNPROCESSED"),
            (FrequencyType::Frequency, "FREQUENCY"),
            (FrequencyType::Speed, "SPEED"),
        ];
        ui.choice("Frequency Option", &mut audio.freq_option, &options);
        ui.choice("Fast-forward", &mut audio.fast_forward, &options[..2]);
        ui.columns(2);
        ui.toggle("Loop the RESULT sound", &mut audio.loop_result_sound);
        ui.toggle(
            "Loop the COURSE RESULT sound",
            &mut audio.loop_course_result_sound,
        );
        equalizer(ui, audio);
        effects(ui, audio);
    }
}

fn equalizer(ui: &mut Ui<'_, '_>, audio: &mut AudioConfig) {
    ui.heading("Equalizer");
    ui.columns(2);
    ui.toggle("Enable the equalizer", &mut audio.equalizer_enabled);
    ui.enabled = audio.equalizer_enabled;
    ui.columns(1);
    let range = EqualizerSettings::MIN_GAIN_DB..=EqualizerSettings::MAX_GAIN_DB;
    for band in 0..EqualizerSettings::BANDS {
        let frequency = EqualizerSettings::band_frequency(band);
        let label = if frequency < 1000.0 {
            format!("{frequency} Hz")
        } else {
            format!("{} kHz", frequency / 1000.0)
        };
        let gain = audio.equalizer_gain(band);
        let shown = format!("{gain:+.0} dB");
        if let Some(gain) = ui.slider(&label, gain, range.clone(), STEP_DB, &shown) {
            audio.set_equalizer_gain(band, gain);
        }
    }
    if ui.button("Reset") {
        audio.set_equalizer(&[]);
    }
    ui.enabled = true;
}

fn effects(ui: &mut Ui<'_, '_>, audio: &mut AudioConfig) {
    ui.heading("Effects (FX)");
    for slot in 0..EffectSettings::SLOTS {
        ui.scope = format!("audio FX#{slot}");
        ui.columns(3);
        let mut is_enabled = audio.is_effect_enabled(slot);
        if ui.toggle(&format!("FX#{slot}"), &mut is_enabled) {
            audio.set_effect_slot_enabled(slot, is_enabled);
        }
        ui.enabled = is_enabled;
        let mut kind = audio.effect_type(slot);
        if ui.index("Type", &mut kind, &EFFECTS) {
            audio.set_effect_type(slot, kind);
        }
        let mut target = audio.effect_target(slot);
        if ui.index("Target", &mut target, &["MASTER", "KEY", "BGM"]) {
            audio.set_effect_target(slot, target);
        }
        ui.columns(2);
        let effect = EffectType::of(kind);
        ui.enabled = is_enabled && effect != EffectType::None;
        for param in 0..EffectSettings::PARAMS {
            let name = effect_parameters::name(effect, param);
            let value = audio.effect_param(slot, param);
            let shown = effect_parameters::format(effect, param, value);
            let range = 0.0..=EffectSettings::PARAM_MAX as f32;
            if let Some(value) = ui.slider(name, value as f32, range, 1.0, &shown) {
                audio.set_effect_param(slot, param, value as i32);
            }
        }
        ui.enabled = true;
    }
}
