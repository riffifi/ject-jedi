mod audio;
mod midi;
mod terminal;

use std::{cell::RefCell, path::Path};

use serde_json::{json, Value};

thread_local! {
    static PLAYER: RefCell<Option<audio::Player>> = const { RefCell::new(None) };
    static SCREEN: RefCell<Option<terminal::Screen>> = const { RefCell::new(None) };
}

fn string(args: &[Value], index: usize) -> Result<&str, String> {
    args.get(index)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Argument {} must be a string", index + 1))
}

fn call(function: &str, args: Vec<Value>) -> Result<Value, String> {
    match function {
        "cell_width" => Ok(json!(unicode_width::UnicodeWidthStr::width(string(
            &args, 0
        )?))),
        "midi_info" => Ok(midi::Song::load(Path::new(string(&args, 0)?))?.info()),
        "audio_open" => {
            let song = midi::Song::load(Path::new(string(&args, 0)?))?;
            let info = song.info();
            PLAYER.with(|player| {
                let mut player = player.borrow_mut();
                if player.is_some() {
                    return Err("Close the current audio player first".into());
                }
                *player = Some(audio::Player::open(
                    song,
                    args.get(1).and_then(Value::as_str).map(Path::new),
                )?);
                Ok(info)
            })
        }
        "audio_control" => PLAYER.with(|player| {
            let player = player.borrow();
            let player = player.as_ref().ok_or("Audio player is closed")?;
            player.control(
                string(&args, 0)?,
                args.get(1).and_then(Value::as_i64).unwrap_or(0),
            )
        }),
        "audio_close" => {
            PLAYER.with(|player| {
                player.borrow_mut().take();
            });
            Ok(Value::Null)
        }
        "screen_open" => SCREEN.with(|screen| {
            let mut screen = screen.borrow_mut();
            if screen.is_some() {
                return Err("Screen is already open".into());
            }
            *screen = Some(terminal::Screen::open().map_err(|err| err.to_string())?);
            Ok(Value::Null)
        }),
        "screen_size" | "screen_draw" | "screen_poll" => SCREEN.with(|screen| {
            let screen = screen.borrow();
            let screen = screen.as_ref().ok_or("Screen is closed")?;
            match function {
                "screen_size" => crossterm::terminal::size()
                    .map(|(columns, rows)| json!({"columns": columns, "rows": rows}))
                    .map_err(|err| err.to_string()),
                "screen_draw" => {
                    screen
                        .draw(string(&args, 0)?)
                        .map_err(|err| err.to_string())?;
                    Ok(Value::Null)
                }
                _ => screen
                    .poll(args.first().and_then(Value::as_u64).unwrap_or(0).min(1000))
                    .map(|key| json!(key))
                    .map_err(|err| err.to_string()),
            }
        }),
        "screen_close" => {
            SCREEN.with(|screen| {
                screen.borrow_mut().take();
            });
            Ok(Value::Null)
        }
        _ => Err(format!("Unknown Jedi function {function}")),
    }
}

ject_native::ject_plugin!(
    "jedi",
    [
        "midi_info",
        "cell_width",
        "audio_open",
        "audio_control",
        "audio_close",
        "screen_open",
        "screen_size",
        "screen_draw",
        "screen_poll",
        "screen_close"
    ],
    call
);
