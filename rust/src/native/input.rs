use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use beatoraja::input::controller::{
    AnalogScratch, AnalogScratchAlgorithm, assign_devices, bm_keys,
};
use beatoraja::input::keyboard::keyboard_shortcut::{MASK_ALT, MASK_CTRL, MASK_SHIFT};
use beatoraja::input::keyboard::{ControlKey, keys, windows_keyboard_mapping};
use beatoraja::input::mouse::{MouseScratch, MouseScratchGeometry, WindowGeometry};
use beatoraja::input::{ControllerState, KeyEvent, KeyStates};
use beatoraja::play_mode_config::ControllerConfig;
use beatoraja::{MainContext, MainStateType, PlayModeConfig};
use sdl2::JoystickSubsystem;
use sdl2::event::Event;
use sdl2::joystick::{HatState, Joystick};
use sdl2::keyboard::Scancode;
use sdl2::mouse::MouseUtil;
use sdl2::video::Window;

pub fn keycode(scancode: Scancode) -> Option<i32> {
    use Scancode::*;
    let code = scancode as i32;
    if (A as i32..=Z as i32).contains(&code) {
        return Some(keys::A + code - A as i32);
    }
    if (Num1 as i32..=Num9 as i32).contains(&code) {
        return Some(keys::NUM_1 + code - Num1 as i32);
    }
    if (F1 as i32..=F12 as i32).contains(&code) {
        return Some(keys::F1 + code - F1 as i32);
    }
    if (Kp1 as i32..=Kp9 as i32).contains(&code) {
        return Some(keys::NUMPAD_1 + code - Kp1 as i32);
    }
    Some(match scancode {
        Num0 => keys::NUM_0,
        Kp0 => keys::NUMPAD_0,
        Return => keys::ENTER,
        KpEnter => keys::NUMPAD_ENTER,
        Escape => keys::ESCAPE,
        Backspace => keys::BACKSPACE,
        Tab => keys::TAB,
        Space => keys::SPACE,
        Minus => keys::MINUS,
        Equals => keys::EQUALS,
        LeftBracket => keys::LEFT_BRACKET,
        RightBracket => keys::RIGHT_BRACKET,
        Backslash => keys::BACKSLASH,
        Semicolon => keys::SEMICOLON,
        Apostrophe => keys::APOSTROPHE,
        Grave => keys::GRAVE,
        Comma => keys::COMMA,
        Period => keys::PERIOD,
        Slash => keys::SLASH,
        LShift => keys::SHIFT_LEFT,
        RShift => keys::SHIFT_RIGHT,
        LCtrl => keys::CONTROL_LEFT,
        RCtrl => keys::CONTROL_RIGHT,
        LAlt => keys::ALT_LEFT,
        RAlt => keys::ALT_RIGHT,
        Up => keys::UP,
        Down => keys::DOWN,
        Left => keys::LEFT,
        Right => keys::RIGHT,
        Delete => keys::FORWARD_DEL,
        Insert => keys::INSERT,
        Home => keys::HOME,
        End => keys::END,
        PageUp => keys::PAGE_UP,
        PageDown => keys::PAGE_DOWN,
        CapsLock => keys::CAPS_LOCK,
        NumLockClear => keys::NUM_LOCK,
        PrintScreen => keys::PRINT_SCREEN,
        ScrollLock => keys::SCROLL_LOCK,
        Pause => keys::PAUSE,
        KpDivide => keys::NUMPAD_DIVIDE,
        KpMultiply => keys::NUMPAD_MULTIPLY,
        KpMinus => keys::NUMPAD_SUBTRACT,
        KpPlus => keys::NUMPAD_ADD,
        KpPeriod => keys::NUMPAD_DOT,
        KpEquals => keys::NUMPAD_EQUALS,
        KpComma => keys::NUMPAD_COMMA,
        International1 => windows_keyboard_mapping::RO,
        International3 => windows_keyboard_mapping::YEN,
        International4 => windows_keyboard_mapping::CONVERT,
        International5 => windows_keyboard_mapping::NONCONVERT,
        NonUsBackslash => keys::WORLD_1,
        _ => return None,
    })
}

fn time(main: &MainContext, age_ms: u32) -> i64 {
    main.timer.start_micro_time() + main.timer.clock_micro_time()
        - main.input.start_time
        - i64::from(age_ms.min(1000)) * 1000
}

