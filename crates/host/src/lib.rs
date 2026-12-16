//! Performs the core's effects: model and tool calls, records and stream frames, under budgets and
//! cancellation, across the host pool.
//!
//! [`Host::run`] drives a [`cc_core::Run`]: it asks the core for effects, performs each through a
//! [`Performer`], streams [`Frame`]s, meters every effect, and feeds the results back until the core
//! gives its outcome. A turn's model and tool effects are independent, so they run side by side, at
//! most [`Host::in_flight`] at once. Cancelling stops the run between effects, and also wakes and
//! abandons a model or tool call still in flight. A sub-run's model call, such as a part reader's, is
//! kept to its own share of the budget, metered apart from the other sub-runs': its reply is cut where
//! its share runs out, and a call still streaming past it is abandoned there (S032).
//!
//! `Performer` is a generic trait whose methods return `impl Future + Send`: implementers write plain
//! `async fn`, and the host's own future stays `Send` for the app's runtime. It is not
//! dyn-compatible; a root that must choose a performer at run time wraps the choice in an enum. The
//! host needs no async runtime of its own.
//!
//! Specified on the Causal Companion wiki: Architecture.md, How-It-Works.md ("The
//! core and the host", "Streaming").

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Instant;

use cc_approvals::{Approval, ApprovalClass, ApprovalError, CallHash};
use cc_catalogue::Catalogued;
use cc_core::{Answer, Decision, Question, ToolClass};
use cc_core::{
    Ceiling, Effect, EffectId, EffectResult, Failure, FileChange, Frame, HandleBook, Meter,
    ModelReply, Next, Outcome, Role, Run, RunInput, RunLog, StepRecord, SubRun, Turn,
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

    /// Runs `fut` until it is done or this is cancelled, whichever comes first; none when cancelled.
    /// For work beside a run that the same switch stops, as the review after an answer is (S099).
    pub async fn until<F: Future>(&self, fut: F) -> Option<F::Output> {
        let fut = std::pin::pin!(fut);
        UntilCancelled { fut, cancel: self }.await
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

/// One performed effect, and for an allowed ask the signed approval the tool will need.
struct Performed {
    result: EffectResult,
    approval: Option<(EffectId, Approval)>,
}

type Pending<'a> = Pin<Box<dyn Future<Output = Performed> + Send + 'a>>;

/// Runs effects side by side, at most `cap` at once, and gives their results in the order asked.
struct SideBySide<'a> {
    futures: Vec<Option<Pending<'a>>>,
    results: Vec<Option<Performed>>,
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
    type Output = Vec<Performed>;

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
    /// Why the run calls the model, for the trace (S398).
    pub purpose: cc_core::ModelPurpose,
    pub system: String,
    pub prompt: String,
    pub schema: Option<Value>,
}

/// A piece of what a model streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Streamed<'a> {
    /// Of its reply.
    Text(&'a str),
    /// Of its thinking before the reply: shown as it comes, and no part of the reply or its share.
    Thinking(&'a str),
}

/// Where what a model streams goes as it comes.
pub type TokenSink<'a> = &'a mut (dyn FnMut(Streamed<'_>) + Send);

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
    ///
    /// For a tool whose class asks, `approval` is the signed approval the person gave for exactly
    /// this call; the host has already matched its call hash. The performer checks it with
    /// `cc_approvals::Approvals::check` (signature, run, expiry, single use) before the tool runs, and
    /// refuses on any doubt.
    fn tool(
        &self,
        call: ToolCall,
        book: &HandleBook,
        approval: Option<&Approval>,
    ) -> impl Future<Output = Result<ToolResult, Failure>> + Send;

    /// Asks the person before a tool whose class asks: an approval card, or for class C the native
    /// dialog. A yes comes back as a signed approval for this exact call. With nobody to ask, as in
    /// the headless command, the answer is [`Asked::NoApprover`], and the run stops needing approval; a run
    /// on a signed allowlist is answered by it instead ([`Asked::Listed`], [`Asked::Paused`],
    /// [`Asked::Blocked`], S069).
    fn ask(&self, request: AskRequest) -> impl Future<Output = Asked> + Send {
        let _ = request;
        async { Asked::NoApprover }
    }

    /// Answers a System One question about `state`, through the composition root's decision model
    /// (`cc_models::DecisionModel`; `cc_core::Decision::choice` takes its answer to thousandths).
    /// With no decision model the answer is [`Decision::Absent`], and the run falls back.
    fn decide(&self, state: &str, question: &Question) -> impl Future<Output = Decision> + Send {
        let _ = (state, question);
        async { Decision::Absent }
    }

    /// Keeps a work-graph step. `book` maps the handles it used back to the keys of what they name. A
    /// failure to keep it ends the run: nothing is lost silently.
    fn record(&self, step: &StepRecord, book: &HandleBook) -> Result<(), Failure>;

    /// The change the tool call `call` just made to a file, when it made one and the performer kept
    /// it (S070): asked once, after the tool ran, and sent to the step list as [`Frame::Changed`], so
    /// the change shows as a diff that can be undone.
    fn changed(&self, call: EffectId) -> Option<FileChange> {
        let _ = call;
        None
    }

    /// A word for the step on what the tool call `call` just did, when the performer has one (S071: a
    /// command that did not end well, with its exit code and its last lines): asked once, after the
    /// tool ran, and sent to the step list as [`Frame::Noted`].
    fn noted(&self, call: EffectId) -> Option<String> {
        let _ = call;
        None
    }
}

/// What an approval card or dialog asks about.
#[derive(Debug, Clone, PartialEq)]
pub struct AskRequest {
    pub id: EffectId,
    pub tool: String,
    pub args: Value,
    pub class: ApprovalClass,
    /// The plain action and the exact arguments, as the card shows them.
    pub words: String,
    /// Who or what receives the call, as its arguments name it (`ToolCall::receiver`): the native dialog
    /// names it (S067).
    pub receiver: String,
    /// The hash an approval must bind to.
    pub call: CallHash,
}

/// The person's answer to an ask, or, in a run with nobody present, its signed allowlist's (S069).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Allowed(Approval),
    Refused(String),
    NoApprover,
    /// The run's signed allowlist covers the call: its approval, for exactly this call.
    Listed(Approval),
    /// The call needs no ask, with why (S190): its approval, for exactly this call, given by the app.
    NoAskNeeded(Approval, String),
    /// The allowlist does not cover it: the run pauses for the person, with why.
    Paused(String),
    /// The allowlist blocks it, with why: it does not run, and the model is told.
    Blocked(String),
}

fn approval_class(c: ToolClass) -> ApprovalClass {
    match c {
        ToolClass::A => ApprovalClass::A,
        ToolClass::B => ApprovalClass::B,
        ToolClass::C => ApprovalClass::C,
    }
}

fn refused(id: EffectId, e: ApprovalError) -> EffectResult {
    EffectResult::Failed {
        id,
        failure: e.entry().into(),
    }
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
        // Approvals the person gave this run, by the ask that got them; each is handed out once.
        let mut approvals: BTreeMap<EffectId, Approval> = BTreeMap::new();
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
                        if let Err(failure) = performer.record(step, run.book()) {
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
                    Effect::Model { .. } | Effect::Ask { .. } | Effect::Decide { .. } => {
                        calls.push(effect)
                    }
                }
                if !matches!(
                    effect,
                    Effect::Tool { .. }
                        | Effect::Model { .. }
                        | Effect::Ask { .. }
                        | Effect::Decide { .. }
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
                // A call whose class asks runs only with the approval its ask got; its class is read
                // for the call, since a command known only to read never asks (S071).
                let asked = run.input();
                let pending: Vec<Pending<'_>> = calls
                    .into_iter()
                    .filter_map(|e| {
                        let approval = approval_for(e, asked, &mut approvals);
                        perform(e, approval, performer, book, &sink)
                    })
                    .collect();
                let together = SideBySide::new(pending, self.in_flight);
                match (UntilCancelled {
                    fut: together,
                    cancel,
                })
                .await
                {
                    Some(performed) => {
                        done += n;
                        performed
                            .into_iter()
                            .map(|p| {
                                if let Some((ask, approval)) = p.approval {
                                    approvals.insert(ask, approval);
                                }
                                p.result
                            })
                            .collect()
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

/// The approval a tool effect runs with: for one that names an ask, the approval that ask got (handed
/// out once); for a call whose class asks ([`RunInput::class_of`]) but that names no ask, `Some(None)`,
/// which is refused; for any other effect, `None`.
fn approval_for(
    effect: &Effect,
    input: &RunInput,
    approvals: &mut BTreeMap<EffectId, Approval>,
) -> Option<Option<Approval>> {
    match effect {
        Effect::Tool {
            approval: Some(ask),
            ..
        } => Some(approvals.remove(ask)),
        Effect::Tool {
            approval: None,
            name,
            args,
            ..
        } if input.class_of(name, args).asks() => Some(None),
        _ => None,
    }
}

/// The future that performs one model or tool effect and meters it.
/// `approval` is set for a tool effect that names an ask: the approval that ask got, if any.
fn perform<'a, P, F>(
    effect: &'a Effect,
    approval: Option<Option<Approval>>,
    performer: &'a P,
    book: &'a HandleBook,
    frames: &'a Mutex<&mut F>,
) -> Option<Pending<'a>>
where
    P: Performer + Sync,
    F: FnMut(Frame) + Send,
{
    let done = |result: EffectResult| Performed {
        result,
        approval: None,
    };
    match effect {
        Effect::Model {
            id,
            role,
            purpose,
            system,
            prompt,
            schema,
            sub_run,
        } => {
            // A sub-run's call is kept to its share of the budget (S032): the most reply its share leaves.
            let share = sub_run.map(|s| (s, s.reply_room(system, prompt, schema.as_ref())));
            let call = ModelCall {
                id: *id,
                role: *role,
                purpose: *purpose,
                system: system.clone(),
                prompt: prompt.clone(),
                schema: schema.clone(),
            };
            let id = *id;
            Some(Box::pin(async move {
                let t0 = Instant::now();
                let kept = Mutex::new(Kept::new(share));
                let mut sink = |piece: Streamed<'_>| {
                    let t = match piece {
                        Streamed::Text(t) => t,
                        Streamed::Thinking(t) => {
                            if let Ok(mut f) = frames.lock() {
                                (*f)(Frame::Thinking {
                                    effect: id,
                                    text: t.to_string(),
                                });
                            }
                            return;
                        }
                    };
                    let t = match kept.lock() {
                        Ok(mut k) => k.take(t),
                        Err(_) => Some(t.to_string()),
                    };
                    if let Some(text) = t
                        && let Ok(mut f) = frames.lock()
                    {
                        (*f)(Frame::Token { effect: id, text });
                    }
                };
                let asked = WithinShare {
                    fut: std::pin::pin!(performer.model(call, &mut sink)),
                    kept: &kept,
                    t0,
                }
                .await;
                done(match asked {
                    Ok(mut reply) => {
                        reply.meter = metered(reply.meter, 1, t0);
                        // A whole reply past its share, as it would have been cut had it streamed.
                        if let Some((s, room)) = share
                            && reply.text.chars().count() > room
                        {
                            reply.text = reply.text.chars().take(room).collect();
                            reply.meter.tokens = reply.meter.tokens.max(s.tokens.saturating_add(1));
                        }
                        if reply.meter.cached > 0
                            && let Ok(mut f) = frames.lock()
                        {
                            (*f)(Frame::FromCache { effect: id });
                        }
                        if let Some(words) = &reply.moved
                            && let Ok(mut f) = frames.lock()
                        {
                            (*f)(Frame::Moved {
                                effect: id,
                                words: words.clone(),
                            });
                        }
                        EffectResult::Model { id, reply }
                    }
                    Err(failure) => EffectResult::Failed { id, failure },
                })
            }))
        }
        Effect::Tool { id, name, args, .. } => {
            let call = ToolCall {
                id: *id,
                name: name.clone(),
                args: args.clone(),
            };
            let id = *id;
            // A tool that needed an approval runs only with the one given for exactly this call.
            let approval = match approval {
                None => None,
                Some(None) => {
                    return Some(Box::pin(async move {
                        done(refused(id, ApprovalError::CheckFailed))
                    }));
                }
                Some(Some(a)) if a.call != call.hash() => {
                    return Some(Box::pin(async move {
                        done(refused(id, ApprovalError::WrongCall))
                    }));
                }
                Some(Some(a)) => Some(a),
            };
            Some(Box::pin(async move {
                let t0 = Instant::now();
                let performed = performer.tool(call, book, approval.as_ref()).await;
                // What the call left for its step to show, however it ended (S071).
                if let Some(words) = performer.noted(id)
                    && let Ok(mut f) = frames.lock()
                {
                    (*f)(Frame::Noted { words });
                }
                done(match performed {
                    Ok(mut output) => {
                        output.meter = metered(output.meter, 0, t0);
                        // A file the call changed shows on its step, as a diff (S070).
                        if let Some(change) = performer.changed(id)
                            && let Ok(mut f) = frames.lock()
                        {
                            (*f)(Frame::Changed { effect: id, change });
                        }
                        EffectResult::Tool { id, output }
                    }
                    Err(failure) => EffectResult::Failed { id, failure },
                })
            }))
        }
        Effect::Ask {
            id,
            tool,
            args,
            class,
            words,
        } => {
            let id = *id;
            let asked = ToolCall {
                id,
                name: tool.clone(),
                args: args.clone(),
            };
            let request = AskRequest {
                id,
                tool: tool.clone(),
                args: args.clone(),
                class: approval_class(*class),
                words: words.clone(),
                receiver: asked.receiver(),
                call: asked.hash(),
            };
            Some(Box::pin(async move {
                match performer.ask(request).await {
                    Asked::Allowed(approval) => Performed {
                        result: EffectResult::Asked {
                            id,
                            answer: Answer::Allowed,
                        },
                        approval: Some((id, approval)),
                    },
                    Asked::Refused(words) => done(EffectResult::Asked {
                        id,
                        answer: Answer::Refused { words },
                    }),
                    Asked::NoApprover => done(EffectResult::Asked {
                        id,
                        answer: Answer::Unattended,
                    }),
                    Asked::Listed(approval) => Performed {
                        result: EffectResult::Asked {
                            id,
                            answer: Answer::Listed,
                        },
                        approval: Some((id, approval)),
                    },
                    Asked::NoAskNeeded(approval, words) => {
                        // The step list is told, so it shows no question where none was asked.
                        if let Ok(mut f) = frames.lock() {
                            (*f)(Frame::NotAsked {
                                effect: id,
                                words: format!("No question needed: {}", words.trim()),
                            });
                        }
                        Performed {
                            result: EffectResult::Asked {
                                id,
                                answer: Answer::NoAskNeeded { words },
                            },
                            approval: Some((id, approval)),
                        }
                    }
                    Asked::Paused(words) => done(EffectResult::Asked {
                        id,
                        answer: Answer::Paused { words },
                    }),
                    Asked::Blocked(words) => {
                        // Not put to the person either: the step list says why in its first
                        // sentence, the rest being for the model.
                        if let Ok(mut f) = frames.lock() {
                            let why = words.split(". ").next().unwrap_or(&words).trim();
                            (*f)(Frame::NotAsked {
                                effect: id,
                                words: format!("Not asked: {}", why.trim_end_matches('.')),
                            });
                        }
                        done(EffectResult::Asked {
                            id,
                            answer: Answer::Blocked { words },
                        })
                    }
                }
            }))
        }
        Effect::Decide {
            id,
            state,
            question,
        } => {
            let id = *id;
            Some(Box::pin(async move {
                done(EffectResult::Decided {
                    id,
                    decision: performer.decide(state, question).await,
                })
            }))
        }
        Effect::Emit(_) | Effect::Record(_) => None,
    }
}

/// What a sub-run's call has said within its share of the budget, as it streams (S032).
struct Kept {
    /// The sub-run and the most characters of reply its share leaves; none for a call of no sub-run.
    share: Option<(SubRun, usize)>,
    text: String,
    chars: usize,
    /// It went past its share: nothing more it says is kept.
    cut: bool,
}

impl Kept {
    fn new(share: Option<(SubRun, usize)>) -> Self {
        Kept {
            share,
            text: String::new(),
            chars: 0,
            cut: false,
        }
    }

    /// What of a streamed piece is within the share, to stream on; past it, the call is cut, and
    /// nothing more streams.
    fn take(&mut self, t: &str) -> Option<String> {
        let Some((_, room)) = self.share else {
            return Some(t.to_string());
        };
        if self.cut {
            return None;
        }
        let n = t.chars().count();
        let left = room.saturating_sub(self.chars);
        let kept: String = if n > left {
            self.cut = true;
            t.chars().take(left).collect()
        } else {
            t.to_string()
        };
        self.chars += kept.chars().count();
        self.text.push_str(&kept);
        (!kept.is_empty()).then_some(kept)
    }

    /// Once cut, the reply: what it said up to its share, metered one token past the share, so the core
    /// sees the share was spent.
    fn cut_reply(&self, t0: Instant) -> Option<ModelReply> {
        let (sub_run, _) = self.share.filter(|_| self.cut)?;
        Some(ModelReply {
            text: self.text.clone(),
            meter: Meter {
                calls: 1,
                tokens: sub_run.tokens.saturating_add(1),
                millis: millis_since(t0),
                cached: 0,
                cached_tokens: 0,
            },
            moved: None,
        })
    }
}

/// Runs a model call until it is done or, for a sub-run's, has gone past its share of the budget,
/// whichever comes first (S032). Past it, the call is abandoned, and what it said up to its share is
/// its reply, whether or not the model went on.
struct WithinShare<'k, F> {
    fut: F,
    kept: &'k Mutex<Kept>,
    t0: Instant,
}

impl<F> Future for WithinShare<'_, F>
where
    F: Future<Output = Result<ModelReply, Failure>> + Unpin,
{
    type Output = Result<ModelReply, Failure>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let ready = Pin::new(&mut this.fut).poll(cx);
        let cut = this.kept.lock().ok().and_then(|k| k.cut_reply(this.t0));
        match (ready, cut) {
            (_, Some(reply)) => Poll::Ready(Ok(reply)),
            (ready, None) => ready,
        }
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
