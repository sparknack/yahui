//! The order in which a machine's agent watches ask for their snapshots
//! (03.03 §8.2), every time they ask: the first load, after the machine's
//! connection comes back, after its route moves. The focused
//! conversation's watch first, then the other visible ones', then the rest
//! in the order they were first asked for.
//!
//! A watch that has not asked yet holds back every watch after it in that
//! order on the same machine, so the requests of one class go out in order.
//! A watch that has asked holds back the lower classes until it has its
//! answer (its snapshot or a failure) or for [`HEAD_START`], whichever comes
//! first: a higher class gets a head start, never the machine to itself. A
//! watch in the pause after a failure of its own holds back nothing (the
//! watch loop decides which pauses those are).
//!
//! What is focused and visible is what the app said last
//! ([`crate::Client::set_visible_conversations`]); nothing said, every
//! watch is in the last class and the order is the request order.
//!
//! So only the first waiting watch of a machine may ask. Each machine keeps
//! its waiting watches sorted by class and first request, and its asked
//! ones by class; each watch keeps its class. A change looks at the machine
//! it is on and wakes only that machine's first waiting watch: a turn costs
//! a lookup, not a pass over every watch.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;
use yahui_protocol::{ConversationId, MachineId};

/// A conversation on a machine.
pub type ConversationKey = (MachineId, ConversationId);

/// How long a watch that has asked and has no answer yet holds back the
/// lower classes.
pub(crate) const HEAD_START: Duration = Duration::from_secs(3);

/// 0: the focused conversation, 1: another visible one, 2: the rest.
type Class = u8;
const CLASSES: usize = 3;

/// Where a watch stands in its machine's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Needs a snapshot and has not asked yet (also in the pause after its
    /// connection closed under it): holds back every watch after it.
    Waiting,
    /// Asked at this instant, no answer yet: holds back the lower classes
    /// for [`HEAD_START`].
    Asked(Instant),
    /// Has its snapshot, or failed and pauses: holds back nothing.
    Settled,
}

impl Phase {
    /// Whether it holds back any watch at `now`.
    fn holds(self, now: Instant) -> bool {
        match self {
            Phase::Waiting => true,
            Phase::Asked(at) => now < at + HEAD_START,
            Phase::Settled => false,
        }
    }
}

struct Entry {
    key: ConversationKey,
    /// From what the app said last.
    class: Class,
    phase: Phase,
    /// Rung when it may have its turn now; its waiting ask listens.
    bell: watch::Sender<()>,
}

/// One machine's watches by where they stand.
#[derive(Default)]
struct Machine {
    /// How many watches it has (kept while it has any).
    watches: usize,
    /// The waiting ones by class, then first request: the first may ask.
    waiting: BTreeSet<(Class, u64)>,
    /// The asked ones without an answer, per class, by when they asked.
    asked: [BTreeSet<(Instant, u64)>; CLASSES],
}

/// Whether a watch may ask now.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Go,
    /// Held back: until a change in the order, and at the latest until this
    /// instant (when the head starts of the higher classes end).
    Held(Option<Instant>),
    /// The order does not know it (it ended): it never asks.
    Gone,
}

#[derive(Default)]
struct State {
    next: u64,
    watches: HashMap<u64, Entry>,
    machines: HashMap<MachineId, Machine>,
    /// The watches of each conversation (two panes may watch one).
    by_key: HashMap<ConversationKey, Vec<u64>>,
    focused: Option<ConversationKey>,
    visible: HashSet<ConversationKey>,
    /// How many turns were decided.
    #[cfg(test)]
    decided: usize,
}

impl State {
    fn class(&self, key: &ConversationKey) -> Class {
        if self.focused.as_ref() == Some(key) {
            0
        } else if self.visible.contains(key) {
            1
        } else {
            2
        }
    }

    /// Whether watch `id` may ask at `now`.
    fn turn(&mut self, id: u64, now: Instant) -> Turn {
        #[cfg(test)]
        {
            self.decided += 1;
        }
        let Some(me) = self.watches.get(&id) else { return Turn::Gone };
        let m = &self.machines[&me.key.0];
        if m.waiting.range(..(me.class, id)).next().is_some() {
            return Turn::Held(None);
        }
        // The latest request of each higher class ends its class's head start last.
        let until = m.asked[..me.class as usize]
            .iter()
            .filter_map(|a| a.last())
            .map(|(at, _)| *at + HEAD_START)
            .filter(|end| now < *end)
            .max();
        match until {
            None => Turn::Go,
            Some(t) => Turn::Held(Some(t)),
        }
    }

