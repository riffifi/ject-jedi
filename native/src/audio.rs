use crate::midi::{Message, Song};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use serde_json::{json, Value};
use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex},
};

struct Voice {
    channel: u8,
    key: u8,
    phase: f32,
    advance: f32,
    amplitude: f32,
    envelope: f32,
    released: bool,
}

struct Transport {
    song: Song,
    rate: f32,
    frame: u64,
    event: usize,
    playing: bool,
    voices: Vec<Voice>,
    error: Option<String>,
}

impl Transport {
    fn new(song: Song, rate: f32) -> Self {
        Self {
            song,
            rate,
            frame: 0,
            event: 0,
            playing: false,
            voices: Vec::with_capacity(64),
            error: None,
        }
    }

    fn seconds(&self) -> f64 {
        self.frame as f64 / f64::from(self.rate)
    }

    fn seek(&mut self, seconds: f64) {
        self.frame = (seconds.clamp(0.0, self.song.duration) * f64::from(self.rate)) as u64;
        self.event = 0;
        self.voices.clear();
        while let Some(&(time, message)) = self.song.events.get(self.event) {
            if time >= self.seconds() {
                break;
            }
            self.apply(message);
            self.event += 1;
        }
        self.voices.retain(|voice| !voice.released);
    }

    fn apply(&mut self, message: Message) {
        match message {
            Message::On(channel, key, velocity) => {
                self.voices
                    .retain(|voice| (voice.channel, voice.key) != (channel, key));
                if self.voices.len() == 64 {
                    self.voices.remove(0);
                }
                let frequency = 440.0 * 2.0_f32.powf((f32::from(key) - 69.0) / 12.0);
                self.voices.push(Voice {
                    channel,
                    key,
                    phase: 0.0,
                    advance: frequency / self.rate,
                    amplitude: f32::from(velocity) / 127.0,
                    envelope: 0.0,
                    released: false,
                });
            }
            Message::Off(channel, key) => {
                for voice in &mut self.voices {
                    if (voice.channel, voice.key) == (channel, key) {
                        voice.released = true;
                    }
                }
            }
            Message::Silence(channel) => self.voices.retain(|voice| voice.channel != channel),
        }
    }

    fn next(&mut self) -> f32 {
        if !self.playing {
            return 0.0;
        }
        let seconds = self.seconds();
        if seconds >= self.song.duration {
            self.playing = false;
            self.voices.clear();
            return 0.0;
        }
        while let Some(&(time, message)) = self.song.events.get(self.event) {
            if time > seconds {
                break;
            }
            self.apply(message);
            self.event += 1;
        }
        let mut sample = 0.0;
        for voice in &mut self.voices {
            let phase = voice.phase * TAU;
            let tone = phase.sin() + 0.27 * (phase * 2.0).sin() + 0.10 * (phase * 3.0).sin();
            voice.phase = (voice.phase + voice.advance).fract();
            if voice.released {
                voice.envelope = (voice.envelope - 1.0 / (0.045 * self.rate)).max(0.0);
            } else {
                voice.envelope = (voice.envelope + 1.0 / (0.008 * self.rate)).min(1.0);
            }
            sample += tone * voice.amplitude * voice.envelope;
        }
        self.voices
            .retain(|voice| !voice.released || voice.envelope > 0.0);
        self.frame += 1;
        (sample * 0.12).tanh()
    }

    fn status(&self) -> Value {
        let mut active: Vec<_> = self
            .voices
            .iter()
            .filter(|v| !v.released)
            .map(|v| v.key)
            .collect();
        active.sort_unstable();
        active.dedup();
        json!({
            "position_ms": (self.seconds().min(self.song.duration) * 1000.0).round() as u64,
            "playing": self.playing,
            "active": active
        })
    }
}

pub struct Player {
    state: Arc<Mutex<Transport>>,
    _stream: Stream,
}

impl Player {
    pub fn open(song: Song) -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device")?;
        let output = device
            .default_output_config()
            .map_err(|err| format!("Cannot configure audio output: {err}"))?;
        let config = output.config();
        let state = Arc::new(Mutex::new(Transport::new(
            song,
            config.sample_rate.0 as f32,
        )));
        let stream = match output.sample_format() {
            SampleFormat::F32 => stream::<f32>(&device, &config, &state),
            SampleFormat::I16 => stream::<i16>(&device, &config, &state),
            SampleFormat::U16 => stream::<u16>(&device, &config, &state),
            SampleFormat::I32 => stream::<i32>(&device, &config, &state),
            format => return Err(format!("Unsupported output sample format {format:?}")),
        }?;
        stream
            .play()
            .map_err(|err| format!("Cannot start audio output: {err}"))?;
        Ok(Self {
            state,
            _stream: stream,
        })
    }

    pub fn control(&self, command: &str, delta_ms: i64) -> Result<Value, String> {
        let mut state = self.state.lock().map_err(|_| "Audio state unavailable")?;
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        match command {
            "status" => {}
            "toggle" => {
                if !state.playing && state.seconds() >= state.song.duration {
                    state.seek(0.0);
                }
                state.playing = !state.playing;
            }
            "restart" => state.seek(0.0),
            "seek" => {
                let target = state.seconds() + delta_ms as f64 / 1000.0;
                state.seek(target);
            }
            _ => return Err(format!("Unknown audio command {command}")),
        }
        Ok(state.status())
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &StreamConfig,
    state: &Arc<Mutex<Transport>>,
) -> Result<Stream, String> {
    let playing = Arc::clone(state);
    let broken = Arc::clone(state);
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                if let Ok(mut state) = playing.lock() {
                    for frame in output.chunks_mut(channels) {
                        frame.fill(T::from_sample(state.next()));
                    }
                } else {
                    output.fill(T::from_sample(0.0));
                }
            },
            move |error| {
                if let Ok(mut state) = broken.lock() {
                    state.error = Some(format!("Audio output failed: {error}"));
                    state.playing = false;
                }
            },
            None,
        )
        .map_err(|err| format!("Cannot open audio stream: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_audio_and_reconstructs_notes_after_seek() {
        let song = Song {
            events: vec![(0.0, Message::On(0, 69, 100)), (0.1, Message::Off(0, 69))],
            duration: 0.2,
            ..Song::default()
        };
        let mut transport = Transport::new(song, 48_000.0);
        transport.playing = true;
        assert!((0..400).any(|_| transport.next().abs() > 0.01));
        transport.seek(0.05);
        assert_eq!(transport.status()["active"], json!([69]));
        transport.seek(0.15);
        assert_eq!(transport.status()["active"], json!([]));
        assert!((0..4000).all(|_| transport.next() == 0.0));
        assert!(!transport.playing);
    }
}
