use beatoraja::input::keyboard::keys;
use beatoraja::play_mode_config::{ControllerConfig, KeyboardConfig, MouseScratchConfig};
use beatoraja::{PlayModeConfig, PlaySide, PlayerConfig};
use sdl2::keyboard::Scancode;

use super::ui::{NOTE, Ui, WARNING};
use super::{Launcher, MODES};
use crate::native::input::keycode;

/// The key that waits for a key press
#[derive(Clone, Copy, PartialEq)]
pub enum Binding {
    Lane(usize),
    Start,
    Select,
}

impl Launcher {
    fn play_input(
        player: &mut PlayerConfig,
        (mode, side): super::InputSlot,
    ) -> &mut PlayModeConfig {
        player.play_input_config(mode, side)
    }

    pub(super) fn input_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Input");
        let is_independent = self.player.is_independent_play_sides();
        let mut slots = Vec::new();
        for (mode, name) in MODES {
            slots.push(((mode, PlaySide::P1), name.to_owned()));
            if is_independent && PlaySide::supports(mode) {
                slots.push(((mode, PlaySide::P2), format!("{name} (2P)")));
            }
        }
        let slots: Vec<_> = slots.iter().map(|(slot, name)| (*slot, &**name)).collect();
        if ui.choice("Mode", &mut self.input_slot, &slots) {
            self.capture = None;
        }
        let config = Self::play_input(&mut self.player, self.input_slot);
        ui.columns(2);
        let range = PlayModeConfig::INPUT_DURATION_MIN..=PlayModeConfig::INPUT_DURATION_MAX;
        // The keyboard and every controller share this value here, as the last controller shows it.
        let controller = config.controller().last();
        let mut duration = controller.map_or(config.keyboard.duration, |it| it.duration);
        if ui.int("Min. duration (ms)", &mut duration, range, 1) {
            config.keyboard.duration = duration;
            for controller in config.controller_mut() {
                controller.duration = duration;
            }
        }
        ui.tip("Minimum input duration (ms)");
        let mut jkoc = config.controller().last().is_some_and(|it| it.jkoc_hack);
        if ui.toggle("JKOC HACK", &mut jkoc) {
            for controller in config.controller_mut() {
                controller.jkoc_hack = jkoc;
            }
        }
        self.key_bindings(ui);

        let slot = self.input_slot;
        let config = Self::play_input(&mut self.player, slot);
        ui.heading("Controllers");
        for (index, controller) in config.controller_mut().iter_mut().enumerate() {
            let side = if slot.1 == PlaySide::P2 { 2 } else { index + 1 };
            ui.scope = format!("input controller {index}");
            let name = match controller.name.as_str() {
                "" => "Not assigned",
                name => name,
            };
            ui.columns(1);
            ui.show(&format!("{side}P"), name);
            ui.columns(3);
            ui.toggle("ANALOG SCRATCH", &mut controller.analog_scratch);
            ui.enabled = controller.analog_scratch;
            let mut threshold = controller.analog_scratch_threshold();
            if ui.int("Threshold", &mut threshold, 1..=1000, 1) {
                controller.set_analog_scratch_threshold(threshold);
            }
            let versions = [
                (ControllerConfig::ANALOG_SCRATCH_VER_2, "Ver. 2 (Newest)"),
                (ControllerConfig::ANALOG_SCRATCH_VER_1, "Ver. 1 (~0.6.9)"),
            ];
            ui.choice("Algorithm", &mut controller.analog_scratch_mode, &versions);
            ui.enabled = true;
        }
        ui.note(
            "Controller and MIDI buttons are assigned on the key configuration screen of the game.",
            NOTE,
        );

        ui.scope = "input mouse".into();
        ui.heading("Mouse Scratch");
        ui.columns(3);
        let mouse = &mut config.keyboard.mouse_scratch_config;
        ui.toggle("Mouse Scratch", &mut mouse.mouse_scratch_enabled);
        ui.enabled = mouse.mouse_scratch_enabled;
        let range = PlayModeConfig::MOUSE_SCRATCH_TIME_THRESHOLD_MIN
            ..=PlayModeConfig::MOUSE_SCRATCH_TIME_THRESHOLD_MAX;
        let threshold = &mut mouse.mouse_scratch_time_threshold;
        ui.int("Threshold (ms)", threshold, range, 1);
        let range =
            PlayModeConfig::MOUSE_SCRATCH_DISTANCE_MIN..=PlayModeConfig::MOUSE_SCRATCH_DISTANCE_MAX;
        ui.int("Distance", &mut mouse.mouse_scratch_distance, range, 1);
        let versions = [
            (MouseScratchConfig::MOUSE_SCRATCH_VER_2, "Ver. 2 (Newest)"),
            (MouseScratchConfig::MOUSE_SCRATCH_VER_1, "Ver. 1 (~0.8.3)"),
        ];
        ui.choice("Algorithm", &mut mouse.mouse_scratch_mode, &versions);
        ui.enabled = true;
        ui.note(
            "While this is on, the game keeps the cursor near the center of its window.",
            NOTE,
        );
    }

    fn key_bindings(&mut self, ui: &mut Ui<'_, '_>) {
        ui.heading("Keyboard");
        let (mode, side) = self.input_slot;
        let keyboard: &KeyboardConfig = &self.player.play_input(mode, side).keyboard;
        let name = |key| keys::name(key).unwrap_or("—");
        let lanes = keyboard.keys.iter().enumerate();
        let lanes = lanes.map(|(lane, &key)| {
            let label = format!("{}: {}", lane + 1, name(key));
            (Binding::Lane(lane), label)
        });
        let others = [
            (Binding::Start, format!("Start: {}", name(keyboard.start))),
            (
                Binding::Select,
                format!("Select: {}", name(keyboard.select)),
            ),
        ];
        let bindings: Vec<_> = lanes.chain(others).collect();
        for row in bindings.chunks(7) {
            let place = ui.block(32.0);
            let width = place.w / 7.0;
            for (column, (binding, label)) in row.iter().enumerate() {
                let mut button = place;
                button.x += column as f32 * width;
                button.w = width - 6.0;
                if ui.button_at(button, label, self.capture == Some(*binding)) {
                    self.capture = Some(*binding);
                }
            }
        }
        if ui.button("Reset keys") {
            let config = Self::play_input(&mut self.player, self.input_slot);
            config.keyboard.set_key_assign(mode, true);
            self.capture = None;
        }
        if self.capture.is_some() {
            ui.note(
                "Press a key to bind it (Escape cancels, Delete clears).",
                WARNING,
            );
        }
    }

    /// Assigns the pressed key.
    pub(super) fn bind(&mut self, binding: Binding, key: Scancode) {
        let key = match key {
            Scancode::Escape => return,
            Scancode::Delete => -1,
            key => match keycode(key) {
                Some(key) => key,
                None => return,
            },
        };
        let config = Self::play_input(&mut self.player, self.input_slot);
        let keyboard = &mut config.keyboard;
        match binding {
            Binding::Lane(lane) => {
                if let Some(lane) = keyboard.keys.get_mut(lane) {
                    *lane = key;
                }
            }
            Binding::Start => keyboard.start = key,
            Binding::Select => keyboard.select = key,
        }
    }
}
