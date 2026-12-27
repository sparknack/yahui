import AppState
import Foundation
import Testing
@testable import TerminalSession

/// A screen that records the terminals focused while it shows the pool's view.
@MainActor private final class FakeScreen: SessionScreen {
    var focused: [String] = []
    func terminalFocused(_ terminalId: String) { focused.append(terminalId) }
}

@MainActor
private func waitFor(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
    let deadline = ContinuousClock.now + .seconds(20)
    while ContinuousClock.now < deadline {
        if cond() { return }
        await Task.yield()
        try? await Task.sleep(for: .milliseconds(2))
    }
    if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
}

/// The iPhone's screens and the iPad's window share one pool and take turns: a size-class
/// change shows one and removes the other, in either order.
@Suite("Shared session pool") @MainActor
struct SharedSessionPoolTests {
    /// The surfaces the sessions make.
    let surf = Surfaces()

    /// The window appears before the iPhone's pane screen has gone (the Duo unfolded): the pane
    /// screen leaving late does not hide the view the window shows now. Then the window leaves (folded
    /// to Home): its view is hidden, kept connected, and shown again when a screen asks for the tab.
    @Test func aScreenThatLeavesLateKeepsTheOtherOnesView() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        let phone = FakeScreen(), window = FakeScreen()
        shared.follow(c)
        let a = shared.display(for: phone, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 40, rows: 30)
        await waitFor { a.phase == .open }
        #expect(shared.current(for: phone) === a && shared.current(for: window) == nil)

        // The window shows the same tab: the same view, now the window's.
        #expect(shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test) === a)
        #expect(shared.current(for: window) === a && shared.current(for: phone) == nil)
        shared.leave(phone)
        #expect(shared.pool.current === a && !a.hidden, "the late leave of the pane screen hides nothing")

