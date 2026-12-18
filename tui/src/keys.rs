//! Key-event predicates shared by the input handlers.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// No modifiers other than Shift (which only picks the character).
pub fn plain(key: &KeyEvent) -> bool {
    (key.modifiers - KeyModifiers::SHIFT).is_empty()
}

/// A key that types a character: no modifiers but Shift, or Ctrl+Alt,
/// which is how AltGr arrives on Windows.
pub fn is_printable(key: &KeyEvent) -> bool {
    let KeyCode::Char(c) = key.code else {
        return false;
    };
    let mods = key.modifiers - KeyModifiers::SHIFT;
    !c.is_control() && (mods.is_empty() || mods == KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// Exactly Ctrl (plus Shift) with character `c` (case-insensitive).
pub fn ctrl_char(key: &KeyEvent, c: char) -> bool {
    key.modifiers - KeyModifiers::SHIFT == KeyModifiers::CONTROL
        && matches!(key.code, KeyCode::Char(k) if k.eq_ignore_ascii_case(&c))
}

/// Exactly Alt (plus Shift) with character `c` (case-insensitive).
pub fn alt_char(key: &KeyEvent, c: char) -> bool {
    key.modifiers - KeyModifiers::SHIFT == KeyModifiers::ALT
        && matches!(key.code, KeyCode::Char(k) if k.eq_ignore_ascii_case(&c))
}

/// Function key `n` with exactly `mods`.
pub fn fkey(key: &KeyEvent, n: u8, mods: KeyModifiers) -> bool {
    key.code == KeyCode::F(n) && key.modifiers == mods
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_accepts_shifted_and_altgr_characters() {
        let k = |c, m| KeyEvent::new(KeyCode::Char(c), m);
        assert!(is_printable(&k('a', KeyModifiers::NONE)));
        assert!(is_printable(&k('A', KeyModifiers::SHIFT)));
        assert!(is_printable(&k(
            '@',
            KeyModifiers::CONTROL | KeyModifiers::ALT
        )));
        assert!(!is_printable(&k('a', KeyModifiers::CONTROL)));
        assert!(!is_printable(&k('a', KeyModifiers::ALT)));
        assert!(ctrl_char(
            &k('R', KeyModifiers::CONTROL | KeyModifiers::SHIFT),
            'r'
        ));
        assert!(alt_char(&k('x', KeyModifiers::ALT), 'x'));
    }
}
