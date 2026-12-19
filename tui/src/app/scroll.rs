//! Cursor movement shared by list-style screens.

use crossterm::event::KeyCode;

/// Moves `cursor` within `0..=last` for Up/Down/PageUp/PageDown/Home/End;
/// whether `code` was one of those keys.
pub(crate) fn move_cursor(cursor: &mut usize, last: usize, code: KeyCode, page: usize) -> bool {
    match code {
        KeyCode::Up => *cursor = cursor.saturating_sub(1),
        KeyCode::Down => *cursor = (*cursor + 1).min(last),
        KeyCode::PageUp => *cursor = cursor.saturating_sub(page),
        KeyCode::PageDown => *cursor = (*cursor + page).min(last),
        KeyCode::Home => *cursor = 0,
        KeyCode::End => *cursor = last,
        _ => return false,
    }
    true
}
