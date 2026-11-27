# Jedi

Rust-backed MIDI inspection, synthesized audio playback, and terminal input for Ject 1.0. The application code uses a small Ject facade.

```sh
ject add jedi --git https://github.com/riffifi/ject-jedi --tag v0.3.0
ject native trust jedi
ject install --locked
```

Native builds need Cargo. On Linux they also need pkg-config and the ALSA development headers (`libasound2-dev` on Debian and Ubuntu). Playback uses the default output device. MIDI inspection and Unicode measurement work without an audio device.

```ject
import "jedi" as jedi

let info = jedi.midi_info("song.mid")
print(info.tracks)
print(info.duration_ms)
```

- `midi_info(path)` returns track names, duration in milliseconds, note count, and low/high MIDI note numbers. Pitch values are `nil` for files with no notes. Reads Standard MIDI File formats 0 and 1, including tempo changes and SMPTE timing. Maximum input size is 32 MiB.
- `open_player(path, soundfont=nil)` opens one paused player and returns the same metadata. Use `playback("toggle")`, `playback("seek", milliseconds)` with a signed relative offset, `playback("restart")`, or `playback()` for a snapshot. Snapshots report `position_ms`, `playing`, and the currently held `active` pitches. Call `close_player()` when done.
- `open_screen()` opens one alternate screen and enables raw input. `screen_size()` returns `columns` and `rows`. `draw(frame)` writes a trusted, pre-rendered ANSI frame. Sanitize user-supplied text before composing a frame. Reserve a column at the right edge to avoid unwanted wraps.
- `poll(timeout_ms=0)` waits up to a second and returns a character or a name such as `left`, `space`, `escape`, `resize`, or `ctrl+c`. An empty string means there was no supported event. Call `close_screen()` on normal and error exits.
- `cell_width(text)` measures printable Unicode terminal text. Pass it as `measure=jedi.cell_width` to TermUI.

Pass an SF2 path to `open_player` for stereo SoundFont synthesis with MIDI instruments, drum patches, sustain, and pitch bend. Without a SoundFont, Jedi uses a built-in 64-voice additive synthesizer with one timbre. No bank is bundled.

Run native tests with `cargo test --manifest-path native/Cargo.toml`. Linux is the verified platform.
