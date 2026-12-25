import Foundation
import Testing
@testable import AppState

/// Where a pane dragged by its header may be dropped on a plate (pointer and touch): the zones, what
/// the capability entries and the three settings offer, home, the settings kept on this device, the
/// window going back after a spring-open.
@Suite("Pane drops")
struct PaneDropRuleTests {
    let all: Set<PaneDirection> = [.left, .right, .up, .down]

    // MARK: Zones

    @Test func aSwapAndSidesSwapInTheCentreThirdAndGoToTheNearestSideElsewhere() {
        let o = PaneDropOffer(swap: true, sides: all)
        #expect(PaneDrop.zone(x: 0.5, y: 0.5, plate: "p", offer: o) == .swap("p"))
        #expect(PaneDrop.zone(x: 0.34, y: 0.66, plate: "p", offer: o) == .swap("p"))
        #expect(PaneDrop.zone(x: 1.0 / 3, y: 0.5, plate: "p", offer: o) == .swap("p"), "the third's edge is in the centre")
        #expect(PaneDrop.zone(x: 0.32, y: 0.5, plate: "p", offer: o) == .beside("p", .left))
        #expect(PaneDrop.zone(x: 0.9, y: 0.4, plate: "p", offer: o) == .beside("p", .right))
        #expect(PaneDrop.zone(x: 0.5, y: 0.1, plate: "p", offer: o) == .beside("p", .up))
        #expect(PaneDrop.zone(x: 0.45, y: 0.95, plate: "p", offer: o) == .beside("p", .down))
        #expect(PaneDrop.zone(x: 0.5, y: 0.3, plate: "p", offer: o) == .beside("p", .up), "outside the centre on one axis")
    }

    @Test func aSwapAloneTakesTheWholePlate() {
        let o = PaneDropOffer(swap: true)
        for (x, y) in [(0.02, 0.5), (0.98, 0.5), (0.5, 0.02), (0.5, 0.98), (0.5, 0.5)] {
            #expect(PaneDrop.zone(x: x, y: y, plate: "p", offer: o) == .swap("p"), "\(x), \(y)")
        }
    }

    @Test func sidesAloneTakeTheWholePlateByTheNearestOfThem() {
        let rd = PaneDropOffer(sides: [.right, .down])
        #expect(PaneDrop.zone(x: 0.05, y: 0.5, plate: "p", offer: rd) == .beside("p", .down), "left is not offered: below is nearer than right")
        #expect(PaneDrop.zone(x: 0.5, y: 0.05, plate: "p", offer: rd) == .beside("p", .right), "up is not offered: right is nearer than below")
        #expect(PaneDrop.zone(x: 0.5, y: 0.5, plate: "p", offer: rd) == .beside("p", .right), "the centre too")
        #expect(PaneDrop.zone(x: 0.6, y: 0.9, plate: "p", offer: rd) == .beside("p", .down))
        let lu = PaneDropOffer(sides: [.left, .up])
        #expect(PaneDrop.zone(x: 0.9, y: 0.5, plate: "p", offer: lu) == .beside("p", .up))
        #expect(PaneDrop.zone(x: 0.2, y: 0.6, plate: "p", offer: lu) == .beside("p", .left))
        let four = PaneDropOffer(sides: all)
        #expect(PaneDrop.zone(x: 0.45, y: 0.5, plate: "p", offer: four) == .beside("p", .left), "no swap: no centre")
    }

    @Test func aSwapWithSomeSidesGoesToTheNearestOfThoseOutsideTheCentre() {
        let o = PaneDropOffer(swap: true, sides: [.right, .down])
        #expect(PaneDrop.zone(x: 0.5, y: 0.5, plate: "p", offer: o) == .swap("p"))
        #expect(PaneDrop.zone(x: 0.05, y: 0.5, plate: "p", offer: o) == .beside("p", .down))
        #expect(PaneDrop.zone(x: 0.5, y: 0.05, plate: "p", offer: o) == .beside("p", .right))
        #expect(PaneDrop.zone(x: 0.9, y: 0.5, plate: "p", offer: o) == .beside("p", .right))
    }

