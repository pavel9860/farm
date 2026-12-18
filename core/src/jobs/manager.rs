//! The UI-facing handle: submits jobs, routes answers, and tracks the
//! latest progress of every unfinished job.

use super::worker::{self, Reply};
use super::{
    ConflictPolicy, ConflictResolution, ErrorAnswer, JobEvent, JobId, JobReport, JobSpec, Progress,
    describe,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

/// Job start states, claimed with compare-and-swap so that a queued job
/// is either started by the lane or finished by `cancel`, never both.
const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const CANCELLED_WHILE_QUEUED: u8 = 2;

/// Owns the event channel and every job submitted through it.
///
/// Dropping the manager cancels all unfinished jobs.
pub struct JobManager {
    events_tx: Sender<JobEvent>,
    events_rx: Receiver<JobEvent>,
    next_id: u64,
    serial: bool,
    lane: Option<Sender<Launch>>,
    jobs: RefCell<BTreeMap<JobId, Tracked>>,
}

/// Manager-side view of an unfinished job.
struct Tracked {
    label: String,
    progress: Progress,
    submitted: Instant,
    cancel: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    replies: Sender<Reply>,
}

/// Everything a worker needs to run one job.
struct Launch {
    id: JobId,
    spec: JobSpec,
    policy: ConflictPolicy,
    events: Sender<JobEvent>,
    replies: Receiver<Reply>,
    cancel: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
}

impl Launch {
    fn run(self) {
        let claimed =
            self.state
                .compare_exchange(QUEUED, STARTED, Ordering::AcqRel, Ordering::Acquire);
        if claimed.is_ok() {
            worker::run_job(
                self.id,
                self.spec,
                self.policy,
                self.events,
                self.replies,
                self.cancel,
            );
        }
    }
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl JobManager {
    /// A manager with no jobs, in serial mode.
    pub fn new() -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        JobManager {
            events_tx,
            events_rx,
            next_id: 1,
            serial: true,
            lane: None,
            jobs: RefCell::new(BTreeMap::new()),
        }
    }

    /// When `serial` (the default), copy and move jobs submitted from now
    /// on wait for earlier copy and move jobs and run one at a time;
    /// delete and trash jobs always start immediately. Jobs already
    /// submitted keep their mode.
    pub fn set_serial(&mut self, serial: bool) {
        self.serial = serial;
    }

    /// Starts (or, in serial mode, queues) a job and returns its id.
    /// `policy` is the initial conflict policy for copy and move jobs.
    pub fn submit(&mut self, spec: JobSpec, policy: ConflictPolicy) -> JobId {
        let id = JobId(self.next_id);
        self.next_id += 1;
        let (replies_tx, replies_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(QUEUED));
        self.jobs.get_mut().insert(
            id,
            Tracked {
                label: describe(&spec),
                progress: Progress::default(),
                submitted: Instant::now(),
                cancel: Arc::clone(&cancel),
                state: Arc::clone(&state),
                replies: replies_tx,
            },
        );
        let queue = self.serial
            && matches!(
                spec,
                JobSpec::Copy { .. }
                    | JobSpec::Move { .. }
                    | JobSpec::Extract { .. }
                    | JobSpec::Pack { .. }
                    | JobSpec::Upload { .. }
            );
        let launch = Launch {
            id,
            spec,
            policy,
            events: self.events_tx.clone(),
            replies: replies_rx,
            cancel,
            state,
        };
        if queue {
            if let Err(mpsc::SendError(launch)) = self.lane().send(launch) {
                self.lane = None;
                self.spawn(launch);
            }
        } else {
            self.spawn(launch);
        }
        id
    }

    /// The serial lane: one thread running queued launches in order.
    fn lane(&mut self) -> &Sender<Launch> {
        self.lane.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Launch>();
            // If the thread cannot start, `rx` is dropped and `submit`
            // falls back to a thread per job.
            let _ = thread::Builder::new()
                .name("farm-jobs-serial".into())
                .spawn(move || rx.into_iter().for_each(Launch::run));
            tx
        })
    }

    fn spawn(&self, launch: Launch) {
        let id = launch.id;
        let started = thread::Builder::new()
            .name(format!("farm-job-{}", id.0))
            .spawn(move || launch.run());
        if let Err(err) = started {
            let report = JobReport {
                errors: vec![(PathBuf::new(), format!("cannot start job thread: {err}"))],
                ..JobReport::default()
            };
            let _ = self.events_tx.send(JobEvent::Finished { id, report });
        }
    }

    /// Requests cancellation. A queued job finishes at once; a running job
    /// stops within one chunk, also when it is waiting for an answer.
    /// Unknown or finished ids are ignored.
    pub fn cancel(&self, id: JobId) {
        let jobs = self.jobs.borrow();
        let Some(job) = jobs.get(&id) else {
            return;
        };
        job.cancel.store(true, Ordering::Relaxed);
        let dequeued = job
            .state
            .compare_exchange(
                QUEUED,
                CANCELLED_WHILE_QUEUED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();
        if dequeued {
            let report = JobReport {
                cancelled: true,
                elapsed: job.submitted.elapsed(),
                ..JobReport::default()
            };
            let _ = self.events_tx.send(JobEvent::Finished { id, report });
        } else {
            let _ = job.replies.send(Reply::Cancel);
        }
    }

    /// Answers the pending [`JobEvent::Conflict`] of job `id`.
    pub fn answer_conflict(&self, id: JobId, r: ConflictResolution) {
        self.reply(id, Reply::Conflict(r));
    }

    /// Answers the pending [`JobEvent::Error`] of job `id`.
    pub fn answer_error(&self, id: JobId, a: ErrorAnswer) {
        self.reply(id, Reply::Error(a));
    }

    fn reply(&self, id: JobId, reply: Reply) {
        if let Some(job) = self.jobs.borrow().get(&id) {
            let _ = job.replies.send(reply);
        }
    }

    /// Returns every event that has arrived, without blocking.
    pub fn try_events(&self) -> Vec<JobEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events_rx.try_recv() {
            self.track(&event);
            events.push(event);
        }
        events
    }

    /// Waits up to `timeout` for the next event.
    pub fn wait_event(&self, timeout: Duration) -> Option<JobEvent> {
        let event = self.events_rx.recv_timeout(timeout).ok()?;
        self.track(&event);
        Some(event)
    }

    /// Unfinished jobs in submission order, with a short label and the
    /// latest progress among the events drained so far.
    pub fn active(&self) -> Vec<(JobId, String, Progress)> {
        self.jobs
            .borrow()
            .iter()
            .map(|(id, job)| (*id, job.label.clone(), job.progress.clone()))
            .collect()
    }

    fn track(&self, event: &JobEvent) {
        let mut jobs = self.jobs.borrow_mut();
        match event {
            JobEvent::Progress { id, progress } => {
                if let Some(job) = jobs.get_mut(id) {
                    job.progress = progress.clone();
                }
            }
            JobEvent::Finished { id, .. } => {
                jobs.remove(id);
            }
            JobEvent::Conflict { .. } | JobEvent::Error { .. } => {}
        }
    }
}

impl Drop for JobManager {
    fn drop(&mut self) {
        for job in self.jobs.get_mut().values() {
            job.cancel.store(true, Ordering::Relaxed);
            let _ = job.state.compare_exchange(
                QUEUED,
                CANCELLED_WHILE_QUEUED,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            let _ = job.replies.send(Reply::Cancel);
        }
    }
}
