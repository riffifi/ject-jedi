use crate::midi::{Message, Song};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use serde_json::{json, Value};
use std::{
    f32::consts::TAU,
    fs::File,
    io::BufReader,
    path::Path,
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
    synth: Option<Synthesizer>,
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
            synth: None,
            error: None,
        }
    }

    fn seconds(&self) -> f64 {
        self.frame as f64 / f64::from(self.rate)
    }

    fn seek(&mut self, seconds: f64) {
        let target = seconds.clamp(0.0, self.song.duration) * f64::from(self.rate);
        self.frame = target.ceil() as u64;
        self.event = 0;
        if let Some(synth) = &mut self.synth {
            synth.reset();
        }
        self.voices.clear();
        if self.seconds() >= self.song.duration {
            self.event = self.song.events.len();
            self.playing = false;
            return;
        }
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
        if let Some(synth) = &mut self.synth {
            let (channel, command, first, second) = match message {
                Message::On(channel, key, velocity) => (channel, 0x90, key, velocity),
                Message::Off(channel, key) => (channel, 0x80, key, 0),
                Message::Silence(channel, controller) => (channel, 0xb0, controller, 0),
                Message::Channel(channel, command, first, second) => {
                    (channel, command, first, second)
                }
            };
            synth.process_midi_message(channel.into(), command.into(), first.into(), second.into());
        }
        if self.synth.is_some() {
            self.voices.retain(|voice| !voice.released);
        }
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
            Message::Silence(channel, _) => self.voices.retain(|voice| voice.channel != channel),
            Message::Channel(..) => {}
        }
    }

    fn next(&mut self) -> [f32; 2] {
        if !self.playing {
            return [0.0; 2];
        }
        let seconds = self.seconds();
        if seconds >= self.song.duration {
            self.playing = false;
            self.voices.clear();
            return [0.0; 2];
        }
        while let Some(&(time, message)) = self.song.events.get(self.event) {
            if time > seconds {
                break;
            }
            self.apply(message);
            self.event += 1;
        }
        self.frame += 1;
        if let Some(synth) = &mut self.synth {
            let mut left = [0.0];
            let mut right = [0.0];
            synth.render(&mut left, &mut right);
            return [left[0].clamp(-1.0, 1.0), right[0].clamp(-1.0, 1.0)];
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
        [(sample * 0.12).tanh(); 2]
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
    pub fn open(song: Song, soundfont: Option<&Path>) -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device")?;
        let output = device
            .default_output_config()
            .map_err(|err| format!("Cannot configure audio output: {err}"))?;
        let config = output.config();
        let mut transport = Transport::new(song, config.sample_rate.0 as f32);
        if let Some(path) = soundfont {
            let file = File::open(path)
                .map_err(|error| format!("Cannot open SoundFont {}: {error}", path.display()))?;
            let font = SoundFont::new(&mut BufReader::new(file))
                .map_err(|error| format!("Cannot load SoundFont {}: {error}", path.display()))?;
            let settings = SynthesizerSettings::new(config.sample_rate.0 as i32);
            transport.synth = Some(
                Synthesizer::new(&Arc::new(font), &settings)
                    .map_err(|error| format!("Cannot initialize SoundFont synthesizer: {error}"))?,
            );
        }
        let state = Arc::new(Mutex::new(transport));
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
                        let [left, right] = state.next();
                        frame.fill(T::from_sample((left + right) * 0.5));
                        if let [first, second, ..] = frame {
                            *first = T::from_sample(left);
                            *second = T::from_sample(right);
                        }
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
    fn seeking_to_the_end_stops_playback_and_clears_held_notes() {
        let song = Song {
            events: vec![(0.0, Message::On(0, 69, 100))],
            duration: 0.2,
            ..Song::default()
        };
        let mut transport = Transport::new(song, 48_000.0);
        transport.playing = true;
        transport.seek(0.1);
        assert_eq!(transport.status()["active"], json!([69]));
        transport.seek(0.2);
        assert_eq!(transport.status()["position_ms"], json!(200));
        assert_eq!(transport.status()["active"], json!([]));
        assert_eq!(transport.status()["playing"], json!(false));

        transport.seek(0.1);
        assert_eq!(transport.status()["active"], json!([69]));
    }

    #[test]
    fn generates_audio_and_reconstructs_notes_after_seek() {
        let song = Song {
            events: vec![(0.0, Message::On(0, 69, 100)), (0.1, Message::Off(0, 69))],
            duration: 0.2,
            ..Song::default()
        };
        let mut transport = Transport::new(song, 48_000.0);
        transport.playing = true;
        assert!((0..400).any(|_| transport.next()[0].abs() > 0.01));
        transport.seek(0.05);
        assert_eq!(transport.status()["active"], json!([69]));
        transport.seek(0.15);
        assert_eq!(transport.status()["active"], json!([]));
        assert!((0..4000).all(|_| transport.next() == [0.0; 2]));
        assert!(!transport.playing);
    }
}
