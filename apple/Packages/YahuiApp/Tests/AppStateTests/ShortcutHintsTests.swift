import Foundation
import Testing
@testable import AppState

/// The shortcut hints while modifiers are held: when they show (`ShortcutHintActivation`, the timer is the test's)
/// and which show where (`ShortcutHints`), always on the user's own chords.
@Suite("Shortcut hints") @MainActor
struct ShortcutHintsTests {
    // MARK: Activation

    /// ⌘ held for the delay with nothing else pressed: shown; keys and changes of the held set keep them; the last
    /// modifier released hides them.
    @Test func heldForTheDelayTheyShowAndStayUntilTheLastModifierIsReleased() {
        var a = ShortcutHintActivation()
        guard case .start(let t) = a.send(.modifiers([.command])) else { Issue.record("no timer"); return }
        #expect(a.shownFor == nil, "not before the delay")
        a.send(.elapsed(timer: t))
        #expect(a.shownFor == [.command])
        a.send(.keyDown)
        a.send(.mouseDown)
        a.send(.modifiers([.command, .option]))
        #expect(a.shownFor == [.command, .option], "keys, a click and another modifier keep them")
        a.send(.modifiers([.option]))
        #expect(a.shownFor == [.option], "one let go: the others still held")
        a.send(.modifiers([]))
        #expect(a.shownFor == nil)
    }

    /// A key or a mouse button before the delay: none until every modifier is released; ⇧ alone never.
    @Test func aKeyOrAClickBeforeTheDelayKeepsThemAway() {
        for spoil in [ShortcutHintActivation.Event.keyDown, .mouseDown] {
            var a = ShortcutHintActivation()
            guard case .start(let t) = a.send(.modifiers([.command])) else { Issue.record("no timer"); return }
            a.send(spoil)
            a.send(.elapsed(timer: t))
            #expect(a.shownFor == nil, "\(spoil)")
            #expect(a.send(.modifiers([.command, .option])) == .none, "no new wait while still held")
            a.send(.modifiers([]))
            guard case .start(let again) = a.send(.modifiers([.control])) else { Issue.record("no timer after the release"); return }
            a.send(.elapsed(timer: again))
            #expect(a.shownFor == [.control])
        }
        var shift = ShortcutHintActivation()
        #expect(shift.send(.modifiers([.shift])) == .none)
        #expect(shift.shownFor == nil)
    }

    /// The window or the app no longer active: gone, and none until the modifiers are all released.
    @Test func inactiveHidesThemUntilAllAreReleased() {
        var a = ShortcutHintActivation()
        guard case .start(let t) = a.send(.modifiers([.command])) else { Issue.record("no timer"); return }
        a.send(.elapsed(timer: t))
        a.send(.inactive)
        #expect(a.shownFor == nil)
        #expect(a.send(.modifiers([.command])) == .none, "⌘ still held on the way back")
        a.send(.modifiers([]))
        #expect(a.send(.modifiers([.command])) != .none)
    }

    /// The window left with no modifier held (Settings came to the front, then a click back): the next hold shows
    /// them after the delay as always.
    @Test func inactiveWithNothingHeldLeavesTheNextHoldAlone() {
        var a = ShortcutHintActivation()
        a.send(.inactive)
        guard case .start(let t) = a.send(.modifiers([.control])) else { Issue.record("no timer after coming back"); return }
        a.send(.elapsed(timer: t))
        #expect(a.shownFor == [.control])
    }

    /// A chord too wide for its place: the full chord first, then without ⌃, then also without ⇧, then also without
    /// ⌥; ⌘ and the key always stay.
    @Test func compactFormsDropModifiersInAFixedOrder() {
        let all = KeyChord("]", [.control, .option, .shift, .command])
        #expect(all.compactDisplays == ["⌃⌥⇧⌘]", "⌥⇧⌘]", "⌥⌘]", "⌘]"])
        #expect(KeyChord("]", [.control, .option, .command]).compactDisplays == ["⌃⌥⌘]", "⌥⌘]", "⌘]"])
        #expect(KeyChord("1", [.control]).compactDisplays == ["⌃1", "1"])
    }

    // MARK: What shows where

