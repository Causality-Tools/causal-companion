//! The agent's state machine: operations that return effects, the harness tree and its pinned core, the
//! ledger and the verifier. It does no I/O: no async runtime, file, socket, process, clock, random
//! source or environment.
//!
//! A host drives a [`Run`]: [`Run::next`] asks effects or gives the outcome, the host performs the
//! effects, and [`Run::feed`] hands their results back. The same input and results always ask the
//! same effects, so every run's [`RunLog`] is a replay test.
//!
//! Specified on the Causal Companion wiki: Architecture.md, How-It-Works.md,
//! Cited-Answers.md, Asking.md.

mod angle;
mod calibration;
mod chat;
mod delivery;
mod effect;
mod error;
mod handle;
mod harness;
mod ledger;
mod offer;
mod packet;
mod run;
mod sections;
mod turn;

pub use angle::{Angle, Angles, MAX_ANGLES};
pub use calibration::{
    Calibrated, Calibration, LEARNING, Label, MARGIN, MIN_KEPT, SAMPLE_EVERY, Saving, Uncalibrated,
    Way, calibrate, sampled, saving, way, way_at,
};
pub use chat::{Chat, ChatTurn, History, PastTurn};
pub use delivery::{
    Claim, ClaimCheck, Delivery, DraftSection, Dropped, Judgement, NO_PROOF, Problem, Suggested,
    Unsupported, Verification, Warning, drop_unsupported, final_answer_schema, final_change_schema,
    final_document_schema, name_warnings, names_in, strip_handles, strip_list_number,
    strip_part_label, verify,
};
pub use effect::{
    Answer, Decision, Effect, EffectId, EffectResult, Ending, Failure, FileChange, Frame, Meter,
    ModelPurpose, ModelReply, NO_ORIENTATION, NO_REASON, Operation, Oriented, PickRecord, Question,
    Role, Shown, StepRecord, Tier, ToolClass, ToolOutput, permille,
};
pub use error::CoreError;
pub use handle::{BookRow, Handle, HandleBook, HandleKind, Written};
pub use harness::{
    Applied, Assembled, Author, CORE, Edit, Layer, LayerName, PINNED_HASH, Refusal,
    SKILL_DESCRIPTION_CHARS, Surface, Suspended, Tree, Why, apply_edit, assemble,
};
pub use ledger::Ledger;
pub use offer::{
    Act, Candidate, Cost, FACT_LINKS, Need, Offer, Offered, PICK_EVIDENCE, PICK_FACT, PICK_HAND_UP,
    PICK_LEAVE, PICK_LINE, PICK_LOOK_UP, PICK_TAKE, PICK_WRITE, asked_words, bears_on, link_reads,
    take_question,
};
pub use run::{
    Budget, CALL_TOOL, CHAT_DID_NOT_WRITE, Ceiling, DirectMode, FLAG_CLOSES, FROM_THE_MAP,
    FURTHER_LINE, FURTHER_LOOK, FURTHER_STOP, FollowUp, FurtherMode, GATE_ENOUGH, GATE_LINE,
    GATE_SHORT, GateMode, KNOW_HOW_OPENS, LOOK_ROUNDS, Limits, Material, NEAR_THE_END,
    NOT_SOURCE_CHECKED, NOT_WRITTEN, Next, Outcome, PickMode, QUOTED_INSTEAD, REPORTED_CAUSE,
    ROUTE_AGAIN, ROUTE_LINE, Reading, RouteMode, Run, RunInput, RunLog, STANDS_ANSWERS,
    STANDS_SHORT, START_FIRST, START_LINE, SkillCard, SubRun, TRIAGE_ADDRESSES, TRIAGE_DOES_NOT,
    TRIAGE_LINE, Task, TaskKind, TriageMode, Turn, UNKNOWN, WriterMaterial, counted,
    decision_purpose, flag_opens, further_question, gate_question, history_chars, kind_from_key,
    kind_key, material_chars, render_output, replay, route_again_question, route_item,
    route_question, span_document, stands_question, start_question, tool_line, triage_item,
    triage_question, triage_score,
};
pub use sections::prompt_sections;
pub use turn::{
    AskedCall, DOUBT_NO, DOUBT_YES, DoubtedCalls, KnownCommand, MAX_PARTS, Note, PartNotes, Plan,
    PlanPart, ReadOnlyCalls, ToolOffer, delivery_step, notes_schema, plan_schema,
    research_plan_schema, turn_schema, turn_schema_with_parts,
};

#[cfg(test)]
mod tests;
