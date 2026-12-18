//! The masked input dialog for passwords and passphrases asked by an SFTP
//! connection. The typed text lives only in a [`Zeroizing`] buffer that
//! is wiped when dropped (and before it is grown), is never echoed unless
//! the server marked the prompt as not secret, and is handed straight to
//! the connection.

use super::dialog::Outcome;
use crate::keys::is_printable;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::vfs::sftp::Zeroizing;
use std::fmt;

const INITIAL_CAPACITY: usize = 128;

/// A question whose answer is a secret.
#[derive(Clone)]
pub struct SecretPrompt {
    /// Frame title.
    pub title: String,
    /// Body lines (host, what is asked).
    pub lines: Vec<String>,
    /// Whether the text may be shown while typed.
    pub echo: bool,
    value: Zeroizing<String>,
}

impl fmt::Debug for SecretPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretPrompt")
            .field("title", &self.title)
            .field("lines", &self.lines)
            .field("echo", &self.echo)
            .finish_non_exhaustive()
    }
}

impl SecretPrompt {
    /// An empty prompt.
    pub fn new(title: impl Into<String>, lines: Vec<String>, echo: bool) -> SecretPrompt {
        SecretPrompt {
            title: title.into(),
            lines,
            echo,
            value: Zeroizing::new(String::with_capacity(INITIAL_CAPACITY)),
        }
    }

    /// How many characters were typed.
    pub fn len(&self) -> usize {
        self.value.chars().count()
    }

    /// Whether nothing was typed.
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    /// The typed text, for display when [`echo`](Self::echo) is set.
    pub fn shown(&self) -> Option<&str> {
        self.echo.then_some(self.value.as_str())
    }

    /// Takes the typed text out, leaving the prompt empty.
    pub fn take(&mut self) -> Zeroizing<String> {
        std::mem::replace(&mut self.value, Zeroizing::new(String::new()))
    }

    /// Appends `c`, moving to a larger wiped-on-drop buffer instead of
    /// letting the string reallocate (which would leave a copy behind).
    pub fn push(&mut self, c: char) {
        if self.value.len() + c.len_utf8() > self.value.capacity() {
            let mut bigger = String::with_capacity(self.value.capacity().max(16) * 2);
            bigger.push_str(&self.value);
            self.value = Zeroizing::new(bigger);
        }
        self.value.push(c);
    }

    /// Appends pasted text, control characters dropped.
    pub fn paste(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            self.push(c);
        }
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => return Outcome::Submit,
            KeyCode::Backspace => {
                self.value.pop();
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => self.value.clear(),
            KeyCode::Char(c) if is_printable(&key) => self.push(c),
            _ => {}
        }
        Outcome::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn typing_editing_and_taking() {
        let mut p = SecretPrompt::new("Password", vec![], false);
        for c in "hunter2".chars() {
            assert_eq!(p.handle_key(key(KeyCode::Char(c))), Outcome::Pending);
        }
        p.handle_key(key(KeyCode::Backspace));
        assert_eq!(p.len(), 6);
        assert_eq!(p.shown(), None);
        assert!(!format!("{p:?}").contains("hunter"));
        for _ in 0..300 {
            p.push('x');
        }
        assert_eq!(p.len(), 306);
        assert_eq!(p.handle_key(key(KeyCode::Enter)), Outcome::Submit);
        let secret = p.take();
        assert!(secret.starts_with("hunter"));
        assert!(p.is_empty());
    }
}
