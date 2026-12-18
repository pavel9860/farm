//! Changing SFTP hosts from the panels: the connect dialog, upload (F5
//! into a host panel), download (F5 from one), make folder, rename and
//! delete as jobs, and the actions refused on hosts with a clear message
//! instead of failing half way.

use super::App;
use super::actions::{items_label, resolve_dest};
use super::dialog::{Confirm, ConfirmKind, Control, Dialog, Form, FormKind, POLICIES};
use super::sftp::is_sftp_text;
use crate::keymap::Action;
use farm_core::jobs::{ConflictPolicy, JobSpec};
use farm_core::vfs::sftp::parse_sftp_url;
use farm_core::vfs::{Location, VPath};
use std::path::{MAIN_SEPARATOR, PathBuf};

/// What submitting an SFTP form does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SftpForm {
    /// The connect dialog: user, host, port, path.
    Connect,
    /// F5 from a local panel into a host panel.
    Upload {
        sources: Vec<PathBuf>,
        dir: Location,
    },
    /// F5 from a host panel into a local one.
    Download { sources: Vec<Location> },
    /// F7 on a host.
    Mkdir { dir: Location },
    /// Shift+F6 on a host.
    Rename { from: Location },
}

fn policy_choice(default: ConflictPolicy) -> Control {
    Control::Choice {
        label: "If the target exists:".into(),
        options: POLICIES.iter().map(|(_, n)| *n).collect(),
        index: POLICIES
            .iter()
            .position(|(p, _)| *p == default)
            .unwrap_or(0),
    }
}

/// The remote path typed in a form, relative to `dir` unless absolute.
fn remote_path(dir: &Location, text: &str) -> Option<Location> {
    let (_, base) = dir.sftp()?;
    let text = text.trim();
    let path = if text.starts_with('/') {
        VPath::parse(text)?
    } else {
        let mut path = base.clone();
        for part in text.split('/').filter(|p| !p.is_empty() && *p != ".") {
            path = if part == ".." {
                path.parent().unwrap_or_default()
            } else {
                path.join(part)?
            };
        }
        path
    };
    Some(dir.with_backend_path(path))
}

/// The address the connect dialog's fields spell.
fn connect_url(user: &str, host: &str, port: &str, path: &str) -> String {
    let mut url = String::from("sftp://");
    if !user.trim().is_empty() {
        url.push_str(user.trim());
        url.push('@');
    }
    let host = host.trim();
    if host.contains(':') && !host.starts_with('[') {
        url.push_str(&format!("[{host}]"));
    } else {
        url.push_str(host);
    }
    if !port.trim().is_empty() {
        url.push(':');
        url.push_str(port.trim());
    }
    let path = path.trim();
    if !path.is_empty() {
        if !path.starts_with('/') {
            url.push('/');
        }
        url.push_str(path);
    }
    url
}

impl App {
    /// Actions that act differently on or into panels showing an SFTP
    /// host. Returns whether `action` was dealt with.
    pub(super) fn sftp_action(&mut self, action: Action) -> bool {
        let a = self.active;
        let here = self.panels[a].is_remote();
        let there = self.panels[1 - a].is_remote();
        let refusal = match action {
            Action::Cancel => return self.cancel_sftp(),
            Action::Connect => {
                self.connect_dialog();
                return true;
            }
            Action::Copy if here && there => {
                "Cannot copy between two SFTP panels; download to a local folder first"
            }
            Action::Copy if here && self.panels[1 - a].is_virtual() => {
                "Cannot download into an archive"
            }
            Action::Copy if here => {
                self.download_dialog();
                return true;
            }
            Action::Copy if there && self.panels[a].is_virtual() => {
                "Cannot upload from inside an archive; extract the files first"
            }
            Action::Copy if there => {
                self.upload_dialog();
                return true;
            }
            Action::Move if here || there => {
                "Moving to or from an SFTP host is not supported; copy, then delete"
            }
            Action::Rename if here => {
                self.remote_rename_dialog();
                return true;
            }
            Action::Mkdir if here => {
                self.remote_mkdir_dialog();
                return true;
            }
            Action::Trash | Action::Delete if here => {
                self.confirm_remote_delete();
                return true;
            }
            Action::CopyHere if here => "Cannot copy within an SFTP host",
            Action::MultiRename | Action::EditorRename if here => {
                "Multi-rename does not work on SFTP hosts; rename one item with Shift+F6"
            }
            Action::Edit | Action::EditExternal if here => {
                "Cannot edit files on an SFTP host; download, edit, then upload"
            }
            Action::Attributes if here => "Cannot change attributes on an SFTP host",
            Action::Link if here || there => "Cannot make links on an SFTP host",
            Action::Find if here => "Find does not search SFTP hosts",
            Action::Compare if here || there => "Compare does not work on SFTP hosts",
            Action::ArchiveAdd if here => "Cannot pack files on an SFTP host; download them first",
            Action::ArchiveAdd if there => "Cannot create an archive on an SFTP host",
            _ => return false,
        };
        self.error_box("SFTP", refusal.to_owned());
        true
    }

