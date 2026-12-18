//! The multi-rename dialog (Ctrl+M) and the editor bulk rename that
//! shares its preview: rule fields, a live preview of old → new names,
//! and applying the batch on a worker thread.

use super::ToolForm;
use super::task::{Polled, Task};
use crate::app::App;
use crate::app::dialog::{Control, Form, FormKind, Outcome};
use crate::event::Effect;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use farm_core::rename::{
    ApplyError, CaseChange, RenamePlan, RenameRule, RenameSource, apply, plan_names, plan_with,
};
use farm_core::undo::UndoOp;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Case choices in the order the dialog cycles through them.
const CASES: [(CaseChange, &str); 4] = [
    (CaseChange::Keep, "Keep"),
    (CaseChange::Lower, "lower"),
    (CaseChange::Upper, "UPPER"),
    (CaseChange::Title, "Title"),
];

/// Result of a batch rename worker.
pub type RenameResult = Result<Vec<(PathBuf, PathBuf)>, ApplyError>;

/// What the app should do after a key in the dialog.
#[derive(Debug)]
pub enum RenameAction {
    /// Nothing more.
    Stay,
    /// Close without renaming.
    Close,
    /// Rename by this plan.
    Apply(RenamePlan),
}

/// State of the multi-rename / editor-rename preview dialog.
pub struct RenameDialog {
    sources: Vec<RenameSource>,
    existing: HashSet<OsString>,
    fields: Option<Form>,
    edited: Vec<OsString>,
    plan: RenamePlan,
    rule_error: Option<String>,
    /// First preview row shown.
    pub scroll: usize,
    notice: Option<String>,
    cursor: Option<PathBuf>,
    applying: Option<Task<(), RenameResult>>,
}

fn rule_fields() -> Form {
    let rule = RenameRule::default();
    Form::new(
        FormKind::Tool(ToolForm::RenameFields),
        "Multi-rename",
        vec![
            Control::text("Template", &rule.template),
            Control::text("Search", ""),
            Control::text("Replace", ""),
            Control::Check {
                label: "Regex".into(),
                checked: false,
            },
            Control::Check {
                label: "Case sensitive".into(),
                checked: false,
            },
            Control::Choice {
                label: "Case".into(),
                options: CASES.iter().map(|c| c.1).collect(),
                index: 0,
            },
            Control::text("Counter", &rule.counter_start.to_string()),
            Control::text("Step", &rule.counter_step.to_string()),
        ],
    )
}

impl RenameDialog {
    /// A multi-rename dialog for `sources`; `existing` are the names
    /// already in their directory, `cursor` the panel's cursor entry.
    pub fn with_rule(
        sources: Vec<RenameSource>,
        existing: HashSet<OsString>,
        cursor: Option<PathBuf>,
    ) -> RenameDialog {
        RenameDialog::new(sources, existing, cursor, Some(rule_fields()), Vec::new())
    }

    /// A preview of renaming `sources` to the names typed in an editor.
    pub fn with_names(
        sources: Vec<RenameSource>,
        names: Vec<OsString>,
        existing: HashSet<OsString>,
        cursor: Option<PathBuf>,
    ) -> RenameDialog {
        RenameDialog::new(sources, existing, cursor, None, names)
    }

    fn new(
        sources: Vec<RenameSource>,
        existing: HashSet<OsString>,
        cursor: Option<PathBuf>,
        fields: Option<Form>,
        edited: Vec<OsString>,
    ) -> RenameDialog {
        let mut dialog = RenameDialog {
            sources,
            existing,
            fields,
            edited,
            plan: RenamePlan::default(),
            rule_error: None,
            scroll: 0,
            notice: None,
            cursor,
            applying: None,
        };
        dialog.update();
        dialog
    }

    /// The rule input fields; `None` for an editor rename.
    pub fn fields(&self) -> Option<&Form> {
        self.fields.as_ref()
    }

    /// The current plan.
    pub fn plan(&self) -> &RenamePlan {
        &self.plan
    }

    /// Why the rule fields do not form a rule, if they don't.
    pub fn rule_error(&self) -> Option<&str> {
        self.rule_error.as_deref()
    }

    /// A message about the last refused Enter.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Whether the batch is being renamed.
    pub fn is_applying(&self) -> bool {
        self.applying.is_some()
    }