/// The time of [`time`] in milliseconds, but from an origin that never changes.
fn scratch_time(main: &MainContext, when: i64) -> i64 {
    (when + main.input.start_time) / 1000
}

/// The position of the cursor in the units of the window.
fn cursor_position() -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    // SDL is initialized while there is a window, and only writes to the two variables.
    unsafe { sdl2::sys::SDL_GetGlobalMouseState(&mut x, &mut y) };
    (x, y)
}

struct Controller {
    joystick: Joystick,
    /// Unique among the connected devices, as stored in the player's bindings.
    name: String,
    buttons: Vec<bool>,
    axes: Vec<f32>,
    hat: u8,
    scratch: RefCell<HashMap<(i32, bool, bool, i32, i32), Scratch>>,
    /// Buttons held at the last [`Self::update_presses`], and those that went down since
    /// the last frame. Only for assigning buttons.
    held: BTreeSet<i32>,
    just_pressed: Vec<i32>,
}

struct Scratch {
    detector: AnalogScratch,
    position: f32,
    last: Instant,
    active: bool,
}

impl Scratch {
    fn update(&mut self, position: f32, plus: bool) -> bool {
        let now = Instant::now();
        let ticks = now.duration_since(self.last).as_millis().min(2001) as usize;
        if ticks > 0 || position != self.position {
            // Account for time without axis movement in millisecond steps. The
            // detector is also fed every actual movement event in SDL order.
            for _ in 0..ticks.saturating_sub(1) {
                self.detector.input(self.position, plus);
            }
            self.active = self.detector.input(position, plus);
            self.position = position;
            self.last = now;
        }
        self.active
    }
}

impl Controller {
    fn new(joystick: Joystick, name: String) -> Self {
        let buttons = (0..joystick.num_buttons())
            .map(|index| joystick.button(index).unwrap_or(false))
            .collect();
        let axes = (0..joystick.num_axes())
            .map(|index| axis_value(joystick.axis(index).unwrap_or(0)))
            .collect();
        let hat = joystick.hat(0).unwrap_or(HatState::Centered).to_raw();
        Self {
            joystick,
            name,
            buttons,
            axes,
            hat,
            scratch: RefCell::default(),
            held: BTreeSet::new(),
            just_pressed: Vec::new(),
        }
    }

    fn held(&self, config: &ControllerConfig) -> BTreeSet<i32> {
        (0..bm_keys::MAX_ID)
            .filter(|&key| self.pressed(key, config).0)
            .collect()
    }

    fn update_presses(&mut self, bindings: Option<&PlayModeConfig>) {
        let mut configs = bindings.into_iter().flat_map(PlayModeConfig::controller);
        let held = match configs.find(|config| config.name == self.name) {
            Some(config) => self.held(config),
            None => self.held(&ControllerConfig::default()),
        };
        self.just_pressed.extend(held.difference(&self.held));
        self.held = held;
    }

    fn pressed(&self, key: i32, config: &ControllerConfig) -> (bool, Option<f32>) {
        match key {
            0..=27 => {
                let physical = config
                    .sdl_raw_button_map
                    .as_ref()
                    .and_then(|map| map.get(key as usize))
                    .copied()
                    .unwrap_or(key);
                (
                    self.buttons
                        .get(physical as usize)
                        .copied()
                        .unwrap_or(false),
                    None,
                )
            }
            28..=31 => {
                let bit = [8, 1, 2, 4][(key - 28) as usize];
                (self.hat & bit != 0, None)
            }
            32..=47 if config.jkoc_hack => {
                let is_beyond = |axis: usize| {
                    let value = self.axes.get(axis).copied().unwrap_or(0.0);
                    (if key == 32 { value } else { -value }) > AXIS_THRESHOLD
                };
                (key <= 33 && (is_beyond(0) || is_beyond(3)), None)
            }
            32..=47 => {
                let index = ((key - 32) / 2) as usize;
                let physical = config
                    .sdl_raw_axis_map
                    .as_ref()
                    .and_then(|map| map.get(index))
                    .copied()
                    .unwrap_or(index as i32);
                let mut value = self.axes.get(physical as usize).copied().unwrap_or(0.0);
                let inverted = config
                    .sdl_raw_axis_inverted
                    .as_ref()
                    .and_then(|map| map.get(index))
                    .copied()
                    .unwrap_or(false);
                if inverted {
                    value = -value;
                }
                let plus = key % 2 == 0;
                let directed = if plus { value } else { -value };
                let pressed = if config.analog_scratch {
                    let threshold = config.analog_scratch_threshold();
                    let mode = config.analog_scratch_mode;
                    let mut scratch = self.scratch.borrow_mut();
                    let key = (physical, inverted, plus, mode, threshold);
                    let scratch = scratch.entry(key).or_insert_with(|| {
                        let algorithm = if mode == 1 {
                            AnalogScratchAlgorithm::Version1
                        } else {
                            AnalogScratchAlgorithm::Version2
                        };
                        let mut detector = AnalogScratch::new(algorithm, threshold);
                        detector.reset(value);
                        Scratch {
                            detector,
                            position: value,
                            last: Instant::now(),
                            active: false,
                        }
                    });
                    scratch.update(value, plus)
                } else {
                    directed > AXIS_THRESHOLD
                };
                // Only an analog scratch scrolls by its position.
                (pressed, config.analog_scratch.then_some(directed))
            }
            _ => (false, None),
        }
    }
}

