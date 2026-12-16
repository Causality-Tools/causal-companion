//! One bounded queue a decision host (S363, ADR 0125): the requests a host answers at once are capped,
//! and those that wait do so in two lanes. A person's question goes ahead of mapping; mapping still
//! advances, one request after every few of a person's; and a request given up while it waits, by a
//! Stop or a deadline, leaves the queue and takes no place.
//!
//! The queue is the process's, by the host's address, so every client of a host shares it whichever
//! routes it was built from. It also keeps whether each decision model there answers (S372): after a
//! run of failed requests a model is not asked for a while, so a request fails at once and does not
//! wait out its time limit; one request is then let through, and an answer clears the record.
//! Admission by tokens and a queue of its own for Locate are not built.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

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

type Waiter = (u64, oneshot::Sender<()>);

/// Whether one decision model on the host answers.
#[derive(Default)]
struct Health {
    /// Failed requests in a row.
    failures: u32,
    /// When it was marked as not answering, or a request was last let through to look.
    away_since: Option<Instant>,
}

#[derive(Default)]
struct State {
    running: usize,
    person: VecDeque<Waiter>,
    mapping: VecDeque<Waiter>,
    /// A person's requests let through in a row while mapping waited.
    person_run: usize,
    next: u64,
    health: HashMap<String, Health>,
}

/// One host's queue.
pub struct HostQueue {
    /// The requests out at once: lowered where a host says it answers fewer, never raised.
    width: AtomicUsize,
    /// Whether the host has been asked how many it takes.
    told: tokio::sync::OnceCell<()>,
    look_again: Duration,
    state: Mutex<State>,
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
            None => {
                s.running = s.running.saturating_sub(1);
                self.queue.grant(&mut s);
            }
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
        Arc::new(HostQueue {
            width: AtomicUsize::new(width.max(1)),
            told: tokio::sync::OnceCell::new(),
            look_again,
            state: Mutex::default(),
        })
    }

    /// The requests this host is sent at once.
    pub fn width(&self) -> usize {
        self.width.load(Ordering::Relaxed)
    }

    /// The host answers no more than `most` at once: the queue sends no more from now on. A
    /// width is only ever lowered, and never below one.
    pub fn at_most(&self, most: usize) {
        self.width.fetch_min(most.max(1), Ordering::Relaxed);
    }

    /// The same, as the host itself says when `asked`: once for as long as the app runs.
    pub async fn at_most_as_told(&self, asked: impl Future<Output = usize>) {
        self.told
            .get_or_init(async || self.at_most(asked.await))
            .await;
    }

    /// The host refused a request as one too many: one fewer is sent at once from now on.
    pub fn narrow(&self) {
        let _ = self
            .width
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |w| {
                (w > 1).then(|| w - 1)
            });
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
                h.away_since = Some(Instant::now());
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
            h.away_since = Some(Instant::now());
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
            .or_insert_with(|| HostQueue::new(DECISIONS_AT_ONCE))
            .clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Waits for a place on the host. Dropping the wait gives it up.
    pub async fn enter(self: &Arc<Self>, lane: Lane) -> Slot {
        let mut waiting = {
            let mut s = self.lock();
            if s.running < self.width() {
                s.running += 1;
                return Slot {
                    queue: self.clone(),
                };
            }
            let (tx, rx) = oneshot::channel();
            let id = s.next;
            s.next += 1;
            match lane {
                Lane::Person => s.person.push_back((id, tx)),
                Lane::Mapping => s.mapping.push_back((id, tx)),
            }
            Waiting {
                queue: self.clone(),
                lane,
                id,
                rx,
                entered: false,
            }
        };
        // The sender is held by the queue, which this wait keeps alive: it is never dropped unsent.
        let _ = (&mut waiting.rx).await;
        waiting.entered = true;
        Slot {
            queue: self.clone(),
        }
    }

    /// Requests waiting: a person's, and mapping's.
    pub fn waiting(&self) -> (usize, usize) {
        let s = self.lock();
        (s.person.len(), s.mapping.len())
    }

    fn release(&self) {
        let mut s = self.lock();
        s.running = s.running.saturating_sub(1);
        self.grant(&mut s);
    }

    /// Gives free places to those waiting: a person's request first, but for one of mapping's after
    /// every [`PERSON_RUN_MOST`] of a person's.
    fn grant(&self, s: &mut State) {
        while s.running < self.width() {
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
    #[test]
    fn a_model_that_stops_answering_is_not_asked_until_it_is_looked_at_again() {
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
        std::thread::sleep(Duration::from_millis(60));
        assert!(q.answers("decider"), "one request looks");
        assert!(!q.answers("decider"), "and only one");
        // It fails: marked for another while.
        q.heard("decider", false);
        assert!(!q.answers("decider"));
        std::thread::sleep(Duration::from_millis(60));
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
        let mut wait: Wait = Box::pin(async move { q.enter(lane).await });
        assert!(once(&mut wait).is_pending(), "the host is full");
        wait
    }

    /// S363, criterion 5: a person's request goes ahead of mapping's that waited longer, and mapping
    /// still advances: one of its requests after every few of a person's.
    #[tokio::test(flavor = "current_thread")]
    async fn a_persons_request_goes_ahead_of_mapping_and_mapping_still_advances() {
        let queue = HostQueue::new(1);
        let mut held = Some(queue.enter(Lane::Mapping).await);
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
        let held = queue.enter(Lane::Person).await;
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
        let mut free: Wait = Box::pin(async move { q.enter(Lane::Person).await });
        assert!(
            once(&mut free).is_ready(),
            "the place it never took is free"
        );
        assert_eq!(queue.waiting(), (0, 0));
    }
}