    fn rule(form: &Form) -> Result<RenameRule, String> {
        let number = |n: usize, what: &str| {
            form.text(n)
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("{what} must be a whole number"))
        };
        Ok(RenameRule {
            template: form.text(0).to_owned(),
            search: form.text(1).to_owned(),
            replace: form.text(2).to_owned(),
            regex: form.checked(0),
            case_sensitive: form.checked(1),
            case: CASES[form.choice(0) % CASES.len()].0,
            counter_start: number(3, "Counter")?,
            counter_step: number(4, "Step")?,
        })
    }

    /// Recomputes the plan from the fields.
    fn update(&mut self) {
        let existing = &self.existing;
        let exists = |_: &RenameSource, target: &Path| {
            target.file_name().is_some_and(|n| existing.contains(n))
        };
        self.rule_error = None;
        self.plan = match &self.fields {
            Some(form) => match Self::rule(form) {
                Ok(rule) => plan_with(&self.sources, &rule, &exists),
                Err(err) => {
                    self.rule_error = Some(err);
                    plan_names(&self.sources, Vec::new(), &exists)
                }
            },
            None => plan_names(&self.sources, self.edited.clone(), &exists),
        };
    }

    /// Handles a key; `page` is the number of preview rows on screen.
    pub fn key(&mut self, key: KeyEvent, page: usize) -> RenameAction {
        if self.applying.is_some() {
            return RenameAction::Stay;
        }
        let last = self.plan.items.len().saturating_sub(1);
        let page = page.max(1);
        let ctrl = key.modifiers == KeyModifiers::CONTROL;
        match key.code {
            KeyCode::PageDown => self.scroll = (self.scroll + page).min(last),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page),
            KeyCode::Home if ctrl => self.scroll = 0,
            KeyCode::End if ctrl => self.scroll = last,
            KeyCode::Down if self.fields.is_none() => self.scroll = (self.scroll + 1).min(last),
            KeyCode::Up if self.fields.is_none() => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Esc => return RenameAction::Close,
            KeyCode::Enter => return self.submit(),
            _ => {
                if let Some(form) = self.fields.as_mut() {
                    match form.handle_key(key) {
                        Outcome::Cancel => return RenameAction::Close,
                        Outcome::Submit => return self.submit(),
                        _ => {}
                    }
                    self.notice = None;
                    self.update();
                }
            }
        }
        RenameAction::Stay
    }

    /// Inserts pasted text into the focused field.
    pub fn paste(&mut self, text: &str) {
        if let Some(line) = self.fields.as_mut().and_then(Form::focused_line) {
            line.insert_str(&crate::app::dialog::single_line(text));
            self.update();
        }
    }

    fn submit(&mut self) -> RenameAction {
        if let Some(err) = &self.rule_error {
            self.notice = Some(err.clone());
        } else if self.plan.is_blocked() {
            let n = self.plan.blocking_count();
            self.notice = Some(format!("{n} problem(s); fix them before renaming"));
        } else if self.plan.changes().next().is_none() {
            self.notice = Some("No name changes".into());
        } else {
            return RenameAction::Apply(self.plan.clone());
        }
        RenameAction::Stay
    }
}

impl App {
    /// Preview rows on screen in the rename dialog, for paging.
    fn rename_page(&self) -> usize {
        usize::from(self.size.1.saturating_sub(10)).max(1)
    }

    pub(super) fn rename_key(&mut self, dialog: &mut RenameDialog, key: KeyEvent) -> bool {
        match dialog.key(key, self.rename_page()) {
            RenameAction::Stay => true,
            RenameAction::Close => false,
            RenameAction::Apply(plan) => {
                match Task::spawn("rename", move |_, _| apply(&plan)) {
                    Ok(task) => dialog.applying = Some(task),
                    Err(err) => dialog.notice = Some(format!("Cannot start renaming: {err}")),
                }
                true
            }
        }
    }

    pub(super) fn poll_rename(&mut self, dialog: &mut RenameDialog, fx: &mut Vec<Effect>) -> bool {
        let Some(task) = &dialog.applying else {
            return true;
        };
        let result = match task.poll() {
            Polled::Running(_) => return true,
            Polled::Done(result) => result,
            Polled::Lost => {
                dialog.applying = None;
                self.error_box("Rename", "The rename worker stopped unexpectedly".into());
                return false;
            }
        };
        dialog.applying = None;
        let a = self.active;
        self.panels[a].clear_selection();
        self.refresh_panel(a);
        match result {
            Ok(pairs) => {
                let cursor = dialog.cursor.as_ref().and_then(|c| {
                    pairs
                        .iter()
                        .find(|(from, _)| from == c)
                        .and_then(|(_, to)| to.file_name())
                });
                if let Some(name) = cursor {
                    self.panels[a].select_name(name);
                }
                self.info(format!("Renamed {} item(s)", pairs.len()));
                let ops = pairs
                    .iter()
                    .map(|(from, to)| UndoOp::Renamed {
                        from: from.clone(),
                        to: to.clone(),
                    })
                    .collect();
                self.record_undo(format!("Rename {} item(s)", pairs.len()), ops);
                fx.push(Effect::Renamed { pairs });
            }
            Err(err) => {
                let outcome = if err.rolled_back() {
                    "Nothing was renamed (completed renames were undone)."
                } else {
                    "Some renames could not be undone; check the folder."
                };
                self.error_box("Rename", format!("{err}. {outcome}"));
            }
        }
        false
    }
}
