//! One launch's state over time: given each read of the launching
//! terminal ([`LaunchScreen`]), what to publish and what to press. Pure:
//! the watcher reads, presses and publishes; this decides, with the
//! launch's timers.
//!
//! - A screen Yahui acts on (ready, an ask, the terminal needed) sets the
//!   state from any state that is not final; `starting` comes back only
//!   from `asking` (the ask answered or gone).
//! - The input box makes the launch `ready` only once every read for the
//!   launch's ready hold ([`READY_HOLD`]) showed it empty (or `unreadable`:
//!   a text-only read): at `ready` a waiting message is typed into whatever
//!   is in front, and an agent may draw a box for a moment before a startup
//!   dialog. The adapters read the boxes they know to be temporary as
//!   `starting` (Codex's composer while its app server starts); the hold
//!   guards against ones not yet seen. A box holding a draft, or a menu
//!   over it, keeps the launch `starting` (a dialog read as a draft never
//!   makes it `ready`): it ends in `launch_timeout` unless the empty box
//!   shows.
//! - An unrecognised screen unchanged for [`UNKNOWN_LIMIT`] while
//!   `starting` or `asking`: `screen_unknown` (not final). It never changes
//!   `ready` (the agent draws its turn) or a `needs_terminal`.
//! - [`START_LIMIT`] in `starting` (time in `asking` not counted):
//!   `launch_timeout` (not final).
//! - After the user declined an ask, the shell back ends the launch: it is
//!   removed, not `agent_exited`, whatever the agent's last frame still
//!   shows on the screen.
//! - A launch Yahui did not type (`adopted`: an agent the user started by
//!   hand, found waiting for its first message) is published only from when
//!   it first offers its input box (`ready`) or an ask (`asking`). It has no
//!   start limit and no unknown screen, and never needs the terminal (a
//!   sign-in or setup screen offers nothing); the shell back removes it. Until
//!   a message went in through it ([`Track::sent`]), reads that offer
//!   neither the box (a draft or a menu over it counts) nor an ask for
//!   [`LOST_HOLD`] remove it.

use super::adapter::LaunchScreen;
use std::time::{Duration, Instant};
use yahui_agents::screen::{Dialog, InputBox};
use yahui_protocol::agent::{LaunchReason, LaunchState, RequestId, ScreenDiagnosis};

/// How long a launch may be `starting` (asking time not counted).
pub const START_LIMIT: Duration = Duration::from_secs(30);
/// How long an unrecognised screen may stay unchanged while `starting` or
/// `asking`.
pub const UNKNOWN_LIMIT: Duration = Duration::from_secs(5);
/// How long the input box must stay up before the launch is `ready`.
pub const READY_HOLD: Duration = Duration::from_secs(1);
/// How long an adopted launch that offered something may offer nothing
/// before it is removed (a redraw, a dialog flashing by keep it).
pub const LOST_HOLD: Duration = Duration::from_secs(3);

/// The id of a launch's ask: the same while the same dialog is shown to
/// the same launch (as a bound agent's request id is per binding token).
pub fn ask_id(launch: &str, d: &Dialog) -> RequestId {
    let fp = format!("{launch}\u{1f}{}", d.fingerprint());
    RequestId::from(format!("rq_{}", yahui_agents::follower::short_hash(fp.as_bytes()).trim_start_matches('g')))
}

