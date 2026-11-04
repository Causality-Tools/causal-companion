//! Performs the core's effects: model and tool calls, records and stream frames, under budgets and
//! cancellation, across the host pool.
//!
//! [`Host::run`] drives a [`cc_core::Run`]: it asks the core for effects, performs each through a
//! [`Performer`], streams [`Frame`]s, meters every effect, and feeds the results back until the core
//! gives its outcome. A turn's model and tool effects are independent, so they run side by side, at
//! most [`Host::in_flight`] at once. Cancelling stops the run between effects, and also wakes and
//! abandons a model or tool call still in flight.
//!
//! `Performer` is a generic trait whose methods return `impl Future + Send`: implementers write plain
//! `async fn`, and the host's own future stays `Send` for the app's runtime. It is not
//! dyn-compatible; a root that must choose a performer at run time wraps the choice in an enum. The
//! host needs no async runtime of its own.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Agent-Loop.md ("The
//! core and the host", "Streaming").

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Instant;

use cc_core::{
    Ceiling, Effect, EffectId, EffectResult, Failure, Frame, HandleBook, Meter, ModelReply, Next,
    Outcome, Role, Run, RunInput, RunLog, StepRecord, Turn,
};
use cc_tools::{ToolCall, ToolResult};
use serde_json::Value;

/// Cancels a run. Clones share one switch; cancelling wakes any call the run is waiting on.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<CancelInner>);

#[derive(Debug, Default)]
struct CancelInner {
    flag: AtomicBool,
    waiting: Mutex<Vec<Waker>>,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        let wakers = match self.0.waiting.lock() {
            Ok(mut w) => std::mem::take(&mut *w),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        for w in wakers {
            w.wake();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::SeqCst)
    }

    fn wake_on_cancel(&self, waker: &Waker) {
        if let Ok(mut w) = self.0.waiting.lock()
            && !w.iter().any(|x| x.will_wake(waker))
        {
            w.push(waker.clone());
        }
    }
}

/// Runs `fut` until it is done or the run is cancelled, whichever comes first.
struct UntilCancelled<'c, F> {
    fut: F,
    cancel: &'c Cancel,
}

impl<F: Future + Unpin> Future for UntilCancelled<'_, F> {
    type Output = Option<F::Output>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.cancel.is_cancelled() {
            return Poll::Ready(None);
        }
        this.cancel.wake_on_cancel(cx.waker());
        if this.cancel.is_cancelled() {
            return Poll::Ready(None);
        }
        Pin::new(&mut this.fut).poll(cx).map(Some)
    }
}

type Pending<'a> = Pin<Box<dyn Future<Output = EffectResult> + Send + 'a>>;

/// Runs effects side by side, at most `cap` at once, and gives their results in the order asked.
struct SideBySide<'a> {
    futures: Vec<Option<Pending<'a>>>,
    results: Vec<Option<EffectResult>>,
    started: usize,
    active: Vec<usize>,
    cap: usize,
}

impl<'a> SideBySide<'a> {
    fn new(futures: Vec<Pending<'a>>, cap: usize) -> Self {
        SideBySide {
            results: futures.iter().map(|_| None).collect(),
            futures: futures.into_iter().map(Some).collect(),
            started: 0,
            active: Vec::new(),
            cap: cap.max(1),
        }
    }

    fn start_more(&mut self) {
        while self.active.len() < self.cap && self.started < self.futures.len() {
            self.active.push(self.started);
            self.started += 1;
        }
    }
}

impl Future for SideBySide<'_> {
    type Output = Vec<EffectResult>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        this.start_more();
        let mut i = 0;
        while i < this.active.len() {
            let idx = this.active[i];
            let ready = match this.futures.get_mut(idx).and_then(Option::as_mut) {
                Some(f) => match f.as_mut().poll(cx) {
                    Poll::Ready(r) => {
                        this.results[idx] = Some(r);
                        true
                    }
                    Poll::Pending => false,
                },
                None => true,
            };
            if ready {
                this.futures[idx] = None;
                this.active.remove(i);
                this.start_more();
            } else {
                i += 1;
            }
        }
        if this.active.is_empty() && this.started >= this.futures.len() {
            Poll::Ready(
                std::mem::take(&mut this.results)
                    .into_iter()
                    .flatten()
                    .collect(),
            )
        } else {
            Poll::Pending
        }
    }
}

