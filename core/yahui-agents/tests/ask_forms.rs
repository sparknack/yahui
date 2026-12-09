//! The question forms of agy, Codex, opencode and omp (`screen::ask`):
//! what each reader sees of a form on the captured screens (agy 1.5.25,
//! Codex 0.170, opencode 2.4.2, omp 18.22.2;
//! `tests/fixtures/screens/<agent>/form-*`, test sessions, invented text),
//! and the keys a walk presses for a whole answer, screen by screen. The
//! screens between two captured ones that were not captured are made from
//! a captured one by moving the cursor or a mark (CONSTRUCTED, marked
//! where used).

use std::path::Path;
use yahui_agents::screen::ask::{self, AskWalk, Place};
use yahui_agents::screen::{agy, codex, opencode, pi, Dialog, Move, Screen, ScreenState, Walk};
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionId, Question, QuestionId, QuestionOption};

fn raw(agent: &str, name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn text(agent: &str, name: &str) -> Screen {
    Screen::from_text(&raw(agent, name, "txt"))
}

fn ansi(agent: &str, name: &str) -> Screen {
    Screen::from_ansi(&raw(agent, name, "ansi"))
}

/// A captured screen changed by `edits` (each found exactly once):
/// CONSTRUCTED.
fn edit(s: &str, edits: &[(&str, &str)]) -> String {
    let mut out = s.to_owned();
    for (from, to) in edits {
        assert_eq!(out.matches(from).count(), 1, "{from:?}");
        out = out.replace(from, to);
    }
    out
}

fn dialog(s: ScreenState) -> Dialog {
    match s {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    }
}

/// The form a reader sees, in one line: place/count, kind, cursor, marks
/// (x marked, . not), texts held, write-in row, open entry, whether Enter
/// sends, Codex's unanswered count, the refusal.
fn show(d: &Dialog) -> String {
    let f = d.form.as_ref().expect("a form");
    let place = match f.place {
        Some(Place::Question(k)) => format!("q{}", k + 1),
        Some(Place::Review) => "review".into(),
        None => "?".into(),
    };
    let mut out = format!("{place}/{}", f.count);
    if f.multi {
        out += " multi";
    }
    let cursor = if d.on_submit { "submit".into() } else { d.selected.map_or("-".into(), |c| c.to_string()) };
    out += &format!(" cursor={cursor} marks={}", f.marks.iter().map(|m| if *m { 'x' } else { '.' }).collect::<String>());
    let texts: Vec<String> = f.texts.iter().enumerate().filter_map(|(i, t)| t.as_ref().map(|t| format!("{i}:{t}"))).collect();
    if !texts.is_empty() {
        out += &format!(" texts=[{}]", texts.join("|"));
    }
    if let Some(w) = f.write_in {
        out += &format!(" write_in={w}");
    }
    if let Some(e) = &f.entry {
        out += &format!(" entry={e:?}");
    }
    if f.sends {
        out += " sends";
    }
    if let Some(u) = f.unanswered {
        out += &format!(" unanswered={u}");
    }
    if let Some(r) = d.answer_in_terminal {
        out += &format!(" refused={r}");
    }
    out
}

fn q(id: &str, text: &str, header: Option<&str>, labels: &[&str], multi: bool) -> Question {
    Question {
        id: QuestionId::from(id),
        text: text.into(),
        header: header.map(str::to_owned),
        options: labels
            .iter()
            .enumerate()
            .map(|(j, l)| QuestionOption { id: OptionId::from(format!("{id}.{j}")), label: (*l).into(), description: None, preview: None })
            .collect(),
        multi_select: Some(multi),
        allows_text: Some(true),
        secret: None,
        value_type: None,
        required: None,
    }
}

fn a(id: &str, options: &[&str], text: Option<&str>) -> AnswerItem {
    AnswerItem { question_id: QuestionId::from(id), option_ids: options.iter().map(|o| OptionId::from(*o)).collect(), text: text.map(str::to_owned) }
}

/// Drives `w` over `screens` (read with `read`): each screen must get the
/// move given beside it.
fn drive(w: &mut AskWalk, read: fn(&Screen) -> ScreenState, screens: &[(&str, Screen, Move)]) {
    for (name, s, want) in screens {
        assert_eq!(w.next(&read(s)), *want, "at {name}");
    }
}

fn keys(k: &[&'static str]) -> Move {
    Move::Keys(k.to_vec())
}

// ---------------------------------------------------------------------------
// agy 1.5.25

fn agy_questions() -> Vec<Question> {
    vec![
        q("version", "Which version is this release?", None, &["0.4.0", "1.0.0"], false),
        q("sections", "Which sections should the notes have?", None, &["Fixes", "Features", "Docs"], true),
    ]
}

#[test]
fn agy_form_screens() {
    let r = |name: &str| show(&dialog(agy::read(&text("agy", name))));
    assert_eq!(r("form-mq-q1"), "q1/2 cursor=0 marks=... write_in=2");
    assert_eq!(r("form-mq-q1-sel2"), "q1/2 cursor=1 marks=... write_in=2");
    assert_eq!(r("form-mq-q1-back"), "q1/2 cursor=1 marks=.x. write_in=2");
    assert_eq!(r("form-mq-q2-after-enter"), "q2/2 multi cursor=0 marks=.... write_in=3 sends");
    assert_eq!(r("form-mq-q2-toggle13"), "q2/2 multi cursor=2 marks=x.x. write_in=3 sends");
    // The hint says "enter Write-in" on that row: Enter would not send.
    assert_eq!(r("form-mq-q2-on-writein"), "q2/2 multi cursor=3 marks=x.x. write_in=3");
    assert_eq!(r("form-mq-q2-writein-open"), "q2/2 multi cursor=3 marks=x.x. write_in=3 entry=\"\" sends");
    assert_eq!(r("form-mq-q2-writein-typed"), "q2/2 multi cursor=3 marks=x.x. write_in=3 entry=\"Upgrade notes\" sends");
    assert_eq!(r("form-mq3-q1"), "q1/3 multi cursor=0 marks=.... write_in=3");
    assert_eq!(r("form-mq3-q2"), "q2/3 cursor=0 marks=... write_in=2");
    // Back at a question answered with written text: "✓ text" in the
    // write-in row.
    assert_eq!(r("form-mq3-q2-back"), "q2/3 cursor=2 marks=..x texts=[2:0.5.0-rc1] write_in=2");
    assert_eq!(r("form-mq3-q3"), "q3/3 cursor=0 marks=... write_in=2 sends");
    assert_eq!(r("form-one-single"), "q1/1 cursor=0 marks=.... write_in=3 sends");
    assert_eq!(r("form-one-single-writein-open"), "q1/1 cursor=3 marks=.... write_in=3 entry=\"\" sends");
    assert_eq!(r("form-one-single-writein-typed"), "q1/1 cursor=3 marks=.... write_in=3 entry=\"Teal, a little darker 青\" sends");
    assert_eq!(r("form-one-multi"), "q1/1 multi cursor=0 marks=.... write_in=3 sends");
    assert_eq!(r("form-one-multi-toggled"), "q1/1 multi cursor=2 marks=..x. write_in=3 sends");
    // The styled captures read the same.
    assert_eq!(show(&dialog(agy::read(&ansi("agy", "form-mq-q2-writein-typed")))), r("form-mq-q2-writein-typed"));
    assert_eq!(show(&dialog(agy::read(&ansi("agy", "form-mq3-q2-back")))), r("form-mq3-q2-back"));
    // Sent: the input box is back.
    assert!(!matches!(agy::read(&text("agy", "form-mq3-submitted")), ScreenState::Dialog { .. }));
    // The write-in row takes text; the labels lose their marks.
    let d = dialog(agy::read(&text("agy", "form-mq-q2-toggle13")));
    assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Fixes", "Features", "Docs", "Write-in..."]);
    assert!(d.options[3].takes_text && !d.options[2].takes_text);
}

#[test]
fn agy_form_is_offered_at_its_first_question_only() {
    let qs = agy_questions();
    assert_eq!(ask::offer(&dialog(agy::read(&text("agy", "form-mq-q1"))), &qs), Ok(()));
    assert_eq!(ask::offer(&dialog(agy::read(&text("agy", "form-mq-q2-after-enter"))), &qs), Err("multiple_questions"));
    // Another form's question, or another count.
    let other = vec![q("v", "Which version?", None, &["0.4.0", "1.0.0"], false), qs[1].clone()];
    assert_eq!(ask::offer(&dialog(agy::read(&text("agy", "form-mq-q1"))), &other), Err("question_not_in_record"));
    assert_eq!(ask::offer(&dialog(agy::read(&text("agy", "form-mq-q1"))), &qs[..1]), Err("question_not_in_record"));
    // Without the record's question the form is left to the terminal.
    let mut d = dialog(agy::read(&text("agy", "form-mq-q1")));
    ask::check(&mut d, None);
    assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
}

/// One choice on the first question; two ticks and written text on the
/// second, which sends.
#[test]
fn agy_walk_answers_two_questions() {
    let qs = agy_questions();
    let answers = [a("version", &["version.1"], None), a("sections", &["sections.0", "sections.2"], Some("Upgrade notes"))];
    let first = dialog(agy::read(&text("agy", "form-mq-q1")));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    let q2 = raw("agy", "form-mq-q2-after-enter", "txt");
    drive(
        &mut w,
        agy::read,
        &[
            ("q1", text("agy", "form-mq-q1"), keys(&["down"])),
            ("q1 on 1.0.0", text("agy", "form-mq-q1-sel2"), keys(&["enter"])),
            ("q2", text("agy", "form-mq-q2-after-enter"), keys(&["space"])),
            ("q2 Fixes ticked", Screen::from_text(&edit(&q2, &[("> 1. [ ] Fixes", "> 1. [x] Fixes")])), keys(&["down", "down"])),
            (
                "q2 on Docs",
                Screen::from_text(&edit(&q2, &[("> 1. [ ] Fixes", "  1. [x] Fixes"), ("  3. [ ] Docs", "> 3. [ ] Docs")])),
                keys(&["space"]),
            ),
            ("q2 Docs ticked", text("agy", "form-mq-q2-toggle13"), keys(&["down"])),
            ("q2 on Write-in", text("agy", "form-mq-q2-on-writein"), keys(&["enter"])),
            ("entry open", text("agy", "form-mq-q2-writein-open"), Move::Type("Upgrade notes".into())),
            ("entry typed", text("agy", "form-mq-q2-writein-typed"), Move::Submit("enter")),
        ],
    );
}

/// One question answered with written text: Enter in the entry sends.
#[test]
fn agy_walk_writes_in_a_single_question() {
    let qs = vec![q("colour", "Which colour do you prefer?", None, &["Red", "Green", "Blue"], false)];
    let first = dialog(agy::read(&text("agy", "form-one-single")));
    assert_eq!(ask::offer(&first, &qs), Ok(()));
    let mut w = AskWalk::answer(&first, &qs, &[a("colour", &[], Some("Teal, a little darker 青"))]).unwrap();
    let one = raw("agy", "form-one-single", "txt");
    drive(
        &mut w,
        agy::read,
        &[
            ("question", text("agy", "form-one-single"), keys(&["down", "down", "down"])),
            ("on Write-in", Screen::from_text(&edit(&one, &[("> 1. Red", "  1. Red"), ("  4. Write-in...", "> 4. Write-in...")])), keys(&["enter"])),
            ("entry open", text("agy", "form-one-single-writein-open"), Move::Type("Teal, a little darker 青".into())),
            ("entry typed", text("agy", "form-one-single-writein-typed"), Move::Submit("enter")),
        ],
    );
}

/// The screen after a key is not what the walk expects: nothing more is
/// pressed. Not redrawn yet: read again.
#[test]
fn agy_walk_stops_at_an_unexpected_screen() {
    let qs = agy_questions();
    let answers = [a("version", &["version.1"], None), a("sections", &["sections.0"], None)];
    let first = dialog(agy::read(&text("agy", "form-mq-q1")));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    assert_eq!(w.next(&agy::read(&text("agy", "form-mq-q1"))), keys(&["down"]));
    // The same screen again: not redrawn yet.
    assert_eq!(w.next(&agy::read(&text("agy", "form-mq-q1"))), Move::Again);
    assert_eq!(w.stalled().0, NotSentReason::SelectionNotConfirmed);
    // Another question shown: stop.
    assert!(matches!(w.next(&agy::read(&text("agy", "form-mq3-q2"))), Move::Stop(NotSentReason::AnswerInTerminal, _)));

    // A question that already holds a written answer is left to the
    // terminal (going back shows "✓ text").
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    assert_eq!(w.next(&agy::read(&text("agy", "form-mq-q1"))), keys(&["down"]));
    assert_eq!(w.next(&agy::read(&text("agy", "form-mq-q1-sel2"))), keys(&["enter"]));
    let q2 = raw("agy", "form-mq-q2-on-writein", "txt");
    let held = Screen::from_text(&edit(&q2, &[("  1. [x] Fixes", "> 1. [x] Fixes"), ("> 4. Write-in...", "  4. ✓ Old notes ")]));
    assert!(matches!(w.next(&agy::read(&held)), Move::Stop(NotSentReason::AnswerInTerminal, _)));

    // The dialog went away.
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    assert!(matches!(w.next(&agy::read(&text("agy", "form-mq3-submitted"))), Move::Stop(NotSentReason::RequestGone, _)));
}

// ---------------------------------------------------------------------------
// Codex 0.170

fn codex_questions() -> Vec<Question> {
    vec![
        q("crust", "Which crust do you want?", Some("Crust"), &["Thin", "Thick"], false),
        q("size", "Which size?", Some("Size"), &["Small", "Large"], false),
        q("drink", "Which drink?", Some("Drink"), &["Water", "Juice"], false),
    ]
}

#[test]
fn codex_form_screens() {
    let r = |name: &str| show(&dialog(codex::read(&text("codex", name))));
    assert_eq!(r("form-q3-1"), "q1/3 cursor=0 marks=... write_in=2 unanswered=3");
    assert_eq!(r("form-q3-1-down"), "q1/3 cursor=1 marks=... write_in=2 unanswered=3");
    // Notes beside an option (Tab), placeholder and typed.
    assert_eq!(r("form-q3-1-notes"), "q1/3 cursor=1 marks=... write_in=2 entry=\"\" unanswered=3");
    assert_eq!(r("form-q3-1-noted"), "q1/3 cursor=1 marks=... write_in=2 entry=\"extra crispy\" unanswered=3");
    assert_eq!(r("form-q3-2"), "q2/3 cursor=0 marks=... write_in=2 unanswered=2");
    assert_eq!(r("form-q3-2-none"), "q2/3 cursor=2 marks=... write_in=2 unanswered=2");
    assert_eq!(r("form-q3-2-none-notes"), "q2/3 cursor=2 marks=... write_in=2 entry=\"\" unanswered=2");
    assert_eq!(r("form-q3-2-none-noted"), "q2/3 cursor=2 marks=... write_in=2 entry=\"Medium please\" unanswered=2");
    assert_eq!(r("form-q3-3"), "q3/3 cursor=0 marks=... write_in=2 sends unanswered=1");
    // Back at an answered question: its notes show again.
    assert_eq!(r("form-q3-2-back"), "q2/3 cursor=2 marks=... write_in=2 entry=\"Medium please\" unanswered=1");
    // The styled captures: the placeholder is faint.
    let s = |name: &str| show(&dialog(codex::read(&ansi("codex", name))));
    assert_eq!(s("form-q3-2-none-notes"), r("form-q3-2-none-notes"));
    assert_eq!(s("form-q3-2-none-noted"), r("form-q3-2-none-noted"));
    assert_eq!(s("form-q3-1"), r("form-q3-1"));
    assert!(!matches!(codex::read(&text("codex", "form-q3-submitted")), ScreenState::Dialog { .. }));
}

#[test]
fn codex_form_is_offered_with_nothing_answered() {
    let qs = codex_questions();
    assert_eq!(ask::offer(&dialog(codex::read(&text("codex", "form-q3-1"))), &qs), Ok(()));
    assert_eq!(ask::offer(&dialog(codex::read(&text("codex", "form-q3-2"))), &qs), Err("multiple_questions"));
    // Back at the first question with answers given: the count says so.
    let back = edit(&raw("codex", "form-q3-1", "txt"), &[("Question 1/3 (3 unanswered)", "Question 1/3 (1 unanswered)")]);
    assert_eq!(ask::offer(&dialog(codex::read(&Screen::from_text(&back))), &qs), Err("multiple_questions"));
}

/// An option, text in "None of the above"'s notes, an option on the last
/// question, which sends.
#[test]
fn codex_walk_answers_three_questions() {
    let qs = codex_questions();
    let answers = [a("crust", &["crust.1"], None), a("size", &[], Some("Medium please")), a("drink", &["drink.1"], None)];
    let first = dialog(codex::read(&text("codex", "form-q3-1")));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    let last = raw("codex", "form-q3-3", "txt");
    drive(
        &mut w,
        codex::read,
        &[
            ("q1", text("codex", "form-q3-1"), keys(&["down"])),
            ("q1 on Thick", text("codex", "form-q3-1-down"), keys(&["enter"])),
            ("q2", text("codex", "form-q3-2"), keys(&["down", "down"])),
            ("q2 on None", text("codex", "form-q3-2-none"), keys(&["enter"])),
            ("notes open", text("codex", "form-q3-2-none-notes"), Move::Type("Medium please".into())),
            ("notes typed", text("codex", "form-q3-2-none-noted"), keys(&["enter"])),
            ("q3", text("codex", "form-q3-3"), keys(&["down"])),
            (
                "q3 on Juice",
                Screen::from_text(&edit(&last, &[("  › 1. Water", "    1. Water"), ("    2. Juice", "  › 2. Juice")])),
                Move::Submit("enter"),
            ),
        ],
    );
}

#[test]
fn codex_walk_checks_the_count_on_arrival() {
    let qs = codex_questions();
    let answers = [a("crust", &["crust.1"], None), a("size", &["size.0"], None), a("drink", &["drink.0"], None)];
    let first = dialog(codex::read(&text("codex", "form-q3-1")));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    assert_eq!(w.next(&codex::read(&text("codex", "form-q3-1"))), keys(&["down"]));
    assert_eq!(w.next(&codex::read(&text("codex", "form-q3-1-down"))), keys(&["enter"]));
    // The second question, but the count does not say one was answered.
    let wrong = edit(&raw("codex", "form-q3-2", "txt"), &[("(2 unanswered)", "(3 unanswered)")]);
    assert!(matches!(w.next(&codex::read(&Screen::from_text(&wrong))), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    assert_eq!(w.stalled().0, NotSentReason::AnswerInTerminal);
}

#[test]
fn codex_answers_are_refused_before_any_key() {
    let qs = codex_questions();
    let d = dialog(codex::read(&text("codex", "form-q3-1")));
    let refused = |answers: &[AnswerItem]| AskWalk::answer(&d, &qs, answers).err().map(|e| e.0);
    let ok = [a("crust", &["crust.1"], None), a("size", &["size.0"], None), a("drink", &["drink.0"], None)];
    assert_eq!(refused(&ok), None);
    // An option and text on a question that takes one.
    assert_eq!(refused(&[a("crust", &["crust.1"], Some("extra crispy")), ok[1].clone(), ok[2].clone()]), Some(NotSentReason::OptionGone));
    // A question without an answer, or answered twice.
    assert_eq!(refused(&ok[..2]), Some(NotSentReason::OptionGone));
    assert_eq!(refused(&[ok[0].clone(), ok[0].clone(), ok[2].clone()]), Some(NotSentReason::OptionGone));
    // Another question's option.
    assert_eq!(refused(&[a("crust", &["size.0"], None), ok[1].clone(), ok[2].clone()]), Some(NotSentReason::OptionGone));
    // Two options where one is taken.
    assert_eq!(refused(&[a("crust", &["crust.0", "crust.1"], None), ok[1].clone(), ok[2].clone()]), Some(NotSentReason::OptionGone));
    // Text over two lines, or with a tab: the notes take one line.
    assert_eq!(refused(&[ok[0].clone(), a("size", &[], Some("Medium\nplease")), ok[2].clone()]), Some(NotSentReason::TextUnsupported));
    assert_eq!(refused(&[ok[0].clone(), a("size", &[], Some("Medium\tplease")), ok[2].clone()]), Some(NotSentReason::TextUnsupported));
    // A question that takes no text, or a secret one.
    let mut no_text = qs.clone();
    no_text[1].allows_text = Some(false);
    let with_text = [ok[0].clone(), a("size", &[], Some("Medium")), ok[2].clone()];
    assert_eq!(AskWalk::answer(&d, &no_text, &with_text).err().map(|e| e.0), Some(NotSentReason::TextUnsupported));
    let mut secret = qs.clone();
    secret[1].secret = Some(true);
    assert_eq!(AskWalk::answer(&d, &secret, &with_text).err().map(|e| e.0), Some(NotSentReason::TextUnsupported));
    // The terminal cannot paste: the source clears `types_text`.
    let mut no_paste = d.clone();
    no_paste.form.as_mut().unwrap().types_text = false;
    assert_eq!(AskWalk::answer(&no_paste, &qs, &with_text).err().map(|e| e.0), Some(NotSentReason::TextUnsupported));
    assert!(AskWalk::answer(&no_paste, &qs, &ok).is_ok());
}

// ---------------------------------------------------------------------------
// Codex 0.175: the notes between two rules (`v175-form*`, 119 columns)

#[test]
fn codex_175_ruled_notes_keep_the_form_readable() {
    for read in [text as fn(&str, &str) -> Screen, ansi] {
        let r = |name: &str| show(&dialog(codex::read(&read("codex", name))));
        assert_eq!(r("v175-form-other"), "q1/1 cursor=2 marks=... write_in=2 sends unanswered=1");
        // Enter on "None of the above": the ruled notes, placeholder, then pasted text.
        assert_eq!(r("v175-form-notes"), "q1/1 cursor=2 marks=... write_in=2 entry=\"\" sends unanswered=1");
        assert_eq!(r("v175-form-noted"), "q1/1 cursor=2 marks=... write_in=2 entry=\"violet café / #2\" sends unanswered=1");
        // Two questions: notes on the first, Enter goes to the second, ← back: the notes kept.
        assert_eq!(r("v175-form2-1"), "q1/2 cursor=0 marks=... write_in=2 unanswered=2");
        assert_eq!(r("v175-form2-1-notes"), "q1/2 cursor=2 marks=... write_in=2 entry=\"\" unanswered=2");
        assert_eq!(r("v175-form2-1-noted"), "q1/2 cursor=2 marks=... write_in=2 entry=\"plum local\" unanswered=2");
        assert_eq!(r("v175-form2-2"), "q2/2 cursor=0 marks=... write_in=2 sends unanswered=1");
        assert_eq!(r("v175-form2-1-back"), "q1/2 cursor=2 marks=... write_in=2 entry=\"plum local\" unanswered=1");
    }
    // The question and its options are the form's, whatever the notes hold.
    let d = dialog(codex::read(&text("codex", "v175-form-noted")));
    assert_eq!(d.question.as_deref(), Some("Which test color?"));
    assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Blue", "None of the above"]);
    assert_eq!(d.fingerprint(), dialog(codex::read(&text("codex", "v175-form-other"))).fingerprint());
}

#[test]
fn codex_175_walk_types_notes_and_sends_once() {
    let qs = vec![q("color", "Which test color?", Some("Color"), &["Red", "Blue"], false)];
    let answers = [a("color", &[], Some("violet café / #2"))];
    let first = dialog(codex::read(&ansi("codex", "v175-form-other")));
    assert_eq!(ask::offer(&first, &qs), Ok(()));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    drive(
        &mut w,
        codex::read,
        &[
            ("on None", ansi("codex", "v175-form-other"), keys(&["enter"])),
            ("notes open", ansi("codex", "v175-form-notes"), Move::Type("violet café / #2".into())),
            ("notes typed", ansi("codex", "v175-form-noted"), Move::Submit("enter")),
        ],
    );
}

/// Enter on the first question's notes goes to the second (not sent); Enter
/// there sends both.
#[test]
fn codex_175_walk_answers_two_questions_with_notes() {
    let qs = vec![
        q("snack", "Which test snack?", Some("Snack"), &["Apple", "Pear"], false),
        q("drink", "Which test drink?", Some("Drink"), &["Tea", "Water"], false),
    ];
    let answers = [a("snack", &[], Some("plum local")), a("drink", &["drink.1"], None)];
    let first = dialog(codex::read(&ansi("codex", "v175-form2-1")));
    assert_eq!(ask::offer(&first, &qs), Ok(()));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    drive(
        &mut w,
        codex::read,
        &[
            ("q1", ansi("codex", "v175-form2-1"), keys(&["down", "down"])),
            ("q1 on None", ansi("codex", "v175-form2-1-other"), keys(&["enter"])),
            ("notes open", ansi("codex", "v175-form2-1-notes"), Move::Type("plum local".into())),
            ("notes typed", ansi("codex", "v175-form2-1-noted"), keys(&["enter"])),
            ("q2", ansi("codex", "v175-form2-2"), keys(&["down"])),
            ("q2 on Water", ansi("codex", "v175-form2-2-water"), Move::Submit("enter")),
        ],
    );
}

// ---------------------------------------------------------------------------
// opencode 2.4.2

fn opencode_questions() -> Vec<Question> {
    vec![
        q("crust", "Which crust do you want?", Some("Crust"), &["Thin", "Thick"], false),
        q("toppings", "Which toppings do you want?", Some("Toppings"), &["Cheese", "Ham", "Olives"], true),
        q("size", "Which size?", Some("Size"), &["Small", "Large"], false),
    ]
}

#[test]
fn opencode_form_screens() {
    let r = |name: &str| show(&dialog(opencode::read(&ansi("opencode", name))));
    assert_eq!(r("form-q3-t1"), "q1/3 cursor=0 marks=... write_in=2");
    assert_eq!(r("form-q3-t1-down"), "q1/3 cursor=1 marks=... write_in=2");
    assert_eq!(r("form-q3-t2"), "q2/3 multi cursor=0 marks=.... write_in=3");
    assert_eq!(r("form-q3-t2-tog1"), "q2/3 multi cursor=0 marks=x... write_in=3");
    assert_eq!(r("form-q3-t2-tog13"), "q2/3 multi cursor=2 marks=x.x. write_in=3");
    assert_eq!(r("form-q3-t2-custom"), "q2/3 multi cursor=3 marks=x.x. write_in=3");
    // The editor ticks the custom row; its placeholder is no text.
    assert_eq!(r("form-q3-t2-editor"), "q2/3 multi cursor=3 marks=x.xx write_in=3 entry=\"\"");
    assert_eq!(r("form-q3-t2-typed"), "q2/3 multi cursor=3 marks=x.xx write_in=3 entry=\"Basil leaves\"");
    assert_eq!(r("form-q3-t2-done"), "q2/3 multi cursor=3 marks=x.xx texts=[3:Basil leaves] write_in=3");
    assert_eq!(r("form-q3-t3"), "q3/3 cursor=0 marks=... write_in=2");
    assert_eq!(r("form-q3-t3-custom"), "q3/3 cursor=2 marks=... write_in=2");
    assert_eq!(r("form-q3-t3-editor"), "q3/3 cursor=2 marks=... write_in=2 entry=\"\"");
    assert_eq!(r("form-q3-t3-typed"), "q3/3 cursor=2 marks=... write_in=2 entry=\"Medium\"");
    // Back at answered questions: "text✓", "label ✓".
    assert_eq!(r("form-q3-t3-back"), "q3/3 cursor=2 marks=..x texts=[2:Medium] write_in=2");
    assert_eq!(r("form-q3-t1-back"), "q1/3 cursor=1 marks=.x. write_in=2");
    assert_eq!(r("form-q3-review"), "review/3 cursor=- marks= sends refused=multiple_questions");
    let d = dialog(opencode::read(&ansi("opencode", "form-q3-review")));
    let rows: Vec<(&str, &str)> = d.form.as_ref().unwrap().review.iter().map(|r| (r.question.as_str(), r.answer.as_str())).collect();
    assert_eq!(rows, [("Crust", "Thick"), ("Toppings", "Cheese, Olives, Basil leaves"), ("Size", "Medium")]);
    // One question: no tabs, Enter sends.
    assert_eq!(r("form-one"), "q1/1 cursor=0 marks=... write_in=2 sends");
    assert_eq!(r("form-one-custom"), "q1/1 cursor=2 marks=... write_in=2 sends");
    assert_eq!(r("form-one-editor"), "q1/1 cursor=2 marks=... write_in=2 entry=\"\" sends");
    assert_eq!(r("form-one-typed"), "q1/1 cursor=2 marks=... write_in=2 entry=\"Teal\" sends");
    // Without colours neither the tab shown nor the cursor is readable.
    let plain = dialog(opencode::read(&text("opencode", "form-q3-t1")));
    assert_eq!(show(&plain), "?/3 cursor=- marks=... write_in=2 refused=selection_unreadable");
    assert_eq!(ask::offer(&plain, &opencode_questions()), Err("selection_unreadable"));
}

/// Tabs: a choice, two ticks and the custom row's text, the custom row
/// alone; the Submit tab lists them and sends.
#[test]
fn opencode_walk_answers_three_tabs() {
    let qs = opencode_questions();
    let answers = [a("crust", &["crust.1"], None), a("toppings", &["toppings.0", "toppings.2"], Some("Basil leaves")), a("size", &[], Some("Medium"))];
    let first = dialog(opencode::read(&ansi("opencode", "form-q3-t1")));
    assert_eq!(ask::offer(&first, &qs), Ok(()));
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    // CONSTRUCTED: the cursor on Olives before it is ticked.
    let tog13 = raw("opencode", "form-q3-t2-tog13", "ansi");
    let on_olives = edit(&tog13, &[("3.\x1b[38;2;255;255;255m \x1b[38;2;118;153;254m[✓]", "3.\x1b[38;2;255;255;255m \x1b[38;2;118;153;254m[ ]")]);
    drive(
        &mut w,
        opencode::read,
        &[
            ("crust", ansi("opencode", "form-q3-t1"), keys(&["down"])),
            ("on Thick", ansi("opencode", "form-q3-t1-down"), keys(&["enter"])),
            ("toppings", ansi("opencode", "form-q3-t2"), keys(&["enter"])),
            ("Cheese ticked", ansi("opencode", "form-q3-t2-tog1"), keys(&["down", "down"])),
            ("on Olives", Screen::from_ansi(&on_olives), keys(&["enter"])),
            ("Olives ticked", ansi("opencode", "form-q3-t2-tog13"), keys(&["down"])),
            ("on the custom row", ansi("opencode", "form-q3-t2-custom"), keys(&["enter"])),
            ("editor", ansi("opencode", "form-q3-t2-editor"), Move::Type("Basil leaves".into())),
            ("typed", ansi("opencode", "form-q3-t2-typed"), keys(&["enter"])),
            ("done", ansi("opencode", "form-q3-t2-done"), keys(&["tab"])),
            ("size", ansi("opencode", "form-q3-t3"), keys(&["down", "down"])),
            ("on the custom row", ansi("opencode", "form-q3-t3-custom"), keys(&["enter"])),
            ("editor", ansi("opencode", "form-q3-t3-editor"), Move::Type("Medium".into())),
            ("typed", ansi("opencode", "form-q3-t3-typed"), keys(&["enter"])),
            ("review", ansi("opencode", "form-q3-review"), Move::Submit("enter")),
        ],
    );
}

#[test]
fn opencode_walk_checks_the_review_and_held_text() {
    let qs = opencode_questions();
    let first = dialog(opencode::read(&ansi("opencode", "form-q3-t1")));
    let tog13 = raw("opencode", "form-q3-t2-tog13", "ansi");
    let on_olives = edit(&tog13, &[("3.\x1b[38;2;255;255;255m \x1b[38;2;118;153;254m[✓]", "3.\x1b[38;2;255;255;255m \x1b[38;2;118;153;254m[ ]")]);
    let to_size = |w: &mut AskWalk| {
        drive(
            w,
            opencode::read,
            &[
                ("crust", ansi("opencode", "form-q3-t1"), keys(&["down"])),
                ("on Thick", ansi("opencode", "form-q3-t1-down"), keys(&["enter"])),
                ("toppings", ansi("opencode", "form-q3-t2"), keys(&["enter"])),
                ("Cheese ticked", ansi("opencode", "form-q3-t2-tog1"), keys(&["down", "down"])),
                ("on Olives", Screen::from_ansi(&on_olives), keys(&["enter"])),
                ("Olives ticked", ansi("opencode", "form-q3-t2-tog13"), keys(&["down"])),
                ("on the custom row", ansi("opencode", "form-q3-t2-custom"), keys(&["enter"])),
                ("editor", ansi("opencode", "form-q3-t2-editor"), Move::Type("Basil leaves".into())),
                ("typed", ansi("opencode", "form-q3-t2-typed"), keys(&["enter"])),
                ("done", ansi("opencode", "form-q3-t2-done"), keys(&["tab"])),
            ],
        )
    };
    // The size tab already holds typed text: left to the terminal.
    let answers = [a("crust", &["crust.1"], None), a("toppings", &["toppings.0", "toppings.2"], Some("Basil leaves")), a("size", &[], Some("Medium"))];
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    to_size(&mut w);
    assert!(matches!(w.next(&opencode::read(&ansi("opencode", "form-q3-t3-back"))), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    // The review lists another answer than the walk gave: Enter is not
    // pressed.
    let answers = [a("crust", &["crust.1"], None), a("toppings", &["toppings.0", "toppings.2"], Some("Basil leaves")), a("size", &[], Some("Mediums"))];
    let mut w = AskWalk::answer(&first, &qs, &answers).unwrap();
    to_size(&mut w);
    assert_eq!(w.next(&opencode::read(&ansi("opencode", "form-q3-t3"))), keys(&["down", "down"]));
    assert_eq!(w.next(&opencode::read(&ansi("opencode", "form-q3-t3-custom"))), keys(&["enter"]));
    assert_eq!(w.next(&opencode::read(&ansi("opencode", "form-q3-t3-editor"))), Move::Type("Mediums".into()));
    let typed = edit(&raw("opencode", "form-q3-t3-typed", "ansi"), &[("Medium", "Mediums")]);
    assert_eq!(w.next(&opencode::read(&Screen::from_ansi(&typed))), keys(&["enter"]));
    assert!(matches!(w.next(&opencode::read(&ansi("opencode", "form-q3-review"))), Move::Stop(NotSentReason::AnswerInTerminal, _)));
}

/// One question without tabs: the custom row's text, Enter sends it.
#[test]
fn opencode_walk_answers_one_question() {
    let qs = vec![q("colour", "Which colour do you prefer?", None, &["Red", "Blue"], false)];
    let first = dialog(opencode::read(&ansi("opencode", "form-one")));
    assert_eq!(ask::offer(&first, &qs), Ok(()));
    let mut w = AskWalk::answer(&first, &qs, &[a("colour", &[], Some("Teal"))]).unwrap();
    drive(
        &mut w,
        opencode::read,
        &[
            ("question", ansi("opencode", "form-one"), keys(&["down", "down"])),
            ("on the custom row", ansi("opencode", "form-one-custom"), keys(&["enter"])),
            ("editor", ansi("opencode", "form-one-editor"), Move::Type("Teal".into())),
            ("typed", ansi("opencode", "form-one-typed"), Move::Submit("enter")),
        ],
    );
}

// ---------------------------------------------------------------------------
// omp 18.22.2

#[test]
fn omp_form_screens() {
    let r = |name: &str| show(&dialog(pi::read_omp(&text("omp", name))));
    assert_eq!(r("form-f1"), "q1/3 cursor=0 marks=........");
    assert_eq!(r("form-f1-thick"), "q1/3 cursor=1 marks=.x......");
    assert_eq!(r("form-f1-cheese-cursor"), "q1/3 cursor=3 marks=.x......");
    assert_eq!(r("form-f1-toppings"), "q1/3 cursor=5 marks=.x.x.x..");
    assert_eq!(r("form-f1-other-cursor"), "q1/3 cursor=6 marks=.x.x.x..");
    assert_eq!(r("form-f1-other-typed"), "q1/3 cursor=6 marks=.x.x.xx. texts=[6:Basil]");
    assert_eq!(r("form-f1-note-cursor"), "q1/3 cursor=7 marks=.x.x.xx. texts=[6:Basil]");
    assert_eq!(r("form-f1-note-typed"), "q1/3 cursor=7 marks=.x.x.xx. texts=[6:Basil|7:Ring twice, side door]");
    assert_eq!(r("form-f1-submit-cursor"), "q1/3 cursor=submit marks=.x.x.xx. texts=[6:Basil|7:Ring twice, side door] sends");
    assert_eq!(show(&dialog(pi::read_omp(&ansi("omp", "form-f1-note-typed")))), r("form-f1-note-typed"));

    // Its questions come from the screen: a radio group, a checkbox group,
    // a text field.
    let d = dialog(pi::read_omp(&text("omp", "form-f1")));
    let qs = ask::questions(&d, None).unwrap();
    let brief: Vec<(&str, &str, Vec<&str>, Option<bool>, Option<bool>)> = qs
        .iter()
        .map(|q| (q.id.as_str(), q.text.as_str(), q.options.iter().map(|o| o.id.as_str()).collect(), q.multi_select, q.allows_text))
        .collect();
    assert_eq!(
        brief,
        [
            ("q1", "Which crust?", vec!["q1.o1", "q1.o2"], Some(false), Some(true)),
            ("q2", "Which toppings?", vec!["q2.o1", "q2.o2", "q2.o3"], Some(true), Some(true)),
            ("q3", "Delivery note", vec![], Some(false), Some(true)),
        ]
    );
    assert_eq!(qs[1].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Cheese", "Ham", "Olives"]);
    assert_eq!(ask::offer(&d, &qs), Ok(()));
    assert_eq!(d.answer_in_terminal, None);
}

fn omp_walk() -> (Vec<Question>, AskWalk) {
    let d = dialog(pi::read_omp(&text("omp", "form-f1")));
    let qs = ask::questions(&d, None).unwrap();
    let answers = [a("q1", &["q1.o2"], None), a("q2", &["q2.o1", "q2.o3"], Some("Basil")), a("q3", &[], Some("Ring twice, side door"))];
    let w = AskWalk::answer(&d, &qs, &answers).unwrap();
    (qs, w)
}

/// A radio pick (Enter), two ticks (Space), Other's text, a text field,
/// then Submit.
#[test]
fn omp_walk_fills_the_form() {
    let (_, mut w) = omp_walk();
    let f1 = raw("omp", "form-f1", "txt");
    let on_cheese = raw("omp", "form-f1-cheese-cursor", "txt");
    let cheese = edit(&on_cheese, &[("│ ❯ ☐ Cheese", "│ ❯ ☑ Cheese")]);
    let on_olives = edit(&cheese, &[("│ ❯ ☑ Cheese", "│   ☑ Cheese"), ("│   ☐ Olives", "│ ❯ ☐ Olives")]);
    drive(
        &mut w,
        pi::read_omp,
        &[
            ("form", text("omp", "form-f1"), keys(&["down"])),
            ("on Thick", Screen::from_text(&edit(&f1, &[("│ ❯ ○ Thin", "│   ○ Thin"), ("│   ○ Thick", "│ ❯ ○ Thick")])), keys(&["enter"])),
            ("Thick picked", text("omp", "form-f1-thick"), keys(&["down", "down"])),
            ("on Cheese", text("omp", "form-f1-cheese-cursor"), keys(&["space"])),
            ("Cheese ticked", Screen::from_text(&cheese), keys(&["down", "down"])),
            ("on Olives", Screen::from_text(&on_olives), keys(&["space"])),
            ("Olives ticked", text("omp", "form-f1-toppings"), keys(&["down"])),
            ("on Other", text("omp", "form-f1-other-cursor"), Move::Type("Basil".into())),
            ("Other typed", text("omp", "form-f1-other-typed"), keys(&["down"])),
            ("on the note", text("omp", "form-f1-note-cursor"), Move::Type("Ring twice, side door".into())),
            ("note typed", text("omp", "form-f1-note-typed"), keys(&["down"])),
            ("on Submit", text("omp", "form-f1-submit-cursor"), Move::Submit("enter")),
        ],
    );
}

/// A field already holding typed text is left to the terminal: nothing is
/// pressed.
#[test]
fn omp_walk_leaves_typed_fields_to_the_terminal() {
    let (qs, _) = omp_walk();
    let answers = [a("q1", &["q1.o2"], None), a("q2", &["q2.o1", "q2.o3"], Some("Basil")), a("q3", &[], Some("Ring twice, side door"))];
    // Other already holds text.
    let typed = text("omp", "form-f1-note-typed");
    let d = dialog(pi::read_omp(&typed));
    let mut w = AskWalk::answer(&d, &qs, &answers).unwrap();
    assert!(matches!(w.next(&pi::read_omp(&typed)), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    // The note already holds text (CONSTRUCTED).
    let note = Screen::from_text(&edit(&raw("omp", "form-f1", "txt"), &[("│   │                       ", "│   │ Ring once, side door  ")]));
    let d = dialog(pi::read_omp(&note));
    assert_eq!(show(&d), "q1/3 cursor=0 marks=........ texts=[7:Ring once, side door]");
    let mut w = AskWalk::answer(&d, &qs, &answers).unwrap();
    assert!(matches!(w.next(&pi::read_omp(&note)), Move::Stop(NotSentReason::AnswerInTerminal, _)));
}

/// The last check before Submit: the form shows another note than the walk
/// typed (changed in the terminal meanwhile): Enter is not pressed.
#[test]
fn omp_walk_does_not_submit_a_form_set_otherwise() {
    let (_, mut w) = omp_walk();
    let f1 = raw("omp", "form-f1", "txt");
    let on_cheese = raw("omp", "form-f1-cheese-cursor", "txt");
    let cheese = edit(&on_cheese, &[("│ ❯ ☐ Cheese", "│ ❯ ☑ Cheese")]);
    let on_olives = edit(&cheese, &[("│ ❯ ☑ Cheese", "│   ☑ Cheese"), ("│   ☐ Olives", "│ ❯ ☐ Olives")]);
    drive(
        &mut w,
        pi::read_omp,
        &[
            ("form", text("omp", "form-f1"), keys(&["down"])),
            ("on Thick", Screen::from_text(&edit(&f1, &[("│ ❯ ○ Thin", "│   ○ Thin"), ("│   ○ Thick", "│ ❯ ○ Thick")])), keys(&["enter"])),
            ("Thick picked", text("omp", "form-f1-thick"), keys(&["down", "down"])),
            ("on Cheese", text("omp", "form-f1-cheese-cursor"), keys(&["space"])),
            ("Cheese ticked", Screen::from_text(&cheese), keys(&["down", "down"])),
            ("on Olives", Screen::from_text(&on_olives), keys(&["space"])),
            ("Olives ticked", text("omp", "form-f1-toppings"), keys(&["down"])),
            ("on Other", text("omp", "form-f1-other-cursor"), Move::Type("Basil".into())),
            ("Other typed", text("omp", "form-f1-other-typed"), keys(&["down"])),
            ("on the note", text("omp", "form-f1-note-cursor"), Move::Type("Ring twice, side door".into())),
            ("note typed", text("omp", "form-f1-note-typed"), keys(&["down"])),
        ],
    );
    let other = edit(&raw("omp", "form-f1-submit-cursor", "txt"), &[("│ Ring twice, side door", "│ Ring once, side door ")]);
    assert!(matches!(w.next(&pi::read_omp(&Screen::from_text(&other))), Move::Stop(NotSentReason::AnswerInTerminal, _)));
}

// ---------------------------------------------------------------------------
// omp 19.4.9: the form above the input box (captured screens of one test
// session, `omp/ask-above-*`). Enter on a radio option submits the form at
// once and Space marks it; the cursor on Submit draws the field as its
// summary.

fn omp_194_walk(answers: &[AnswerItem]) -> Result<AskWalk, (NotSentReason, &'static str)> {
    let d = dialog(pi::read_omp(&text("omp", "ask-above-season")));
    assert_eq!(show(&d), "q1/1 cursor=0 marks=x..");
    let qs = ask::questions(&d, None).unwrap();
    assert_eq!(ask::offer(&d, &qs), Ok(()));
    AskWalk::answer(&d, &qs, answers)
}

/// Down to Autumn, Space (the mark checked at rest: the screen right after
/// Space is not redrawn yet), down to Submit, one Enter there.
#[test]
fn omp_194_walk_marks_with_space_and_submits_once() {
    let mut w = omp_194_walk(&[a("q1", &["q1.o2"], None)]).unwrap();
    let r = |name: &str| show(&dialog(pi::read_omp(&text("omp", name))));
    assert_eq!(r("ask-above-season-autumn"), "q1/1 cursor=1 marks=.x.");
    assert_eq!(r("ask-above-season-submit"), "q1/1 cursor=submit marks=.x sends refused=unknown_dialog");
    assert_eq!(show(&dialog(pi::read_omp(&ansi("omp", "ask-above-season-submit")))), r("ask-above-season-submit"));
    drive(
        &mut w,
        pi::read_omp,
        &[
            ("on Spring", text("omp", "ask-above-season"), keys(&["down"])),
            ("on Autumn", text("omp", "ask-above-season-autumn-cursor"), keys(&["space"])),
            ("not redrawn yet", text("omp", "ask-above-season-autumn-space"), Move::Again),
            ("Autumn marked", text("omp", "ask-above-season-autumn"), keys(&["down", "down"])),
            ("on Submit", text("omp", "ask-above-season-submit"), Move::Submit("enter")),
        ],
    );
}

/// The option already marked: straight to Submit. At Submit the summary
/// must show the answer: another option marked there (CONSTRUCTED) stops
/// the walk before Enter. Typed text is not offered for this form.
#[test]
fn omp_194_walk_checks_the_summary_and_takes_no_text() {
    let mut w = omp_194_walk(&[a("q1", &["q1.o2"], None)]).unwrap();
    drive(&mut w, pi::read_omp, &[("Autumn marked", text("omp", "ask-above-season-autumn"), keys(&["down", "down"]))]);
    let spring = edit(&raw("omp", "ask-above-season-submit", "txt"), &[("│    Spring   ✓ Autumn", "│    ✓ Spring   Autumn")]);
    assert!(matches!(w.next(&pi::read_omp(&Screen::from_text(&spring))), Move::Stop(NotSentReason::AnswerInTerminal, _)));

    let mut w = omp_194_walk(&[a("q1", &["q1.o1"], None)]).unwrap();
    drive(
        &mut w,
        pi::read_omp,
        &[
            ("on Spring", text("omp", "ask-above-season"), keys(&["down", "down", "down"])),
            (
                "on Submit, Spring",
                Screen::from_text(&edit(&raw("omp", "ask-above-season-submit", "txt"), &[("│    Spring   ✓ Autumn", "│    ✓ Spring   Autumn")])),
                Move::Submit("enter"),
            ),
        ],
    );

    assert!(matches!(omp_194_walk(&[a("q1", &[], Some("Summer"))]), Err((NotSentReason::TextUnsupported, _))));
}

// ---------------------------------------------------------------------------
// Text typed in the terminal

/// Text typed into a form in the terminal (an entry open on the first
/// question, a row holding text) leaves the form to the terminal when it
/// is read: every walk refuses it before any key, so the request is not
/// offered (`multiple_questions`, as for an answer given there). Seen in
/// an end-to-end run: omp's card was offered with a note typed in the
/// terminal, and the answer was then refused.
#[test]
fn forms_holding_text_typed_in_the_terminal_are_left_to_it() {
    // omp: a note typed in the terminal (Thick and Olives chosen there too).
    let note = dialog(pi::read_omp(&text("omp", "form-f2-note-from-terminal")));
    assert_eq!(show(&note), "q1/3 cursor=7 marks=.x..x... texts=[7:Back gate]");
    assert_eq!(show(&dialog(pi::read_omp(&ansi("omp", "form-f2-note-from-terminal")))), show(&note));
    let qs = ask::questions(&note, None).unwrap();
    assert_eq!(ask::offer(&note, &qs), Err("multiple_questions"));
    let mut d = dialog(pi::read_omp(&text("omp", "form-f2-note-from-terminal")));
    ask::check(&mut d, None);
    assert_eq!(d.answer_in_terminal, Some("multiple_questions"));
    // Other's text and a note.
    let typed = dialog(pi::read_omp(&text("omp", "form-f1-note-typed")));
    assert_eq!(ask::offer(&typed, &ask::questions(&typed, None).unwrap()), Err("multiple_questions"));
    // Choices made in the terminal alone are set again by the walk.
    let thick = dialog(pi::read_omp(&text("omp", "form-f1-thick")));
    assert_eq!(ask::offer(&thick, &ask::questions(&thick, None).unwrap()), Ok(()));

    // Codex: notes open beside the first question's option, empty or typed.
    for name in ["form-q3-1-notes", "form-q3-1-noted"] {
        assert_eq!(ask::offer(&dialog(codex::read(&text("codex", name))), &codex_questions()), Err("multiple_questions"), "{name}");
    }
    // agy: the write-in entry open on the only question, empty or typed.
    let colour = vec![q("colour", "Which colour do you prefer?", None, &["Red", "Green", "Blue"], false)];
    for name in ["form-one-single-writein-open", "form-one-single-writein-typed"] {
        assert_eq!(ask::offer(&dialog(agy::read(&text("agy", name))), &colour), Err("multiple_questions"), "{name}");
    }
    // opencode: the custom row's editor on the only question.
    let colour = vec![q("colour", "Which colour do you prefer?", None, &["Red", "Blue"], false)];
    for name in ["form-one-editor", "form-one-typed"] {
        assert_eq!(ask::offer(&dialog(opencode::read(&ansi("opencode", name))), &colour), Err("multiple_questions"), "{name}");
    }
}
