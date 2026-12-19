//! Ctrl+Z: recording what file operations did and undoing the newest.

use super::App;
use super::jobs::FinishedJob;
use farm_core::jobs::{ConflictPolicy, JobId, JobSpec};
use farm_core::undo::{UndoBatch, UndoJournal, UndoOp};

impl App {
    /// Recent file operations that Ctrl+Z can undo.
    pub fn undo_journal(&self) -> &UndoJournal {
        &self.undo
    }

    /// Records one user action's reversing steps.
    pub(super) fn record_undo(&mut self, label: String, ops: Vec<UndoOp>) {
        self.undo.record(label, ops);
    }

    /// Undoes the newest recorded action in the background.
    pub(super) fn undo_last(&mut self) {
        let Some(batch) = self.undo.take_last() else {
            self.info("Nothing to undo");
            return;
        };
        let pending = (batch.label.clone(), batch.ops.len());
        self.info(format!("Undoing {}…", pending.0));
        let spec = JobSpec::Undo { batch };
        if let Some(id) = self.submit_job(spec, ConflictPolicy::Skip) {
            self.undoing.insert(id, pending);
        }
    }

    /// Bookkeeping for a finished job: records the steps of a trash or
    /// move job, and reports the outcome of an undo job, keeping the steps
    /// it could not reverse for another try.
    pub(super) fn undo_after_job(&mut self, id: JobId, job: &FinishedJob) {
        let report = &job.report;
        let Some((label, steps)) = self.undoing.remove(&id) else {
            self.record_undo(job.label.clone(), report.undo.clone());
            return;
        };
        if report.undo.is_empty() && report.errors.is_empty() {
            self.info(format!("Undone: {label}"));
            return;
        }
        self.undo.record(label.clone(), report.undo.clone());
        let why = match (report.errors.first(), report.cancelled) {
            (Some((_, err)), _) => err.clone(),
            (None, true) => "cancelled".into(),
            (None, false) => "some items were skipped".into(),
        };
        let retry = if report.undo.is_empty() {
            ""
        } else {
            "; Ctrl+Z tries again"
        };
        if report.undo.len() == steps {
            self.error(format!("Cannot undo {label}: {why}{retry}"));
        } else {
            self.error(format!("Undo of {label} incomplete: {why}{retry}"));
        }
    }
}

/// The batch the jobs screen lists, newest first, as display lines.
pub fn history_lines(journal: &UndoJournal) -> Vec<String> {
    journal
        .history()
        .map(|batch: &UndoBatch| {
            let steps = batch.ops.len();
            if steps == 1 {
                batch.label.clone()
            } else {
                format!("{}  ({steps} steps)", batch.label)
            }
        })
        .collect()
}
