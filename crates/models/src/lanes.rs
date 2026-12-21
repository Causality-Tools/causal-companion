//! One bounded queue a decision host (S363, ADR 0125): the requests a host answers at once are capped,
//! and those that wait do so in two lanes. A person's question goes ahead of mapping; mapping still
//! advances, one request after every few of a person's; and a request given up while it waits, by a
//! Stop or a deadline, leaves the queue and takes no place.
//!
//! A request holds its place until it is polled to its end, and a request waiting is given a place
//! as one comes free whether it is polled or not. One left unpolled while its caller awaits another
//! request to the same host can keep its place for ever (a stream of requests whose loop asks again
//! between their answers): a queue that is full with no place taken or given back for
//! [`JAMMED_AFTER`] is held by such requests, and every request waiting on it gives up, so the fault
//! fails requests and never hangs a question.
//!
//! A host that refuses a request as one too many is sent one fewer at once, and one more again for
//! each [`WIDEN_AFTER`] with no refusal, up to as many as it says it takes: a host is full for a
//! while, after a burst or while it finishes requests the app gave up, not for good. A host that
//! could not say how many it takes is asked again after [`LOOK_AGAIN_AFTER`].
//!
//! The queue is the process's, by the host's address, so every client of a host shares it whichever
//! routes it was built from. It also keeps whether each decision model there answers (S372): after a
//! run of failed requests a model is not asked for a while, so a request fails at once and does not
//! wait out its time limit; one request is then let through, and an answer clears the record.
//! Admission by tokens and a queue of its own for Locate are not built.

use crate::trace;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tokio::sync::oneshot;

/// The queue's own clock: the runtime's, which a test may pause.
type Now = tokio::time::Instant;

/// Whose work a decision request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lane {
    /// A person is waiting on it: a question's routing, ranking, checks.
    #[default]
    Person,
    /// A map's: the skim of a folder's passages, the joining of its events.
    Mapping,
}

/// How many decision requests a host answers at once (`assumption`): what a question's ranking alone
/// sent at once before the queue.
pub const DECISIONS_AT_ONCE: usize = 8;

/// While mapping waits, this many of a person's requests go before one of mapping's does
/// (`assumption`): mapping is never starved.
pub const PERSON_RUN_MOST: usize = 4;

/// A run of this many failed requests marks a decision model as not answering (`assumption`).
pub const AWAY_AFTER: u32 = 3;

/// While a model is marked so, one request is let through this often to see whether it is back
/// (`assumption`).
pub const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(30);

/// A queue that is full with no place taken or given back for this long is jammed. Every request out
/// ends within its time limit ([`crate::DECISION_TIMEOUT`]), so a queue still for three of them is
/// held by requests nobody is finishing, not by slow ones.
pub const JAMMED_AFTER: Duration = Duration::from_secs(3 * crate::DECISION_TIMEOUT.as_secs());

/// A queue narrowed by a refusal as one too many is sent one more at once again after this long with
/// no refusal (`assumption`): several of a decision request's lifetimes.
pub const WIDEN_AFTER: Duration = Duration::from_secs(5);

/// A wait for a place this long or longer is a line of the trace.
const NOTED_WAIT: Duration = Duration::from_secs(5);

/// While the trace is on, a request still waiting for a place is a line of it this often, so a
/// wait that never ends is seen as it goes on.
const STILL_WAITING_EVERY: Duration = Duration::from_secs(30);

/// A wait for a place that gave up: the queue was full with no place taken or given back for
/// [`JAMMED_AFTER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jammed {
    /// How long this request waited: none where it found the queue jammed already.
    pub waited: Duration,
}

type Waiter = (u64, oneshot::Sender<()>);

/// Whether one decision model on the host answers.
#[derive(Default)]
struct Health {
    /// Failed requests in a row.
    failures: u32,
    /// When it was marked as not answering, or a request was last let through to look.
    away_since: Option<Now>,
}

