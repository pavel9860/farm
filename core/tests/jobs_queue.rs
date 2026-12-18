//! OPS-002 job scheduling: serial copy/move lane, immediate deletes,
//! cancellation while queued or waiting for an answer.

mod jobs_common;

use farm_core::jobs::{
    ConflictAnswer, ConflictPolicy, ConflictResolution, JobEvent, JobId, JobManager, JobSpec, Phase,
};
use jobs_common::*;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// How long to watch for events that must not happen.
const QUIET: Duration = Duration::from_millis(300);

/// A copy job that blocks on a conflict until answered.
struct Blocked {
    _tmp: tempfile::TempDir,
    dest: std::path::PathBuf,
}

fn blocking_copy(m: &mut JobManager) -> (JobId, Blocked) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a");
    write(&src, b"new");
    let dest = tmp.path().join("dest");
    write(&dest.join("a"), b"old");
    let id = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);
    assert!(matches!(next_notable(m, id), JobEvent::Conflict { .. }));
    (id, Blocked { _tmp: tmp, dest })
}

fn overwrite() -> ConflictResolution {
    ConflictResolution {
        answer: ConflictAnswer::Overwrite,
        apply_to_all: false,
    }
}

/// Events that arrive within `QUIET`.
fn quiet_events(m: &JobManager) -> Vec<JobEvent> {
    let mut events = Vec::new();
    while let Some(event) = m.wait_event(QUIET) {
        events.push(event);
    }
    events
}

#[test]
fn serial_copies_wait_for_the_previous_one() {
    let mut m = JobManager::new();
    let (first, _blocked) = blocking_copy(&mut m);
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("b");
    write(&src, b"b");
    let dest = tmp.path().join("out");
    let second = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);

    assert!(quiet_events(&m).is_empty(), "the queued job started");
    assert!(!dest.exists());
    let active = m.active();
    assert_eq!(active.len(), 2);
    assert_eq!(active[1].0, second);
    assert_eq!(active[1].2.phase, Phase::Scanning);
    assert_eq!(active[1].2.files_total, 0);

    m.answer_conflict(first, overwrite());
    let mut finished = Vec::new();
    while finished.len() < 2 {
        if let JobEvent::Finished { id, report } = next(&m) {
            assert!(!report.cancelled);
            finished.push(id);
        }
    }
    assert_eq!(finished, [first, second]);
    assert_eq!(fs::read(&dest).unwrap(), b"b");
}

#[test]
fn deletes_run_while_a_copy_is_blocked() {
    let mut m = JobManager::new();
    let (first, _blocked) = blocking_copy(&mut m);
    let tmp = tempfile::tempdir().unwrap();
    let doomed = tmp.path().join("doomed");
    write(&doomed, b"x");

    let del = m.submit(
        JobSpec::Delete {
            paths: vec![doomed.clone()],
        },
        ConflictPolicy::Ask,
    );
    let report = finish(&m, del);

    assert_eq!(report.files_done, 1);
    assert!(!doomed.exists());
    m.cancel(first);
    assert!(finish(&m, first).cancelled);
}

#[test]
fn queued_job_can_be_cancelled() {
    let mut m = JobManager::new();
    let (first, blocked) = blocking_copy(&mut m);
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("b");
    write(&src, b"b");
    let dest = tmp.path().join("out");
    let second = m.submit(copy(&[&src], &dest), ConflictPolicy::Ask);

    m.cancel(second);
    let report = finish(&m, second);
    assert!(report.cancelled);
    assert_eq!(report.files_done, 0);
    assert_eq!(m.active().len(), 1);

    m.answer_conflict(first, overwrite());
    assert!(!finish(&m, first).cancelled);
    assert!(quiet_events(&m).is_empty(), "the cancelled job ran");
    assert!(!dest.exists());
    assert_eq!(fs::read(blocked.dest.join("a")).unwrap(), b"new");
}

#[test]
fn parallel_mode_starts_copies_immediately() {
    let mut m = JobManager::new();
    m.set_serial(false);
    let (first, _blocked) = blocking_copy(&mut m);
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("b");
    write(&src, b"b");
    let second = m.submit(copy(&[&src], &tmp.path().join("out")), ConflictPolicy::Ask);

    assert!(!finish(&m, second).cancelled);
    m.cancel(first);
    assert!(finish(&m, first).cancelled);
}

#[test]
fn cancel_unblocks_a_job_waiting_on_a_conflict() {
    let mut m = JobManager::new();
    let (first, blocked) = blocking_copy(&mut m);

    m.cancel(first);
    let report = finish(&m, first);

    assert!(report.cancelled);
    assert_eq!(fs::read(blocked.dest.join("a")).unwrap(), b"old");
    assert!(!has_temp_files(&blocked.dest));
}

#[test]
fn answers_for_unknown_jobs_are_ignored() {
    let m = JobManager::new();
    m.cancel(JobId(42));
    m.answer_conflict(JobId(42), overwrite());
    m.answer_error(JobId(42), farm_core::jobs::ErrorAnswer::Skip);
    assert!(m.try_events().is_empty());
    assert!(m.active().is_empty());
}

#[test]
fn try_events_drains_without_blocking() {
    let mut m = JobManager::new();
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a");
    write(&src, b"a");
    let id = m.submit(
        copy(&[&src], Path::new(&tmp.path().join("b"))),
        ConflictPolicy::Ask,
    );
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, JobEvent::Finished { .. })) {
        seen.extend(m.try_events());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(seen.iter().all(|e| e.id() == id));
    assert!(m.active().is_empty());
}