    /// The connect dialog.
    pub(super) fn connect_dialog(&mut self) {
        let controls = vec![
            Control::text("User (empty: from ~/.ssh/config or your login):", ""),
            Control::text("Host:", ""),
            Control::text("Port (empty: 22 or ~/.ssh/config):", ""),
            Control::text("Folder (empty: home folder):", ""),
            Control::Label("Or type sftp://user@host:port/path on the command line".into()),
        ];
        let form = Form::new(
            FormKind::Sftp(SftpForm::Connect),
            "Connect to SFTP",
            controls,
        );
        self.dialog = Some(Dialog::Form(form));
    }

    fn download_dialog(&mut self) {
        let a = self.active;
        let sources = self.panels[a].target_locations();
        let Some(first) = sources.first() else {
            return;
        };
        let first = PathBuf::from(first.file_name().unwrap_or_default());
        let mut dest = self.panels[1 - a].cwd().display().to_string();
        if !dest.ends_with(MAIN_SEPARATOR) {
            dest.push(MAIN_SEPARATOR);
        }
        let controls = vec![
            Control::text(
                format!("Download {} to:", items_label(sources.len(), &first)),
                &dest,
            ),
            policy_choice(self.default_policy),
        ];
        let kind = FormKind::Sftp(SftpForm::Download { sources });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Download", controls)));
    }

    fn upload_dialog(&mut self) {
        let a = self.active;
        let sources = self.panels[a].targets();
        let Some(first) = sources.first() else {
            return;
        };
        let dir = self.panels[1 - a].location();
        let Some((host, path)) = dir.sftp() else {
            return;
        };
        let mut text = format!("/{}", path.as_str());
        if !text.ends_with('/') {
            text.push('/');
        }
        let controls = vec![
            Control::text(
                format!(
                    "Upload {} to sftp://{host} folder:",
                    items_label(sources.len(), first)
                ),
                &text,
            ),
            policy_choice(self.default_policy),
            Control::Label("Files go to a temporary name first; links are not uploaded".into()),
        ];
        let kind = FormKind::Sftp(SftpForm::Upload { sources, dir });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Upload", controls)));
    }

    fn remote_mkdir_dialog(&mut self) {
        let dir = self.active_panel().location();
        let controls = vec![Control::text(format!("Create the folder in {dir}:"), "")];
        let kind = FormKind::Sftp(SftpForm::Mkdir { dir });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Make folder", controls)));
    }

    fn remote_rename_dialog(&mut self) {
        let panel = self.active_panel();
        let Some(entry) = panel.cursor_entry().filter(|e| !e.is_parent) else {
            return;
        };
        let from = panel.location_of(&entry.path);
        let name = entry.name.clone();
        let controls = vec![Control::text(format!("Rename \"{name}\" to:"), &name)];
        let kind = FormKind::Sftp(SftpForm::Rename { from });
        self.dialog = Some(Dialog::Form(Form::new(kind, "Rename", controls)));
    }