/// Whether the host has been asked how many it takes.
#[derive(Clone, Copy)]
enum Ask {
    Due,
    Asking,
    Told,
    /// It could not be asked then: the next request after [`LOOK_AGAIN_AFTER`] asks again.
    Failed(Now),
}

struct State {
    running: usize,
    person: VecDeque<Waiter>,
    mapping: VecDeque<Waiter>,
    /// A person's requests let through in a row while mapping waited.
    person_run: usize,
    next: u64,
    health: HashMap<String, Health>,
    /// The requests sent at once: lowered by a refusal as one too many, raised again in time.
    width: usize,
    /// The most the host is sent at once: lowered where it says it answers fewer, never raised.
    most: usize,
    /// When a refusal last narrowed the queue, or it was last widened after one.
    narrowed: Option<Now>,
    /// When a place was last taken or given back.
    moved: Option<Now>,
    ask: Ask,
}

/// The most `s`'s host is sent at once, lowered to `most`, never below one; the width with it.
fn lower(s: &mut State, most: usize) {
    s.most = s.most.min(most.max(1));
    s.width = s.width.min(s.most);
}

/// One host's queue.
pub struct HostQueue {
    /// The host's address, as the trace names it; none for a queue of its own.
    name: String,
    look_again: Duration,
    state: Mutex<State>,
}

/// The host being asked how many it takes: dropped before it answered, the ask is left to the next
/// request.
struct Asking<'a>(Option<&'a HostQueue>);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        if let Some(queue) = self.0 {
            let mut s = queue.lock();
            if matches!(s.ask, Ask::Asking) {
                s.ask = Ask::Due;
            }
        }
    }
}

/// A place on the host: held while a request is out, and given to the next in the queue when dropped.
pub struct Slot {
    queue: Arc<HostQueue>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.queue.release();
    }
}

/// A request waiting its turn. Dropped before its turn, it leaves the queue; dropped just after a
/// place was given to it, it gives the place on.
struct Waiting {
    queue: Arc<HostQueue>,
    lane: Lane,
    id: u64,
    rx: oneshot::Receiver<()>,
    entered: bool,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if self.entered {
            return;
        }
        let mut s = self.queue.lock();
        let lane = match self.lane {
            Lane::Person => &mut s.person,
            Lane::Mapping => &mut s.mapping,
        };
        match lane.iter().position(|(id, _)| *id == self.id) {
            Some(at) => {
                lane.remove(at);
            }
            // Its turn had come: the place goes to the next.
            None => self.queue.give_back(&mut s),
        }
    }
}

impl HostQueue {
    /// A queue of its own, `width` requests out at once.
    pub fn new(width: usize) -> Arc<HostQueue> {
        HostQueue::looking_again_after(width, LOOK_AGAIN_AFTER)
    }

    /// A queue of its own that lets a request through to a model marked as not answering once
    /// every `look_again`.
    pub fn looking_again_after(width: usize, look_again: Duration) -> Arc<HostQueue> {
        HostQueue::named(String::new(), width, look_again)
    }

    fn named(name: String, width: usize, look_again: Duration) -> Arc<HostQueue> {
        let width = width.max(1);
        Arc::new(HostQueue {
            name,
            look_again,
            state: Mutex::new(State {
                running: 0,
                person: VecDeque::new(),
                mapping: VecDeque::new(),
                person_run: 0,
                next: 0,
                health: HashMap::new(),
                width,
                most: width,
                narrowed: None,
                moved: None,
                ask: Ask::Due,
            }),
        })
    }

    /// The requests this host is sent at once now.
    pub fn width(&self) -> usize {
        let mut s = self.lock();
        self.widened(&mut s)
    }

    /// The width, one more for each [`WIDEN_AFTER`] since a refusal narrowed it, up to as many as
    /// the host takes.
    fn widened(&self, s: &mut State) -> usize {
        if s.width < s.most
            && let Some(at) = s.narrowed
        {
            let steps = at.elapsed().as_nanos() / WIDEN_AFTER.as_nanos();
            if steps > 0 {
                s.width = usize::try_from(steps)
                    .map_or(s.most, |n| s.width.saturating_add(n))
                    .min(s.most);
                s.narrowed = Some(Now::now());
                trace!("queue {}: {} at once again", self.name, s.width);
            }
        }
        s.width
    }

