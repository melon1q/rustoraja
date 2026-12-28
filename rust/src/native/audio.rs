use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use beatoraja::Config;
use beatoraja::audio::{AudioDevice, AudioDriver, SoftwareMixer};
use sdl2::AudioSubsystem;
use sdl2::audio::{AudioCallback, AudioDevice as SdlDevice, AudioSpecDesired};

struct Queue {
    samples: Mutex<VecDeque<i16>>,
    space: Condvar,
    capacity: usize,
}

struct OutputCallback(Arc<Queue>);

impl AudioCallback for OutputCallback {
    type Channel = i16;

    fn callback(&mut self, out: &mut [i16]) {
        let mut queue = self
            .0
            .samples
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for sample in out {
            *sample = queue.pop_front().unwrap_or(0);
        }
        self.0.space.notify_one();
    }
}

/// The PCM mixer writes on its own thread; SDL's device callback only consumes
/// the bounded PCM buffer. A disconnected device cannot block shutdown forever.
struct OutputWriter(Arc<Queue>);

impl AudioDevice for OutputWriter {
    fn is_mono(&self) -> bool {
        false
    }
    fn latency(&self) -> usize {
        self.0.capacity / 2
    }

    fn write_samples(&mut self, mut samples: &[i16]) -> io::Result<()> {
        let mut queue = self
            .0
            .samples
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while !samples.is_empty() {
            let space = self.0.capacity - queue.len();
            if space == 0 {
                let (next, timeout) = self
                    .0
                    .space
                    .wait_timeout(queue, Duration::from_secs(1))
                    .unwrap_or_else(|error| error.into_inner());
                queue = next;
                if timeout.timed_out() && queue.len() == self.0.capacity {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "SDL audio device stopped consuming samples",
                    ));
                }
            } else {
                let count = space.min(samples.len());
                queue.extend(&samples[..count]);
                samples = &samples[count..];
            }
        }
        Ok(())
    }
}

pub struct NativeAudio {
    pub driver: Arc<dyn AudioDriver>,
    device: SdlDevice<OutputCallback>,
}

impl NativeAudio {
    pub fn open(audio: &AudioSubsystem, config: &Config) -> Result<Self, String> {
        let rate = if config.audio.sample_rate > 0 {
            config.audio.sample_rate
        } else {
            44100
        };
        let frames = config.audio.device_buffer_size.clamp(64, 4096) as u16;
        let frames = frames.next_power_of_two();
        let capacity = usize::from(frames) * 2 * 2;
        let queue = Arc::new(Queue {
            samples: Mutex::new(VecDeque::with_capacity(capacity)),
            space: Condvar::new(),
            capacity,
        });
        let spec = AudioSpecDesired {
            freq: Some(rate),
            channels: Some(2),
            samples: Some(frames),
        };
        let name = config
            .audio
            .driver_name
            .as_deref()
            .filter(|name| !name.is_empty());
        let open = |name| audio.open_playback(name, &spec, |_| OutputCallback(queue.clone()));
        let device = open(name).or_else(|error| {
            if name.is_some() {
                log::warn!("Audio device unavailable: {error}; opening the default device");
                open(None)
            } else {
                Err(error)
            }
        })?;
        let actual = device.spec();
        if actual.channels != 2 {
            return Err("SDL did not provide stereo output".to_owned());
        }
        let mut settings = config.audio.clone();
        settings.sample_rate = actual.freq;
        let mixer = SoftwareMixer::new(&settings, |_| Ok(OutputWriter(queue)))
            .map_err(|error| error.to_string())?;
        let driver = Arc::new(mixer.into_driver(config));
        device.resume();
        Ok(Self { driver, device })
    }

    pub fn close(&self) {
        self.driver.dispose();
        self.device.pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_drains_interleaved_samples_and_fills_underruns() {
        let queue = Arc::new(Queue {
            samples: Mutex::new(VecDeque::with_capacity(8)),
            space: Condvar::new(),
            capacity: 8,
        });
        let mut writer = OutputWriter(queue.clone());
        writer.write_samples(&[1, -1, 2, -2]).unwrap();
        let mut callback = OutputCallback(queue);
        let mut output = [99; 6];
        callback.callback(&mut output);
        assert_eq!(output, [1, -1, 2, -2, 0, 0]);
        assert_eq!(writer.latency(), 4);
    }
}