    /// Moves watch `id` to `class` and `phase` in its machine's order;
    /// returns its machine and its phase before (`None`: not known).
    fn place(&mut self, id: u64, class: Class, phase: Phase) -> Option<(MachineId, Phase)> {
        let e = self.watches.get_mut(&id)?;
        let (was_class, was) = (std::mem::replace(&mut e.class, class), std::mem::replace(&mut e.phase, phase));
        let m = self.machines.get_mut(&e.key.0).expect("a watch's machine");
        match was {
            Phase::Waiting => m.waiting.remove(&(was_class, id)),
            Phase::Asked(at) => m.asked[was_class as usize].remove(&(at, id)),
            Phase::Settled => false,
        };
        match phase {
            Phase::Waiting => m.waiting.insert((class, id)),
            Phase::Asked(at) => m.asked[class as usize].insert((at, id)),
            Phase::Settled => false,
        };
        Some((e.key.0.clone(), was))
    }

    /// [`State::place`] in its own class.
    fn set_phase(&mut self, id: u64, phase: Phase) -> Option<(MachineId, Phase)> {
        let class = self.watches.get(&id)?.class;
        self.place(id, class, phase)
    }

    /// Wakes `machine`'s first waiting watch, the only one that may ask.
    fn ring(&self, machine: &MachineId) {
        if let Some((_, id)) = self.machines.get(machine).and_then(|m| m.waiting.first()) {
            self.watches[id].bell.send_replace(());
        }
    }
}

/// Every agent watch of a client, in its machine's order.
///
/// Locks: `st` is taken by the app's thread ([`WatchOrder::show`]) and by
/// the watches' tasks, with no other lock held; under it only `writing` and
/// the watches' bells are taken (`st`, then `writing`). The client state's
/// lock is never taken under either (a watch reads its route before it
/// takes `st`), and the client never takes these while it holds its own.
#[derive(Default)]
pub(crate) struct WatchOrder {
    st: Mutex<State>,
    /// Held from a watch's turn until its request is written, so requests
    /// go out in the order their turns came; under it only the
    /// connection's own locks are taken.
    writing: Mutex<()>,
}

impl WatchOrder {
    /// A new watch of `key`, last in the order of first requests; it has to
    /// ask.
    pub(crate) fn add(&self, key: ConversationKey) -> u64 {
        let mut st = self.st.lock().unwrap();
        st.next += 1;
        let id = st.next;
        let class = st.class(&key);
        let m = st.machines.entry(key.0.clone()).or_default();
        m.watches += 1;
        m.waiting.insert((class, id));
        st.by_key.entry(key.clone()).or_default().push(id);
        st.watches.insert(id, Entry { key, class, phase: Phase::Waiting, bell: watch::channel(()).0 });
        id
    }

    /// Watch `id` ended: it never asks again (an ask under way returns).
    pub(crate) fn remove(&self, id: u64) {
        let mut st = self.st.lock().unwrap();
        let Some((machine, was)) = st.set_phase(id, Phase::Settled) else { return };
        let e = st.watches.remove(&id).expect("known");
        if let Some(ids) = st.by_key.get_mut(&e.key) {
            ids.retain(|x| *x != id);
            if ids.is_empty() {
                st.by_key.remove(&e.key);
            }
        }
        let m = st.machines.get_mut(&machine).expect("a watch's machine");
        m.watches -= 1;
        if m.watches == 0 {
            st.machines.remove(&machine);
        } else if was.holds(Instant::now()) {
            st.ring(&machine);
        }
    }

    /// Watch `id` needs a snapshot and has not asked yet. Holding back more
    /// than before lets no watch go: nobody is woken.
    pub(crate) fn wait(&self, id: u64) {
        self.st.lock().unwrap().set_phase(id, Phase::Waiting);
    }

    /// Watch `id` has its answer (its snapshot, or a failure): it holds back
    /// nothing now.
    pub(crate) fn settle(&self, id: u64) {
        let mut st = self.st.lock().unwrap();
        if let Some((machine, was)) = st.set_phase(id, Phase::Settled) {
            if was.holds(Instant::now()) {
                st.ring(&machine);
            }
        }
    }