    /// The host answers no more than `most` at once: the queue sends no more from now on. The
    /// most is only ever lowered, and never below one.
    pub fn at_most(&self, most: usize) {
        lower(&mut self.lock(), most);
    }

    /// The same, as the host itself says when `asked`, which the first request alone awaits: the
    /// others go on at the width the queue has, and never wait on another request's ask, which
    /// could be left unpolled. A request given up before the host answered leaves the ask to the
    /// next. A host that could not be asked says nothing, and the width stands until the first
    /// request after [`LOOK_AGAIN_AFTER`] asks again: a host that takes fewer refuses the rest as
    /// one too many meanwhile, and the queue narrows then.
    pub async fn at_most_as_told(&self, asked: impl Future<Output = Option<usize>>) {
        {
            let mut s = self.lock();
            match s.ask {
                Ask::Due => {}
                Ask::Failed(at) if at.elapsed() >= self.look_again => {}
                Ask::Asking | Ask::Told | Ask::Failed(_) => return,
            }
            s.ask = Ask::Asking;
        }
        let mut asking = Asking(Some(self));
        let said = asked.await;
        asking.0 = None;
        let mut s = self.lock();
        match said {
            Some(most) => {
                s.ask = Ask::Told;
                lower(&mut s, most);
                trace!("queue {}: the host takes {most} at once", self.name);
            }
            None => {
                s.ask = Ask::Failed(Now::now());
                trace!(
                    "queue {}: the host did not say how many it takes, {} at once meanwhile",
                    self.name, s.width
                );
            }
        }
    }

    /// The host refused a request as one too many: one fewer is sent at once, until
    /// [`WIDEN_AFTER`] passes with no refusal.
    pub fn narrow(&self) {
        let mut s = self.lock();
        s.width = s.width.saturating_sub(1).max(1);
        s.narrowed = Some(Now::now());
        trace!(
            "queue {}: refused as one too many, {} at once now",
            self.name, s.width
        );
    }

    /// Whether a request may be sent to `model`: always while it answers. Once a run of
    /// [`AWAY_AFTER`] requests has failed it is not, but for one request every so often, which
    /// looks whether the model is back.
    pub fn answers(&self, model: &str) -> bool {
        let mut s = self.lock();
        let Some(h) = s.health.get_mut(model) else {
            return true;
        };
        match h.away_since {
            None => true,
            Some(since) if since.elapsed() >= self.look_again => {
                // This request looks; the others wait for what it hears.
                h.away_since = Some(Now::now());
                true
            }
            Some(_) => false,
        }
    }

    /// Whether `model` is marked as not answering now, asking nothing and changing nothing (S385):
    /// a step whose own last requests marked it, with none after to hear so, looks it up here.
    pub fn is_away(&self, model: &str) -> bool {
        self.lock()
            .health
            .get(model)
            .is_some_and(|h| h.away_since.is_some())
    }

    /// Records what a request to `model` heard: an answer clears its record, and a failure to
    /// answer counts towards marking it as not answering.
    pub fn heard(&self, model: &str, answered: bool) {
        let mut s = self.lock();
        let h = s.health.entry(model.to_string()).or_default();
        if answered {
            *h = Health::default();
            return;
        }
        h.failures = h.failures.saturating_add(1);
        if h.failures >= AWAY_AFTER {
            if h.away_since.is_none() {
                trace!(
                    "queue {}: {model} marked as not answering after {} failed requests in a row",
                    self.name, h.failures
                );
            }
            h.away_since = Some(Now::now());
        }
    }

