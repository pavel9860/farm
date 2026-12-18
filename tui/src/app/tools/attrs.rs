//! The attributes dialog (Ctrl+A): permission bits with a mixed state for
//! multiple targets, modification time, owner and group, optionally
//! recursive. Only what the user changed is applied.

use super::Tool;
use super::task::{Polled, Task};
use crate::app::App;
use crate::app::dialog::edit_line;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use crossterm::event::{KeyCode, KeyEvent};
use farm_core::attrs::{self, AttrChange, AttrReport, Attrs};
use farm_core::command_line::CommandLine;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

/// The twelve permission bits in display order: rwx for user, group and
/// others, then setuid, setgid and sticky.
pub const BITS: [u32; 12] = [
    0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001, 0o4000, 0o2000, 0o1000,
];

/// Format of the modification time field.
pub const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

/// State of one checkbox over several entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    /// Clear on every entry.
    Off,
    /// Set on every entry.
    On,
    /// Differs between entries.
    Mixed,
}

/// Focus positions after the twelve bits.
pub const FOCUS_TIME: usize = 12;
/// Owner field.
pub const FOCUS_OWNER: usize = 13;
/// Group field.
pub const FOCUS_GROUP: usize = 14;
/// Recursive checkbox.
pub const FOCUS_RECURSIVE: usize = 15;

/// What the loader worker found.
pub struct Loaded {
    attrs: Vec<Attrs>,
    errors: usize,
    owner: Option<String>,
    group: Option<String>,
}

/// The editable dialog.
pub struct AttrsDialog {
    /// Current state of each bit of [`BITS`].
    pub bits: [Tri; 12],
    initial: [Tri; 12],
    /// Modification time.
    pub mtime: CommandLine,
    mtime0: String,
    /// Owner (name or id).
    pub owner: CommandLine,
    owner0: String,
    /// Group (name or id).
    pub group: CommandLine,
    group0: String,
    /// Apply inside directories too.
    pub recursive: bool,
    /// Some target is a directory (recursion is offered).
    pub has_dirs: bool,
    /// Focused control (see the `FOCUS_*` constants; 0–11 are bits).
    pub focus: usize,
    /// Number of targets.
    pub count: usize,
    /// Targets that could not be read.
    pub unreadable: usize,
    /// Why the last Enter was refused.
    pub error: Option<String>,
}

/// A change ready to apply; owner and group are resolved on the worker.
struct Request {
    change: AttrChange,
    owner: Option<String>,
    group: Option<String>,
    recursive: bool,
}

/// Where the attributes tool is.
pub enum AttrsPhase {
    /// Reading the targets' attributes.
    Loading(Task<(), Loaded>),
    /// Editing.
    Edit(Box<AttrsDialog>),
    /// Applying.
    Applying(Task<(), io::Result<AttrReport>>),
}

/// The attributes tool.
pub struct AttrsTool {
    paths: Vec<PathBuf>,
    /// Current phase.
    pub phase: AttrsPhase,
}

fn tri(values: impl Iterator<Item = bool>) -> Tri {
    let (mut on, mut off) = (false, false);
    for v in values {
        on |= v;
        off |= !v;
    }
    match (on, off) {
        (true, false) => Tri::On,
        (false, _) => Tri::Off,
        (true, true) => Tri::Mixed,
    }
}

/// The common value of `values`, if they all agree.
fn common<T: PartialEq + Copy>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

fn line(text: &str) -> CommandLine {
    let mut l = CommandLine::new();
    l.set_text(text);
    l
}

fn format_time(t: SystemTime) -> String {
    DateTime::<Local>::from(t).format(TIME_FORMAT).to_string()
}

fn parse_time(text: &str) -> Result<SystemTime, String> {
    let naive = NaiveDateTime::parse_from_str(text.trim(), TIME_FORMAT)
        .map_err(|_| format!("time must look like {}", format_time(SystemTime::now())))?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(SystemTime::from)
        .ok_or_else(|| "that local time does not exist".to_owned())
}

