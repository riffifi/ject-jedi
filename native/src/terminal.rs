use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, queue,
    style::Print,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    io::{self, IsTerminal, Write},
    time::Duration,
};

pub struct Screen;

impl Screen {
    pub fn open() -> io::Result<Self> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(io::Error::other(
                "Interactive playback requires terminal input and output",
            ));
        }
        terminal::enable_raw_mode()?;
        let screen = Self;
        execute!(io::stdout(), EnterAlternateScreen, Hide)?;
        Ok(screen)
    }

    pub fn draw(&self, frame: &str) -> io::Result<()> {
        let mut output = io::stdout().lock();
        let (_, rows) = terminal::size()?;
        for (row, line) in (0..rows).zip(frame.split('\n')) {
            queue!(
                output,
                MoveTo(0, row),
                Clear(ClearType::CurrentLine),
                Print(line)
            )?;
        }
        let first_unused = frame.split('\n').count();
        if first_unused < usize::from(rows) {
            queue!(
                output,
                MoveTo(0, first_unused as u16),
                Clear(ClearType::FromCursorDown)
            )?;
        }
        output.flush()
    }

    pub fn poll(&self, timeout: u64) -> io::Result<String> {
        if !event::poll(Duration::from_millis(timeout))? {
            return Ok(String::new());
        }
        let key = match event::read()? {
            Event::Resize(..) => "resize",
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Char(ch) if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(format!("ctrl+{ch}"));
                }
                KeyCode::Char(' ') => "space",
                KeyCode::Char(ch) => return Ok(ch.to_string()),
                KeyCode::Esc => "escape",
                KeyCode::Enter => "enter",
                KeyCode::Tab => "tab",
                KeyCode::Left => "left",
                KeyCode::Right => "right",
                KeyCode::Up => "up",
                KeyCode::Down => "down",
                _ => "",
            },
            _ => "",
        };
        Ok(key.into())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}