/// One model call, as the core asked it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCall {
    pub id: EffectId,
    pub role: Role,
    pub system: String,
    pub prompt: String,
    pub schema: Option<Value>,
}

/// Where a model's tokens go as they stream.
pub type TokenSink<'a> = &'a mut (dyn FnMut(&str) + Send);

/// Performs effects for the host. A failure comes back in its catalogue words and is fed to the core.
pub trait Performer {
    /// Calls a model for this role, streaming its tokens into `tokens`, and returns the whole reply.
    fn model(
        &self,
        call: ModelCall,
        tokens: TokenSink<'_>,
    ) -> impl Future<Output = Result<ModelReply, Failure>> + Send;

    /// Runs a tool from the run's closed set. `book` maps the handles in its arguments back to keys.
    /// Approvals are checked here, before the tool runs.
    fn tool(
        &self,
        call: ToolCall,
        book: &HandleBook,
    ) -> impl Future<Output = Result<ToolResult, Failure>> + Send;

    /// Keeps a work-graph step. A failure to keep it ends the run: nothing is lost silently.
    fn record(&self, step: &StepRecord) -> Result<(), Failure>;
}

/// Drives runs. Holds no state between runs.
#[derive(Debug, Clone, Copy)]
pub struct Host {
    /// The most model and tool calls one run has in flight at once.
    pub in_flight: usize,
}

impl Default for Host {
    /// Four calls in flight (an assumption, to be measured against the host pool).
    fn default() -> Self {
        Host { in_flight: 4 }
    }
}

impl Host {
    pub fn new() -> Self {
        Self::default()
    }

    /// A host with at most `in_flight` calls in flight at once (at least one).
    pub fn with_in_flight(in_flight: usize) -> Self {
        Host {
            in_flight: in_flight.max(1),
        }
    }

    /// Runs a task to its outcome, streaming frames. Ends `stopped` once `cancel` is set, between
    /// effects or during a call, and `over budget` once the run's wall time passes its ceiling.
    pub async fn run<P, F>(
        &self,
        input: RunInput,
        performer: &P,
        frames: F,
        cancel: &Cancel,
    ) -> Outcome
    where
        P: Performer + Sync,
        F: FnMut(Frame) + Send,
    {
        self.run_logged(input, performer, frames, cancel).await.0
    }

    /// As [`Host::run`], also returning the run's log, which replays to the same outcome.
    pub async fn run_logged<P, F>(
        &self,
        input: RunInput,
        performer: &P,
        mut frames: F,
        cancel: &Cancel,
    ) -> (Outcome, RunLog)
    where
        P: Performer + Sync,
        F: FnMut(Frame) + Send,
    {
        let started = Instant::now();
        let ceiling = input.budget.millis;
        let mut log = RunLog::new(input.clone());
        let mut run = Run::start(input);
        let mut done: u32 = 0;
        let outcome = 'run: loop {
            if cancel.is_cancelled() {
                break Outcome::Stopped { effects_done: done };
            }
            let effects = match run.next() {
                Next::Done(outcome) => break outcome,
                Next::Effects(effects) => effects,
            };
            let elapsed = millis_since(started);
            if elapsed >= ceiling {
                let mut spent = run.spent();
                spent.millis = spent.millis.max(elapsed);
                break 'run Outcome::OverBudget {
                    ceiling: Ceiling::Minutes,
                    spent,
                };
            }
            // Frames and records in the order asked; calls gathered to run side by side.
            let mut calls: Vec<&Effect> = Vec::new();
            for effect in &effects {
                match effect {
                    Effect::Emit(frame) => frames(frame.clone()),
                    Effect::Record(step) => {
                        if let Err(failure) = performer.record(step) {
                            break 'run Outcome::Failed { failure };
                        }
                    }
                    Effect::Tool { id, name, args, .. } => {
                        frames(Frame::ToolCalled {
                            effect: *id,
                            name: name.clone(),
                            summary: summary(args),
                        });
                        calls.push(effect);
                    }
                    Effect::Model { .. } | Effect::Ask { .. } => calls.push(effect),
                }
                if !matches!(
                    effect,
                    Effect::Tool { .. } | Effect::Model { .. } | Effect::Ask { .. }
                ) {
                    done += 1;
                }
            }
            let results = if calls.is_empty() {
                Vec::new()
            } else {
                let n = u32::try_from(calls.len()).unwrap_or(u32::MAX);
                let sink = Mutex::new(&mut frames);
                let book = run.book();
                let pending: Vec<Pending<'_>> = calls
                    .into_iter()
                    .filter_map(|e| perform(e, performer, book, &sink))
                    .collect();
                let together = SideBySide::new(pending, self.in_flight);
                match (UntilCancelled {
                    fut: together,
                    cancel,
                })
                .await
                {
                    Some(results) => {
                        done += n;
                        results
                    }
                    None => break 'run Outcome::Stopped { effects_done: done },
                }
            };
            run.feed(results.clone());
            log.turns.push(Turn { effects, results });
        };
        frames(Frame::Ended {
            ending: outcome.ending(),
            words: outcome.words(),
        });
        log.outcome = Some(outcome.clone());
        (outcome, log)
    }
}

