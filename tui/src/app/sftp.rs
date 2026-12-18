//! SFTP hosts on the panels: connecting (`sftp://` on the command line,
//! `cd sftp://…`, the connect dialog, folder history and bookmarks),
//! listing remote folders and answering the connection's questions.
//!
//! Everything that touches the network runs on worker threads; the
//! panel only ever reads listings the backend has cached. A change to a
//! folder that was not listed yet starts a listing and finishes the
//! change when it arrives; Esc cancels it. Host-key and password
//! questions come from the worker through a channel and are shown as
//! dialogs; a dialog closed without an answer cancels the question.

use super::App;
use super::secret::SecretPrompt;
use super::sftp_prompt::{Asked, ChannelPrompter, is_question, question_dialog};
use farm_core::vfs::sftp::{Answer, Prompter, SftpUrl, SshSettings, parse_sftp_url};
use farm_core::vfs::{Location, SftpBackend, Vfs, is_cancelled, is_not_loaded};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;

/// The SFTP state of the app.
pub(super) struct SftpState {
    settings: Option<SshSettings>,
    prompter: Arc<ChannelPrompter>,
    questions: Receiver<Asked>,
    /// Where the answer to the question being shown goes.
    pending: Option<Sender<Answer>>,
    tasks: Vec<Task>,
    /// Per panel: re-read again once the running re-read ends (something
    /// changed while it ran).
    again: [bool; 2],
}

impl Default for SftpState {
    fn default() -> SftpState {
        let (tx, questions) = mpsc::channel();
        SftpState {
            settings: None,
            prompter: Arc::new(ChannelPrompter { tx: Mutex::new(tx) }),
            questions,
            pending: None,
            tasks: Vec::new(),
            again: [false; 2],
        }
    }
}

impl Drop for SftpState {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.cancel.store(true, Ordering::Relaxed);
        }
    }
}

struct Task {
    cancel: Arc<AtomicBool>,
    rx: Receiver<io::Result<Done>>,
    goal: Goal,
}

enum Done {
    Connected(Arc<SftpBackend>, Location),
    Listed,
}

enum Goal {
    /// Show the host in panel `panel`.
    Connect { panel: usize, what: String },
    /// Finish changing panel `panel` from `from` to the synthetic `dest`.
    Enter {
        panel: usize,
        from: PathBuf,
        dest: PathBuf,
    },
    /// Re-read panel `panel`'s folder.
    Refresh { panel: usize, dir: PathBuf },
}

impl Goal {
    fn quiet(&self) -> bool {
        matches!(self, Goal::Refresh { .. })
    }
}

fn spawn(
    goal: Goal,
    work: impl FnOnce(&AtomicBool) -> io::Result<Done> + Send + 'static,
) -> io::Result<Task> {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let flag = Arc::clone(&cancel);
    thread::Builder::new()
        .name("farm-sftp".into())
        .spawn(move || {
            let _ = tx.send(work(&flag));
        })?;
    Ok(Task { cancel, rx, goal })
}

/// Whether `text` starts with `sftp://` (any case).
pub(super) fn is_sftp_text(text: &str) -> bool {
    text.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("sftp://"))
}

fn is_sftp_path(path: &Path) -> bool {
    path.to_str().is_some_and(is_sftp_text)
}

impl App {
    /// Uses `settings` for SFTP connections instead of the environment's
    /// (`~/.ssh`, `SSH_AUTH_SOCK`).
    pub fn set_ssh_settings(&mut self, settings: SshSettings) {
        self.sftp.settings = Some(settings);
    }

    fn vfs(&self) -> Vfs {
        self.archives.vfs().clone()
    }

    /// Whether SFTP work the user waits for (connect, listing) runs.
    pub fn sftp_busy(&self) -> bool {
        self.sftp.tasks.iter().any(|t| !t.goal.quiet())
    }

    /// Connects panel `i` to `url` on a worker thread.
    pub(super) fn connect_sftp(&mut self, i: usize, url: SftpUrl, what: String) {
        let settings = self
            .sftp
            .settings
            .get_or_insert_with(SshSettings::from_env)
            .clone();
        let prompter: Arc<dyn Prompter> = self.sftp.prompter.clone();
        let vfs = self.vfs();
        self.sftp
            .tasks
            .retain(|t| !matches!(t.goal, Goal::Connect { panel, .. } if panel == i));
        let goal = Goal::Connect {
            panel: i,
            what: what.clone(),
        };
        let task = spawn(goal, move |cancel| {
            let (backend, loc) = vfs.connect_sftp(&url, &settings, prompter, cancel)?;
            if let Some((_, path)) = loc.sftp() {
                backend.list_c(path, cancel)?;
            }
            Ok(Done::Connected(backend, loc))
        });
        match task {
            Ok(task) => {
                self.sftp.tasks.push(task);
                self.info(format!("Connecting to {what}… (Esc cancels)"));
            }
            Err(err) => self.error_box("SFTP", format!("{what}: {err}")),
        }
    }

