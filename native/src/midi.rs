use midly::{Format, MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug)]
pub enum Message {
    On(u8, u8, u8),
    Off(u8, u8),
    Silence(u8, u8),
    Channel(u8, u8, u8, u8),
}

#[derive(Default)]
pub struct Song {
    pub events: Vec<(f64, Message)>,
    pub duration: f64,
    pub tracks: Vec<String>,
    pub notes: usize,
    pub min_pitch: Option<u8>,
    pub max_pitch: Option<u8>,
}

impl Song {
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
        use std::io::Read;
        const LIMIT: usize = 32 * 1024 * 1024;
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        if bytes.len() > LIMIT {
            return Err("MIDI file exceeds 32 MiB".into());
        }
        Self::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let smf = Smf::parse(bytes).map_err(|err| format!("invalid MIDI file: {err}"))?;
        if smf.header.format == Format::Sequential {
            return Err("MIDI format 2 contains independent songs. Use format 0 or 1.".into());
        }
        let mut song = Self::default();
        let mut pending = Vec::new();
        let mut end_tick = 0;
        for (index, track) in smf.tracks.iter().enumerate() {
            let mut name = format!("Track {}", index + 1);
            let mut tick = 0u64;
            for event in track {
                tick += u64::from(event.delta.as_int());
                if let TrackEventKind::Meta(MetaMessage::TrackName(text)) = event.kind {
                    name = String::from_utf8_lossy(text).into_owned();
                }
                pending.push((tick, event.kind));
            }
            end_tick = end_tick.max(tick);
            song.tracks.push(name);
        }
        pending.sort_by_key(|(tick, _)| *tick);
        let mut tempo = 500_000.0;
        let seconds_per_tick = |tempo: f64| match smf.header.timing {
            Timing::Metrical(ticks) => tempo / 1_000_000.0 / f64::from(ticks.as_int()),
            Timing::Timecode(fps, subframes) => {
                1.0 / f64::from(fps.as_f32()) / f64::from(subframes)
            }
        };
        if !seconds_per_tick(tempo).is_finite() {
            return Err("MIDI timing division is zero".into());
        }
        let mut time = 0.0;
        let mut previous = 0;
        for (tick, event) in pending {
            time += (tick - previous) as f64 * seconds_per_tick(tempo);
            previous = tick;
            let message = match event {
                TrackEventKind::Meta(MetaMessage::Tempo(value)) if value.as_int() > 0 => {
                    tempo = f64::from(value.as_int());
                    continue;
                }
                TrackEventKind::Midi { channel, message } => {
                    let channel = channel.as_int();
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                            let key = key.as_int();
                            song.notes += 1;
                            song.min_pitch = Some(song.min_pitch.map_or(key, |min| min.min(key)));
                            song.max_pitch = Some(song.max_pitch.map_or(key, |max| max.max(key)));
                            Message::On(channel, key, vel.as_int())
                        }
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                            Message::Off(channel, key.as_int())
                        }
                        MidiMessage::Controller { controller, .. }
                            if matches!(controller.as_int(), 120 | 123) =>
                        {
                            Message::Silence(channel, controller.as_int())
                        }
                        MidiMessage::Controller { controller, value } => {
                            Message::Channel(channel, 0xb0, controller.as_int(), value.as_int())
                        }
                        MidiMessage::ProgramChange { program } => {
                            Message::Channel(channel, 0xc0, program.as_int(), 0)
                        }
                        MidiMessage::PitchBend { bend } => {
                            let value = bend.0.as_int();
                            Message::Channel(channel, 0xe0, (value & 127) as u8, (value >> 7) as u8)
                        }
                        _ => continue,
                    }
                }
                _ => continue,
            };
            song.events.push((time, message));
        }
        song.duration = time + (end_tick - previous) as f64 * seconds_per_tick(tempo);
        Ok(song)
    }

    pub fn info(&self) -> Value {
        json!({
            "duration_ms": (self.duration * 1000.0).round() as u64,
            "tracks": self.tracks,
            "notes": self.notes,
            "low": self.min_pitch,
            "high": self.max_pitch
        })
    }
}
