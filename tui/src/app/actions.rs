//! File operations started from the panels (copy, move, rename, mkdir,
//! trash, delete, quit) and what each dialog's answer does.

use super::dialog::{
    Confirm, ConfirmKind, Control, Dialog, Form, FormKind, MenuKind, Message, Outcome, POLICIES,
    TransferOp,
};
use super::{App, Screen};
use crate::event::Effect;
use farm_core::fileops::{make_dir, rename_entry};
use farm_core::glob::Mask;
use farm_core::jobs::{ConflictPolicy, JobSpec};
use farm_core::undo::UndoOp;
use farm_core::view::format_size;
use std::ffi::OsStr;
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};

/// Resolves a destination typed in a dialog: `~` expands to `home`,
/// relative paths are taken from `cwd`. A trailing separator is kept,
/// since it tells the job engine the destination is a directory.
pub(super) fn resolve_dest(input: &str, cwd: &Path, home: Option<&Path>) -> PathBuf {
    let input = input.trim();
    if let Some(home) = home {
        if input == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = input.strip_prefix("~/") {
            return home.join(rest);
        }
    }
    cwd.join(input)
}

/// `name` if it is a single plain path component (no separators, not `.`
/// or `..`).
fn plain_name(input: &str) -> Option<&OsStr> {
    let mut comps = Path::new(input).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(name)), None) if !input.ends_with(['/', MAIN_SEPARATOR]) => {
            Some(name)
        }
        _ => None,
    }
}

pub(super) fn items_label(count: usize, first: &Path) -> String {
    if count == 1 {
        let name = first.file_name().unwrap_or(first.as_os_str());
        format!("\"{}\"", name.to_string_lossy())
    } else {
        format!("{count} items")
    }
}

impl App {
    /// Opens an error message box (or queues it behind the open dialog).
    pub(super) fn error_box(&mut self, title: &str, text: String) {
        let message = Dialog::Message(Message {
            title: title.to_owned(),
            lines: vec![text],
            error: true,
        });
        if self.dialog.is_none() {
            self.dialog = Some(message);
        } else {
            self.prompts.push_back(message);
        }
    }

    pub(super) fn transfer_dialog(&mut self, op: TransferOp, same_panel: bool) {
        let a = self.active;
        let sources = self.panels[a].targets();
        let Some(first) = sources.first() else {
            return;
        };
        let verb = match (op, same_panel) {
            (TransferOp::Copy, _) => "Copy",
            (TransferOp::Move, false) => "Move",
            (TransferOp::Move, true) => "Rename or move",
        };
        let prefill = if same_panel {
            match sources.as_slice() {
                [one] => one
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                _ => String::new(),
            }
        } else {
            let mut dest = self.panels[1 - a].cwd().display().to_string();
            if !dest.ends_with(MAIN_SEPARATOR) {
                dest.push(MAIN_SEPARATOR);
            }
            dest
        };
        let prompt = format!("{verb} {} to:", items_label(sources.len(), first));
        let policy = POLICIES
            .iter()
            .position(|(p, _)| *p == self.default_policy)
            .unwrap_or(0);
        let controls = vec![
            Control::text(prompt, &prefill),
            Control::Choice {
                label: "If the target exists:".into(),
                options: POLICIES.iter().map(|(_, n)| *n).collect(),
                index: policy,
            },
        ];
        let kind = FormKind::Transfer {
            op,
            sources,
            same_panel,
        };
        self.dialog = Some(Dialog::Form(Form::new(kind, verb, controls)));
    }