/// How far a digital axis must move to count as pressed.
const AXIS_THRESHOLD: f32 = 0.9;

/// Adds a number to the names of identical devices so that both can be bound.
fn unique_name<'a>(name: &str, used: impl Iterator<Item = &'a str>) -> String {
    let mut unique = name.to_owned();
    let mut index = 1;
    for used in used {
        if used == unique {
            index += 1;
            unique = format!("{name}-{index}");
        }
    }
    unique
}

fn axis_value(value: i16) -> f32 {
    (value as f32 / 32767.0).clamp(-1.0, 1.0)
}

pub struct Input {
    subsystem: JoystickSubsystem,
    controllers: Vec<Controller>,
    bindings: Option<Arc<PlayModeConfig>>,
    kind: Option<MainStateType>,
    focused: bool,
    mouse: Option<MouseScratch>,
    mouse_geometry: MouseScratchGeometry,
    /// Where the cursor was after the last sample.
    mouse_origin: Option<(i32, i32)>,
    /// The mouse was released, so its position is not a movement.
    mouse_is_released: bool,
    /// Wayland does not let a window move the cursor.
    can_move_cursor: bool,
    midi: super::midi::Midi,
}

impl Input {
    pub fn new(subsystem: JoystickSubsystem, can_move_cursor: bool) -> Self {
        let mut input = Self {
            subsystem,
            controllers: Vec::new(),
            bindings: None,
            kind: None,
            focused: true,
            mouse: None,
            mouse_geometry: MouseScratchGeometry::default(),
            mouse_origin: None,
            mouse_is_released: false,
            can_move_cursor,
            midi: super::midi::Midi::new(),
        };
        for index in 0..input.subsystem.num_joysticks().unwrap_or(0) {
            input.add(index);
        }
        input
    }

    fn add(&mut self, index: u32) {
        if let Ok(device) = self.subsystem.open(index) {
            if !self
                .controllers
                .iter()
                .any(|old| old.joystick.instance_id() == device.instance_id())
            {
                let used = self.controllers.iter().map(|old| old.name.as_str());
                let name = unique_name(&device.name(), used);
                self.controllers.push(Controller::new(device, name));
            }
        }
    }

