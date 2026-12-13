//! The terminal itself: raw mode, the alternate screen, and putting both back on every way out.

use std::io::{self, Stdout};

use crossterm::cursor;
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::Terminal as Screen;
use ratatui::backend::CrosstermBackend;

use crate::state::Screen as State;

/// The console's input mode that reports every key with its modifiers and its state (Windows only; the sequences are
/// ignored by the others).
const WIN32_INPUT_ON: &str = "\u{1b}[?9001h";
const WIN32_INPUT_OFF: &str = "\u{1b}[?9001l";

/// The terminal, restored when this is dropped (a normal exit, an error or a panic).
pub(crate) struct Terminal {
    inner: Screen<CrosstermBackend<Stdout>>,
}

impl Terminal {
    /// Takes the terminal: raw mode, the alternate screen, no cursor until the composer puts one.
    ///
    /// # Errors
    /// The terminal cannot be put in raw mode, or the alternate screen cannot be entered.
    pub(crate) fn start() -> io::Result<Self> {
        enable_raw_mode()?;
        if let Err(error) = execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            // Without it, a key that has no legacy escape code — `Shift+Enter` is one — arrives as the raw
            // `CSI 13;2u` of the keyboard protocol and is typed into the composer. With it, the console encodes
            // every key as a record that says which modifier was held.
            Print(WIN32_INPUT_ON),
            cursor::Hide
        ) {
            let _ = disable_raw_mode();
            return Err(error);
        }
        match Screen::new(CrosstermBackend::new(io::stdout())) {
            Ok(inner) => Ok(Self { inner }),
            Err(error) => {
                restore();
                Err(error)
            }
        }
    }

    /// Draws `screen`.
    ///
    /// # Errors
    /// The terminal could not be written to.
    pub(crate) fn draw(&mut self, screen: &State) -> io::Result<()> {
        self.inner.draw(|frame| crate::view::draw(frame, screen)).map(|_| ())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore();
    }
}

/// Leaves the alternate screen, shows the cursor and stops raw mode, in that order, ignoring what fails: the terminal may
/// already be gone.
fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        LeaveAlternateScreen,
        DisableBracketedPaste,
        Print(WIN32_INPUT_OFF),
        cursor::Show
    );
}
