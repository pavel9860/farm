//! Tracking of background jobs for display: progress, throughput, ETA, and
//! the reports of finished jobs.

use farm_core::jobs::{JobId, JobReport, Phase, Progress};
use farm_core::view::format_size;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// How far back throughput samples are kept.
const RATE_WINDOW: Duration = Duration::from_secs(3);

/// How many finished-job reports are kept for the jobs screen.
const FINISHED_KEEP: usize = 50;

/// A running job as the UI sees it.
#[derive(Debug, Clone)]
pub struct JobView {
    /// Short description, e.g. `Copy 3 items → /x`.
    pub label: String,
    /// Latest progress.
    pub progress: Progress,
    samples: VecDeque<(Instant, u64)>,
}

impl JobView {
    fn new(label: String) -> JobView {
        JobView {
            label,
            progress: Progress::default(),
            samples: VecDeque::new(),
        }
    }

    /// Completion in percent: by bytes when the job moves file data, else
    /// by files. `None` while scanning or when there is nothing to count.
    pub fn percent(&self) -> Option<u8> {
        let p = &self.progress;
        if p.phase == Phase::Scanning {
            return None;
        }
        let (done, total) = if p.bytes_total > 0 {
            (p.bytes_done, p.bytes_total)
        } else {
            (p.files_done, p.files_total)
        };
        (total > 0).then(|| (u128::from(done.min(total)) * 100 / u128::from(total)) as u8)
    }

    /// Bytes per second over the recent sample window.
    pub fn rate(&self) -> Option<f64> {
        let (t0, b0) = *self.samples.front()?;
        let (t1, b1) = *self.samples.back()?;
        let secs = t1.saturating_duration_since(t0).as_secs_f64();
        (secs >= 0.2 && b1 > b0).then(|| (b1 - b0) as f64 / secs)
    }

    /// Estimated time left at the current rate.
    pub fn eta(&self) -> Option<Duration> {
        let rate = self.rate()?;
        let left = self
            .progress
            .bytes_total
            .saturating_sub(self.progress.bytes_done);
        Some(Duration::from_secs_f64(left as f64 / rate))
    }

    /// One-line summary: label, percent, rate and ETA.
    pub fn summary(&self) -> String {
        let p = &self.progress;
        let mut s = self.label.clone();
        if p.phase == Phase::Scanning {
            s.push_str(&format!("  scanning {} files", p.files_total));
            return s;
        }
        if let Some(pct) = self.percent() {
            s.push_str(&format!("  {pct}%"));
        }
        if let Some(rate) = self.rate() {
            s.push_str(&format!("  {}", format_rate(rate)));
        }
        if let Some(eta) = self.eta() {
            s.push_str(&format!("  ETA {}", format_duration(eta)));
        }
        s
    }
}

/// A job that ended, kept for the jobs screen.
#[derive(Debug, Clone)]
pub struct FinishedJob {
    /// The job's label.
    pub label: String,
    /// Its final report.
    pub report: JobReport,
}

impl FinishedJob {
    /// One-line outcome, e.g. `Copy a → /x: 3 files, 1.2M in 0:02`.
    pub fn summary(&self) -> String {
        let r = &self.report;
        let mut s = format!(
            "{}: {} files, {} in {}",
            self.label,
            r.files_done,
            format_size(r.bytes_done),
            format_duration(r.elapsed)
        );
        if r.skipped > 0 {
            s.push_str(&format!(", {} skipped", r.skipped));
        }
        if !r.errors.is_empty() {
            s.push_str(&format!(", {} errors (F12)", r.errors.len()));
        }
        if r.cancelled {
            s.push_str(", cancelled");
        }
        s
    }
}

/// All jobs of the session.
#[derive(Debug, Default)]
pub struct JobTracker {
    active: BTreeMap<JobId, JobView>,
    finished: Vec<FinishedJob>,
}

impl JobTracker {
    /// Starts tracking a submitted job.
    pub fn submitted(&mut self, id: JobId, label: String) {
        self.active.insert(id, JobView::new(label));
    }