    pub fn configure(&mut self, main: &mut MainContext, kind: MainStateType) {
        let changed = match (&self.bindings, &main.input.bindings) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            (None, None) => false,
            _ => true,
        };
        if self.kind == Some(kind) && !changed {
            return;
        }
        self.kind = Some(kind);
        self.bindings = main.input.bindings.clone();
        if changed {
            if let Some(old) = &self.mouse {
                for (key, _) in old
                    .analog_values()
                    .filter(|&(key, _)| key < KeyStates::KEYS)
                {
                    main.input.set_analog(key, false, 0.0);
                }
            }
            let bindings = self.bindings.as_ref();
            self.mouse = bindings
                .and_then(|bindings| MouseScratch::new(&bindings.keyboard.mouse_scratch_config));
            self.mouse_origin = None;
            self.mouse_geometry.invalidate();
        }
        for device in &self.controllers {
            device.scratch.borrow_mut().clear();
        }
        // What is already held was not pressed for this screen.
        self.update_presses();
        for device in &mut self.controllers {
            device.just_pressed.clear();
        }
        let bindings = self.bindings.as_ref();
        main.input.shortcuts.configure(
            &main.player,
            kind,
            |key| {
                kind != MainStateType::Play
                    || !bindings.is_some_and(|config| config.keyboard.keys.contains(&key))
            },
            |key| main.devices.keys.contains(&key),
        );
        self.sync(main, time(main, 0));
    }

    /// Finds newly pressed buttons for the screen that assigns them.
    fn update_presses(&mut self) {
        if self.kind == Some(MainStateType::Config) {
            for device in &mut self.controllers {
                device.update_presses(self.bindings.as_deref());
            }
        }
    }

    fn sync(&self, main: &mut MainContext, when: i64) {
        let mut pressed = [false; KeyStates::KEYS];
        let Some(bindings) = main.input.bindings.clone() else {
            return;
        };
        let raw_keys = &main.devices.keys;
        let accepting = self.focused && !main.skin.is_editing_text && !main.devices.is_overlay;
        let keyboard = &bindings.keyboard;
        for (target, &key) in pressed.iter_mut().zip(&keyboard.keys) {
            *target = accepting && raw_keys.contains(&key) && !main.input.shortcuts.owns(key);
        }
        main.input.set_start(
            None,
            accepting
                && (raw_keys.contains(&keyboard.start) || self.midi.pressed(bindings.midi.start)),
        );
        main.input.set_select(
            None,
            accepting
                && (raw_keys.contains(&keyboard.select) || self.midi.pressed(bindings.midi.select)),
        );
        for (target, &key) in pressed.iter_mut().zip(&bindings.midi.keys) {
            *target |= accepting && self.midi.pressed(key);
        }
        let names = self.controllers.iter().map(|device| device.name.as_str());
        let assigned = assign_devices(names, bindings.controller());
        for (side, config) in bindings.controller().iter().take(2).enumerate() {
            let device = assigned[side].map(|index| &self.controllers[index]);
            let down = |key| device.map_or((false, None), |device| device.pressed(key, config));
            for (index, &key) in config.keys.iter().take(pressed.len()).enumerate() {
                if key < 0 {
                    continue;
                }
                let (is_down, analog) = down(key);
                pressed[index] |= accepting && is_down;
                main.input
                    .set_analog(index, accepting && analog.is_some(), analog.unwrap_or(0.0));
            }
            main.input
                .set_start(Some(side), accepting && down(config.start).0);
            main.input
                .set_select(Some(side), accepting && down(config.select).0);
        }
        if let Some(mouse) = &self.mouse {
            for key in mouse.pressed_keys() {
                if let Some(pressed) = pressed.get_mut(key) {
                    *pressed |= accepting;
                }
            }
            if accepting && mouse.is_start_pressed() {
                main.input.set_start(None, true);
            }
            if accepting && mouse.is_select_pressed() {
                main.input.set_select(None, true);
            }
            for (key, value) in mouse
                .analog_values()
                .filter(|&(key, _)| key < pressed.len())
            {
                main.input.set_analog(key, accepting, value);
            }
        }
        for (key, pressed) in pressed.into_iter().enumerate() {
            main.input.keys.change(KeyEvent {
                key,
                pressed,
                time: when,
            });
        }
    }

    pub fn begin_frame(&mut self, main: &mut MainContext) {
        main.devices.just_pressed_keys.clear();
        main.devices.just_pressed_midi.clear();
        main.devices.just_moved_mouse_scratch.clear();
        self.midi.just_pressed.clear();
        main.devices.just_pressed_buttons.fill(false);
        main.devices.cursor_delta = (0, 0);
    }

    pub fn event(&mut self, main: &mut MainContext, event: &Event, tick: u32) {
        // The state before the event lasted until then.
        let age = tick.wrapping_sub(event.get_timestamp());
        self.stop_mouse(main, time(main, age));
        let mut age = 0;
        match *event {
            Event::KeyDown {
                scancode: Some(scan),
                timestamp,
                repeat: false,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                if let Some(key) = keycode(scan) {
                    if self.focused && main.devices.keys.insert(key) {
                        main.devices.just_pressed_keys.insert(key);
                    }
                }
            }
            Event::KeyUp {
                scancode: Some(scan),
                timestamp,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                if let Some(key) = keycode(scan) {
                    main.devices.keys.remove(&key);
                }
            }
            Event::JoyDeviceAdded { which, .. } => self.add(which),
            Event::JoyDeviceRemoved { which, .. } => self
                .controllers
                .retain(|device| device.joystick.instance_id() != which),
            Event::JoyButtonDown {
                which,
                button_idx,
                timestamp,
                ..
            }
            | Event::JoyButtonUp {
                which,
                button_idx,
                timestamp,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                let pressed = matches!(event, Event::JoyButtonDown { .. });
                if let Some(button) = self
                    .controllers
                    .iter_mut()
                    .find(|device| device.joystick.instance_id() == which)
                    .and_then(|device| device.buttons.get_mut(button_idx as usize))
                {
                    *button = pressed;
                }
            }
            Event::JoyAxisMotion {
                which,
                axis_idx,
                value,
                timestamp,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                if let Some(axis) = self
                    .controllers
                    .iter_mut()
                    .find(|device| device.joystick.instance_id() == which)
                    .and_then(|device| device.axes.get_mut(axis_idx as usize))
                {
                    *axis = axis_value(value);
                }
            }
            Event::JoyHatMotion {
                which,
                hat_idx: 0,
                state,
                timestamp,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                if let Some(device) = self
                    .controllers
                    .iter_mut()
                    .find(|device| device.joystick.instance_id() == which)
                {
                    device.hat = state.to_raw();
                }
            }
            Event::MouseMotion {
                xrel,
                yrel,
                timestamp,
                ..
            } => {
                age = tick.wrapping_sub(timestamp);
                main.devices.cursor_delta.0 += xrel;
                main.devices.cursor_delta.1 += yrel;
            }
            Event::MouseWheel {
                precise_x,
                precise_y,
                direction,
                ..
            } if !main.devices.is_overlay => {
                let direction = if direction == sdl2::mouse::MouseWheelDirection::Flipped {
                    -1.0
                } else {
                    1.0
                };
                main.input
                    .add_scroll(precise_x * direction, -precise_y * direction);
            }
            Event::Window {
                win_event: sdl2::event::WindowEvent::FocusLost,
                ..
            } => {
                self.focused = false;
                self.midi.clear();
                for device in &mut self.controllers {
                    device.scratch.borrow_mut().clear();
                    device.just_pressed.clear();
                }
                self.release_mouse();
                main.devices.keys.clear();
                main.devices.buttons.fill(false);
                main.input.release_all(time(main, 0));
            }
            Event::Window {
                win_event: sdl2::event::WindowEvent::FocusGained,
                ..
            } => self.focused = true,
            _ => {}
        }
        // A button may go down and up again within one frame.
        if event.is_joy() {
            self.update_presses();
        }
        let keys = &main.devices.keys;
        let modifiers =
            i32::from(keys.contains(&keys::SHIFT_LEFT) || keys.contains(&keys::SHIFT_RIGHT))
                * MASK_SHIFT
                | i32::from(
                    keys.contains(&keys::CONTROL_LEFT) || keys.contains(&keys::CONTROL_RIGHT),
                ) * MASK_CTRL
                | i32::from(keys.contains(&keys::ALT_LEFT) || keys.contains(&keys::ALT_RIGHT))
                    * MASK_ALT;
        main.input.modifiers = modifiers;
        main.input.shortcuts.poll(
            |key| keys.contains(&key),
            modifiers,
            main.skin.is_editing_text,
        );
        for key in ControlKey::all() {
            main.input.set_control(
                key,
                keys.contains(&key.keycode()) && !main.input.shortcuts.owns(key.keycode()),
            );
        }
        self.sync(main, time(main, age));
    }

    fn release_mouse(&mut self) {
        if let Some(mouse) = &mut self.mouse {
            mouse.release();
        }
        self.mouse_origin = None;
        self.mouse_geometry.invalidate();
        self.mouse_is_released = true;
    }

    /// Releases the mouse scratch at the times it stopped before `when`.
    fn stop_mouse(&mut self, main: &mut MainContext, when: i64) {
        let end = scratch_time(main, when);
        while let Some(stopped) = self.mouse.as_mut().and_then(|mouse| mouse.idle_before(end)) {
            self.sync(main, stopped * 1000 - main.input.start_time);
        }
    }

    /// Reads how far the mouse scratch moved, once per frame after the events, and puts the
    /// cursor back to the center when it strays so that it never reaches the edge of the screen.
    fn sample_mouse(&mut self, main: &mut MainContext, window: &Window, util: &MouseUtil) {
        if self.mouse.is_none() {
            return;
        }
        let is_focused = self.focused && window.has_input_focus() && !window.is_minimized();
        if !is_focused || main.skin.is_editing_text || main.devices.is_overlay {
            self.release_mouse();
            return;
        }
        let ((width, height), buffer, origin) =
            (window.size(), window.drawable_size(), window.position());
        let is_stable = self.mouse_geometry.sample(WindowGeometry {
            handle: window.id().into(),
            fullscreen_monitor: window.fullscreen_state() as i64,
            width: width as i32,
            height: height as i32,
            buffer_width: buffer.0 as i32,
            buffer_height: buffer.1 as i32,
            window_x: origin.0,
            window_y: origin.1,
            scale_x: 1.0,
            scale_y: 1.0,
            focused: is_focused,
            iconified: false,
        });
        let position = cursor_position();
        let motion = match self.mouse_origin {
            Some((x, y)) if is_stable => (position.0 - x, position.1 - y),
            _ => (0, 0),
        };
        // The events also contain the way back to the center.
        main.devices.cursor_delta = motion;

        let when = time(main, 0);
        self.stop_mouse(main, when);
        let now = scratch_time(main, when);
        if let Some(mouse) = &mut self.mouse {
            let old = mouse.active();
            if mouse.advance(now, motion) {
                let started = (0..).zip(old.into_iter().zip(mouse.active()));
                let started = started.filter(|(_, (old, new))| !old && *new);
                let started = started.map(|(input, _)| input);
                main.devices.just_moved_mouse_scratch.extend(started);
            }
        }
        self.sync(main, when);
        if std::mem::take(&mut self.mouse_is_released) {
            for (key, _) in self.mouse.iter().flat_map(MouseScratch::analog_values) {
                if key < KeyStates::KEYS {
                    main.input.reset_analog(key, main.now);
                }
            }
        }

        self.mouse_origin = Some(position);
        let (width, height) = (width as i32, height as i32);
        let center = (origin.0 + width / 2, origin.1 + height / 2);
        // Windows rounds the position on a scaled desktop. Moving the cursor on every frame would
        // drop what is left of a slow movement.
        let has_strayed =
            (position.0 - center.0).abs() > width / 8 || (position.1 - center.1).abs() > height / 8;
        if self.can_move_cursor && has_strayed {
            util.warp_mouse_in_window(window, width / 2, height / 2);
            self.mouse_origin = Some(cursor_position());
        }
    }

    pub fn end_frame(&mut self, main: &mut MainContext, window: &Window, util: &MouseUtil) {
        while let Some(age) = self.midi.next() {
            self.sync(main, time(main, age));
        }
        if !self.focused {
            self.midi.clear();
        }
        self.sample_mouse(main, window, util);
        self.sync(main, time(main, 0));
        self.update_presses();
        let is_focused = self.focused;
        if is_focused {
            let presses = self.midi.just_pressed.iter().copied();
            main.devices.just_pressed_midi.extend(presses);
        }
        let states = self.controllers.iter_mut().map(|device| {
            let mut just_pressed_buttons = std::mem::take(&mut device.just_pressed);
            if !is_focused {
                just_pressed_buttons.clear();
            }
            ControllerState {
                name: device.name.clone(),
                buttons: device.held(&ControllerConfig::default()),
                just_pressed_buttons,
            }
        });
        main.devices.controllers = states.collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_gameplay_and_control_keys_to_existing_bindings() {
        assert_eq!(keycode(Scancode::Z), Some(keys::Z));
        assert_eq!(keycode(Scancode::LShift), Some(keys::SHIFT_LEFT));
        assert_eq!(keycode(Scancode::F12), Some(keys::F12));
        assert_eq!(keycode(Scancode::Num0), Some(keys::NUM_0));
        assert_eq!(keycode(Scancode::KpEnter), Some(keys::NUMPAD_ENTER));
    }

    #[test]
    fn identical_devices_get_their_own_bindings() {
        let mut names: Vec<String> = Vec::new();
        for name in ["Pad", "Pad", "Turntable", "Pad"] {
            let name = unique_name(name, names.iter().map(String::as_str));
            names.push(name);
        }
        assert_eq!(names, ["Pad", "Pad-2", "Turntable", "Pad-3"]);
    }
}
