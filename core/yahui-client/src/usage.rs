//! Account usage (docs/03-agents/03.03 §7.2): the newest
//! rate-limit reading of each provider, from every conversation this client
//! watches. Rate limits belong to the agent's account, not to a pane, so the
//! app draws them once (the sidebar footer's usage meter) from here instead
//! of reading each conversation's `info.rate_limits`.
//!
//! A provider is an agent kind on one machine: a login lives in the
//! machine's agent configuration, and two machines can be signed in to
//! different accounts. Of the readings offered for a provider the one
//! observed last wins (`observed_at`, compared as time): a second pane's
//! snapshot of an older session never replaces a newer reading. Each reading
//! keeps its conversation's `info.account` (when the agent names one), so the
//! app can show one meter for an account read on several machines.
//!
//! An agent kind with an account usage assignment
//! ([`crate::account_usage`]) is left out of [`crate::Client::usage`]: its
//! meter comes from the assigned machine's tokscale reading instead.

use std::collections::BTreeMap;
use yahui_protocol::agent::{ConversationState, RateLimitWindow};
use yahui_protocol::MachineId;

/// The newest reading of one provider (an agent kind on one machine).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderUsage {
    pub machine: MachineId,
    /// The conversations' agent kind ([`AgentOrigin::kind`]).
    pub agent: String,
    /// The reading's conversation's `info.account`: the same key on two
    /// machines is the same account.
    pub account: Option<String>,
    /// The windows as the source gave them, in its order.
    pub windows: Vec<RateLimitWindow>,
    /// When the reading was taken: the latest `observed_at` of its windows.
    pub observed_at: Option<String>,
}

struct Reading {
    account: Option<String>,
    windows: Vec<RateLimitWindow>,
    observed_at: Option<String>,
    at_ms: Option<i64>,
}

/// The readings by provider. Bounded by the providers of the watched
/// conversations (a few per machine).
#[derive(Default)]
pub(crate) struct UsageBook {
    by: BTreeMap<(MachineId, String), Reading>,
}

impl UsageBook {
    /// A conversation's `info.rate_limits`; true when the book changed. No
    /// windows: nothing to learn. An older reading than the kept one, or the
    /// same again, changes nothing; one without any time never replaces one
    /// with a time.
    pub(crate) fn offer(
        &mut self,
        machine: &MachineId,
        agent: &str,
        account: Option<&str>,
        windows: &[RateLimitWindow],
    ) -> bool {
        if windows.is_empty() {
            return false;
        }
        let newest = windows
            .iter()
            .filter_map(|w| {
                w.observed_at
                    .as_deref()
                    .and_then(|s| unix_ms(s).map(|ms| (ms, s)))
            })
            .max_by_key(|(ms, _)| *ms);
        let at_ms = newest.map(|(ms, _)| ms);
        let observed_at = newest.map(|(_, s)| s.to_owned());
        let key = (machine.clone(), agent.to_owned());
        if let Some(kept) = self.by.get(&key) {
            let newer = match (at_ms, kept.at_ms) {
                (Some(n), Some(k)) => n > k,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => kept.windows != windows || kept.account.as_deref() != account,
            };
            if !newer {
                return false;
            }
        }
        self.by.insert(
            key,
            Reading {
                account: account.map(str::to_owned),
                windows: windows.to_vec(),
                observed_at,
                at_ms,
            },
        );
        true
    }

    /// Every provider's reading, by machine, then agent kind.
    pub(crate) fn list(&self) -> Vec<ProviderUsage> {
        self.by
            .iter()
            .map(|((machine, agent), r)| ProviderUsage {
                machine: machine.clone(),
                agent: agent.clone(),
                account: r.account.clone(),
                windows: r.windows.clone(),
                observed_at: r.observed_at.clone(),
            })
            .collect()
    }

    /// Drops a removed machine's readings; true when there were any.
    pub(crate) fn forget(&mut self, machine: &MachineId) -> bool {
        let before = self.by.len();
        self.by.retain(|(m, _), _| m != machine);
        self.by.len() != before
    }
}

/// `list` without the agent kinds in `kinds` (those with an account usage
/// assignment: their meters come from [`crate::account_usage`], so each
/// agent kind has one source for its meter, never two).
pub(crate) fn without_kinds(list: Vec<ProviderUsage>, kinds: &[String]) -> Vec<ProviderUsage> {
    list.into_iter()
        .filter(|p| !kinds.iter().any(|k| k == &p.agent))
        .collect()
}

/// What a watched conversation tells the book: its agent kind, its account
/// and its rate limits (empty: none reported).
pub(crate) fn reading(s: &ConversationState) -> (String, Option<String>, Vec<RateLimitWindow>) {
    (
        s.conversation().agent.kind.clone(),
        s.info().account.clone(),
        s.info().rate_limits.clone(),
    )
}

