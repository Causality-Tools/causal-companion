//! The host driven by a scripted fake performer, on a minimal executor (no async runtime needed).

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use cc_core::{
    Budget, Ending, Failure, Frame, HandleBook, HandleKind, Material, Meter, ModelReply, Outcome,
    RunInput, StepRecord, Task, TaskKind, replay,
};
use cc_tools::{ToolCall, ToolResult};

use crate::{Cancel, Host, ModelCall, Performer, TokenSink};

fn block_on<F: Future>(f: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

/// Answers each model call with the next scripted reply, streamed word by word.
#[derive(Default)]
struct Scripted {
    replies: Mutex<Vec<Result<String, Failure>>>,
    records: Mutex<Vec<StepRecord>>,
    refuse_records: bool,
    cancel_on_model: Option<Cancel>,
}

impl Scripted {
    fn new(replies: Vec<Result<String, Failure>>) -> Self {
        let mut replies = replies;
        replies.reverse();
        Scripted {
            replies: Mutex::new(replies),
            ..Default::default()
        }
    }
}

impl Performer for Scripted {
    async fn model(&self, _call: ModelCall, tokens: TokenSink<'_>) -> Result<ModelReply, Failure> {
        if let Some(c) = &self.cancel_on_model {
            c.cancel();
        }
        let next = self.replies.lock().map(|mut r| r.pop()).ok().flatten();
        let text = next.unwrap_or_else(|| Ok("{}".into()))?;
        for word in text.split_inclusive(' ') {
            tokens(word);
        }
        Ok(ModelReply {
            text,
            meter: Meter {
                calls: 1,
                tokens: 300,
                millis: 0,
            },
        })
    }

    async fn tool(&self, call: ToolCall, _book: &HandleBook) -> Result<ToolResult, Failure> {
        Err(Failure {
            problem: "tools/unknown-tool".into(),
            message: format!("No tool called {}.", call.name),
            next_step: "Nothing to do.".into(),
        })
    }

    fn record(&self, step: &StepRecord) -> Result<(), Failure> {
        if self.refuse_records {
            return Err(Failure {
                problem: "graph/write-failed".into(),
                message: "The step could not be kept.".into(),
                next_step: "Check the disk has space.".into(),
            });
        }
        if let Ok(mut r) = self.records.lock() {
            r.push(step.clone());
        }
        Ok(())
    }
}

fn input() -> RunInput {
    RunInput {
        task: Task {
            kind: TaskKind::Answer,
            text: "What led to the delay?".into(),
        },
        budget: Budget::default(),
        material: vec![Material {
            kind: HandleKind::Evidence,
            key: "doc-1:10-40".into(),
            text: "The supplier missed the March delivery.".into(),
        }],
    }
}

const GOOD: &str = r#"{"claims": [{"text": "The supplier missed the delivery.", "cites": ["ev_1"]}], "caveats": []}"#;

fn run(
    performer: &Scripted,
    input: RunInput,
    cancel: &Cancel,
) -> (Outcome, Vec<Frame>, cc_core::RunLog) {
    let mut frames = Vec::new();
    let (outcome, log) =
        block_on(Host::new().run_logged(input, performer, |f| frames.push(f), cancel));
    (outcome, frames, log)
}

#[test]
fn a_scripted_answer_streams_its_steps_and_ends_verified() {
    let p = Scripted::new(vec![Ok(GOOD.into())]);
    let (outcome, frames, log) = run(&p, input(), &Cancel::new());
    let Outcome::Delivered { verification, .. } = &outcome else {
        panic!("expected a delivery, got {outcome:?}");
    };
    assert!(verification.verified);
    let tokens: String = frames
        .iter()
        .filter_map(|f| match f {
            Frame::Token { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, GOOD);
    assert!(
        frames
            .iter()
            .any(|f| matches!(f, Frame::Verified { verified: true, .. }))
    );
    assert!(matches!(
        frames.last(),
        Some(Frame::Ended { ending: Ending::Delivered, words }) if words == "Done. Every claim is backed by what was read."
    ));
    assert_eq!(p.records.lock().map(|r| r.len()).unwrap_or(0), 2);
    let json = serde_json::to_string(&log).expect("the log serialises");
    let back: cc_core::RunLog = serde_json::from_str(&json).expect("the log reads back");
    assert_eq!(replay(&back), Ok(outcome));
}

#[test]
fn a_cancelled_run_stops_between_effects_and_says_so() {
    let cancel = Cancel::new();
    let mut p = Scripted::new(vec![Ok(GOOD.into())]);
    p.cancel_on_model = Some(cancel.clone());
    let (outcome, frames, log) = run(&p, input(), &cancel);
    assert!(matches!(outcome, Outcome::Stopped { effects_done: 3 }));
    assert!(matches!(
        frames.last(),
        Some(Frame::Ended { ending: Ending::Stopped, words }) if words == "Stopped, with what was done so far kept."
    ));
    assert_eq!(replay(&log), Ok(outcome));
}

#[test]
fn a_run_cancelled_before_it_starts_does_nothing() {
    let cancel = Cancel::new();
    cancel.cancel();
    let p = Scripted::new(vec![]);
    let (outcome, frames, _) = run(&p, input(), &cancel);
    assert_eq!(outcome, Outcome::Stopped { effects_done: 0 });
    assert_eq!(frames.len(), 1);
}

#[test]
fn a_run_with_no_time_left_ends_over_budget() {
    let mut i = input();
    i.budget.millis = 0;
    let p = Scripted::new(vec![Ok(GOOD.into())]);
    let (outcome, _, _) = run(&p, i, &Cancel::new());
    assert!(matches!(
        outcome,
        Outcome::OverBudget {
            ceiling: cc_core::Ceiling::Minutes,
            ..
        }
    ));
    assert_eq!(
        outcome.words(),
        "Stopped: the run used all its time. Go on with a bigger budget to finish."
    );
}

#[test]
fn a_step_that_cannot_be_kept_fails_the_run_in_its_words() {
    let mut p = Scripted::new(vec![Ok(GOOD.into())]);
    p.refuse_records = true;
    let (outcome, _, _) = run(&p, input(), &Cancel::new());
    assert_eq!(
        outcome.words(),
        "The step could not be kept. Check the disk has space."
    );
}

#[test]
fn a_failed_model_call_reaches_the_outcome() {
    let p = Scripted::new(vec![Err(Failure {
        problem: "models/host-lost".into(),
        message: "The model host stopped answering.".into(),
        next_step: "Check it is switched on.".into(),
    })]);
    let (outcome, _, _) = run(&p, input(), &Cancel::new());
    assert!(
        matches!(outcome, Outcome::Failed { ref failure } if failure.problem == "models/host-lost")
    );
}

#[test]
fn the_hosts_future_is_send_for_the_apps_runtime() {
    fn assert_send<T: Send>(_: &T) {}
    let p = Scripted::new(vec![]);
    let cancel = Cancel::new();
    let host = Host::new();
    let fut = host.run(input(), &p, |_f| {}, &cancel);
    assert_send(&fut);
}