    /// The process's queue for the host at `address`.
    pub fn of(address: &str) -> Arc<HostQueue> {
        static QUEUES: OnceLock<Mutex<HashMap<String, Arc<HostQueue>>>> = OnceLock::new();
        QUEUES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(address.to_string())
            .or_insert_with(|| {
                HostQueue::named(address.to_string(), DECISIONS_AT_ONCE, LOOK_AGAIN_AFTER)
            })
            .clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Waits for a place on the host. Dropping the wait gives it up, and so does a queue found
    /// jammed: full with no place taken or given back for [`JAMMED_AFTER`].
    pub async fn enter(self: &Arc<Self>, lane: Lane) -> Result<Slot, Jammed> {
        let began = Now::now();
        let mut waiting = {
            let mut s = self.lock();
            if s.running < self.widened(&mut s) && s.person.is_empty() && s.mapping.is_empty() {
                s.running += 1;
                s.moved = Some(began);
                return Ok(Slot {
                    queue: self.clone(),
                });
            }
            let (tx, rx) = oneshot::channel();
            let id = s.next;
            s.next += 1;
            match lane {
                Lane::Person => s.person.push_back((id, tx)),
                Lane::Mapping => s.mapping.push_back((id, tx)),
            }
            // A place a widening freed goes to those waiting, in their turn, this request among them.
            self.grant(&mut s);
            Waiting {
                queue: self.clone(),
                lane,
                id,
                rx,
                entered: false,
            }
        };
        // The sender is held by the queue, which this wait keeps alive: it is never dropped unsent.
        let jammed_at = || self.lock().moved.unwrap_or(began) + JAMMED_AFTER;
        let mut note_at = began + STILL_WAITING_EVERY;
        loop {
            let until = match trace::on() {
                true => jammed_at().min(note_at),
                false => jammed_at(),
            };
            match tokio::time::timeout_at(until, &mut waiting.rx).await {
                Ok(_) => break,
                // A place was taken or given back meanwhile: the queue is moving, only not to it.
                Err(_) if jammed_at() > Now::now() => {
                    if Now::now() >= note_at {
                        note_at += STILL_WAITING_EVERY;
                        let s = self.lock();
                        trace!(
                            "queue {}: a {lane:?} request still waits after {} s, {} out of {} at once; {} of a person's and {} of mapping's wait",
                            self.name,
                            began.elapsed().as_secs(),
                            s.running,
                            s.width,
                            s.person.len(),
                            s.mapping.len()
                        );
                    }
                }
                // Dropped (its lock let go first), the wait leaves the queue, or gives on a place
                // given it since.
                Err(_) => {
                    let s = self.lock();
                    trace!(
                        "queue {}: jammed, {} out of {} at once and none given back for {} s; {} of a person's and {} of mapping's wait; a {lane:?} request gives up",
                        self.name,
                        s.running,
                        s.width,
                        JAMMED_AFTER.as_secs(),
                        s.person.len(),
                        s.mapping.len()
                    );
                    drop(s);
                    return Err(Jammed {
                        waited: began.elapsed(),
                    });
                }
            }
        }
        waiting.entered = true;
        let waited = began.elapsed();
        if waited >= NOTED_WAIT {
            trace!(
                "queue {}: a {lane:?} request waited {:.1} s for a place",
                self.name,
                waited.as_secs_f64()
            );
        }
        Ok(Slot {
            queue: self.clone(),
        })
    }

    /// Requests waiting: a person's, and mapping's.
    pub fn waiting(&self) -> (usize, usize) {
        let s = self.lock();
        (s.person.len(), s.mapping.len())
    }

    fn release(&self) {
        let mut s = self.lock();
        self.give_back(&mut s);
    }

    /// A place comes free, and goes to those waiting.
    fn give_back(&self, s: &mut State) {
        s.running = s.running.saturating_sub(1);
        s.moved = Some(Now::now());
        self.grant(s);
    }

    /// Gives free places to those waiting: a person's request first, but for one of mapping's after
    /// every [`PERSON_RUN_MOST`] of a person's.
    fn grant(&self, s: &mut State) {
        while s.running < self.widened(s) {
            let persons =
                !s.person.is_empty() && (s.mapping.is_empty() || s.person_run < PERSON_RUN_MOST);
            let next = if persons {
                if !s.mapping.is_empty() {
                    s.person_run += 1;
                }
                s.person.pop_front()
            } else {
                s.person_run = 0;
                s.mapping.pop_front()
            };
            let Some((_, tx)) = next else {
                break;
            };
            // A waiter leaves the queue before its receiver goes, so this is always received.
            if tx.send(()).is_ok() {
                s.running += 1;
                s.moved = Some(Now::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S372, criterion 3: a decision model that fails a run of requests is marked as not answering,
    /// so a request fails at once; one request is let through a little later, and an answer clears
    /// the record. Another model on the same host is not touched.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_model_that_stops_answering_is_not_asked_until_it_is_looked_at_again() {
        let q = HostQueue::looking_again_after(2, Duration::from_millis(40));
        for _ in 0..AWAY_AFTER - 1 {
            q.heard("decider", false);
        }
        assert!(q.answers("decider"), "not yet a run of failures");
        assert!(!q.is_away("decider"));
        q.heard("decider", false);
        // S385: looked up after the run of failures, with no request since, it is away, and looking
        // changes nothing.
        assert!(q.is_away("decider") && q.is_away("decider"));
        assert!(!q.is_away("another"));
        q.heard("decider", true);
        assert!(!q.is_away("decider"));
        for _ in 0..AWAY_AFTER {
            assert!(q.answers("decider"), "an answer cleared the count");
            q.heard("decider", false);
        }
        assert!(!q.answers("decider"), "marked: not asked");
        assert!(q.answers("another"), "each model has its own record");
        tokio::time::advance(Duration::from_millis(60)).await;
        assert!(q.answers("decider"), "one request looks");
        assert!(!q.answers("decider"), "and only one");
        // It fails: marked for another while.
        q.heard("decider", false);
        assert!(!q.answers("decider"));
        tokio::time::advance(Duration::from_millis(60)).await;
        assert!(q.answers("decider"));
        q.heard("decider", true);
        assert!(q.answers("decider") && q.answers("decider"), "back");
    }
    use std::future::Future;
    use std::pin::Pin;

    type Wait = Pin<Box<dyn Future<Output = Slot>>>;

    /// One look at a wait: whether its place has come.
    fn once(wait: &mut Wait) -> std::task::Poll<Slot> {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        wait.as_mut().poll(&mut cx)
    }

    /// A request that has joined the queue and waits.
    fn queued(queue: &Arc<HostQueue>, lane: Lane) -> Wait {
        let q = queue.clone();
        let mut wait: Wait = Box::pin(async move { q.enter(lane).await.expect("a place") });
        assert!(once(&mut wait).is_pending(), "the host is full");
        wait
    }

    /// S363, criterion 5: a person's request goes ahead of mapping's that waited longer, and mapping
    /// still advances: one of its requests after every few of a person's.
    #[tokio::test(flavor = "current_thread")]
    async fn a_persons_request_goes_ahead_of_mapping_and_mapping_still_advances() {
        let queue = HostQueue::new(1);
        let mut held = Some(queue.enter(Lane::Mapping).await.expect("a place"));
        let mut waits: Vec<(&str, Wait)> = Vec::new();
        for name in ["m1", "m2"] {
            waits.push((name, queued(&queue, Lane::Mapping)));
        }
        for name in ["p1", "p2", "p3", "p4", "p5", "p6"] {
            waits.push((name, queued(&queue, Lane::Person)));
        }
        assert_eq!(queue.waiting(), (6, 2));
        let mut order = Vec::new();
        while !waits.is_empty() {
            // The request out ends: its place goes to exactly one of those waiting.
            held.take();
            let mut next = None;
            for (i, (_, wait)) in waits.iter_mut().enumerate() {
                if let std::task::Poll::Ready(slot) = once(wait) {
                    assert!(next.is_none(), "one place, one request");
                    next = Some((i, slot));
                }
            }
            let (i, slot) = next.expect("someone goes");
            order.push(waits.remove(i).0);
            held = Some(slot);
        }
        assert_eq!(order, ["p1", "p2", "p3", "p4", "m1", "p5", "p6", "m2"]);
    }

    /// S363, criterion 5: Stop reaches a queued request. A wait that is dropped leaves the queue and
    /// takes no place, whether its turn had not come or had just come.
    #[tokio::test(flavor = "current_thread")]
    async fn a_request_given_up_while_it_waits_leaves_the_queue_and_takes_no_place() {
        let queue = HostQueue::new(1);
        let held = queue.enter(Lane::Person).await.expect("a place");
        let stopped = queued(&queue, Lane::Mapping);
        let mut after = queued(&queue, Lane::Mapping);
        assert_eq!(queue.waiting(), (0, 2));
        // Stopped before its turn: it is no longer in the queue, and the next has the place.
        drop(stopped);
        assert_eq!(queue.waiting(), (0, 1));
        drop(held);
        let slot = match once(&mut after) {
            std::task::Poll::Ready(slot) => slot,
            std::task::Poll::Pending => panic!("the place went to the request still waiting"),
        };
        // Stopped just as its turn came, before it took the place: the place goes on.
        let late = queued(&queue, Lane::Mapping);
        drop(slot);
        assert_eq!(queue.waiting(), (0, 0), "its turn has come");
        drop(late);
        let q = queue.clone();
        let mut free: Wait = Box::pin(async move { q.enter(Lane::Person).await.expect("a place") });
        assert!(
            once(&mut free).is_ready(),
            "the place it never took is free"
        );
        assert_eq!(queue.waiting(), (0, 0));
    }

    /// A queue full with no place taken or given back for as long as a jam takes is held by requests
    /// nobody is finishing: a request waiting on it gives up and leaves it, and one that comes after
    /// gives up at once, never waiting the time again.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_queue_that_gives_back_no_place_is_jammed_and_every_request_on_it_gives_up() {
        let queue = HostQueue::new(1);
        let _held = queue.enter(Lane::Person).await.expect("a place");
        let gave_up = queue.enter(Lane::Mapping).await;
        let waited = gave_up.err().map(|j| j.waited);
        assert!(
            waited.is_some_and(|w| w >= JAMMED_AFTER),
            "no place came back: {waited:?}"
        );
        assert_eq!(queue.waiting(), (0, 0), "it left the queue");
        let after = queue.enter(Lane::Person).await;
        assert_eq!(
            after.err(),
            Some(Jammed {
                waited: Duration::ZERO
            }),
            "found jammed, it gives up at once"
        );
    }

    /// A request that sees a place given back waits on past the time a jam takes: the queue is
    /// moving, only not to it yet. A person's request takes the place first, then it has the next.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_wait_on_a_moving_queue_waits_on_past_the_time_a_jam_takes() {
        let queue = HostQueue::new(1);
        let held = queue.enter(Lane::Person).await.expect("a place");
        let began = Now::now();
        let most = JAMMED_AFTER * 3 / 4;
        let (mapping, ()) = tokio::join!(queue.enter(Lane::Mapping), async {
            let (person, ()) = tokio::join!(queue.enter(Lane::Person), async move {
                tokio::time::sleep(most).await;
                drop(held);
            });
            let person = person.expect("a person's request goes first");
            tokio::time::sleep(most).await;
            drop(person);
        });
        assert!(mapping.is_ok(), "a place came back within the time");
        assert_eq!(
            began.elapsed(),
            most * 2,
            "it waited past the time a jam takes"
        );
    }

    /// A host that refused a request as one too many is sent one fewer at once, never below one, and
    /// one more again after each while with no refusal, up to as many as it says it takes.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_queue_narrowed_by_a_refusal_widens_again_in_time_up_to_what_the_host_takes() {
        let queue = HostQueue::new(DECISIONS_AT_ONCE);
        queue.at_most(3);
        assert_eq!(queue.width(), 3, "as the host said");
        for _ in 0..3 {
            queue.narrow();
        }
        assert_eq!(queue.width(), 1, "never below one");
        tokio::time::advance(WIDEN_AFTER / 2).await;
        assert_eq!(queue.width(), 1, "not before the while has passed");
        tokio::time::advance(WIDEN_AFTER / 2).await;
        assert_eq!(queue.width(), 2);
        // Refused again: narrowed, and the while starts again.
        queue.narrow();
        tokio::time::advance(WIDEN_AFTER).await;
        assert_eq!(queue.width(), 2);
        tokio::time::advance(WIDEN_AFTER).await;
        assert_eq!(queue.width(), 3);
        tokio::time::advance(WIDEN_AFTER).await;
        assert_eq!(queue.width(), 3, "never past what the host takes");
        // A while with no request: one more for each time a widening takes, all at once.
        for _ in 0..3 {
            queue.narrow();
        }
        tokio::time::advance(WIDEN_AFTER * 2).await;
        assert_eq!(queue.width(), 3, "two whiles, two more");
    }

    /// A place a widening frees goes to the request that waited for one, never to one of its lane
    /// that comes after it.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_place_a_widening_frees_goes_to_the_request_that_waited() {
        let queue = HostQueue::new(2);
        queue.narrow();
        let _held = queue.enter(Lane::Person).await.expect("a place");
        let mut waited = queued(&queue, Lane::Mapping);
        tokio::time::advance(WIDEN_AFTER).await;
        let q = queue.clone();
        let mut after: Wait =
            Box::pin(async move { q.enter(Lane::Mapping).await.expect("a place") });
        assert!(once(&mut after).is_pending(), "it waits its turn");
        assert!(
            once(&mut waited).is_ready(),
            "the place went to the request waiting"
        );
    }

