//! OPS-002 trash job through the environment-selected home trash. This is
//! the only test in its binary because it sets process-global variables.

#![cfg(all(unix, not(target_os = "macos")))]

#[path = "it/jobs_common/mod.rs"]
mod jobs_common;

use farm_core::jobs::{ConflictPolicy, JobSpec};
use jobs_common::*;

#[test]
fn trash_job_uses_xdg_data_home() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    // SAFETY: no other thread of this test binary reads the environment.
    unsafe { std::env::set_var("XDG_DATA_HOME", &data) };
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    write(&a, b"a");
    write(&b.join("inner"), b"b");

    let report = run_ok(
        JobSpec::Trash {
            paths: vec![a.clone(), b.clone()],
        },
        ConflictPolicy::Ask,
    );

    assert_eq!(report.files_done, 2);
    assert!(!a.exists() && !b.exists());
    assert_eq!(names(&data.join("Trash/files")), ["a", "b"]);
    assert_eq!(
        names(&data.join("Trash/info")),
        ["a.trashinfo", "b.trashinfo"]
    );
}
