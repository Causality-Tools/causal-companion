//! One bounded queue a decision host (S363, ADR 0125): the requests a host answers at once are capped,
//! and those that wait do so in two lanes. A person's question goes ahead of mapping; mapping still
//! advances, one request after every few of a person's; and a request given up while it waits, by a
//! Stop or a deadline, leaves the queue and takes no place.
//!
//! The queue is the process's, by the host's address, so every client of a host shares it whichever
//! routes it was built from. Admission by tokens, a breaker when the host fails and a queue of its own
//! for Locate are not built.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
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

type Waiter = (u64, oneshot::Sender<()>);

#[derive(Default)]
struct State {
    running: usize,
    person: VecDeque<Waiter>,
    mapping: VecDeque<Waiter>,
    /// A person's requests let through in a row while mapping waited.
    person_run: usize,
    next: u64,
}

/// One host's queue.
pub struct HostQueue {
    width: usize,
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
        Arc::new(HostQueue {
            width: width.max(1),
            state: Mutex::default(),
        })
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
            if s.running < self.width {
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
        while s.running < self.width {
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