    pub(super) fn mkdir_dialog(&mut self) {
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::MakeDir,
            "Make folder",
            vec![Control::text("Create the folder:", "")],
        )));
    }

    pub(super) fn confirm_delete(&mut self, permanent: bool) {
        let panel = self.active_panel();
        let paths = panel.targets();
        if paths.is_empty() {
            return;
        }
        let bytes = if panel.selected_count() > 0 {
            panel.selected_bytes()
        } else {
            panel
                .cursor_entry()
                .filter(|e| !e.is_dir())
                .map_or(0, |e| e.size)
        };
        let what = items_label(paths.len(), &paths[0]);
        let size = format!("{} in files", format_size(bytes));
        let confirm = if permanent {
            Confirm {
                title: "Delete".into(),
                lines: vec![
                    format!("Permanently delete {what}?"),
                    size,
                    "This cannot be undone.".into(),
                ],
                buttons: vec!["Delete permanently".into(), "Cancel".into()],
                focus: 1,
                danger: true,
                kind: ConfirmKind::Delete(paths),
            }
        } else {
            Confirm {
                title: "Move to trash".into(),
                lines: vec![format!("Move {what} to the trash?"), size],
                buttons: vec!["Trash".into(), "Delete permanently".into(), "Cancel".into()],
                focus: 0,
                danger: false,
                kind: ConfirmKind::Trash(paths),
            }
        };
        if self.confirms_removal(permanent) {
            self.dialog = Some(Dialog::Confirm(confirm));
        } else {
            self.confirmed(confirm.kind, &mut Vec::new());
        }
    }

    pub(super) fn confirm_quit(&mut self) {
        let running = self.tracker.active_count();
        let mut lines = vec!["Do you want to quit farm?".to_owned()];
        if running > 0 {
            lines.push(format!("{running} running job(s) will be cancelled."));
        }
        self.dialog = Some(Dialog::Confirm(Confirm {
            kind: ConfirmKind::Quit,
            title: "Quit".into(),
            lines,
            buttons: vec!["Quit".into(), "Cancel".into()],
            focus: 0,
            danger: running > 0,
        }));
    }

    /// Acts on a closed dialog's outcome.
    pub(super) fn finish_dialog(&mut self, dialog: Dialog, outcome: Outcome, fx: &mut Vec<Effect>) {
        match (dialog, outcome) {
            (Dialog::Form(form), Outcome::Submit) => self.submit_form(form),
            (Dialog::Confirm(c), Outcome::Button(0)) => self.confirmed(c.kind, fx),
            // "Delete permanently" on the trash dialog: ask again, as Shift+Del does.
            (Dialog::Confirm(c), Outcome::Button(1)) if matches!(c.kind, ConfirmKind::Trash(_)) => {
                self.confirm_delete(true);
            }
            (Dialog::Secret(s), Outcome::Submit) => self.answer_secret(s),
            (Dialog::Conflict(p), Outcome::Conflict(r)) => self.jobs.answer_conflict(p.id, r),
            (Dialog::JobError(p), Outcome::JobError(a)) => self.jobs.answer_error(p.id, a),
            (Dialog::Menu(m), Outcome::Pick(i)) => match m.kind {
                MenuKind::FolderHistory(dirs) => {
                    if let Some(dir) = dirs.get(i) {
                        let a = self.active;
                        self.change_dir(a, dir);
                    }
                }
                MenuKind::CommandHistory(lines) => {
                    if let Some(line) = lines.get(i) {
                        self.command.set_text(line);
                    }
                }
                MenuKind::Options => self.apply_option(m, i, fx),
                MenuKind::User(entries) => {
                    if let Some(entry) = entries.get(i) {
                        self.run_user_entry(entry, fx);
                    }
                }
                MenuKind::Tools => self.pick_command(i, fx),
            },
            _ => {}
        }
    }

    fn confirmed(&mut self, kind: ConfirmKind, fx: &mut Vec<Effect>) {
        match kind {
            ConfirmKind::Trash(paths) => {
                self.panels[self.active].clear_selection();
                self.submit_job(JobSpec::Trash { paths }, ConflictPolicy::Ask);
            }
            ConfirmKind::Delete(paths) => {
                self.panels[self.active].clear_selection();
                self.submit_job(JobSpec::Delete { paths }, ConflictPolicy::Ask);
            }
            ConfirmKind::Quit => {
                for (id, _, _) in self.jobs.active() {
                    self.jobs.cancel(id);
                }
                fx.push(Effect::Quit {
                    cwd: self.active_panel().host_dir().to_path_buf(),
                });
            }
            ConfirmKind::RunCommand { cmd, cwd } => fx.push(Effect::RunShell { cmd, cwd }),
            ConfirmKind::EditorDiscard => self.close_editor(),
            ConfirmKind::TrustHost => self.trust_host(),
            ConfirmKind::RemoteDelete(paths) => self.remote_delete(paths),
        }
    }

    fn submit_form(&mut self, form: Form) {
        let a = self.active;
        let text = form.text(0).to_owned();
        match &form.kind {
            FormKind::SelectMask | FormKind::DeselectMask | FormKind::Filter => {
                let mask = if text.trim().is_empty() && form.kind == FormKind::Filter {
                    None
                } else {
                    match Mask::new(text.trim()) {
                        Ok(mask) => Some(mask),
                        Err(err) => {
                            self.error_box("Mask", format!("{}: {err}", text.trim()));
                            return;
                        }
                    }
                };
                let panel = &mut self.panels[a];
                match (&form.kind, mask) {
                    (FormKind::SelectMask, Some(m)) => panel.select_mask(&m),
                    (FormKind::DeselectMask, Some(m)) => panel.deselect_mask(&m),
                    (FormKind::Filter, m) => panel.set_filter(m),
                    _ => {}
                }
            }
            FormKind::MakeDir => self.make_dir(text.trim()),
            FormKind::Transfer {
                op,
                sources,
                same_panel,
            } => {
                let policy = POLICIES[form.choice(0) % POLICIES.len()].0;
                self.transfer(*op, sources.clone(), *same_panel, text.trim(), policy);
            }
            FormKind::Find => self.start_find(&form),
            FormKind::Tool(kind) => self.submit_tool_form(kind.clone(), &form),
            FormKind::Archive(kind) => self.submit_archive_form(kind.clone(), &form),
            FormKind::Sftp(kind) => self.submit_sftp_form(kind.clone(), &form),
            FormKind::EditorSearch => self.editor_search_from_form(&form),
            FormKind::ViewerSearch => {
                if let Screen::Viewer(v) = &mut self.screen {
                    v.search_from_form(&form);
                }
            }
        }
    }

    fn make_dir(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        let a = self.active;
        let path = self.panels[a].cwd().join(name);
        match make_dir(&path) {
            Ok(created) => {
                let ops = created.into_iter().map(|path| UndoOp::Created { path });
                self.record_undo(format!("Make folder {name}"), ops.collect());
            }
            Err(err) => {
                self.error_box("Make folder", format!("{name}: {err}"));
                return;
            }
        }
        self.refresh_panel(a);
        let first = Path::new(name).components().find_map(|c| match c {
            Component::Normal(n) => Some(n.to_os_string()),
            _ => None,
        });
        if let Some(first) = first {
            self.panels[a].select_name(&first);
        }
    }

    fn transfer(
        &mut self,
        op: TransferOp,
        sources: Vec<PathBuf>,
        same_panel: bool,
        input: &str,
        policy: ConflictPolicy,
    ) {
        if input.is_empty() {
            return;
        }
        let a = self.active;
        if same_panel
            && op == TransferOp::Move
            && let ([src], Some(name)) = (sources.as_slice(), plain_name(input))
        {
            match rename_entry(src, name) {
                Ok(new) => {
                    if new != *src {
                        let label = format!(
                            "Rename {} → {input}",
                            src.file_name().unwrap_or(src.as_os_str()).to_string_lossy()
                        );
                        let op = UndoOp::Renamed {
                            from: src.clone(),
                            to: new,
                        };
                        self.record_undo(label, vec![op]);
                    }
                    self.panels[a].clear_selection();
                    self.refresh_panel(a);
                    self.panels[a].select_name(name);
                }
                Err(err) => self.error_box("Rename", format!("{input}: {err}")),
            }
            return;
        }
        let dest = resolve_dest(input, self.panels[a].cwd(), self.home.as_deref());
        let spec = match op {
            TransferOp::Copy => JobSpec::Copy { sources, dest },
            TransferOp::Move => JobSpec::Move { sources, dest },
        };
        self.panels[a].clear_selection();
        self.submit_job(spec, policy);
    }

    /// Opens the find dialog.
    pub(super) fn find_dialog(&mut self) {
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::Find,
            "Find files",
            vec![
                Control::text("File name mask:", "*"),
                Control::text("Containing text (optional):", ""),
                Control::Check {
                    label: "Case sensitive text".into(),
                    checked: false,
                },
            ],
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_resolve_relative_to_the_panel() {
        let cwd = Path::new("/a/b");
        assert_eq!(resolve_dest("c", cwd, None), Path::new("/a/b/c"));
        assert_eq!(resolve_dest("/x/", cwd, None).to_string_lossy(), "/x/");
        assert_eq!(
            resolve_dest("~/d", cwd, Some(Path::new("/h"))),
            Path::new("/h/d")
        );
    }

    #[test]
    fn plain_names_have_one_component() {
        assert_eq!(plain_name("new.txt"), Some(OsStr::new("new.txt")));
        assert_eq!(plain_name("sub/new.txt"), None);
        assert_eq!(plain_name(".."), None);
        assert_eq!(plain_name("dir/"), None);
    }
}