    @Test func nothingOfferedIsNoTarget() {
        #expect(PaneDrop.zone(x: 0.5, y: 0.5, plate: "p", offer: .none) == nil)
        #expect(PaneDrop.zone(x: 0.05, y: 0.5, plate: "p", offer: .none) == nil)
    }

    // MARK: What is offered

    static let herdr: Set<String> = ["pane.move", "pane.swap", "pane.move:composed_left_up", "pane.move:composed_same_tab",
                                     "pane.move:composed_same_tab_left_up"]
    static let direct: Set<String> = ["pane.move", "pane.swap", "pane.move:same_tab", "pane.move:left_up", "pane.swap:cross_tab"]

    func offer(_ caps: Set<String>, sameTab: Bool, _ on: Set<PaneDropSetting> = []) -> PaneDropOffer {
        PaneDropOffer.of(sameTab: sameTab, supports: { caps.contains($0) }, settings: on)
    }

    @Test func sameTabSwap() {
        #expect(offer(["pane.swap"], sameTab: true).swap)
        #expect(!offer(["pane.move"], sameTab: true).swap)
    }

    @Test func sameTabRightAndBelow() {
        #expect(offer(Self.direct, sameTab: true).sides.isSuperset(of: [.right, .down]), "pane.move:same_tab")
        #expect(offer(Self.herdr, sameTab: true).sides.isEmpty, "composed, its setting off")
        #expect(offer(Self.herdr, sameTab: true, [.sameTabRightDown]).sides == [.right, .down], "composed, its setting on")
        #expect(offer(["pane.move", "pane.swap"], sameTab: true, [.sameTabRightDown]).sides.isEmpty, "the setting without the entry")
        #expect(offer(["pane.move:same_tab", "pane.move:composed_same_tab"], sameTab: true, [.sameTabRightDown]).sides.isEmpty,
                "no pane.move at all")
    }

    @Test func sameTabLeftAndAbove() {
        #expect(offer(Self.direct, sameTab: true).sides == Set(all))
        #expect(offer(["pane.move", "pane.move:same_tab"], sameTab: true).sides == [.right, .down], "left_up is needed too")
        #expect(offer(["pane.move", "pane.move:left_up"], sameTab: true).sides.isEmpty, "left_up alone is for other tabs")
        #expect(offer(Self.herdr, sameTab: true, [.sameTabLeftUp]).sides == [.left, .up], "composed, its setting on; right and below stay off")
        #expect(offer(Self.herdr, sameTab: true, [.otherTabLeftUp]).sides.isEmpty, "another setting does not offer it")
        #expect(offer(Self.herdr, sameTab: true, Set(PaneDropSetting.allCases)).sides == Set(all))
    }

    @Test func otherTabRightAndBelow() {
        #expect(offer(["pane.move"], sameTab: false).sides == [.right, .down])
        #expect(offer(Self.herdr, sameTab: false).sides == [.right, .down], "every setting off")
        #expect(offer(["pane.swap"], sameTab: false).sides.isEmpty)
    }

    @Test func otherTabLeftAndAbove() {
        #expect(offer(["pane.move", "pane.move:left_up"], sameTab: false).sides == Set(all))
        #expect(offer(Self.herdr, sameTab: false, [.otherTabLeftUp]).sides == Set(all), "composed, its setting on")
        #expect(offer(Self.herdr, sameTab: false, [.sameTabRightDown, .sameTabLeftUp]).sides == [.right, .down],
                "the same-tab settings do not offer it")
        #expect(offer(["pane.move"], sameTab: false, [.otherTabLeftUp]).sides == [.right, .down], "the setting without the entry")
    }

    @Test func otherTabSwap() {
        #expect(offer(Self.direct, sameTab: false).swap)
        #expect(!offer(Self.herdr, sameTab: false, Set(PaneDropSetting.allCases)).swap, "never composed")
        #expect(!offer(["pane.swap:cross_tab"], sameTab: false).swap, "pane.swap is needed too")
    }

    /// Each setting names the entry of the runtime that composes it; the texts are there.
    @Test func eachSettingHasItsEntryAndText() {
        #expect(PaneDropSetting.otherTabLeftUp.entry == "pane.move:composed_left_up")
        #expect(PaneDropSetting.sameTabRightDown.entry == "pane.move:composed_same_tab")
        #expect(PaneDropSetting.sameTabLeftUp.entry == "pane.move:composed_same_tab_left_up")
        for s in PaneDropSetting.allCases {
            #expect(!s.title.hasPrefix("settings.") && !s.detail.hasPrefix("settings."), "\(s)")
            #expect(s.detail.contains("fail"), "\(s): says what can go wrong")
        }
        for s in [PaneDropSetting.otherTabLeftUp, .sameTabLeftUp] {
            #expect(s.detail.contains("pane focused"), "\(s): ends with a swap, so Herdr shows the target's tab, the pane focused")
        }
        for s in [PaneDropSetting.sameTabRightDown, .sameTabLeftUp] {
            #expect(s.detail.contains("new tab") && s.detail.contains("resized twice"), "\(s): goes through a new tab")
        }
        #expect(PaneDropSetting.sectionTitle == "Dragging Panes")
    }

    // MARK: Home

    @Test func aSideItAlreadySitsOnAsTheSiblingIsHome() {
        let two: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        #expect(PaneDrop.isHome(two, pane: "a", beside: "b", .left), "a is left of b already, whatever the ratio")
        #expect(PaneDrop.isHome(two, pane: "b", beside: "a", .right))
        #expect(!PaneDrop.isHome(two, pane: "a", beside: "b", .right))
        #expect(!PaneDrop.isHome(two, pane: "a", beside: "b", .up))
        let three: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                       second: .split(.vertical, ratio: 0.25, first: .pane("b"), second: .pane("c")))
        #expect(PaneDrop.isHome(three, pane: "b", beside: "c", .up))
        #expect(PaneDrop.isHome(three, pane: "c", beside: "b", .down))
        #expect(!PaneDrop.isHome(three, pane: "b", beside: "a", .right), "beside a, b would split a's half")
        #expect(!PaneDrop.isHome(three, pane: "a", beside: "b", .left), "a's sibling is the split, not b")
        #expect(!PaneDrop.isHome(three, pane: "a", beside: "a", .left))
        #expect(!PaneDrop.isHome(three, pane: "x", beside: "b", .left), "a pane of another tab")
    }
}