impl AttrsDialog {
    fn new(loaded: Loaded, count: usize) -> AttrsDialog {
        let a = &loaded.attrs;
        let bits = BITS.map(|bit| tri(a.iter().map(|x| x.mode & bit != 0)));
        let mtime = common(a.iter().map(|x| x.mtime))
            .flatten()
            .map(format_time)
            .unwrap_or_default();
        let owner = loaded.owner.unwrap_or_default();
        let group = loaded.group.unwrap_or_default();
        AttrsDialog {
            bits,
            initial: bits,
            mtime: line(&mtime),
            mtime0: mtime,
            owner: line(&owner),
            owner0: owner,
            group: line(&group),
            group0: group,
            recursive: false,
            has_dirs: a.iter().any(|x| x.is_dir),
            focus: 0,
            count,
            unreadable: loaded.errors,
            error: None,
        }
    }

    /// Whether bit `i` was mixed when the dialog opened.
    pub fn was_mixed(&self, i: usize) -> bool {
        self.initial.get(i) == Some(&Tri::Mixed)
    }

    fn focusable(&self, focus: usize) -> bool {
        match focus {
            FOCUS_OWNER | FOCUS_GROUP => cfg!(unix),
            FOCUS_RECURSIVE => self.has_dirs,
            f => f <= FOCUS_RECURSIVE,
        }
    }

    fn move_focus(&mut self, forward: bool) {
        let n = FOCUS_RECURSIVE + 1;
        for step in 1..=n {
            let f = if forward {
                (self.focus + step) % n
            } else {
                (self.focus + n - step) % n
            };
            if self.focusable(f) {
                self.focus = f;
                return;
            }
        }
    }

    fn toggle(&mut self) {
        if self.focus == FOCUS_RECURSIVE {
            self.recursive = !self.recursive;
            return;
        }
        let Some(bit) = self.bits.get_mut(self.focus) else {
            return;
        };
        *bit = match (*bit, self.initial[self.focus]) {
            (Tri::Mixed, _) => Tri::On,
            (Tri::On, _) => Tri::Off,
            (Tri::Off, Tri::Mixed) => Tri::Mixed,
            (Tri::Off, _) => Tri::On,
        };
    }

    fn focused_line(&mut self) -> Option<&mut CommandLine> {
        match self.focus {
            FOCUS_TIME => Some(&mut self.mtime),
            FOCUS_OWNER => Some(&mut self.owner),
            FOCUS_GROUP => Some(&mut self.group),
            _ => None,
        }
    }

    /// The change the dialog describes: only bits and fields that differ
    /// from their initial state.
    fn request(&self) -> Result<Request, String> {
        let mut change = AttrChange::default();
        for (i, &bit) in BITS.iter().enumerate() {
            match (self.bits[i], self.initial[i]) {
                (Tri::On, Tri::On) | (Tri::Off, Tri::Off) | (Tri::Mixed, _) => {}
                (Tri::On, _) => change.set |= bit,
                (Tri::Off, _) => change.clear |= bit,
            }
        }
        if self.mtime.text() != self.mtime0 {
            change.mtime = Some(parse_time(self.mtime.text())?);
        }
        let changed = |l: &CommandLine, initial: &str| {
            let t = l.text().trim();
            (t != initial && !t.is_empty()).then(|| t.to_owned())
        };
        Ok(Request {
            change,
            owner: changed(&self.owner, &self.owner0),
            group: changed(&self.group, &self.group0),
            recursive: self.recursive && self.has_dirs,
        })
    }
}

impl AttrsTool {
    /// Inserts pasted text into the focused field.
    pub fn paste(&mut self, text: &str) {
        if let AttrsPhase::Edit(d) = &mut self.phase
            && let Some(l) = d.focused_line()
        {
            l.insert_str(&crate::app::dialog::single_line(text));
        }
    }
}

fn load(paths: &[PathBuf]) -> Loaded {
    let mut attrs = Vec::with_capacity(paths.len());
    let mut errors = 0;
    for path in paths {
        match attrs::read(path) {
            Ok(a) => attrs.push(a),
            Err(_) => errors += 1,
        }
    }
    let owner = common(attrs.iter().map(|a| a.uid))
        .flatten()
        .map(|uid| attrs::user_name(uid).unwrap_or_else(|| uid.to_string()));
    let group = common(attrs.iter().map(|a| a.gid))
        .flatten()
        .map(|gid| attrs::group_name(gid).unwrap_or_else(|| gid.to_string()));
    Loaded {
        attrs,
        errors,
        owner,
        group,
    }
}

