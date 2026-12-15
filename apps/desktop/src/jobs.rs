//! Long jobs: each streams its frames over a channel and stops within a second of being cancelled
//! (Architecture.md, The IPC surface). Tauri-free, so it can move to the shared wiring crate in Phase 2.

use cc_catalogue::{Catalogued, Entry};
use cc_ipc::JobFrame;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// The longest one step may run without looking at its cancel flag: a cancel lands within this.
pub const STEP_LIMIT: Duration = Duration::from_millis(100);

/// The jobs running now, each with its cancel flag.
#[derive(Debug, Default)]
pub struct Jobs {
    next: AtomicU32,
    running: Mutex<HashMap<u32, Arc<AtomicBool>>>,
    /// The projects a map the app started on its own is running or waiting its turn for (S047).
    own_maps: Mutex<HashSet<String>>,
}

impl Jobs {
    /// Registers a new job: its id and the flag that cancels it.
    pub fn start(&self) -> (u32, Arc<AtomicBool>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let flag = Arc::new(AtomicBool::new(false));
        self.running().insert(id, flag.clone());
        (id, flag)
    }

    /// Asks a job to stop. False if no such job is running (it may have ended already).
    pub fn cancel(&self, job: u32) -> bool {
        match self.running().get(&job) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// Forgets a job once it has ended.
    pub fn end(&self, job: u32) {
        self.running().remove(&job);
    }

    /// Notes that a map the app starts on its own is under way for `project`. False when one already
    /// is: opening a project again while its own map runs starts no second one behind it (S047).
    pub fn begin_own_map(&self, project: &str) -> bool {
        self.own_maps
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(project.to_string())
    }

    /// Forgets a project's own map once it has ended.
    pub fn end_own_map(&self, project: &str) {
        self.own_maps
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(project);
    }

    fn running(&self) -> MutexGuard<'_, HashMap<u32, Arc<AtomicBool>>> {
        // A panic while holding the lock leaves the map usable; carry on with it.
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Why a job failed. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// The window stopped listening, so no one could see the job's progress.
    WindowGone,
}

impl Catalogued for JobError {
    fn entry(&self) -> Entry {
        match self {
            JobError::WindowGone => Entry::new(
                "job/window-gone",
                "The job stopped because the window stopped listening to it.",
                "Start the job again.",
            ),
        }
    }
}

/// Runs a job of `total` steps: `step(n)` does step `n` (1-based) and must return within [`STEP_LIMIT`].
/// Every frame goes to `send`, which returns false once the window has gone. Returns the last frame.
pub fn run(
    job: u32,
    words: &str,
    total: u32,
    cancel: &AtomicBool,
    mut send: impl FnMut(JobFrame) -> bool,
    mut step: impl FnMut(u32) -> Result<(), Entry>,
) -> JobFrame {
    let started = JobFrame::Started {
        job,
        words: words.to_string(),
        total,
    };
    if !send(started) {
        return failed(JobError::WindowGone.entry());
    }
    for n in 1..=total {
        if cancel.load(Ordering::Relaxed) {
            return finish(
                &mut send,
                JobFrame::Stopped {
                    done: n - 1,
                    total,
                    words: None,
                },
            );
        }
        if let Err(entry) = step(n) {
            return finish(&mut send, failed(entry));
        }
        if !send(JobFrame::Progress { done: n, total }) {
            return failed(JobError::WindowGone.entry());
        }
    }
    finish(
        &mut send,
        JobFrame::Finished {
            words: format!("Done: {words}, {total} steps."),
            notes: Vec::new(),
            short: None,
            needs_models: false,
        },
    )
}

fn failed(entry: Entry) -> JobFrame {
    JobFrame::Failed {
        failure: entry.into(),
    }
}

fn finish(send: &mut impl FnMut(JobFrame) -> bool, last: JobFrame) -> JobFrame {
    // If the window has gone there is no one left to tell; the frame is still returned to the caller.
    send(last.clone());
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    fn pause(_: u32) -> Result<(), Entry> {
        std::thread::sleep(STEP_LIMIT);
        Ok(())
    }

    #[test]
    fn a_job_streams_its_progress_then_finishes() {
        let mut frames = Vec::new();
        let last = run(
            1,
            "counting",
            3,
            &AtomicBool::new(false),
            |f| {
                frames.push(f);
                true
            },
            |_| Ok(()),
        );
        assert_eq!(
            frames[0],
            JobFrame::Started {
                job: 1,
                words: "counting".into(),
                total: 3
            }
        );
        assert_eq!(frames[3], JobFrame::Progress { done: 3, total: 3 });
        assert_eq!(
            last,
            JobFrame::Finished {
                words: "Done: counting, 3 steps.".into(),
                notes: Vec::new(),
                short: None,
                needs_models: false,
            }
        );
        assert_eq!(frames.len(), 5);
    }

    #[test]
    fn cancelling_stops_the_job_within_one_second() {
        let jobs = Arc::new(Jobs::default());
        let (id, flag) = jobs.start();
        let (tx, rx) = mpsc::channel();
        let runner = {
            let jobs = jobs.clone();
            std::thread::spawn(move || {
                let last = run(id, "counting", 600, &flag, |f| tx.send(f).is_ok(), pause);
                jobs.end(id);
                last
            })
        };
        // Wait until it is under way, then cancel.
        while !matches!(rx.recv(), Ok(JobFrame::Progress { done: 2, .. })) {}
        let asked = Instant::now();
        assert!(jobs.cancel(id));
        let last = runner.join().expect("the job ends");
        let took = asked.elapsed();
        assert!(took < Duration::from_secs(1), "stopped in {took:?}");
        assert!(
            matches!(last, JobFrame::Stopped { done, total: 600, .. } if (2..600).contains(&done)),
            "{last:?}"
        );
        assert!(
            rx.try_iter().any(|f| matches!(f, JobFrame::Stopped { .. })),
            "the window is told it stopped"
        );
        assert!(!jobs.cancel(id), "an ended job is forgotten");
    }

    #[test]
    fn a_projects_own_map_is_started_once_until_it_ends() {
        let jobs = Jobs::default();
        assert!(jobs.begin_own_map("p1"));
        assert!(!jobs.begin_own_map("p1"), "one is already under way");
        assert!(jobs.begin_own_map("p2"), "another project's is its own");
        jobs.end_own_map("p1");
        assert!(jobs.begin_own_map("p1"), "ended, so the next opening maps");
    }

    #[test]
    fn a_failing_step_ends_the_job_with_its_catalogue_entry() {
        let mut frames = Vec::new();
        let last = run(
            1,
            "reading",
            5,
            &AtomicBool::new(false),
            |f| {
                frames.push(f);
                true
            },
            |n| {
                if n == 3 {
                    Err(Entry::new(
                        "test/unreadable",
                        "The third file could not be read.",
                        "Check it is there.",
                    ))
                } else {
                    Ok(())
                }
            },
        );
        match &last {
            JobFrame::Failed { failure } => {
                assert_eq!(failure.message, "The third file could not be read.");
                assert_eq!(failure.next_step, "Check it is there.");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(frames.last(), Some(&last));
        assert!(!frames.contains(&JobFrame::Progress { done: 3, total: 5 }));
    }

    #[test]
    fn a_window_that_stops_listening_ends_the_job() {
        let last = run(
            1,
            "counting",
            5,
            &AtomicBool::new(false),
            |_| false,
            |_| Ok(()),
        );
        match last {
            JobFrame::Failed { failure } => {
                assert_eq!(failure.problem, "job/window-gone");
                assert_eq!(
                    failure.message,
                    "The job stopped because the window stopped listening to it."
                );
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}