/// The settings are kept on this device with the other client preferences.
@Suite("Pane drop settings") @MainActor
struct PaneDropSettingsTests {
    @Test func allOnByDefault() {
        #expect(AppPreferences(storage: MemoryStorage()).paneDrops == Set(PaneDropSetting.allCases))
    }

    /// Preferences saved while every switch was off (the old default, under the old key) read as all on, the
    /// other settings kept.
    @Test func aStoreSavedWithNoneOnReadsAllOn() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"paneDrops":[],"showHooks":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppPreferences(storage: storage)
        #expect(p.paneDrops == Set(PaneDropSetting.allCases) && p.showHooks)
    }

    @Test func aSwitchTurnedOffStaysOffOverAReload() {
        let storage = MemoryStorage()
        let p = AppPreferences(storage: storage)
        p.setPaneDrop(.otherTabLeftUp, false)
        p.setPaneDrop(.sameTabLeftUp, false)
        p.setPaneDrop(.sameTabLeftUp, true)
        let again = AppPreferences(storage: storage)
        #expect(again.paneDrops == [.sameTabRightDown, .sameTabLeftUp])
        #expect(!again.paneDrop(.otherTabLeftUp) && again.paneDrop(.sameTabLeftUp))
    }

    @Test func anUnknownSettingIsDroppedTheRestKept() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"paneDropsOff":["sameTabRightDown","later"],"showHooks":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppPreferences(storage: storage)
        #expect(p.paneDrops == [.otherTabLeftUp, .sameTabLeftUp] && p.showHooks)
    }
}

/// A drag that sprang tabs open and took nothing shows the tab it began in again.
@Suite("Spring-open return") @MainActor
struct SpringOpenReturnTests {
    @Test func withoutADropTakenTheWindowGoesBack() {
        let w = WindowState(id: "spring", storage: MemoryStorage())
        w.selectTab("t1", in: "w1")
        w.springOpen("t2", in: "w1")
        #expect(w.selectedTabs["w1"] == "t2" && w.sprangOpen)
        w.springOpen("t3", in: "w1")
        #expect(w.selectedTabs["w1"] == "t3")
        w.endSpringOpen(taken: false)
        #expect(w.selectedTabs["w1"] == "t1", "the tab the drag began in, not the first sprung")
        #expect(!w.sprangOpen)
        w.endSpringOpen(taken: false)
        #expect(w.selectedTabs["w1"] == "t1", "nothing kept for the next drag")
    }