fn run(
    paths: &[PathBuf],
    request: Request,
    cancel: &std::sync::atomic::AtomicBool,
) -> io::Result<AttrReport> {
    let mut change = request.change;
    if let Some(owner) = &request.owner {
        change.uid = Some(attrs::user_id(owner)?);
    }
    if let Some(group) = &request.group {
        change.gid = Some(attrs::group_id(group)?);
    }
    attrs::apply(paths, &change, request.recursive, cancel)
}

impl App {
    pub(super) fn open_attrs(&mut self) {
        let paths = self.active_panel().targets();
        if paths.is_empty() {
            return;
        }
        let list = paths.clone();
        match Task::spawn("attrs", move |_, _| load(&list)) {
            Ok(task) => {
                self.tool = Some(Tool::Attrs(AttrsTool {
                    paths,
                    phase: AttrsPhase::Loading(task),
                }));
            }
            Err(err) => self.error(format!("Cannot read attributes: {err}")),
        }
    }

    pub(super) fn poll_attrs(&mut self, tool: &mut AttrsTool) -> bool {
        match &tool.phase {
            AttrsPhase::Edit(_) => true,
            AttrsPhase::Loading(task) => match task.poll() {
                Polled::Running(_) => true,
                Polled::Lost => {
                    self.error("Attributes: the worker stopped unexpectedly");
                    false
                }
                Polled::Done(loaded) if loaded.attrs.is_empty() => {
                    self.error("Attributes: the targets cannot be read");
                    false
                }
                Polled::Done(loaded) => {
                    self.dirty = true;
                    let dialog = AttrsDialog::new(loaded, tool.paths.len());
                    tool.phase = AttrsPhase::Edit(Box::new(dialog));
                    true
                }
            },
            AttrsPhase::Applying(task) => {
                let result = match task.poll() {
                    Polled::Running(_) => return true,
                    Polled::Lost => Err(io::Error::other("the worker stopped unexpectedly")),
                    Polled::Done(result) => result,
                };
                self.refresh_panel(0);
                self.refresh_panel(1);
                match result {
                    Ok(report) if report.errors.is_empty() => {
                        self.info(format!("Attributes changed on {} item(s)", report.changed));
                    }
                    Ok(report) => {
                        let (path, err) = &report.errors[0];
                        self.error_box(
                            "Attributes",
                            format!(
                                "{} item(s) failed; first: {}: {err}",
                                report.errors.len(),
                                path.display()
                            ),
                        );
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                        self.info("Attributes: cancelled; some items may have changed");
                    }
                    Err(err) => self.error_box("Attributes", err.to_string()),
                }
                false
            }
        }
    }

    pub(super) fn attrs_key(&mut self, tool: &mut AttrsTool, key: KeyEvent) -> bool {
        let dialog = match &mut tool.phase {
            AttrsPhase::Edit(dialog) => dialog,
            AttrsPhase::Loading(_) => return key.code != KeyCode::Esc,
            AttrsPhase::Applying(task) => {
                // Keep polling: the worker reports how far it got.
                if key.code == KeyCode::Esc {
                    task.cancel();
                }
                return true;
            }
        };
        match key.code {
            KeyCode::Esc => return false,
            KeyCode::Tab | KeyCode::Down => dialog.move_focus(true),
            KeyCode::BackTab | KeyCode::Up => dialog.move_focus(false),
            KeyCode::Right | KeyCode::Left if dialog.focused_line().is_none() => {
                dialog.move_focus(key.code == KeyCode::Right);
            }
            KeyCode::Char(' ') if dialog.focused_line().is_none() => dialog.toggle(),
            KeyCode::Enter => {
                let request = match dialog.request() {
                    Ok(r) => r,
                    Err(err) => {
                        dialog.error = Some(err);
                        return true;
                    }
                };
                if request.change.is_empty() && request.owner.is_none() && request.group.is_none() {
                    self.info("Attributes: nothing changed");
                    return false;
                }
                let paths = tool.paths.clone();
                match Task::spawn("attrs", move |cancel, _| run(&paths, request, cancel)) {
                    Ok(task) => tool.phase = AttrsPhase::Applying(task),
                    Err(err) => dialog.error = Some(format!("Cannot start: {err}")),
                }
            }
            _ => {
                if let Some(l) = dialog.focused_line() {
                    edit_line(l, key);
                }
            }
        }
        true
    }
}