/// What to do after a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing changed.
    Keep,
    /// Publish this state (already the tracker's).
    Set(LaunchState),
    /// The launch ends: the user declined and the shell is back.
    Remove,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub state: LaunchState,
    /// When the command line was typed.
    started: Instant,
    /// Time spent in `asking` before the current stay.
    asked: Duration,
    asking_since: Option<Instant>,
    /// The unrecognised screen seen (hash), since when, and its line.
    unknown: Option<(u64, Instant, Option<String>)>,
    /// The user chose the ask's decline option.
    pub declined: bool,
    /// How long the input box must stay up before `ready`.
    hold: Duration,
    /// Since when every read showed the input box (not yet `ready`).
    ready_since: Option<Instant>,
    /// Yahui did not type the command line: an agent started by hand, found
    /// waiting for its first message.
    pub adopted: bool,
    /// The agent's own screen was there ([`Track::own_screen`]). An adopted
    /// launch is published since (it never needs the terminal: only its
    /// box or an ask count for it).
    own_screen: bool,
    /// A message went in through the launch (`launch.send`).
    pub sent: bool,
    /// Since when every read of an adopted launch that offered something
    /// offered nothing.
    lost_since: Option<Instant>,
}

impl Track {
    /// A launch typed at `now`, `ready` after `hold` of input box.
    pub fn new(now: Instant, hold: Duration) -> Track {
        Track {
            state: LaunchState::Starting,
            started: now,
            asked: Duration::ZERO,
            asking_since: None,
            unknown: None,
            declined: false,
            hold,
            ready_since: None,
            adopted: false,
            own_screen: false,
            sent: false,
            lost_since: None,
        }
    }

    /// A launch of an agent started by hand, found at `now`.
    pub fn adopted(now: Instant, hold: Duration) -> Track {
        Track { adopted: true, ..Track::new(now, hold) }
    }

    /// Whether the state is published (`Terminal.launch`): a launch Yahui
    /// typed always; an adopted one once it offered something.
    pub fn published(&self) -> bool {
        !self.adopted || self.own_screen
    }

    /// Whether the agent's own screen was there: the launch was `ready` (its
    /// input box held), `asking` (its startup ask) or `needs_terminal` for
    /// its sign-in or first-run setup. Only the agent draws these, so the
    /// agent ran, whatever process runs it.
    pub fn own_screen(&self) -> bool {
        self.own_screen
    }

    /// Time spent `starting` (or `asking`) since the line was typed, the
    /// time in `asking` left out.
    fn starting_for(&self, now: Instant) -> Duration {
        let asking = self.asking_since.map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
        now.saturating_duration_since(self.started).saturating_sub(self.asked + asking)
    }

    /// Moves to `next` (the asking clock follows).
    pub fn set(&mut self, next: LaunchState, now: Instant) {
        let was_asking = matches!(self.state, LaunchState::Asking { .. });
        let asking = matches!(next, LaunchState::Asking { .. });
        if was_asking && !asking {
            if let Some(s) = self.asking_since.take() {
                self.asked += now.saturating_duration_since(s);
            }
        }
        if asking && !was_asking {
            self.asking_since = Some(now);
        }
        if next == LaunchState::Ready {
            self.declined = false;
        }
        self.own_screen |= matches!(
            next,
            LaunchState::Ready | LaunchState::Asking { .. } | LaunchState::NeedsTerminal { reason: LaunchReason::SignedOut | LaunchReason::FirstRunSetup, .. }
        );
        self.state = next;
    }