    @Test func aDropTakenStaysWhereItPutTheWindow() {
        let w = WindowState(id: "spring-taken", storage: MemoryStorage())
        w.selectTab("t1", in: "w1")
        w.springOpen("t2", in: "w1")
        w.endSpringOpen(taken: true)
        #expect(w.selectedTabs["w1"] == "t2" && !w.sprangOpen)
    }

    @Test func noTabSelectedBeforeGoesBackToNone() {
        let w = WindowState(id: "spring-none", storage: MemoryStorage())
        w.springOpen("t2", in: "w1")
        w.endSpringOpen(taken: false)
        #expect(w.selectedTabs["w1"] == nil, "the workspace shows its default tab again")
    }

    @Test func aDragThatSprangNothingChangesNothing() {
        let w = WindowState(id: "spring-off", storage: MemoryStorage())
        w.selectTab("t1", in: "w1")
        w.endSpringOpen(taken: false)
        #expect(w.selectedTabs["w1"] == "t1")
    }
}

/// The model's answer for a pane carried over a plate: the offer of its runtime and this device's
/// settings, the commands' availability, and a swap across tabs.
@Suite("Pane drop target") @MainActor
struct PaneDropTargetTests {
    static let composed = ["pane.move:composed_left_up", "pane.move:composed_same_tab", "pane.move:composed_same_tab_left_up"]

    @Test func theOfferFollowsTheEntriesAndTheSettings() async {
        let m = await startedModel(managedClient(extra: Self.composed))
        m.select(rowId: "n-w1")
        for s in PaneDropSetting.allCases { m.preferences.setPaneDrop(s, false) }
        #expect(m.paneDropTarget("m1", "p1", overTab: "t1") == PaneDropTarget(offer: PaneDropOffer(swap: true), swap: .enabled, move: .enabled))
        #expect(m.paneDropTarget("m1", "p1", overTab: "t2").offer == PaneDropOffer(sides: [.right, .down]))
        m.preferences.setPaneDrop(.sameTabRightDown, true)
        m.preferences.setPaneDrop(.otherTabLeftUp, true)
        #expect(m.paneDropTarget("m1", "p1", overTab: "t1").offer == PaneDropOffer(swap: true, sides: [.right, .down]))
        #expect(m.paneDropTarget("m1", "p1", overTab: "t2").offer == PaneDropOffer(sides: [.left, .right, .up, .down]))
        #expect(m.paneDropTarget("m1", "nope", overTab: "t2") == .none)
    }

    @Test func aZoomedDestinationRefusesTheMoveWithItsReason() async {
        let c = managedClient(extra: ["pane.zoom"]) { cat in
            cat.tabs.append(TabInfo(id: "t6", workspaceId: "w1", runtimeId: "r1", label: "six", paneIds: ["p6", "p7"],
                                    layout: .split(.horizontal, ratio: 0.5, first: .pane("p6"), second: .pane("p7")), zoomedPaneId: "p6"))
        }
        let m = await startedModel(c)
        let t = m.paneDropTarget("m1", "p3", overTab: "t6")
        #expect(t.offer.sides == [.right, .down], "still offered: refused with why")
        #expect(t.move == .disabled(L10n.t("availability.zoomedTab")))
    }

    @Test func aSwapAcrossTabsOnlyWhereTheRuntimeSwapsAcross() async {
        let plain = managedClient()
        let m = await startedModel(plain)
        #expect(m.canSwapPane("m1", "p1", acrossTo: "t2") == .hidden)
        await m.swapPane("m1", "p1", with: "p3")
        #expect(plain.submits.isEmpty, "not sent: the runtime swaps only within a tab")

        let across = managedClient(extra: ["pane.swap:cross_tab"])
        let m2 = await startedModel(across)
        #expect(m2.canSwapPane("m1", "p1", acrossTo: "t2") == .enabled)
        #expect(m2.paneDropTarget("m1", "p1", overTab: "t2").offer.swap)
        await m2.swapPane("m1", "p1", with: "p3")
        #expect(across.submits.map(\.input) == [#"{"pane_id":"p1","with_pane_id":"p3"}"#])
    }
}