    static let order = ["w1", "w2", "w3", "w4"].map { WorkspaceRef(machineId: "m1", workspaceId: $0) }
    static let grid: LayoutTree = .split(.horizontal, ratio: 0.5,
                                         first: .split(.vertical, ratio: 0.5, first: .pane("a"), second: .pane("c")),
                                         second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("d")))

    static func context(focused: String = "a", base: WorkspaceRef? = order[0]) -> ShortcutHints.Context {
        ShortcutHints.Context(tabs: ["t1", "t2", "t3"], selectedTab: "t1", layout: grid, focusedPane: focused,
                              order: order, base: base)
    }

    static func hints(_ held: KeyChord.Modifiers, chord: (ShortcutCommand) -> KeyChord? = { $0.defaultChord },
                      _ c: ShortcutHints.Context = context()) -> ShortcutHints {
        ShortcutHints.compute(held: held, chord: chord, enabled: { _ in true }, c)
    }

    static func texts(_ h: [ShortcutHint]?) -> [String] { (h ?? []).map(\.text) }

    /// Default chords: ⌘ shows the tabs' ⌘N and every chord with ⌘ (⌥⌘ arrows, ⌥⌘] / ⌥⌘[); ⌥⌘ only the latter; ⌃
    /// the workspaces' ⌃N. The selected tab and the workspace the steps go from carry none.
    @Test func theShownSetFollowsTheHeldModifiers() {
        let cmd = Self.hints([.command])
        #expect(cmd.tabs.keys.sorted() == ["t2", "t3"])
        #expect(Self.texts(cmd.tabs["t2"]) == ["⌘2"])
        #expect(Self.texts(cmd.panes["b"]) == ["⌥⌘→"])
        #expect(cmd.workspaces[Self.order[1]]?.text == "⌥⌘]" && cmd.workspaces[Self.order[3]]?.text == "⌥⌘[")
        #expect(cmd.workspaces[Self.order[2]] == nil, "⌃3 is not reached from ⌘")
        let optCmd = Self.hints([.option, .command])
        #expect(optCmd.tabs.isEmpty)
        #expect(Self.texts(optCmd.panes["c"]) == ["⌥⌘↓"])
        #expect(optCmd.workspaces.count == 2)
        let ctrl = Self.hints([.control])
        #expect(ctrl.tabs.isEmpty && ctrl.panes.isEmpty)
        #expect(ctrl.workspaces.mapValues(\.text) == [Self.order[1]: "⌃2", Self.order[2]: "⌃3", Self.order[3]: "⌃4"])
        #expect(Self.hints([]).workspaces.isEmpty)
    }

    /// A chord re-recorded (Next Workspace on ⌃]) shows while ⌃ is held, not while ⌘ is; a cleared one shows nowhere;
    /// a disabled command neither.
    @Test func theHintsAreTheUsersOwnChords() {
        let store = ShortcutStore(storage: MemoryStorage())
        #expect(store.assign(KeyChord("]", [.control]), to: .nextWorkspace) == .assigned)
        #expect(store.assign(nil, to: .tab2) == .assigned)
        let ctrl = Self.hints([.control], chord: { store.chord($0) })
        #expect(ctrl.workspaces[Self.order[1]]?.text == "⌃]", "Next on the user's chord, over ⌃2")
        let cmd = Self.hints([.command], chord: { store.chord($0) })
        #expect(cmd.workspaces[Self.order[1]] == nil, "not while ⌘ is held")
        #expect(cmd.workspaces[Self.order[3]]?.text == "⌥⌘[")
        #expect(cmd.tabs["t2"] == nil && Self.texts(cmd.tabs["t3"]) == ["⌘3"], "Tab 2 has no shortcut")
        let off = ShortcutHints.compute(held: [.command], chord: { $0.defaultChord }, enabled: { $0 != .tab3 }, Self.context())
        #expect(off.tabs["t3"] == nil)
    }

    /// A 2×2 layout: from each pane the Focus hints are on the panes their direction leads to; none on the focused
    /// pane, none while a pane is shown alone.
    @Test func thePaneSlotsOfATwoByTwoLayout() {
        let expected: [String: [String: [String]]] = [
            "a": ["b": ["⌥⌘→"], "c": ["⌥⌘↓"]],
            "b": ["a": ["⌥⌘←"], "d": ["⌥⌘↓"]],
            "c": ["d": ["⌥⌘→"], "a": ["⌥⌘↑"]],
            "d": ["c": ["⌥⌘←"], "b": ["⌥⌘↑"]],
        ]
        for (from, slots) in expected {
            let h = Self.hints([.option, .command], Self.context(focused: from))
            #expect(h.panes.mapValues { $0.map(\.text) } == slots, "from \(from)")
        }
        var alone = Self.context(focused: "a")
        alone.shownAlone = true
        #expect(Self.hints([.option, .command], alone).panes.isEmpty)
    }

    /// Next and Previous sit on the workspaces after and before the pending target (else the current one).
    @Test func theWorkspaceSlotsMoveWithAPendingSwitch() {
        let now = Self.hints([.option, .command], Self.context(base: Self.order[0]))
        #expect(now.workspaces.mapValues(\.text) == [Self.order[1]: "⌥⌘]", Self.order[3]: "⌥⌘["])
        let pending = Self.hints([.option, .command], Self.context(base: Self.order[2]))
        #expect(pending.workspaces.mapValues(\.text) == [Self.order[3]: "⌥⌘]", Self.order[1]: "⌥⌘["])
        let m = NeedsYouListTests.model()
        m.select(rowId: "n-w1")
        m.stepWorkspace(1, modifiers: [.option, .command])
        let model = m.shortcutHints(held: [.option, .command]) { _ in true }
        #expect(model.workspaces[WorkspaceRef(machineId: "m1", workspaceId: "w1")]?.text == "⌥⌘]", "two workspaces: Next kept")
    }
}