        shared.leave(window)
        #expect(shared.pool.current == nil && a.hidden && shared.pool.hidden.map(\.tabId) == ["t1"])
        #expect(c.views[0].closes == 0, "hidden, still connected")
        #expect(shared.display(for: phone, client: c, machineId: "m", tabId: "t1", theme: .test) === a)
        #expect(c.opened.map(\.tab) == ["t1"], "no second view")
    }

    /// The iPhone's pane screen appears before the window has gone (the Duo folded) and shows
    /// another tab: the window leaving late leaves the pane screen's view alone.
    @Test func theWindowLeavingLateLeavesThePaneScreensView() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        let phone = FakeScreen(), window = FakeScreen()
        shared.follow(c)
        let a = shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 120, rows: 40)
        await waitFor { a.phase == .open }
        let b = shared.display(for: phone, client: c, machineId: "m", tabId: "t2", theme: .test)!
        #expect(a.hidden, "the window's tab is hidden by the pane screen's display")
        shared.leave(window)
        #expect(shared.pool.current === b && shared.current(for: phone) === b)
    }

    /// A terminal taking the keyboard is the business of the screen that holds the view.
    @Test func focusGoesToTheScreenThatHoldsTheView() {
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        let c = FakeViewClient()
        let phone = FakeScreen(), window = FakeScreen()
        shared.display(for: phone, client: c, machineId: "m", tabId: "t1", theme: .test)
        shared.terminalFocused("x1")
        shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test)
        shared.terminalFocused("x2")
        #expect(phone.focused == ["x1"] && window.focused == ["x2"])
        // The window leaves while the pane screen still claims the view: the pane screen holds it again.
        shared.leave(window)
        shared.terminalFocused("x3")
        #expect(window.focused == ["x2"] && phone.focused == ["x1", "x3"])
    }

    /// The iPad's window displays after the iPhone's pane screen (the Duo unfolded), then the pane screen, still
    /// alive, displays again (a late update of the layout going away) and leaves: the window keeps the view, shown.
    @Test func anOlderScreenDisplayingAgainTakesNothingBack() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        let phone = FakeScreen(), window = FakeScreen()
        shared.follow(c)
        let a = shared.display(for: phone, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 40, rows: 30)
        await waitFor { a.phase == .open }
        #expect(shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test) === a)
        #expect(shared.display(for: phone, client: c, machineId: "m", tabId: "t1", theme: .test) == nil, "the older screen takes nothing back")
        #expect(shared.current(for: window) === a && shared.current(for: phone) == nil)
        shared.leave(phone)
        #expect(shared.current(for: window) === a && !a.hidden, "the window's view stays shown")
    }

    /// The newer screen leaves while an older one still claims the view (the newer layout's view went first): the
    /// older one holds it at once and its own tab is shown, with no display of its own.
    @Test func theNewestRemainingScreenHoldsTheViewWhenTheHolderLeaves() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        let phone = FakeScreen(), window = FakeScreen()
        shared.follow(c)
        let a = shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 120, rows: 40)
        await waitFor { a.phase == .open }
        let b = shared.display(for: phone, client: c, machineId: "m", tabId: "t2", theme: .test)!
        #expect(a.hidden && shared.current(for: phone) === b)
        shared.leave(phone)
        #expect(shared.current(for: window) === a && shared.pool.current === a, "the window holds the view again, its tab shown")
        await waitFor { !a.hidden }
    }

    /// A tab the window draws no terminal of: every view of it closes, the shown one, a hidden one
    /// and one still opening, and a size claim waiting for the layout's rest goes with it. Hiding is
    /// not enough (a hidden view keeps the tab's size in the runtime). Other tabs' views stay.
    @Test func releaseClosesEveryViewOfTheTab() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let clock = RestClock()
        let rest = LayoutRest(schedule: clock.schedule)
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        pool.rest = rest
        let shared = SharedSessionPool(pool: pool)
        let window = FakeScreen()
        shared.follow(c)
        let a = shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 80, rows: 24)
        clock.advance()
        await waitFor { a.phase == .open }
        let b = shared.display(for: window, client: c, machineId: "m", tabId: "t2", theme: .test)!
        b.open(cols: 80, rows: 24)
        clock.advance()
        await waitFor { b.phase == .open }
        #expect(a.hidden && pool.hidden.map(\.tabId) == ["t1"])

        // A hidden view closes; the shown tab's stays.
        shared.release(machineId: "m", tabId: "t1")
        #expect(pool.hidden.isEmpty && pool.current === b)
        await waitFor { c.views[0].closed }
        #expect(c.views[0].inputs == ["visibility false"], "never shown again")
        #expect(!c.views[1].closed)

        // The shown view closes.
        shared.release(machineId: "m", tabId: "t2")
        #expect(pool.current == nil && shared.current(for: window) == nil)
        await waitFor { c.views[1].closed }

        // A neighbour warming and a shown tab, both waiting for the layout's rest to open: both stop,
        // their claims go, and nothing opens once the layout rests.
        let spring = rest.hold()
        pool.warm(client: c, machineId: "m", tabId: "t3", cols: 80, rows: 24, theme: .test)
        let d = shared.display(for: window, client: c, machineId: "m", tabId: "t4", theme: .test)!
        d.open(cols: 90, rows: 30)
        #expect(rest.waitingReports == 2 && pool.warming.map(\.tabId) == ["t3"])
        shared.release(machineId: "m", tabId: "t3")
        shared.release(machineId: "m", tabId: "t4")
        #expect(rest.waitingReports == 0, "their size claims went with them")
        #expect(pool.warming.isEmpty && pool.hidden.isEmpty && pool.current == nil)
        spring.release()
        clock.advance(.seconds(1))
        for _ in 0..<20 { await Task.yield() }
        #expect(c.opened.map(\.tab) == ["t1", "t2"], "no view opened for them")
        #expect(d.phase == .idle)
    }

    /// A new client closes every view once, and the kept surfaces with them, whichever screen
    /// sees it first; the other screen seeing the same client closes nothing more.
    @Test func aNewClientClosesEveryViewOnce() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let shared = SharedSessionPool(pool: TerminalSessionPool(makeSurface: surf.factory))
        var dropped = 0
        shared.onNewClient = { dropped += 1 }
        let phone = FakeScreen(), window = FakeScreen()
        shared.follow(c)
        #expect(dropped == 1)
        let a = shared.display(for: window, client: c, machineId: "m", tabId: "t1", theme: .test)!
        a.open(cols: 80, rows: 24)
        await waitFor { a.phase == .open }
        shared.follow(c)
        #expect(dropped == 1 && shared.pool.current === a, "the same client closes nothing")

        let c2 = FakeViewClient()
        shared.follow(c2)
        await waitFor { c.views[0].closes == 1 }
        #expect(dropped == 2 && shared.pool.current == nil)
        let b = shared.display(for: phone, client: c2, machineId: "m", tabId: "t1", theme: .test)!
        shared.follow(c2)
        #expect(dropped == 2 && shared.pool.current === b, "the other screen sees the same new client: nothing more closes")
        shared.follow(nil)
        #expect(dropped == 3 && shared.pool.current == nil)
    }
}