    fn confirm_remote_delete(&mut self) {
        let a = self.active;
        let paths = self.panels[a].target_locations();
        let Some(first) = paths.first() else {
            return;
        };
        let first = PathBuf::from(first.file_name().unwrap_or_default());
        let host = self.panels[a]
            .remote_host()
            .map(ToString::to_string)
            .unwrap_or_default();
        self.dialog = Some(Dialog::Confirm(Confirm {
            title: "Delete".into(),
            lines: vec![
                format!(
                    "Delete {} from {host} permanently?",
                    items_label(paths.len(), &first)
                ),
                "SFTP hosts have no trash; folders are deleted with their contents.".into(),
            ],
            buttons: vec!["Delete".into(), "Cancel".into()],
            focus: 0,
            danger: true,
            kind: ConfirmKind::RemoteDelete(paths),
        }));
    }

    /// Starts the work of a confirmed remote delete.
    pub(super) fn remote_delete(&mut self, paths: Vec<Location>) {
        let vfs = self.archives.vfs().clone();
        self.panels[self.active].clear_selection();
        self.submit_job(JobSpec::RemoteDelete { vfs, paths }, ConflictPolicy::Ask);
    }

    /// Acts on a submitted SFTP form.
    pub(super) fn submit_sftp_form(&mut self, kind: SftpForm, form: &Form) {
        let a = self.active;
        let vfs = self.archives.vfs().clone();
        let input = form.text(0).trim().to_owned();
        match kind {
            SftpForm::Connect => {
                let host = form.text(1).trim();
                if host.is_empty() {
                    self.error_box("SFTP", "Type the host to connect to".into());
                    return;
                }
                let url = connect_url(&input, host, form.text(2), form.text(3));
                self.change_dir(a, std::path::Path::new(&url));
            }
            SftpForm::Download { sources } => {
                if input.is_empty() {
                    return;
                }
                if is_sftp_text(&input) {
                    self.error_box("Download", "Download to a local folder".into());
                    return;
                }
                let dest = resolve_dest(&input, self.panels[a].host_dir(), self.home.as_deref());
                if self
                    .panels
                    .iter()
                    .any(|p| p.is_virtual() && !matches!(p.location_of(&dest), Location::Local(_)))
                {
                    self.error_box("Download", format!("{input}: not a local folder"));
                    return;
                }
                let policy = POLICIES[form.choice(0) % POLICIES.len()].0;
                self.panels[a].clear_selection();
                self.submit_job(JobSpec::Extract { vfs, sources, dest }, policy);
            }
            SftpForm::Upload { sources, dir } => {
                let text = match parse_sftp_url(&input) {
                    Some(Ok(url)) => url.path.map(|p| format!("/{}", p.as_str())),
                    Some(Err(err)) => {
                        self.error_box("Upload", format!("{input}: {err}"));
                        return;
                    }
                    None => Some(input.clone()),
                };
                let Some(dest) = text.and_then(|t| remote_path(&dir, &t)) else {
                    self.error_box("Upload", format!("{input}: not a valid remote path"));
                    return;
                };
                let policy = POLICIES[form.choice(0) % POLICIES.len()].0;
                self.panels[a].clear_selection();
                self.submit_job(JobSpec::Upload { vfs, sources, dest }, policy);
            }
            SftpForm::Mkdir { dir } => {
                if input.is_empty() {
                    return;
                }
                match remote_path(&dir, &input).filter(|p| *p != dir) {
                    Some(dir) => {
                        self.submit_job(JobSpec::RemoteMkdir { vfs, dir }, ConflictPolicy::Ask);
                    }
                    None => self.error_box("Make folder", format!("{input}: not a valid name")),
                }
            }
            SftpForm::Rename { from } => {
                if input.is_empty() || from.file_name().as_deref() == Some(input.as_str()) {
                    return;
                }
                let parent = from.parent().unwrap_or_else(|| from.clone());
                match remote_path(&parent, &input).filter(|p| *p != from) {
                    Some(to) => {
                        self.submit_job(
                            JobSpec::RemoteRename { vfs, from, to },
                            ConflictPolicy::Ask,
                        );
                    }
                    None => self.error_box("Rename", format!("{input}: not a valid name")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_fields_make_an_address() {
        assert_eq!(connect_url("", "h", "", ""), "sftp://h");
        assert_eq!(connect_url("u", "h", "2222", "srv"), "sftp://u@h:2222/srv");
        assert_eq!(connect_url("", "::1", "", "/x"), "sftp://[::1]/x");
    }
}