    /// Records a progress update received at `now`.
    pub fn progress(&mut self, id: JobId, progress: Progress, now: Instant) {
        let Some(view) = self.active.get_mut(&id) else {
            return;
        };
        if progress.phase == Phase::Running {
            view.samples.push_back((now, progress.bytes_done));
            while view
                .samples
                .front()
                .is_some_and(|(t, _)| now.saturating_duration_since(*t) > RATE_WINDOW)
                && view.samples.len() > 2
            {
                view.samples.pop_front();
            }
        }
        view.progress = progress;
    }

    /// Stops tracking a job and returns its record. Reports with errors
    /// are kept for [`finished`](Self::finished).
    pub fn finished(&mut self, id: JobId, report: JobReport) -> FinishedJob {
        let label = self
            .active
            .remove(&id)
            .map_or_else(|| format!("Job {}", id.0), |v| v.label);
        let job = FinishedJob { label, report };
        if !job.report.errors.is_empty() {
            self.finished.push(job.clone());
            if self.finished.len() > FINISHED_KEEP {
                self.finished.remove(0);
            }
        }
        job
    }

    /// Running jobs in submission order.
    pub fn active(&self) -> impl Iterator<Item = (JobId, &JobView)> {
        self.active.iter().map(|(id, v)| (*id, v))
    }

    /// Number of running jobs.
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Finished jobs that reported errors, oldest first.
    pub fn failed(&self) -> &[FinishedJob] {
        &self.finished
    }

    /// The status-line text: the oldest running job's summary plus
    /// `+N more`, or `None` when nothing runs.
    pub fn status_line(&self) -> Option<String> {
        let mut jobs = self.active.values();
        let first = jobs.next()?;
        let mut s = first.summary();
        let more = jobs.count();
        if more > 0 {
            s.push_str(&format!("  +{more} more"));
        }
        Some(s)
    }
}

/// `1.5 KB/s`, `12.3 MB/s`, ... in binary units.
pub fn format_rate(bytes_per_sec: f64) -> String {
    const UNITS: [&str; 5] = ["B/s", "KB/s", "MB/s", "GB/s", "TB/s"];
    let mut value = bytes_per_sec.max(0.0);
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(done: u64, total: u64) -> Progress {
        Progress {
            phase: Phase::Running,
            files_total: 3,
            files_done: 1,
            bytes_total: total,
            bytes_done: done,
            current: None,
        }
    }

    #[test]
    fn status_line_shows_percent_rate_eta_and_more() {
        let mut t = JobTracker::default();
        let now = Instant::now();
        t.submitted(JobId(1), "Copy 3 items → /x".into());
        t.submitted(JobId(2), "Move a → /y".into());
        t.progress(JobId(1), running(0, 100 << 20), now);
        t.progress(
            JobId(1),
            running(45 << 20, 100 << 20),
            now + Duration::from_secs(1),
        );
        let line = t.status_line().unwrap();
        assert!(
            line.starts_with("Copy 3 items → /x  45%  45.0 MB/s  ETA 0:01"),
            "{line}"
        );
        assert!(line.ends_with("+1 more"), "{line}");
    }

    #[test]
    fn scanning_jobs_show_counts() {
        let mut t = JobTracker::default();
        t.submitted(JobId(1), "Delete x".into());
        let p = Progress {
            files_total: 7,
            ..Progress::default()
        };
        t.progress(JobId(1), p, Instant::now());
        assert_eq!(t.status_line().unwrap(), "Delete x  scanning 7 files");
    }

    #[test]
    fn finished_jobs_with_errors_are_kept() {
        let mut t = JobTracker::default();
        t.submitted(JobId(1), "Copy a → /b".into());
        let report = JobReport {
            errors: vec![("a".into(), "denied".into())],
            ..JobReport::default()
        };
        let job = t.finished(JobId(1), report);
        assert!(job.summary().contains("1 errors (F12)"));
        assert_eq!(t.failed().len(), 1);
        assert!(t.status_line().is_none());
    }

    #[test]
    fn rates_and_durations_format() {
        assert_eq!(format_rate(512.0), "512 B/s");
        assert_eq!(format_rate(1536.0), "1.5 KB/s");
        assert_eq!(format_duration(Duration::from_secs(75)), "1:15");
        assert_eq!(format_duration(Duration::from_secs(3725)), "1:02:05");
    }
}
