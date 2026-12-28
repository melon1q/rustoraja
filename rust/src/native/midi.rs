use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use beatoraja::play_mode_config::{MidiInput, MidiInputType};

pub struct Packet {
    port: usize,
    data: [u8; 3],
    at: Instant,
}

pub struct Midi {
    #[cfg(windows)]
    _connections: Vec<midir::MidiInputConnection<()>>,
    receive: mpsc::Receiver<Packet>,
    overflow: Arc<AtomicBool>,
    held: HashSet<(usize, u8, MidiInput)>,
    /// Inputs that went down since they were last taken.
    pub just_pressed: Vec<MidiInput>,
}

impl Midi {
    pub fn new() -> Self {
        let (send, receive) = mpsc::sync_channel(4096);
        let overflow = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let connections = {
            let mut connections = Vec::new();
            if let Ok(midi) = midir::MidiInput::new("rustoraja") {
                for (index, port) in midi.ports().into_iter().enumerate() {
                    let Ok(input) = midir::MidiInput::new("rustoraja") else {
                        continue;
                    };
                    let send = send.clone();
                    let overflow = overflow.clone();
                    let callback = move |_: u64, bytes: &[u8], _: &mut ()| {
                        if let [status, first, second, ..] = bytes {
                            let packet = Packet {
                                port: index,
                                data: [*status, *first, *second],
                                at: Instant::now(),
                            };
                            if send.try_send(packet).is_err() {
                                overflow.store(true, Ordering::Release);
                            }
                        }
                    };
                    match input.connect(&port, "rustoraja input", callback, ()) {
                        Ok(connection) => connections.push(connection),
                        Err(error) => log::warn!("MIDI input: {error}"),
                    }
                }
            }
            connections
        };
        drop(send);
        Self {
            #[cfg(windows)]
            _connections: connections,
            receive,
            overflow,
            held: HashSet::new(),
            just_pressed: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.just_pressed.clear();
        while self.receive.try_recv().is_ok() {}
    }

    pub fn pressed(&self, input: Option<MidiInput>) -> bool {
        input.is_some_and(|input| self.held.iter().any(|(_, _, key)| *key == input))
    }

    pub fn next(&mut self) -> Option<u32> {
        if self.overflow.swap(false, Ordering::AcqRel) {
            self.clear();
            return Some(0);
        }
        let packet = self.receive.try_recv().ok()?;
        self.apply(&packet);
        Some(packet.at.elapsed().as_millis().min(1000) as u32)
    }

    fn apply(&mut self, packet: &Packet) {
        let [status, first, second] = packet.data;
        let channel = status & 0x0f;
        let mut set = |input, down| {
            let key = (packet.port, channel, input);
            if down {
                if self.held.insert(key) {
                    self.just_pressed.push(input);
                }
            } else {
                self.held.remove(&key);
            }
        };
        match status & 0xf0 {
            0x80 | 0x90 => set(
                MidiInput::note(first.into()),
                status & 0xf0 == 0x90 && second != 0,
            ),
            0xe0 => {
                let pitch = (i32::from(second) << 7 | i32::from(first)) - 8192;
                set(MidiInput::new(MidiInputType::PitchBend, 1), pitch > 256);
                set(MidiInput::new(MidiInputType::PitchBend, -1), pitch < -256);
            }
            0xb0 if matches!(first, 120 | 123) => self
                .held
                .retain(|(port, c, _)| *port != packet.port || *c != channel),
            0xb0 => set(
                MidiInput::new(MidiInputType::ControlChange, first.into()),
                second >= 64,
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_and_pitch_transitions() {
        let (_, receive) = mpsc::sync_channel(1);
        let mut midi = Midi {
            #[cfg(windows)]
            _connections: Vec::new(),
            receive,
            overflow: Arc::default(),
            held: HashSet::new(),
            just_pressed: Vec::new(),
        };
        let packet = |data| Packet {
            port: 0,
            data,
            at: Instant::now(),
        };
        midi.apply(&packet([0x90, 60, 80]));
        assert!(midi.pressed(Some(MidiInput::note(60))));
        midi.apply(&packet([0x90, 60, 0]));
        assert!(!midi.pressed(Some(MidiInput::note(60))));
        let plus = MidiInput::new(MidiInputType::PitchBend, 1);
        let minus = MidiInput::new(MidiInputType::PitchBend, -1);
        midi.apply(&packet([0xe0, 0, 100]));
        assert!(midi.pressed(Some(plus)));
        midi.apply(&packet([0xe0, 0, 20]));
        assert!(!midi.pressed(Some(plus)) && midi.pressed(Some(minus)));
        midi.apply(&packet([0xe0, 0, 64]));
        assert!(!midi.pressed(Some(minus)));
        assert_eq!(midi.just_pressed, [MidiInput::note(60), plus, minus]);
    }
}