    /// The host is asked how many it takes by the first request alone: the others go on at the
    /// width the queue has, never waiting on that ask, and one asked later is not asked again. A
    /// host that could not say leaves the width as it was.
    #[tokio::test(flavor = "current_thread")]
    async fn the_host_is_asked_how_many_it_takes_by_the_first_request_alone() {
        let queue = HostQueue::new(DECISIONS_AT_ONCE);
        let (tell, told) = oneshot::channel::<usize>();
        let mut first = Box::pin(queue.at_most_as_told(async { told.await.ok() }));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(
            first.as_mut().poll(&mut cx).is_pending(),
            "it waits on the host"
        );
        let mut second = Box::pin(queue.at_most_as_told(async { Some(1) }));
        assert!(
            second.as_mut().poll(&mut cx).is_ready(),
            "the next does not wait on the first's ask"
        );
        assert_eq!(
            queue.width(),
            DECISIONS_AT_ONCE,
            "and is never asked itself"
        );
        tell.send(6).expect("the first still waits");
        first.await;
        assert_eq!(queue.width(), 6);
        let silent = HostQueue::new(DECISIONS_AT_ONCE);
        silent.at_most_as_told(async { None }).await;
        assert_eq!(
            silent.width(),
            DECISIONS_AT_ONCE,
            "nothing said, the width stands"
        );
        // A host that could not say is asked again, by the first request after a while.
        let failed = HostQueue::looking_again_after(DECISIONS_AT_ONCE, Duration::ZERO);
        failed.at_most_as_told(async { None }).await;
        failed.at_most_as_told(async { Some(5) }).await;
        assert_eq!(failed.width(), 5, "asked again");
        failed.at_most_as_told(async { Some(1) }).await;
        assert_eq!(failed.width(), 5, "and once it has said, never again");
        // A request given up while the host was being asked leaves the ask to the next.
        let dropped = HostQueue::new(DECISIONS_AT_ONCE);
        let mut given_up = Box::pin(dropped.at_most_as_told(std::future::pending()));
        assert!(given_up.as_mut().poll(&mut cx).is_pending());
        drop(given_up);
        dropped.at_most_as_told(async { Some(4) }).await;
        assert_eq!(dropped.width(), 4, "asked again by the next request");
    }
}
