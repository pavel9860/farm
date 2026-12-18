//! The archive dialogs: extracting from an archive panel (F5) and adding
//! the selection to a new archive (Shift+F1), and the jobs they start.

use super::App;
use super::actions::{items_label, resolve_dest};
use super::dialog::{Control, Dialog, Form, FormKind, POLICIES};
use farm_core::jobs::{ConflictPolicy, JobSpec, PackFormat};
use farm_core::vfs::Location;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

/// What submitting an archive form does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveForm {
    /// Extract these entries.
    Extract {
        /// Entries of the archive panel.
        sources: Vec<Location>,
    },
    /// Pack these files into a new archive.
    Pack {
        /// Files and folders of the active panel.
        sources: Vec<PathBuf>,
    },
}

/// Format names in the order the dialog cycles through them.
const FORMATS: [&str; 3] = ["zip", "tar.gz", "tar.zst"];

/// The archive name proposed for `sources` taken from folder `cwd`.
fn proposed_name(sources: &[PathBuf], cwd: &Path) -> String {
    let base = match sources {
        [one] if one.is_dir() => one.file_name(),
        [one] => one.file_stem(),
        _ => cwd.file_name(),
    };
    let base = base.map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let base = base.trim_start_matches('.');
    if base.is_empty() {
        "archive".to_owned()
    } else {
        base.to_owned()
    }
}

fn with_separator(dir: &Path) -> String {
    let mut text = dir.display().to_string();
    if !text.ends_with(MAIN_SEPARATOR) {
        text.push(MAIN_SEPARATOR);
    }
    text
}

impl App {
    /// F5 in an archive panel.
    pub(super) fn extract_dialog(&mut self) {
        let a = self.active;
        let sources = self.panels[a].target_locations();
        let Some(first) = sources.first() else {
            return;
        };
        if self.panels[1 - a].is_archive() {
            self.error_box(
                "Archive",
                "Cannot extract into an archive: archives are opened read-only".into(),
            );
            return;
        }
        let first = PathBuf::from(first.file_name().unwrap_or_default());
        let prompt = format!("Extract {} to:", items_label(sources.len(), &first));
        let policy = POLICIES
            .iter()
            .position(|(p, _)| *p == self.default_policy)
            .unwrap_or(0);
        let controls = vec![
            Control::text(prompt, &with_separator(self.panels[1 - a].cwd())),
            Control::Choice {
                label: "If the target exists:".into(),
                options: POLICIES.iter().map(|(_, n)| *n).collect(),
                index: policy,
            },
        ];
        let kind = FormKind::Archive(ArchiveForm::Extract { sources });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Extract", controls)));
    }

    /// Shift+F1: add the selection (or the cursor entry) to a new archive.
    pub(super) fn pack_dialog(&mut self) {
        let a = self.active;
        if self.panels[a].is_archive() {
            self.error_box(
                "Archive",
                "Files inside an archive cannot be added to another archive; extract them first"
                    .into(),
            );
            return;
        }
        let sources = self.panels[a].targets();
        let Some(first) = sources.first() else {
            return;
        };
        let dir = if self.panels[1 - a].is_archive() {
            self.panels[a].cwd()
        } else {
            self.panels[1 - a].cwd()
        };
        let name = format!("{}.zip", proposed_name(&sources, self.panels[a].cwd()));
        let prompt = format!("Add {} to the archive:", items_label(sources.len(), first));
        let controls = vec![
            Control::text(prompt, &dir.join(name).display().to_string()),
            Control::Choice {
                label: "Format (when the name has no archive suffix):".into(),
                options: FORMATS.to_vec(),
                index: 0,
            },
        ];
        let kind = FormKind::Archive(ArchiveForm::Pack { sources });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Add to archive", controls)));
    }

    /// Starts the job of a submitted archive form.
    pub(super) fn submit_archive_form(&mut self, kind: ArchiveForm, form: &Form) {
        let a = self.active;
        let input = form.text(0).trim();
        if input.is_empty() {
            return;
        }
        let dest = resolve_dest(input, self.panels[a].host_dir(), self.home.as_deref());
        if self
            .panels
            .iter()
            .any(|p| matches!(p.location_of(&dest), Location::Archive { .. }))
        {
            self.error_box("Archive", format!("{input}: archives are opened read-only"));
            return;
        }
        match kind {
            ArchiveForm::Extract { sources } => {
                let policy = POLICIES[form.choice(0) % POLICIES.len()].0;
                let vfs = self.archives.vfs().clone();
                self.panels[a].clear_selection();
                self.submit_job(JobSpec::Extract { vfs, sources, dest }, policy);
            }
            ArchiveForm::Pack { sources } => {
                let (format, dest) = match PackFormat::from_name(input) {
                    Some(format) => (format, dest),
                    None => {
                        let format = PackFormat::ALL[form.choice(0) % PackFormat::ALL.len()];
                        let mut name = dest.into_os_string();
                        name.push(format.suffix());
                        (format, PathBuf::from(name))
                    }
                };
                if std::fs::symlink_metadata(&dest).is_ok() {
                    self.error_box(
                        "Add to archive",
                        format!("{} already exists", dest.display()),
                    );
                    return;
                }
                self.panels[a].clear_selection();
                let spec = JobSpec::Pack {
                    sources,
                    dest,
                    format,
                };
                self.submit_job(spec, ConflictPolicy::Ask);
            }
        }
    }
}