    /// What the user sees now: the focused conversation and the others on
    /// screen. Kept until the next call; the same values again change
    /// nothing and wake nobody.
    pub(crate) fn show(&self, focused: Option<ConversationKey>, visible: Vec<ConversationKey>) {
        let visible: HashSet<ConversationKey> = visible.into_iter().collect();
        let mut st = self.st.lock().unwrap();
        if st.focused == focused && st.visible == visible {
            return;
        }
        // Only the conversations said before or now can change class.
        let said: HashSet<ConversationKey> = st.focused.iter().chain(&st.visible).chain(focused.iter()).chain(&visible).cloned().collect();
        st.focused = focused;
        st.visible = visible;
        let mut machines = HashSet::new();
        for key in said {
            let class = st.class(&key);
            for id in st.by_key.get(&key).cloned().unwrap_or_default() {
                let e = &st.watches[&id];
                if e.class != class {
                    let phase = e.phase;
                    st.place(id, class, phase);
                    machines.insert(key.0.clone());
                }
            }
        }
        for m in &machines {
            st.ring(m);
        }
    }

    /// A machine that had no route has one now: the watches waiting for it
    /// look again.
    pub(crate) fn route_appeared(&self) {
        let st = self.st.lock().unwrap();
        for m in st.machines.keys() {
            st.ring(m);
        }
    }

