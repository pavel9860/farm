//! What the app does with job events (progress, questions, the end of a
//! job) and how it submits jobs.

use super::App;
use super::dialog::{self, Dialog};
use farm_core::jobs::{ConflictPolicy, JobEvent, JobId, JobSpec, describe};
use std::time::Instant;

impl App {
    pub(super) fn on_job_event(&mut self, event: JobEvent) {
        self.dirty = true;
        match event {
            JobEvent::Progress { id, progress } => {
                self.tracker.progress(id, progress, Instant::now());
            }
            JobEvent::Conflict {
                id,
                src,
                dest,
                src_size,
                src_modified,
                dest_size,
                dest_modified,
            } => self.push_prompt(Dialog::Conflict(dialog::ConflictPrompt {
                id,
                src,
                dest,
                src_size,
                src_modified,
                dest_size,
                dest_modified,
                apply_all: false,
                focus: 0,
            })),
            JobEvent::Error { id, path, message } => {
                self.push_prompt(Dialog::JobError(dialog::ErrorPrompt {
                    id,
                    path,
                    message,
                    focus: 0,
                }))
            }
            JobEvent::Finished { id, report } => {
                let job = self.tracker.finished(id, report);
                self.prompts.retain(|d| d.job() != Some(id));
                if self.dialog.as_ref().and_then(Dialog::job) == Some(id) {
                    self.dialog = self.prompts.pop_front();
                }
                let failed = !job.report.errors.is_empty();
                self.post(job.summary(), failed);
                self.undo_after_job(id, &job);
                self.after_restore_trash(id, job.report.cancelled);
                self.clear_dir_sizes();
                self.refresh_panel_in_background(0);
                self.refresh_panel_in_background(1);
            }
        }
    }

    pub(super) fn push_prompt(&mut self, prompt: Dialog) {
        if self.dialog.is_none() {
            self.dialog = Some(prompt);
        } else {
            self.prompts.push_back(prompt);
        }
    }

    /// Submits a job and starts tracking it.
    /// Returns `None` when a protected folder is in the way.
    pub(super) fn submit_job(&mut self, spec: JobSpec, policy: ConflictPolicy) -> Option<JobId> {
        if let Err(why) = self.safety.guard.check(&spec) {
            self.error_box("Protected", why);
            return None;
        }
        let label = describe(&spec);
        let id = self.jobs.submit(spec, policy);
        self.tracker.submitted(id, label);
        Some(id)
    }
}