    /// One read of the terminal: `seen` as the adapter read it, `hash` of
    /// the screen's text, `launch` the launch id (for the ask's id).
    pub fn see(&mut self, seen: LaunchScreen, hash: u64, launch: &str, now: Instant) -> Step {
        if self.state.is_final() {
            return Step::Keep;
        }
        if self.adopted {
            let offers = matches!(seen, LaunchScreen::Ready { .. } | LaunchScreen::Ask(_));
            if offers || !self.own_screen || self.sent {
                self.lost_since = None;
            } else if now.saturating_duration_since(*self.lost_since.get_or_insert(now)) >= LOST_HOLD {
                return Step::Remove;
            }
        }
        if !matches!(seen, LaunchScreen::Unknown { .. }) {
            self.unknown = None;
        }
        // The hold counts only reads of the empty box.
        let empty_box = matches!(seen, LaunchScreen::Ready { input: Some(InputBox::Empty | InputBox::Unreadable), .. });
        if !empty_box {
            self.ready_since = None;
        }
        let next = match seen {
            LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, .. } if self.declined || self.adopted => return Step::Remove,
            // Yahui did not type it: the user is at the terminal already.
            LaunchScreen::NeedsTerminal { .. } if self.adopted => None,
            LaunchScreen::NeedsTerminal { reason, detail } => Some(LaunchState::NeedsTerminal { reason, detail, overridable: reason.overridable(), diagnosis: None }),
            LaunchScreen::Ready { .. } if self.state == LaunchState::Ready => None,
            // A draft in the box, or a menu over it: not ready (a waiting
            // message would be typed into it); an ask before it is gone.
            LaunchScreen::Ready { .. } if !empty_box => matches!(self.state, LaunchState::Asking { .. }).then_some(LaunchState::Starting),
            LaunchScreen::Ready { .. } => {
                let since = *self.ready_since.get_or_insert(now);
                if now.saturating_duration_since(since) < self.hold {
                    // Not ready yet (and not timed out meanwhile); an ask
                    // shown before is gone.
                    if matches!(self.state, LaunchState::Asking { .. }) {
                        self.set(LaunchState::Starting, now);
                        return Step::Set(LaunchState::Starting);
                    }
                    return Step::Keep;
                }
                self.ready_since = None;
                Some(LaunchState::Ready)
            }
            LaunchScreen::Ask(a) => Some(LaunchState::Asking { ask: a.request(ask_id(launch, &a.dialog)) }),
            LaunchScreen::Starting => matches!(self.state, LaunchState::Asking { .. }).then_some(LaunchState::Starting),
            LaunchScreen::Unknown { detail, .. } => {
                if self.unknown.as_ref().is_none_or(|(h, _, _)| *h != hash) {
                    self.unknown = Some((hash, now, detail));
                }
                let (_, since, detail) = self.unknown.as_ref().expect("set above");
                let early = !self.adopted && matches!(self.state, LaunchState::Starting | LaunchState::Asking { .. });
                (early && now.saturating_duration_since(*since) >= UNKNOWN_LIMIT)
                    .then(|| LaunchState::NeedsTerminal { reason: LaunchReason::ScreenUnknown, detail: detail.clone(), overridable: LaunchReason::ScreenUnknown.overridable(), diagnosis: None })
            }
        };
        if let Some(n) = next {
            if n != self.state {
                self.set(n, now);
                return Step::Set(self.state.clone());
            }
        }
        self.timed_out(now)
    }

    /// What the unrecognised screen of a `screen_unknown` launch looked
    /// like (the watcher describes the read that set it): kept in the
    /// state and returned as the state to publish.
    pub fn diagnose(&mut self, d: ScreenDiagnosis) -> LaunchState {
        if let LaunchState::NeedsTerminal { reason: LaunchReason::ScreenUnknown, diagnosis, .. } = &mut self.state {
            *diagnosis = Some(d);
        }
        self.state.clone()
    }

    /// A read that failed (or one that showed neither the input box nor a
    /// state change): the input box is not seen held; the start limit (not
    /// for an adopted launch).
    pub fn timed_out(&mut self, now: Instant) -> Step {
        self.ready_since = None;
        if !self.adopted && self.state == LaunchState::Starting && self.starting_for(now) >= START_LIMIT {
            let detail = self.unknown.as_ref().and_then(|(_, _, d)| d.clone());
            self.set(LaunchState::NeedsTerminal { reason: LaunchReason::LaunchTimeout, detail, overridable: LaunchReason::LaunchTimeout.overridable(), diagnosis: None }, now);
            return Step::Set(self.state.clone());
        }
        Step::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_agents::launch::{Act, LaunchAsk, LaunchOption};
    use yahui_agents::screen::{Confirm, DialogKind, EscMeaning, ShownOption};
    use yahui_protocol::agent::{OptionKind, RequestKind, RequestSubject};

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A track whose input box counts at once (the hold has its own test).
    fn track(t0: Instant) -> Track {
        Track::new(t0, Duration::ZERO)
    }

    /// The empty input box.
    fn ready() -> LaunchScreen {
        LaunchScreen::Ready { input: Some(InputBox::Empty), dismiss: None }
    }

    fn unknown(d: &str) -> LaunchScreen {
        LaunchScreen::Unknown { why: "test", detail: Some(d.into()) }
    }

    fn ask() -> LaunchScreen {
        let opt = |l: &str| ShownOption { label: l.into(), digit: None, key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() };
        let dialog = Dialog {
            requester: None,
            kind: DialogKind::Other,
            title: "Accessing workspace:".into(),
            question: None,
            subject: vec!["Folder: /Users/example/app".into()],
            options: vec![opt("No, exit"), opt("Yes, I trust this folder")],
            selected: Some(0),
            chosen: None,
            on_submit: false,
            confirm: Confirm::Enter,
            horizontal: false,
            esc: EscMeaning::Unknown,
            progress: None,
            answer_in_terminal: None,
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            ends: None,
        };
        LaunchScreen::Ask(LaunchAsk {
            kind: RequestKind::Trust,
            title: "Accessing workspace".into(),
            message: None,
            subject: RequestSubject { paths: vec!["/Users/example/app".into()], ..Default::default() },
            options: vec![
                LaunchOption { id: "o1".into(), label: "No, exit".into(), kind: OptionKind::Decline, act: Act { choose: 0, then: None } },
                LaunchOption { id: "o2".into(), label: "Yes, I trust this folder".into(), kind: OptionKind::AllowAlways, act: Act { choose: 1, then: None } },
            ],
            dialog,
        })
    }

    fn exited() -> LaunchScreen {
        LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None }
    }

    #[test]
    fn starting_asking_starting_ready() {
        let t0 = Instant::now();
        let mut t = track(t0);
        assert_eq!(t.see(LaunchScreen::Starting, 1, "ln_1", t0), Step::Keep);
        let Step::Set(LaunchState::Asking { ask: a }) = t.see(ask(), 2, "ln_1", t0 + s(1)) else { panic!("{:?}", t.state) };
        assert_eq!(a.kind, RequestKind::Trust);
        assert_eq!(a.id, ask_id("ln_1", ask_dialog()), "the id is the launch's and the dialog's");
        assert_ne!(a.id, ask_id("ln_2", ask_dialog()));
        // The same dialog read again: nothing to publish.
        assert_eq!(t.see(ask(), 2, "ln_1", t0 + s(2)), Step::Keep);
        assert_eq!(t.see(LaunchScreen::Starting, 3, "ln_1", t0 + s(3)), Step::Set(LaunchState::Starting));
        assert_eq!(t.see(ready(),4, "ln_1", t0 + s(4)), Step::Set(LaunchState::Ready));
        // Ready stays through what the agent draws while it works.
        assert_eq!(t.see(unknown("Working"), 5, "ln_1", t0 + s(5)), Step::Keep);
        assert_eq!(t.see(unknown("Working"), 5, "ln_1", t0 + s(60)), Step::Keep);
        assert_eq!(t.see(LaunchScreen::Starting, 6, "ln_1", t0 + s(61)), Step::Keep);
    }

    fn ask_dialog() -> &'static Dialog {
        static D: std::sync::OnceLock<Dialog> = std::sync::OnceLock::new();
        D.get_or_init(|| match ask() {
            LaunchScreen::Ask(a) => a.dialog,
            _ => unreachable!(),
        })
    }

    /// An input box drawn for a moment before a startup dialog is not
    /// `ready`: the launch is `ready` once every read for the hold showed
    /// the input box, so no waiting message is typed into the dialog.
    #[test]
    fn the_input_box_must_hold_before_ready() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(READY_HOLD, ms(1000));
        let mut t = Track::new(t0, READY_HOLD);
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(400)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(900)), Step::Keep);
        assert_eq!(t.state, LaunchState::Starting);
        assert!(matches!(t.see(ask(), 2, "l", t0 + ms(1300)), Step::Set(LaunchState::Asking { .. })));
        // The ask gone (answered in the terminal): starting, the hold anew.
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(2000)), Step::Set(LaunchState::Starting));
        // Another screen in between restarts the hold.
        assert_eq!(t.see(LaunchScreen::Starting, 3, "l", t0 + ms(2600)), Step::Keep);
        let from = t0 + ms(2800);
        assert_eq!(t.see(ready(), 1, "l", from), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", from + READY_HOLD - ms(1)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", from + READY_HOLD), Step::Set(LaunchState::Ready));

        // A failed read restarts it too.
        let mut t = Track::new(t0, READY_HOLD);
        assert_eq!(t.see(ready(), 1, "l", t0), Step::Keep);
        assert_eq!(t.timed_out(t0 + s(1)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + s(2)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + READY_HOLD + s(1)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + READY_HOLD + s(2)), Step::Set(LaunchState::Ready));

        // An input box held across the start limit is not a timeout.
        let mut t = Track::new(t0, READY_HOLD);
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(29_600)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(30_200)), Step::Keep);
        assert_eq!(t.see(ready(), 1, "l", t0 + ms(29_600) + READY_HOLD), Step::Set(LaunchState::Ready));
    }

    #[test]
    fn the_start_limit_leaves_asking_time_out() {
        let t0 = Instant::now();
        let mut t = track(t0);
        assert_eq!(t.see(LaunchScreen::Starting, 1, "l", t0 + s(10)), Step::Keep);
        assert!(matches!(t.see(ask(), 2, "l", t0 + s(10)), Step::Set(_)));
        // Ten minutes asking: no timeout.
        assert_eq!(t.see(ask(), 2, "l", t0 + s(610)), Step::Keep);
        assert_eq!(t.see(LaunchScreen::Starting, 3, "l", t0 + s(611)), Step::Set(LaunchState::Starting));
        assert_eq!(t.timed_out(t0 + s(630)), Step::Keep, "10 s + 19 s starting");
        assert_eq!(
            t.timed_out(t0 + s(631)),
            Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::LaunchTimeout, detail: None, overridable: true, diagnosis: None })
        );
        // Not final: the input box still makes it ready.
        assert_eq!(t.see(ready(),4, "l", t0 + s(700)), Step::Set(LaunchState::Ready));
    }

    #[test]
    fn an_unknown_screen_unchanged_for_five_seconds() {
        let t0 = Instant::now();
        let mut t = track(t0);
        assert_eq!(t.see(unknown("Loading"), 1, "l", t0), Step::Keep);
        // A screen still changing restarts the wait.
        assert_eq!(t.see(unknown("Loading."), 2, "l", t0 + s(4)), Step::Keep);
        assert_eq!(t.see(unknown("Loading."), 2, "l", t0 + s(8)), Step::Keep);
        assert_eq!(
            t.see(unknown("Loading."), 2, "l", t0 + s(9)),
            Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::ScreenUnknown, detail: Some("Loading.".into()), overridable: true, diagnosis: None })
        );
        assert_eq!(t.see(ready(),3, "l", t0 + s(10)), Step::Set(LaunchState::Ready));
    }

    #[test]
    fn the_shell_back_after_a_decline_removes_the_launch() {
        let t0 = Instant::now();
        let mut t = track(t0);
        t.see(ask(), 1, "l", t0);
        t.declined = true;
        t.set(LaunchState::Starting, t0 + s(1));
        assert_eq!(t.see(exited(), 2, "l", t0 + s(2)), Step::Remove);

        // Without a decline the agent exited: final.
        let mut t = track(t0);
        t.see(ready(),1, "l", t0);
        assert_eq!(t.see(exited(), 2, "l", t0 + s(1)), Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None, overridable: false, diagnosis: None }));
        assert!(t.state.is_final());
        assert_eq!(t.see(ready(),3, "l", t0 + s(2)), Step::Keep, "final: only a new launch replaces it");
    }

    #[test]
    fn needs_terminal_until_the_input_box() {
        let t0 = Instant::now();
        let mut t = track(t0);
        let signed_out = LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, detail: Some("Select login method:".into()) };
        assert!(matches!(t.see(signed_out, 1, "l", t0), Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::SignedOut, .. })));
        // The user signs in in the terminal: screens Yahui does not know.
        assert_eq!(t.see(unknown("Paste code here"), 2, "l", t0 + s(1)), Step::Keep);
        assert_eq!(t.see(unknown("Paste code here"), 2, "l", t0 + s(100)), Step::Keep);
        assert_eq!(t.timed_out(t0 + s(100)), Step::Keep);
        assert_eq!(t.see(ready(),3, "l", t0 + s(101)), Step::Set(LaunchState::Ready));
        let nf = LaunchScreen::NeedsTerminal { reason: LaunchReason::CommandNotFound, detail: Some("zsh: command not found: claude".into()) };
        let mut t = track(t0);
        assert!(matches!(t.see(nf, 1, "l", t0), Step::Set(_)));
        assert!(t.state.is_final());
    }

    /// Only the agent draws its input box, its asks, its sign-in and its
    /// first-run setup: each makes the launch's screen the agent's own (the
    /// shell alone in front ends the launch from then on). An unrecognised
    /// screen and a timeout do not. Before: a sign-in or first-run screen
    /// did not count.
    #[test]
    fn the_agents_own_screens() {
        let t0 = Instant::now();
        for reason in [LaunchReason::SignedOut, LaunchReason::FirstRunSetup] {
            let mut t = track(t0);
            assert!(!t.own_screen());
            assert!(matches!(t.see(LaunchScreen::NeedsTerminal { reason, detail: None }, 1, "l", t0), Step::Set(_)));
            assert!(t.own_screen(), "{reason:?}");
        }
        for seen in [ask(), ready()] {
            let mut t = track(t0);
            assert!(matches!(t.see(seen, 1, "l", t0), Step::Set(_)));
            assert!(t.own_screen(), "{:?}", t.state);
        }
        let mut t = track(t0);
        assert_eq!(t.see(unknown("Loading"), 1, "l", t0), Step::Keep);
        assert!(matches!(t.see(unknown("Loading"), 1, "l", t0 + UNKNOWN_LIMIT), Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::ScreenUnknown, .. })));
        assert!(!t.own_screen());
        let mut t = track(t0);
        assert!(matches!(t.timed_out(t0 + START_LIMIT), Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::LaunchTimeout, .. })));
        assert!(!t.own_screen());
    }

    /// A box holding a draft (a startup dialog read as one) or a menu over
    /// it never makes the launch `ready`, however long it shows: a waiting
    /// message would be typed into whatever is in front. The launch stays
    /// `starting` (an ask before it gone) and ends in `launch_timeout`; the
    /// empty box held makes it `ready` still. Before: `ready` after the
    /// hold.
    #[test]
    fn a_draft_held_one_second_does_not_make_the_launch_ready() {
        let t0 = Instant::now();
        for input in [Some(InputBox::Draft), None] {
            let seen = || LaunchScreen::Ready { input, dismiss: None };
            let mut t = Track::new(t0, READY_HOLD);
            assert_eq!(t.see(seen(), 1, "l", t0), Step::Keep, "{input:?}");
            assert_eq!(t.see(seen(), 1, "l", t0 + READY_HOLD), Step::Keep, "{input:?}");
            assert_eq!(t.see(seen(), 1, "l", t0 + s(10)), Step::Keep, "{input:?}");
            assert_eq!(t.state, LaunchState::Starting, "{input:?}");
            assert!(matches!(t.see(ask(), 2, "l", t0 + s(11)), Step::Set(LaunchState::Asking { .. })));
            assert_eq!(t.see(seen(), 1, "l", t0 + s(12)), Step::Set(LaunchState::Starting), "{input:?}");
            assert_eq!(
                t.see(seen(), 1, "l", t0 + s(13) + START_LIMIT),
                Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::LaunchTimeout, detail: None, overridable: true, diagnosis: None }),
                "{input:?}"
            );
            let empty = || LaunchScreen::Ready { input: Some(InputBox::Empty), dismiss: None };
            assert_eq!(t.see(empty(), 3, "l", t0 + s(50)), Step::Keep);
            assert_eq!(t.see(empty(), 3, "l", t0 + s(50) + READY_HOLD), Step::Set(LaunchState::Ready));
        }
    }

    /// An agent started by hand: nothing is published until its input box
    /// has held or it asks; no unknown screen, no timeout, no sign-in card;
    /// a draft or a menu over the box still offers it; anything else for
    /// `LOST_HOLD` removes it, unless a message went in through it; the
    /// agent's end removes it, never `agent_exited`.
    #[test]
    fn an_adopted_launch_offers_only_its_box_or_an_ask() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut t = Track::adopted(t0, READY_HOLD);
        assert!(!t.published());
        assert_eq!(t.see(unknown("Loading"), 1, "l", t0), Step::Keep);
        assert_eq!(t.see(unknown("Loading"), 1, "l", t0 + s(60)), Step::Keep);
        assert_eq!(t.timed_out(t0 + s(61)), Step::Keep);
        let signed_out = LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, detail: None };
        assert_eq!(t.see(signed_out, 2, "l", t0 + s(62)), Step::Keep);
        assert_eq!((t.state.clone(), t.published()), (LaunchState::Starting, false));
        assert_eq!(t.see(ready(), 3, "l", t0 + s(63)), Step::Keep, "the hold");
        assert_eq!(t.see(ready(), 3, "l", t0 + s(63) + READY_HOLD), Step::Set(LaunchState::Ready));
        assert!(t.published());
        let from = t0 + s(70);
        for input in [Some(InputBox::Draft), None] {
            assert_eq!(t.see(LaunchScreen::Ready { input, dismiss: None }, 4, "l", from + LOST_HOLD * 2), Step::Keep, "{input:?}");
        }
        assert_eq!(t.see(unknown("Working"), 5, "l", from + LOST_HOLD * 2), Step::Keep);
        assert_eq!(t.see(unknown("Working"), 5, "l", from + LOST_HOLD * 3 - ms(1)), Step::Keep);
        assert_eq!(t.see(ready(), 3, "l", from + LOST_HOLD * 3), Step::Keep, "back: the hold starts again");
        assert_eq!(t.see(LaunchScreen::Starting, 6, "l", from + LOST_HOLD * 4), Step::Keep);
        assert_eq!(t.see(LaunchScreen::Starting, 6, "l", from + LOST_HOLD * 5), Step::Remove);

        // A message went in: it stays while the agent works; its end removes it.
        let mut t = Track::adopted(t0, Duration::ZERO);
        assert_eq!(t.see(ready(), 1, "l", t0), Step::Set(LaunchState::Ready));
        t.sent = true;
        assert_eq!(t.see(unknown("Working"), 2, "l", t0 + s(1)), Step::Keep);
        assert_eq!(t.see(unknown("Working"), 2, "l", t0 + s(600)), Step::Keep);
        assert_eq!(t.see(exited(), 3, "l", t0 + s(601)), Step::Remove);

        // An ask is offered; answered, `starting` is published until the box.
        let mut t = Track::adopted(t0, Duration::ZERO);
        assert!(matches!(t.see(ask(), 1, "l", t0), Step::Set(LaunchState::Asking { .. })));
        t.set(LaunchState::Starting, t0 + s(1));
        assert!(t.published());
        assert_eq!(t.see(ready(), 2, "l", t0 + s(2)), Step::Set(LaunchState::Ready));
    }
}