    /// Starts listing the folder `dest` (synthetic) of panel `i`'s host.
    fn list_remote(&mut self, i: usize, dest: PathBuf, refresh: bool) {
        let panel = &self.panels[i];
        let Some((host, path)) = panel
            .location_of(&dest)
            .sftp()
            .map(|(h, p)| (h.clone(), p.clone()))
        else {
            self.error_box("SFTP", format!("{}: not on the host", panel.display_dir()));
            return;
        };
        let goal = if refresh {
            if self
                .sftp
                .tasks
                .iter()
                .any(|t| matches!(&t.goal, Goal::Refresh { panel, .. } if *panel == i))
            {
                self.sftp.again[i] = true;
                return;
            }
            Goal::Refresh {
                panel: i,
                dir: dest,
            }
        } else {
            self.sftp
                .tasks
                .retain(|t| !matches!(&t.goal, Goal::Enter { panel, .. } if *panel == i));
            Goal::Enter {
                panel: i,
                from: panel.cwd().to_path_buf(),
                dest,
            }
        };
        let vfs = self.vfs();
        let shown = Location::Sftp {
            host: host.clone(),
            path: path.clone(),
        }
        .to_string();
        let quiet = goal.quiet();
        let task = spawn(goal, move |cancel| {
            vfs.sftp_backend(&host)?.list_c(&path, cancel)?;
            Ok(Done::Listed)
        });
        match task {
            Ok(task) => {
                self.sftp.tasks.push(task);
                if !quiet {
                    self.info(format!("Reading {shown}… (Esc cancels)"));
                }
            }
            Err(err) => self.error_box("SFTP", format!("{shown}: {err}")),
        }
    }

    /// [`App::change_dir`] and the jumps for `sftp://` targets and for
    /// panels showing a host. `None` leaves the change to the caller.
    pub(super) fn sftp_change_dir(&mut self, i: usize, target: &Path) -> Option<bool> {
        if let Some(text) = target.to_str().filter(|t| is_sftp_text(t)) {
            match parse_sftp_url(text) {
                Some(Ok(url)) => self.connect_sftp(i, url, text.to_owned()),
                Some(Err(err)) => self.error_box("SFTP", format!("{text}: {err}")),
                None => {}
            }
            return Some(false);
        }
        if !self.panels[i].is_remote() {
            return None;
        }
        match self.panels[i].change_dir(target) {
            Ok(()) => {
                self.after_dir_change(i);
                Some(true)
            }
            Err(err) => {
                if !self.sftp_retry(i, target, &err) {
                    self.error_box("Change directory", format!("{}: {err}", target.display()));
                }
                Some(false)
            }
        }
    }

    /// After a failed change of panel `i` to `target`: lists the folder
    /// if it was only not read yet. Returns whether it did.
    pub(super) fn sftp_retry(&mut self, i: usize, target: &Path, err: &io::Error) -> bool {
        if !is_not_loaded(err) || !self.panels[i].is_remote() {
            return false;
        }
        let dest = self.panels[i].resolve_target(target);
        self.list_remote(i, dest, false);
        true
    }

    /// Re-reads a panel showing a host in the background. Returns whether
    /// panel `i` shows one.
    pub(super) fn sftp_refresh(&mut self, i: usize) -> bool {
        if !self.panels[i].is_remote() {
            return false;
        }
        let dir = self.panels[i].cwd().to_path_buf();
        self.list_remote(i, dir, true);
        true
    }

    /// The command line's `sftp://…`, `cd sftp://…` and, on a host,
    /// `cd /path` (a remote path). Returns whether `line` was one.
    pub(super) fn sftp_command(&mut self, line: &str) -> bool {
        let line = line.trim();
        let a = self.active;
        let (arg, is_cd) = match line.strip_prefix("cd") {
            Some(rest) if rest.starts_with(char::is_whitespace) => (rest.trim(), true),
            _ => (line, false),
        };
        let arg = arg
            .strip_prefix(['"', '\''])
            .and_then(|a| a.strip_suffix(['"', '\'']))
            .unwrap_or(arg);
        if is_sftp_text(arg) {
            self.change_dir(a, Path::new(arg));
            return true;
        }
        if is_cd
            && arg.starts_with('/')
            && let Some(host) = self.panels[a].remote_host()
        {
            let dest = Location::sftp_root(host).join(arg.trim_start_matches('/'));
            self.change_dir(a, &dest);
            return true;
        }
        false
    }

