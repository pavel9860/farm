//! Shared helpers for the jobs_* integration tests.
#![allow(deprecated)] // filetime: std replacements need a newer toolchain
#![allow(dead_code)]

use farm_core::jobs::{
    ConflictPolicy, ErrorAnswer, JobEvent, JobId, JobManager, JobReport, JobSpec, Progress,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Upper bound for any single wait; tests normally finish far sooner.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Next event of any job, failing the test on timeout.
pub fn next(m: &JobManager) -> JobEvent {
    m.wait_event(TIMEOUT)
        .expect("timed out waiting for a job event")
}

/// Next non-progress event of job `id`, failing on other jobs' questions.
pub fn next_notable(m: &JobManager, id: JobId) -> JobEvent {
    loop {
        let event = next(m);
        match &event {
            JobEvent::Progress { .. } => {}
            e if e.id() == id => return event,
            JobEvent::Finished { .. } => {}
            other => panic!("unexpected event from another job: {other:?}"),
        }
    }
}

/// Waits for job `id` to finish, failing on any question it asks.
pub fn finish(m: &JobManager, id: JobId) -> JobReport {
    match next_notable(m, id) {
        JobEvent::Finished { report, .. } => report,
        other => panic!("expected Finished, got {other:?}"),
    }
}

/// Runs `spec` on a fresh manager and returns the report and every event.
pub fn run(spec: JobSpec, policy: ConflictPolicy) -> (JobReport, Vec<JobEvent>) {
    let mut m = JobManager::new();
    let id = m.submit(spec, policy);
    let mut events = Vec::new();
    loop {
        let event = next(&m);
        events.push(event.clone());
        match event {
            JobEvent::Finished { report, .. } => return (report, events),
            JobEvent::Progress { .. } => {}
            other => panic!("unexpected question in job {id:?}: {other:?}"),
        }
    }
}

/// Runs `spec` with no questions expected and returns the report.
pub fn run_ok(spec: JobSpec, policy: ConflictPolicy) -> JobReport {
    run(spec, policy).0
}

/// Expects an Error event for job `id`, answers it, and returns its path.
pub fn expect_error(m: &JobManager, id: JobId, answer: ErrorAnswer) -> (PathBuf, String) {
    match next_notable(m, id) {
        JobEvent::Error { path, message, .. } => {
            m.answer_error(id, answer);
            (path, message)
        }
        other => panic!("expected Error, got {other:?}"),
    }
}

/// Progress snapshots in event order.
pub fn progresses(events: &[JobEvent]) -> Vec<Progress> {
    events
        .iter()
        .filter_map(|e| match e {
            JobEvent::Progress { progress, .. } => Some(progress.clone()),
            _ => None,
        })
        .collect()
}

pub fn copy(sources: &[&Path], dest: &Path) -> JobSpec {
    JobSpec::Copy {
        sources: sources.iter().map(|p| p.to_path_buf()).collect(),
        dest: dest.to_path_buf(),
    }
}

pub fn mv(sources: &[&Path], dest: &Path) -> JobSpec {
    JobSpec::Move {
        sources: sources.iter().map(|p| p.to_path_buf()).collect(),
        dest: dest.to_path_buf(),
    }
}

pub fn write(path: &Path, contents: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

/// Sets the modification time to `secs` seconds before now.
pub fn age(path: &Path, secs: u64) {
    let t = SystemTime::now() - Duration::from_secs(secs);
    filetime::set_file_mtime(path, filetime::FileTime::from_system_time(t)).unwrap();
}

pub fn mtime(path: &Path) -> SystemTime {
    fs::symlink_metadata(path).unwrap().modified().unwrap()
}

/// Sorted entry names of `dir`.
pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// True if `dir` holds a leftover temporary file.
pub fn has_temp_files(dir: &Path) -> bool {
    names(dir).iter().any(|n| n.starts_with(".farm-part"))
}