/// RFC 3339 (`YYYY-MM-DDTHH:MM:SS[.f](Z|±HH:MM)`) → milliseconds since the
/// epoch; `None` for anything else.
pub(crate) fn unix_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (y, mo, d, h, mi, sec) = (
        num(0..4)?,
        num(5..7)?,
        num(8..10)?,
        num(11..13)?,
        num(14..16)?,
        num(17..19)?,
    );
    let mut rest = &s[19..];
    let mut frac_ms = 0;
    if let Some(f) = rest.strip_prefix('.') {
        let n = f.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        frac_ms = format!("{:0<3}", &f[..n.min(3)]).parse::<i64>().ok()?;
        rest = &f[n..];
    }
    let offset_s = match rest {
        "Z" | "z" => 0,
        o if o.len() == 6 && matches!(o.as_bytes()[0], b'+' | b'-') && o.as_bytes()[3] == b':' => {
            let v = o[1..3].parse::<i64>().ok()? * 3600 + o[4..6].parse::<i64>().ok()? * 60;
            if o.starts_with('-') {
                -v
            } else {
                v
            }
        }
        _ => return None,
    };
    // Days from civil (Howard Hinnant).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + sec - offset_s) * 1000 + frac_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(window: &str, used: f64, at: Option<&str>) -> RateLimitWindow {
        RateLimitWindow {
            window: window.into(),
            used_percent: Some(used),
            resets_at: Some("2030-01-01T15:00:00Z".into()),
            observed_at: at.map(str::to_owned),
            ..Default::default()
        }
    }

    fn m(id: &str) -> MachineId {
        MachineId::from(id)
    }

    #[test]
    fn times_compare_as_time_not_text() {
        assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            unix_ms("2030-01-01T10:00:00.5Z"),
            Some(unix_ms("2030-01-01T10:00:00Z").unwrap() + 500)
        );
        assert_eq!(
            unix_ms("2030-01-01T12:00:00+02:00"),
            unix_ms("2030-01-01T10:00:00Z")
        );
        assert_eq!(
            unix_ms("2030-01-01T10:00:00.123456Z"),
            Some(unix_ms("2030-01-01T10:00:00Z").unwrap() + 123)
        );
        assert_eq!(
            unix_ms("2028-02-29T00:00:00Z").unwrap() + 86_400_000,
            unix_ms("2028-03-01T00:00:00Z").unwrap(),
            "a leap day"
        );
        for bad in [
            "",
            "2030-01-01",
            "2030-01-01T10:00:00",
            "2030-01-01T10:00:00.Z",
            "2030-0a-01T10:00:00Z",
            "2030-01-01T10:00:00+0200",
        ] {
            assert_eq!(unix_ms(bad), None, "{bad}");
        }
    }

    /// The newest reading of a provider wins; an older one (another pane's
    /// snapshot of an earlier session) is ignored; the same one again
    /// changes nothing.
    #[test]
    fn the_newest_reading_wins() {
        let mut b = UsageBook::default();
        let now = [
            w("300m", 42.0, Some("2030-01-01T10:00:00.5Z")),
            w("10080m", 12.0, Some("2030-01-01T10:00:00Z")),
        ];
        assert!(b.offer(&m("m1"), "codex", None, &now));
        let l = b.list();
        assert_eq!(l.len(), 1);
        assert_eq!(
            (l[0].machine.as_str(), l[0].agent.as_str()),
            ("m1", "codex")
        );
        assert_eq!(l[0].windows, now.to_vec());
        assert_eq!(
            l[0].observed_at.as_deref(),
            Some("2030-01-01T10:00:00.5Z"),
            "the latest of its windows"
        );

        assert!(!b.offer(&m("m1"), "codex", None, &now), "the same again");
        let older = [w("300m", 90.0, Some("2030-01-01T09:59:59Z"))];
        assert!(!b.offer(&m("m1"), "codex", None, &older), "an older reading");
        // Later in time (10:00:01Z), written with an offset.
        let later = [w("300m", 47.0, Some("2030-01-01T11:00:01+01:00"))];
        assert!(b.offer(&m("m1"), "codex", None, &later));
        assert_eq!(b.list()[0].windows, later.to_vec());
    }

    #[test]
    fn a_provider_is_an_agent_kind_on_one_machine() {
        let mut b = UsageBook::default();
        assert!(b.offer(
            &m("m2"),
            "codex", None,
            &[w("300m", 10.0, Some("2030-01-01T10:00:00Z"))]
        ));
        assert!(
            b.offer(
                &m("m1"),
                "codex", None,
                &[w("300m", 70.0, Some("2030-01-01T09:00:00Z"))]
            ),
            "another machine: another provider, older or not"
        );
        assert!(b.offer(
            &m("m1"),
            "claude", None,
            &[w("five_hour", 5.0, Some("2030-01-01T09:00:00Z"))]
        ));
        let l: Vec<_> = b
            .list()
            .into_iter()
            .map(|p| (p.machine.to_string(), p.agent, p.windows[0].used_percent))
            .collect();
        assert_eq!(
            l,
            vec![
                ("m1".into(), "claude".into(), Some(5.0)),
                ("m1".into(), "codex".into(), Some(70.0)),
                ("m2".into(), "codex".into(), Some(10.0)),
            ]
        );
        assert!(b.forget(&m("m1")));
        assert!(!b.forget(&m("m1")));
        assert_eq!(b.list().len(), 1);
    }

    /// Each reading keeps its conversation's account: the same key from two
    /// machines is one account (the app draws one meter); a newer reading on
    /// a machine signed in to another account carries the new key.
    #[test]
    fn a_reading_keeps_its_account() {
        let mut b = UsageBook::default();
        let at = |t: &str| [w("300m", 10.0, Some(t))];
        assert!(b.offer(&m("m1"), "codex", Some("acct-a"), &at("2030-01-01T10:00:00Z")));
        assert!(b.offer(&m("m2"), "codex", Some("acct-a"), &at("2030-01-01T10:00:00Z")));
        let l = b.list();
        assert_eq!(l.len(), 2, "still a reading per machine");
        assert!(l.iter().all(|p| p.account.as_deref() == Some("acct-a")));
        assert!(b.offer(&m("m2"), "codex", Some("acct-b"), &at("2030-01-01T11:00:00Z")));
        assert_eq!(b.list()[1].account.as_deref(), Some("acct-b"));
        assert!(b.offer(&m("m3"), "codex", None, &[w("300m", 1.0, None)]));
        assert!(
            b.offer(&m("m3"), "codex", Some("acct-a"), &[w("300m", 1.0, None)]),
            "untimed, the same windows, an account now named"
        );
        assert_eq!(b.list()[2].account.as_deref(), Some("acct-a"));
    }

    #[test]
    fn no_windows_teach_nothing_and_untimed_readings_never_replace_timed_ones() {
        let mut b = UsageBook::default();
        assert!(!b.offer(&m("m1"), "codex", None, &[]));
        assert!(b.list().is_empty());
        let untimed = [w("300m", 30.0, None)];
        assert!(b.offer(&m("m1"), "codex", None, &untimed));
        assert_eq!(b.list()[0].observed_at, None);
        assert!(
            !b.offer(&m("m1"), "codex", None, &untimed),
            "the same untimed reading"
        );
        assert!(
            b.offer(&m("m1"), "codex", None, &[w("300m", 31.0, None)]),
            "untimed after untimed: the last offered"
        );
        assert!(
            b.offer(
                &m("m1"),
                "codex", None,
                &[w("300m", 32.0, Some("2030-01-01T10:00:00Z"))]
            ),
            "a timed one beats an untimed one"
        );
        assert!(
            !b.offer(&m("m1"), "codex", None, &[w("300m", 99.0, None)]),
            "an untimed one never replaces a timed one"
        );
        assert!(
            !b.offer(&m("m1"), "codex", None, &[w("300m", 99.0, Some("not a time"))]),
            "nor one whose time cannot be read"
        );
        assert_eq!(b.list()[0].windows[0].used_percent, Some(32.0));
    }

    /// An agent kind with an account usage assignment leaves the session
    /// readings: its meter comes from the assigned machine's tokscale.
    #[test]
    fn assigned_kinds_leave_the_session_readings() {
        let mut b = UsageBook::default();
        let at = [w("300m", 10.0, Some("2030-01-01T10:00:00Z"))];
        b.offer(&m("m1"), "codex", None, &at);
        b.offer(&m("m1"), "claude", None, &at);
        b.offer(&m("m2"), "codex", None, &at);
        let left = without_kinds(b.list(), &["codex".to_owned()]);
        assert_eq!(
            left.iter().map(|p| (p.machine.as_str(), p.agent.as_str())).collect::<Vec<_>>(),
            [("m1", "claude")]
        );
        assert_eq!(without_kinds(b.list(), &[]).len(), 3);
    }

    /// A watched conversation offers its agent kind and its rate limits.
    #[test]
    fn a_conversation_offers_its_agent_and_rate_limits() {
        let snap: yahui_protocol::agent::ConversationSnapshot =
            serde_json::from_str(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../yahui-protocol/tests/fixtures/agent/conversation_snapshot.json"
            )))
            .unwrap();
        let s = ConversationState::from_snapshot(snap).unwrap();
        let (agent, account, windows) = reading(&s);
        assert_eq!(agent, "claude");
        assert_eq!(account, s.info().account);
        assert!(account.is_some());
        assert!(!windows.is_empty());
        assert_eq!(windows, s.info().rate_limits);
    }
}
