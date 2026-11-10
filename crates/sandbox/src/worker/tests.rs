//! The client against stand-in workers: `cat` answers every line with itself, and small shell scripts
//! answer, exit when done or crash at once.

use super::*;

fn launch(program: &str, args: &[&str]) -> Launch {
    Launch {
        program: PathBuf::from(program),
        args: args.iter().map(OsString::from).collect(),
    }
}

/// A worker that answers one request with itself and then ends with `code`.
fn answers_once_then_exits(code: u8) -> ModelWorker {
    let script = format!("read line; echo \"$line\"; exit {code}");
    ModelWorker::new(launch("/bin/sh", &["-c", &script]))
}

#[test]
fn answers_come_back_in_the_order_asked() {
    let worker = ModelWorker::new(launch("/bin/cat", &[]));
    for line in [r#"{"op":"a"}"#, r#"{"op":"b"}"#, r#"{"op":"c"}"#] {
        assert_eq!(worker.request(line).as_deref(), Ok(line));
    }
    assert_eq!(worker.starts(), 1);
    assert!(!worker.is_off());
}

#[test]
fn a_crash_fails_the_request_and_a_second_within_a_minute_turns_the_worker_off() {
    // A child that exits at once with a fault.
    let worker = ModelWorker::new(launch("/usr/bin/false", &[]));
    let first = worker.request("{}").expect_err("crashed");
    assert_eq!(first, WorkerError::Crashed("it ended with code 1".into()));
    assert_eq!(first.entry().problem, "sandbox/model-worker-crashed");
    assert_eq!(worker.starts(), 1);
    // Started once more, for the next request; it crashes again within the minute.
    let second = worker.request("{}").expect_err("off");
    assert_eq!(second, WorkerError::Off);
    assert_eq!(worker.starts(), 2);
    assert!(worker.is_off());
    assert_eq!(
        second.entry().message,
        "In-app models are off for this session: their worker stopped twice within a minute."
    );
    // Off for the session: never started again.
    assert_eq!(worker.request("{}"), Err(WorkerError::Off));
    assert_eq!(worker.starts(), 2);
}

#[test]
fn crashes_further_apart_than_the_window_each_fail_only_their_request() {
    let worker = ModelWorker::new(launch("/usr/bin/false", &[])).crashes_within(Duration::ZERO);
    for _ in 0..3 {
        assert!(matches!(worker.request("{}"), Err(WorkerError::Crashed(_))));
    }
    assert_eq!(worker.starts(), 3);
    assert!(!worker.is_off());
}

#[test]
fn a_restarted_worker_answers_and_a_second_crash_turns_it_off() {
    let worker = answers_once_then_exits(3);
    assert_eq!(worker.request("one").as_deref(), Ok("one"));
    // It ended with a fault after answering: the next request fails, and the worker starts again.
    assert_eq!(
        worker.request("two"),
        Err(WorkerError::Crashed("it ended with code 3".into()))
    );
    assert_eq!(worker.request("three").as_deref(), Ok("three"));
    assert_eq!(worker.starts(), 2);
    assert_eq!(worker.request("four"), Err(WorkerError::Off));
}

#[test]
fn a_worker_that_left_when_idle_is_started_again_and_asked_again() {
    // It exits cleanly after each answer, as the worker does after five idle minutes.
    let worker = answers_once_then_exits(0);
    for line in ["one", "two", "three"] {
        assert_eq!(worker.request(line).as_deref(), Ok(line));
    }
    assert_eq!(worker.starts(), 3);
    assert!(!worker.is_off());
}

#[test]
fn a_worker_that_exits_cleanly_without_ever_answering_counts_as_a_crash() {
    let worker = ModelWorker::new(launch("/usr/bin/true", &[]));
    assert_eq!(
        worker.request("{}"),
        Err(WorkerError::Crashed("it ended with code 0".into()))
    );
    assert_eq!(worker.starts(), 2);
}

#[test]
fn a_program_that_cannot_start_is_said() {
    let worker = ModelWorker::new(launch("/no/such/program", &[]));
    let e = worker.request("{}").expect_err("not started");
    assert!(matches!(e, WorkerError::NotStarted(_)), "{e:?}");
    assert_eq!(e.entry().problem, "sandbox/model-worker-not-started");
    assert!(!worker.is_off());
}
