//! The questions an SFTP connection asks (unknown host key, password,
//! key passphrase, keyboard-interactive prompts): carried from the worker
//! to the UI thread and shown as dialogs.

use super::dialog::{Confirm, ConfirmKind, Dialog};
use super::secret::SecretPrompt;
use farm_core::vfs::sftp::{Answer, Prompter, Question, SecretKind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

/// A question from a connection, with where its answer goes.
pub(super) struct Asked {
    pub(super) question: Question,
    pub(super) reply: Sender<Answer>,
}

/// Forwards questions to the UI thread and waits for the answer.
pub(super) struct ChannelPrompter {
    pub(super) tx: Mutex<Sender<Asked>>,
}

impl Prompter for ChannelPrompter {
    fn ask(&self, question: Question, cancel: &AtomicBool) -> Answer {
        let (reply, answers) = mpsc::channel();
        let sent = match self.tx.lock() {
            Ok(tx) => tx.send(Asked { question, reply }).is_ok(),
            Err(_) => false,
        };
        if !sent {
            return Answer::Cancel;
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Answer::Cancel;
            }
            match answers.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Answer::Cancel,
            }
        }
    }
}

/// Whether `d` is one of the dialogs that answer a connection question.
pub(super) fn is_question(d: &Dialog) -> bool {
    matches!(
        d,
        Dialog::Secret(_)
            | Dialog::Confirm(Confirm {
                kind: ConfirmKind::TrustHost,
                ..
            })
    )
}

pub(super) fn question_dialog(question: Question) -> Dialog {
    match question {
        Question::NewHost {
            host,
            key_type,
            fingerprint,
        } => Dialog::Confirm(Confirm {
            kind: ConfirmKind::TrustHost,
            title: "Unknown host key".into(),
            lines: vec![
                format!("The authenticity of {host} cannot be established."),
                format!("{key_type} key fingerprint:"),
                fingerprint,
                "Compare it with the fingerprint the host's administrator gave you.".into(),
                "Trust this key and add it to known_hosts?".into(),
            ],
            buttons: vec!["Trust and connect".into(), "Cancel".into()],
            focus: 1,
            danger: true,
        }),
        Question::Secret {
            host,
            kind,
            prompt,
            echo,
        } => {
            let (title, mut lines) = match kind {
                SecretKind::Password => ("Password", vec![format!("Password for {host}:")]),
                SecretKind::Passphrase(path) => (
                    "Key passphrase",
                    vec![format!("Passphrase for the key {}:", path.display())],
                ),
                SecretKind::KeyboardInteractive { name, instructions } => {
                    let mut lines = vec![format!("{host} asks:")];
                    lines.extend([name, instructions].into_iter().filter(|s| !s.is_empty()));
                    lines.push(prompt.clone());
                    ("Login", lines)
                }
            };
            if prompt.starts_with("Wrong") {
                lines.insert(0, prompt);
            }
            Dialog::Secret(SecretPrompt::new(title, lines, echo))
        }
    }
}