/// A tab a carried pane sprang open is no Back / Forward entry: left again by the return, the history is as
/// it was; a drop taken there records it once, as the drag ends.
@Suite("Spring-open and Back") @MainActor
struct SpringOpenHistoryTests {
    @Test func aTabSprungOpenAndLeftAgainLeavesNoEntry() async {
        let m = await startedModel(managedClient())
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        m.recordLocation()
        let before = m.history.entries
        #expect(before.last?.tabId == "t1")
        m.window.springOpen("t2", in: "w1")
        m.recordLocation()
        #expect(m.history.entries == before, "sprung open under the drag: no visit")
        m.window.endSpringOpen(taken: false)
        m.recordLocation()
        await settle { !m.historyRecordPending }
        #expect(m.window.selectedTabs["w1"] == "t1")
        #expect(m.history.entries == before, "back where the drag began: no entry either")
    }

    @Test func aDropTakenThereRecordsItOnceAsTheDragEnds() async {
        let m = await startedModel(managedClient())
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        m.recordLocation()
        let before = m.history.entries
        m.window.springOpen("t2", in: "w1")
        m.recordLocation()
        #expect(m.history.entries == before)
        m.window.endSpringOpen(taken: true)
        await settle { m.history.entries.count == before.count + 1 }
        #expect(m.history.entries.map(\.tabId) == before.map(\.tabId) + ["t2"])
    }
}

/// A move the runtime composes that stopped part-way fails with `layout_conflict` and
/// `details.placed`: the failure says where the pane is, whether the command was refused at once
/// or failed while followed.
@Suite("Part-way moves") @MainActor
struct PartMoveTests {
    @Test func eachPlaceHasItsOwnPlainSentence() {
        let sentences = ["right", "down", "own_tab", "new_tab"].compactMap { CommandRunner.partMove($0, name: "chat") }
        #expect(sentences.count == 4 && Set(sentences).count == 4)
        for s in sentences {
            #expect(s.contains("“chat”"), "\(s)")
            #expect(!CommandRunner.looksTechnical(s), "\(s)")
        }
        #expect(CommandRunner.partMove(nil, name: "chat") == nil)
        #expect(CommandRunner.partMove("elsewhere", name: "chat") == nil, "a word not known: the plain layout conflict")
    }

    @Test func aRefusedMoveSaysWhereThePaneIs() async {
        let c = managedClient(extra: PaneDropTargetTests.composed)
        c.submitResult = { _ in
            var o = SubmitOutcome(commandId: "c1", status: .rejected, errorCode: "layout_conflict", errorMessage: "stopped")
            o.errorPlaced = "right"
            return o
        }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.movePane("m1", "p1", to: .beside(tabId: "t2", paneId: "p3", direction: .left))
        let t = m.commands.toasts.toasts
        #expect(t.count == 1)
        #expect(t.first?.message == "Couldn’t finish moving “shell”: it is right of the pane it was dropped on.")
    }

    @Test func aFollowedMoveThatFailsSaysWhereThePaneIs() async {
        let c = managedClient(extra: PaneDropTargetTests.composed)
        c.submitResult = { _ in SubmitOutcome(commandId: "c5", status: .outcomeUnknown, errorCode: "timeout") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.movePane("m1", "p1", to: .beside(tabId: "t1", paneId: "p2", direction: .down))
        var r = CommandRecordInfo(id: "c5", kind: "pane.move", state: .failed, errorCode: "layout_conflict")
        r.errorPlaced = "own_tab"
        c.records["c5"] = r
        await settle { m.commands.tracked.isEmpty }
        #expect(m.commands.toasts.toasts.first?.message == "Couldn’t finish moving “shell”: it is back in its own tab, in a new place.")
    }

    @Test func withoutAPlaceTheLayoutConflictIsAsBefore() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c1", status: .rejected, errorCode: "layout_conflict", errorMessage: "changed") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.movePane("m1", "p1", to: .beside(tabId: "t2", paneId: "p3", direction: .right))
        #expect(m.commands.toasts.toasts.first?.message == "The layout changed on another device. Try again.")
    }
}