    /// Esc while SFTP work the user waits for runs: stops it.
    pub(super) fn cancel_sftp(&mut self) -> bool {
        let before = self.sftp.tasks.len();
        self.sftp.tasks.retain(|t| {
            let keep = t.goal.quiet();
            if !keep {
                t.cancel.store(true, Ordering::Relaxed);
            }
            keep
        });
        if self.sftp.tasks.len() == before {
            return false;
        }
        self.sftp.pending = None;
        if self.dialog.as_ref().is_some_and(is_question) {
            self.dialog = self.prompts.pop_front();
        }
        self.prompts.retain(|d| !is_question(d));
        self.info("Cancelled");
        true
    }

    /// The answer to the host-key question: trust the key.
    pub(super) fn trust_host(&mut self) {
        if let Some(reply) = self.sftp.pending.take() {
            let _ = reply.send(Answer::Yes);
        }
    }

    /// The answer to a password or passphrase question.
    pub(super) fn answer_secret(&mut self, mut prompt: SecretPrompt) {
        if let Some(reply) = self.sftp.pending.take() {
            let _ = reply.send(Answer::Secret(prompt.take()));
        }
    }

    /// The path folder history and bookmarks keep for panel `i`: the
    /// `sftp://` address of a host, else the real directory.
    pub(super) fn visit_path(&self, i: usize) -> PathBuf {
        let panel = &self.panels[i];
        if panel.is_remote() {
            PathBuf::from(panel.location().to_string())
        } else {
            panel.host_dir().to_path_buf()
        }
    }

    /// Shows connection questions and applies finished SFTP work (called
    /// on every tick).
    pub(super) fn poll_sftp(&mut self) {
        let shown =
            self.dialog.as_ref().is_some_and(is_question) || self.prompts.iter().any(is_question);
        if self.sftp.pending.is_some() && !shown {
            // Closed without an answer: the connection sees a cancel.
            self.sftp.pending = None;
        }
        if self.sftp.pending.is_none() {
            match self.sftp.questions.try_recv() {
                Ok(asked) => {
                    self.sftp.pending = Some(asked.reply);
                    self.push_prompt(question_dialog(asked.question));
                    self.dirty = true;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
            }
        }
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.sftp.tasks.len() {
            let result = match self.sftp.tasks[i].rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(io::Error::other("the SFTP worker stopped")))
                }
            };
            match result {
                Some(result) => ready.push((self.sftp.tasks.remove(i).goal, result)),
                None => i += 1,
            }
        }
        for (goal, result) in ready {
            self.dirty = true;
            self.sftp_done(goal, result);
        }
    }

    fn sftp_done(&mut self, goal: Goal, result: io::Result<Done>) {
        if !goal.quiet() {
            self.message = None;
        }
        match (goal, result) {
            (_, Err(err)) if is_cancelled(&err) => {}
            (Goal::Connect { what, .. }, Err(err)) => {
                self.error_box("SFTP", format!("Cannot open {what}:\n{err}"));
            }
            (Goal::Enter { dest, panel, .. }, Err(err)) => {
                let shown = self.panels[panel].location_of(&dest).to_string();
                self.error_box("Change directory", format!("{shown}: {err}"));
            }
            (Goal::Refresh { panel, dir }, Err(err)) => {
                if std::mem::take(&mut self.sftp.again[panel]) {
                    self.sftp_refresh(panel);
                } else if self.panels[panel].cwd() == dir {
                    let shown = self.panels[panel].display_dir();
                    self.error(format!("Cannot read {shown}: {err}"));
                }
            }
            (Goal::Connect { panel, what }, Ok(Done::Connected(backend, loc))) => {
                match self.panels[panel].open_remote(backend, &loc) {
                    Ok(()) => {
                        self.after_dir_change(panel);
                        self.info(format!("Connected: {loc}"));
                    }
                    Err(err) => self.error_box("SFTP", format!("{what}: {err}")),
                }
            }
            (Goal::Enter { panel, from, dest }, Ok(_)) => {
                if self.panels[panel].cwd() != from {
                    return;
                }
                match self.panels[panel].change_dir(&dest) {
                    Ok(()) => self.after_dir_change(panel),
                    Err(err) => {
                        let shown = self.panels[panel].location_of(&dest).to_string();
                        self.error_box("Change directory", format!("{shown}: {err}"));
                    }
                }
            }
            (Goal::Refresh { panel, dir }, Ok(_)) => {
                if std::mem::take(&mut self.sftp.again[panel]) {
                    self.sftp_refresh(panel);
                    return;
                }
                if self.panels[panel].cwd() != dir {
                    return;
                }
                if let Err(err) = self.panels[panel].refresh() {
                    let shown = self.panels[panel].display_dir();
                    self.error(format!("Cannot read {shown}: {err}"));
                }
            }
            (_, Ok(_)) => {}
        }
    }
}

/// Whether a path from folder history or bookmarks is an `sftp://`
/// address rather than a real directory.
pub(super) fn is_remote_entry(path: &Path) -> bool {
    is_sftp_path(path)
}
