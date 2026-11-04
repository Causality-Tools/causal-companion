//! Performs the core's effects: model and tool calls, records and stream frames, under budgets and
//! cancellation, across the host pool.
//!
//! [`Host::run`] drives a [`cc_core::Run`]: it asks the core for effects, performs each through a
//! [`Performer`], streams [`Frame`]s, meters every effect, and feeds the results back until the core
//! gives its outcome. The composition roots implement [`Performer`] over `models`, `tools` and `graph`.
//!
//! `Performer` is a generic trait whose methods return `impl Future + Send`: implementers write plain
//! `async fn`, nothing is boxed, and the host's own future stays `Send` for the app's runtime. It is
//! not dyn-compatible; a root that must choose a performer at run time wraps the choice in an enum.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Agent-Loop.md ("The
//! core and the host", "Streaming").

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use cc_core::{
    Ceiling, Effect, EffectId, EffectResult, Failure, Frame, HandleBook, Meter, ModelReply, Next,
    Outcome, Role, Run, RunInput, RunLog, StepRecord, Turn,
};
use cc_tools::{ToolCall, ToolResult};
use serde_json::Value;

/// Cancels a run between effects. Clones share one switch.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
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
#[derive(Debug, Clone, Copy, Default)]
pub struct Host;

impl Host {
    pub fn new() -> Self {
        Host
    }

    /// Runs a task to its outcome, streaming frames. Ends `stopped` between effects once `cancel` is
    /// set, and `over budget` once the run's wall time passes its ceiling.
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
            let mut results = Vec::new();
            for effect in &effects {
                if cancel.is_cancelled() {
                    break 'run Outcome::Stopped { effects_done: done };
                }
                let elapsed = millis_since(started);
                if elapsed >= ceiling {
                    let mut spent = run.spent();
                    spent.millis = spent.millis.max(elapsed);
                    break 'run Outcome::OverBudget {
                        ceiling: Ceiling::Minutes,
                        spent,
                    };
                }
                match effect {
                    Effect::Emit(frame) => frames(frame.clone()),
                    Effect::Record(step) => {
                        if let Err(failure) = performer.record(step) {
                            break 'run Outcome::Failed { failure };
                        }
                    }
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
                        let t0 = Instant::now();
                        let mut sink = |t: &str| {
                            frames(Frame::Token {
                                effect: *id,
                                text: t.to_string(),
                            })
                        };
                        let reply = performer.model(call, &mut sink).await;
                        results.push(match reply {
                            Ok(mut reply) => {
                                reply.meter = metered(reply.meter, 1, t0);
                                EffectResult::Model { id: *id, reply }
                            }
                            Err(failure) => EffectResult::Failed { id: *id, failure },
                        });
                    }
                    Effect::Tool { id, name, args } => {
                        frames(Frame::ToolCalled {
                            effect: *id,
                            name: name.clone(),
                            summary: summary(args),
                        });
                        let call = ToolCall {
                            id: *id,
                            name: name.clone(),
                            args: args.clone(),
                        };
                        let t0 = Instant::now();
                        results.push(match performer.tool(call, run.book()).await {
                            Ok(mut output) => {
                                output.meter = metered(output.meter, 0, t0);
                                EffectResult::Tool { id: *id, output }
                            }
                            Err(failure) => EffectResult::Failed { id: *id, failure },
                        });
                    }
                }
                done += 1;
            }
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