/// The future that performs one model or tool effect and meters it.
fn perform<'a, P, F>(
    effect: &'a Effect,
    performer: &'a P,
    book: &'a HandleBook,
    frames: &'a Mutex<&mut F>,
) -> Option<Pending<'a>>
where
    P: Performer + Sync,
    F: FnMut(Frame) + Send,
{
    match effect {
        Effect::Model {
            id,
            role,
            system,
            prompt,
            schema,
        } => {
            let call = ModelCall {
                id: *id,
                role: *role,
                system: system.clone(),
                prompt: prompt.clone(),
                schema: schema.clone(),
            };
            let id = *id;
            Some(Box::pin(async move {
                let t0 = Instant::now();
                let mut sink = |t: &str| {
                    if let Ok(mut f) = frames.lock() {
                        (*f)(Frame::Token {
                            effect: id,
                            text: t.to_string(),
                        });
                    }
                };
                match performer.model(call, &mut sink).await {
                    Ok(mut reply) => {
                        reply.meter = metered(reply.meter, 1, t0);
                        EffectResult::Model { id, reply }
                    }
                    Err(failure) => EffectResult::Failed { id, failure },
                }
            }))
        }
        Effect::Tool { id, name, args, .. } => {
            let call = ToolCall {
                id: *id,
                name: name.clone(),
                args: args.clone(),
            };
            let id = *id;
            Some(Box::pin(async move {
                let t0 = Instant::now();
                match performer.tool(call, book).await {
                    Ok(mut output) => {
                        output.meter = metered(output.meter, 0, t0);
                        EffectResult::Tool { id, output }
                    }
                    Err(failure) => EffectResult::Failed { id, failure },
                }
            }))
        }
        // No approver yet: every ask is answered as unattended, so the run stops needing approval.
        Effect::Ask { id, .. } => {
            let id = *id;
            Some(Box::pin(async move {
                EffectResult::Asked {
                    id,
                    answer: cc_core::Answer::Unattended,
                }
            }))
        }
        Effect::Emit(_) | Effect::Record(_) => None,
    }
}

fn millis_since(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The meter with the measured time and at least `calls` calls.
fn metered(mut m: Meter, calls: u32, t0: Instant) -> Meter {
    m.calls = m.calls.max(calls);
    m.millis = m.millis.max(millis_since(t0));
    m
}

/// A tool call's arguments in one short line for the step list.
fn summary(args: &Value) -> String {
    const MOST: usize = 120;
    let text = args.to_string();
    if text.chars().count() <= MOST {
        text
    } else {
        let mut cut: String = text.chars().take(MOST).collect();
        cut.push('…');
        cut
    }
}

#[cfg(test)]
mod tests;