    /// Waits for watch `id`'s turn, then writes its request in it and marks
    /// it asked. `route` gives the connection to ask on (`None`: the machine
    /// has no route now, and the watch waits until one appears or the order
    /// changes); `write` writes the request on it. Requests written in their
    /// turns go out in the order. `None`: the order does not know `id` (the
    /// watch ended); nothing was written.
    pub(crate) async fn ask<C, T>(&self, id: u64, mut route: impl FnMut() -> Option<C>, write: impl FnOnce(C) -> T) -> Option<T> {
        // Rung from here on: a change after the look below wakes it.
        let mut bell = self.st.lock().unwrap().watches.get(&id)?.bell.subscribe();
        loop {
            let until = match route() {
                None => None,
                Some(conn) => {
                    let mut st = self.st.lock().unwrap();
                    let now = Instant::now();
                    match st.turn(id, now) {
                        Turn::Gone => return None,
                        Turn::Held(until) => until,
                        Turn::Go => {
                            let (machine, _) = st.set_phase(id, Phase::Asked(now)).expect("known");
                            let writing = self.writing.lock().unwrap();
                            // The watch after it may go (its class at once, a
                            // lower one after the head start).
                            st.ring(&machine);
                            drop(st);
                            let t = write(conn);
                            drop(writing);
                            return Some(t);
                        }
                    }
                }
            };
            let rung = match until {
                Some(t) => tokio::time::timeout_at(t, bell.changed()).await.unwrap_or(Ok(())),
                None => bell.changed().await,
            };
            // Its bell is gone with it: the watch ended.
            if rung.is_err() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(m: &str, c: &str) -> ConversationKey {
        (MachineId::from(m), ConversationId::from(c))
    }

    impl WatchOrder {
        fn turn_now(&self, id: u64) -> Turn {
            self.st.lock().unwrap().turn(id, Instant::now())
        }

        fn may_ask(&self, id: u64) -> bool {
            self.turn_now(id) == Turn::Go
        }

        fn set(&self, id: u64, phase: Phase) {
            self.st.lock().unwrap().set_phase(id, phase).unwrap();
        }

        /// What watch `id`'s ask would hear.
        fn bell(&self, id: u64) -> watch::Receiver<()> {
            self.st.lock().unwrap().watches[&id].bell.subscribe()
        }
    }

    /// Who may ask, by hand: the classes, the order of first requests
    /// within a class, an answer or a failure releasing the next, the head
    /// start of a class that asked, and another machine never in the way.
    #[tokio::test(start_paused = true)]
    async fn a_watch_asks_after_the_higher_classes_answered_and_after_the_earlier_ones_of_its_class() {
        let o = WatchOrder::default();
        let b1 = o.add(key("machine-a", "b1"));
        let b2 = o.add(key("machine-a", "b2"));
        let v = o.add(key("machine-a", "v"));
        let f = o.add(key("machine-a", "f"));
        let other = o.add(key("machine-b", "x"));
        // Nothing said: the order of first requests.
        assert_eq!([b1, b2, v, f, other].map(|id| o.may_ask(id)), [true, false, false, false, true]);
        o.show(Some(key("machine-a", "f")), vec![key("machine-a", "v"), key("machine-a", "f")]);
        assert_eq!([b1, b2, v, f].map(|id| o.may_ask(id)), [false, false, false, true]);
        // Asked: the visible one waits for its answer, at most the head start.
        let asked = Instant::now();
        o.set(f, Phase::Asked(asked));
        assert_eq!(o.turn_now(v), Turn::Held(Some(asked + HEAD_START)));
        assert_eq!([b1, b2].map(|id| o.may_ask(id)), [false, false]);
        // Failed (pausing): released.
        o.settle(f);
        assert_eq!([b1, b2, v].map(|id| o.may_ask(id)), [false, false, true]);
        // Waiting again after its pause: it goes first again.
        o.wait(f);
        assert_eq!([b1, b2, v, f].map(|id| o.may_ask(id)), [false, false, false, true]);
        o.settle(f);
        o.set(v, Phase::Asked(Instant::now()));
        assert_eq!([b1, b2].map(|id| o.may_ask(id)), [false, false]);
        // The head start is over: the rest asks without waiting for it.
        tokio::time::advance(HEAD_START).await;
        assert_eq!([b1, b2].map(|id| o.may_ask(id)), [true, false]);
        o.settle(v);
        // Within the rest: b2 after b1 asked, not after its answer.
        o.set(b1, Phase::Asked(Instant::now()));
        assert!(o.may_ask(b2));
        // A watch that ended holds back nothing, and never asks.
        o.wait(b1);
        assert!(!o.may_ask(b2));
        o.remove(b1);
        assert!(o.may_ask(b2));
        assert_eq!(o.turn_now(b1), Turn::Gone);
    }

    /// A change wakes only the watch that may go now: a watch that starts
    /// waiting wakes nobody, nor a watch that settles while it held nothing,
    /// nor the app saying again what it said last (in any order). A change
    /// that can let a watch go wakes the first waiting one of that machine,
    /// and only it.
    #[test]
    fn a_change_wakes_only_the_first_waiting_watch_of_its_machine() {
        let o = WatchOrder::default();
        let a = o.add(key("machine-a", "a"));
        let b = o.add(key("machine-a", "b"));
        let c = o.add(key("machine-a", "c"));
        let other = o.add(key("machine-b", "x"));
        let mut bells = [a, b, c, other].map(|id| o.bell(id));
        // Which bells rang since the last look (the bell of a watch that ended: none).
        let mut rung = || {
            bells
                .iter_mut()
                .map(|r| {
                    let rang = r.has_changed().unwrap_or(false);
                    r.borrow_and_update();
                    rang
                })
                .collect::<Vec<_>>()
        };
        o.wait(a);
        o.wait(b);
        assert_eq!(rung(), [false; 4], "a watch that starts waiting holds back more, lets none go");
        o.show(Some(key("machine-a", "b")), vec![key("machine-a", "a"), key("machine-a", "b")]);
        assert_eq!(rung(), [false, true, false, false], "the new focus is the first of its machine");
        o.show(Some(key("machine-a", "b")), vec![key("machine-a", "b"), key("machine-a", "a")]);
        assert_eq!(rung(), [false; 4], "the same focus and screen again");
        o.settle(b);
        assert_eq!(rung(), [true, false, false, false], "a waiting watch that settles lets the next go");
        o.settle(b);
        o.remove(b);
        assert_eq!(rung(), [false; 4], "a settled watch held nothing back");
        o.remove(a);
        assert_eq!(rung(), [false, false, true, false], "a waiting watch that ends lets the next go");
        o.route_appeared();
        assert_eq!(rung(), [false, false, true, true], "a route: the first of each machine looks again");
    }

    /// A wake-up decides the turn of the watch that may go, not of every
    /// waiting watch: a machine's watches that waited for a route ask in
    /// their order once it appears, with about one decision each (not one
    /// per waiting watch at every wake-up, W² in all).
    #[tokio::test(start_paused = true)]
    async fn watches_that_waited_for_a_route_ask_in_order_with_about_one_decision_each() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        const W: usize = 64;
        let o = Arc::new(WatchOrder::default());
        let routed = Arc::new(AtomicBool::new(false));
        let ids: Vec<u64> = (0..W).map(|i| o.add(key("machine-a", &format!("c{i}")))).collect();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for &id in &ids {
            let (o, routed, tx) = (o.clone(), routed.clone(), tx.clone());
            tokio::spawn(async move {
                o.ask(id, || routed.load(Ordering::SeqCst).then_some(()), |()| tx.send(id).unwrap()).await;
            });
        }
        // Every watch finds no route and waits.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(o.st.lock().unwrap().decided, 0);
        routed.store(true, Ordering::SeqCst);
        o.route_appeared();
        let mut asked = Vec::new();
        for _ in 0..W {
            asked.push(rx.recv().await.unwrap());
        }
        assert_eq!(asked, ids, "in the order of first requests");
        let decided = o.st.lock().unwrap().decided;
        assert!(decided <= 2 * W, "{decided} turns decided for {W} watches");
    }
}
