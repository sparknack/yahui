import Foundation
import Testing
@testable import AppState

/// A model's name without its broad word (`ModelNameForms`), and the order in which the touch box's capsule gives up
/// its text (`ComposerBox.Capsule.forms`, `form(in:width:)`).
@Suite struct ModelNameFormsTests {
    @Test func theBroadWordLeaves() {
        #expect(ModelNameForms.short("Gemini Carbon") == "Carbon")
        #expect(ModelNameForms.short("Gemini-Carbon") == "Carbon")
        #expect(ModelNameForms.short("GPT-6.2-Sol") == "6.2-Sol")
        #expect(ModelNameForms.short("Claude Opus 5.5") == "Opus 5.5")
        #expect(ModelNameForms.short("Claude Fable 5.2") == "Fable 5.2")
        #expect(ModelNameForms.short("Orchestrator(Carbon)") == "Carbon")
        #expect(ModelNameForms.short("Orchestrator (Carbon)") == "Carbon")
        #expect(ModelNameForms.short("Orchestrator(Gemini Carbon)") == "Carbon")
        #expect(ModelNameForms.short("gpt-6.2-sol") == "6.2-sol")
    }

    @Test func aNameWithoutABroadWordOrOnlyThatWordStays() {
        #expect(ModelNameForms.short("Opus 5.5") == nil)
        #expect(ModelNameForms.short("Carbon") == nil)
        #expect(ModelNameForms.short("Gemini") == nil)
        #expect(ModelNameForms.short("GPT") == nil)
        #expect(ModelNameForms.short("Orchestrator") == nil)
        #expect(ModelNameForms.short("Orchestrator()") == nil)
        // A family name as part of a longer word is not the broad word.
        #expect(ModelNameForms.short("Claudette 2") == nil)
        #expect(ModelNameForms.short("GPTX-1") == nil)
    }

    typealias Capsule = ComposerBox.Capsule

    static func capsule(_ model: String?, _ effort: String?) -> Capsule {
        Capsule(model: model.map { .init(label: $0, unconfirmed: false, cut: .start) },
                effort: effort.map { .init(label: $0, unconfirmed: false, cut: .end) },
                busy: false, failed: false, enabled: true)
    }

    /// A form's text as drawn: the model, two spaces, the effort; `…` before a cut form.
    static func text(_ f: Capsule.Form) -> String {
        (f.cut ? "…" : "") + [f.model?.label, f.effort?.label].compactMap { $0 }.joined(separator: "  ")
    }

    /// Ten points a character.
    static func width(_ f: Capsule.Form) -> Double { Double([f.model?.label, f.effort?.label].compactMap { $0 }.joined(separator: "  ").count * 10) }

    @Test func theCapsuleGivesUpTheBroadWordThenTheEffortThenCuts() {
        let c = Self.capsule("Gemini Carbon", "High")
        #expect(c.forms.map(Self.text) == ["Gemini Carbon  High", "Carbon  High", "Carbon", "…Carbon"])
        func shown(_ room: Double) -> String { Self.text(c.form(in: room, width: Self.width)) }
        #expect(shown(400) == "Gemini Carbon  High")
        #expect(shown(190) == "Gemini Carbon  High")
        #expect(shown(189) == "Carbon  High")
        #expect(shown(120) == "Carbon  High")
        #expect(shown(119) == "Carbon")
        #expect(shown(60) == "Carbon")
        #expect(shown(59) == "…Carbon")
        #expect(shown(0) == "…Carbon")
    }

    @Test func withoutABroadWordTheEffortGoesFirst() {
        let c = Self.capsule("Opus 5.5", "Medium")
        #expect(c.forms.map(Self.text) == ["Opus 5.5  Medium", "Opus 5.5", "…Opus 5.5"])
        #expect(Self.text(c.form(in: 159, width: Self.width)) == "Opus 5.5")
        #expect(Self.text(c.form(in: 79, width: Self.width)) == "…Opus 5.5")
    }

    @Test func aModelAloneOrAnEffortAlone() {
        #expect(Self.capsule("GPT-6.2-Sol", nil).forms.map(Self.text) == ["GPT-6.2-Sol", "6.2-Sol", "…6.2-Sol"])
        #expect(Self.capsule(nil, "High").forms.map(Self.text) == ["High", "…High"])
        // The unconfirmed mark and the end that is cut go with the shorter form.
        let pending = Capsule(model: .init(label: "Claude Opus 5.5", unconfirmed: true, cut: .start), effort: nil,
                              busy: true, failed: false, enabled: false)
        #expect(pending.forms[1].model == .init(label: "Opus 5.5", unconfirmed: true, cut: .start))
    }
}
