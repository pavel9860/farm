//! Alt+F6: create a symbolic or hard link to the cursor entry.

use super::ToolForm;
use crate::app::App;
use crate::app::dialog::{Control, Dialog, Form, FormKind};
use farm_core::links::{LinkKind, create_link};
use std::path::{Path, PathBuf};

const KINDS: [(LinkKind, &str); 3] = [
    (LinkKind::SymbolicRelative, "Symbolic, relative"),
    (LinkKind::SymbolicAbsolute, "Symbolic, absolute"),
    (LinkKind::Hard, "Hard"),
];

impl App {
    pub(super) fn link_dialog(&mut self) {
        let a = self.active;
        let Some(entry) = self.panels[a].cursor_entry().filter(|e| !e.is_parent) else {
            return;
        };
        let target = entry.path.clone();
        let link = self.panels[1 - a].cwd().join(&entry.file_name);
        let prompt = format!("Link to \"{}\" named:", entry.name);
        self.dialog = Some(Dialog::Form(Form::new(
            FormKind::Tool(ToolForm::Link { target }),
            "Create link",
            vec![
                Control::text(prompt, &link.display().to_string()),
                Control::Choice {
                    label: "Type:".into(),
                    options: KINDS.iter().map(|k| k.1).collect(),
                    index: 0,
                },
            ],
        )));
    }

    pub(super) fn create_link_from(&mut self, target: &Path, form: &Form) {
        let input = form.text(0).trim();
        if input.is_empty() {
            return;
        }
        let a = self.active;
        let link: PathBuf = match (input.strip_prefix("~/"), self.home.as_deref()) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => self.panels[a].cwd().join(input),
        };
        let (kind, label) = KINDS[form.choice(0) % KINDS.len()];
        match create_link(target, &link, kind) {
            Ok(()) => {
                self.refresh_panel(0);
                self.refresh_panel(1);
                self.info(format!(
                    "Created {} link {}",
                    label.to_lowercase(),
                    link.display()
                ));
            }
            Err(err) => self.error_box("Create link", format!("{}: {err}", link.display())),
        }
    }
}
