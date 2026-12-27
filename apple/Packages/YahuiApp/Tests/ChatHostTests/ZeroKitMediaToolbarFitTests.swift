import CoreGraphics
import Testing
@testable import ChatHost

/// The rule fitting the picture viewer's toolbar: the name truncates down to about six characters first, then the
/// text buttons become their icons, then the readout leaves, then the controls leave into "…", then the counter,
/// then the name. Every control stays whole on one line at every width.
@Suite("ZeroKit media toolbar fit")
struct ZeroKitMediaToolbarFitTests {
    // Widths of the toolbar's pieces as drawn for a picture on this Mac: the zoom controls (two icons, "Fit", "100%"),
    // the actions ("Copy Image", "Save As…", "Finder"), each icon 16 wide.
    static let zoom: [ZeroKitMediaToolbarFit.Control] = [
        .init(id: "zoom-out", text: 16, icon: 16),
        .init(id: "zoom-in", text: 16, icon: 16),
        .init(id: "fit", text: 18, icon: 16),
        .init(id: "actual-size", text: 30, icon: 16),
    ]
    static let actions: [ZeroKitMediaToolbarFit.Control] = [
        .init(id: "copy", text: 62, icon: 16),
        .init(id: "save", text: 50, icon: 16),
        .init(id: "finder", text: 38, icon: 16),
    ]
    static let leaveOrder = ["finder", "actual-size", "fit", "zoom-out", "zoom-in", "save", "copy"]

    /// A long name (260 wide whole, 48 as "lan…png").
    static func pieces(name: CGFloat = 260, nameMinimum: CGFloat = 48, counter: CGFloat = 0) -> ZeroKitMediaToolbarFit.Pieces {
        .init(name: name, nameMinimum: nameMinimum, counter: counter, readout: 38, close: 16, more: 20, divider: 1,
              gap: 8, spacing: 8)
    }

    /// The toolbar's width inside its insets in a pane `pane` wide: the viewer's margin (18 each side) and the
    /// toolbar's insets (14 each side).
    static func toolbar(pane: CGFloat) -> CGFloat { pane - 36 - 28 }

    static func fit(_ available: CGFloat, _ p: ZeroKitMediaToolbarFit.Pieces = pieces()) -> ZeroKitMediaToolbarFit.Fit {
        ZeroKitMediaToolbarFit.fit(zoom: zoom, actions: actions, leaveOrder: leaveOrder, pieces: p, available: available)
    }

    /// The width the fitted toolbar takes.
    static func used(_ f: ZeroKitMediaToolbarFit.Fit, _ p: ZeroKitMediaToolbarFit.Pieces = pieces()) -> CGFloat {
        var w: [CGFloat] = []
        if f.counter { w.append(p.counter) }
        if f.name > 0 { w.append(f.name) }
        w.append(p.gap)
        let z = zoom.filter { f.shown.contains($0.id) }, a = actions.filter { f.shown.contains($0.id) }
        w += z.map { f.icons ? $0.icon : $0.text }
        if f.readout { w.append(p.readout) }
        if (!z.isEmpty || f.readout) && !a.isEmpty { w.append(p.divider) }
        w += a.map { f.icons ? $0.icon : $0.text }
        if f.more { w.append(p.more) }
        w.append(p.close)
        return w.reduce(0, +) + p.spacing * CGFloat(w.count - 1)
    }

    @Test func wideShowsEverythingAsText() {
        let f = Self.fit(1000)
        #expect(f.name == 260 && !f.icons && f.readout && !f.more)
        #expect(f.shown == ["zoom-out", "zoom-in", "fit", "actual-size", "copy", "save", "finder"])
    }

    /// The name gives up its room first, in the middle, down to its minimum; the buttons keep their text meanwhile.
    @Test func theNameTruncatesFirst() {
        let whole = Self.used(Self.fit(1000))
        let f = Self.fit(whole - 100)
        #expect(!f.icons && f.readout && f.left.isEmpty)
        #expect(f.name == 160)
        let atMinimum = Self.fit(whole - 212)
        #expect(!atMinimum.icons && atMinimum.name == 48)
        let under = Self.fit(whole - 213)
        #expect(under.icons, "under the name's minimum the buttons become icons")
        #expect(under.name >= 48)
    }

    /// At every width: the toolbar fits whenever anything but Close and the name is left to give, and the name is
    /// never under its minimum while a button still shows its text.
    @Test func everyWidthFitsOnOneLine() {
        var lastStage = 0
        for a in stride(from: CGFloat(700), through: 0, by: -1) {
            let f = Self.fit(a)
            if !f.icons {
                #expect(f.name >= 48, "the name is at least its minimum while a button shows text (width \(a))")
            }
            if f.name > 0 {
                #expect(Self.used(f) <= a, "the toolbar fits in \(a)")
            }
            // The stages only move forward as the toolbar narrows.
            let stage = !f.icons ? 0 : f.readout ? 1 : f.left.count < Self.leaveOrder.count ? 2 + f.left.count : 10
            #expect(stage >= lastStage, "width \(a)")
            lastStage = stage
            #expect(f.shown.count + f.left.count == 7)
        }
    }

    /// As the toolbar narrows: the buttons become icons, then the readout leaves, then the controls leave into "…"
    /// in their order, then the name; "…" lists what left in row order.
    @Test func iconsThenReadoutThenControlsLeaveInOrder() {
        var events: [String] = []
        var prev = Self.fit(1000)
        for a in stride(from: CGFloat(1000), through: 0, by: -1) {
            let f = Self.fit(a)
            if f.icons && !prev.icons { events.append("icons") }
            if !f.readout && prev.readout { events.append("readout") }
            // Two can leave in one step: the first brings in "…", which takes room of its own.
            events += Self.leaveOrder.filter { f.left.contains($0) && !prev.left.contains($0) }
            if f.name == 0 && prev.name > 0 { events.append("name") }
            if f.left.count == 2 {
                #expect(f.left == ["actual-size", "finder"], "listed in row order")
                #expect(f.shown == ["zoom-out", "zoom-in", "fit", "copy", "save"])
            }
            prev = f
        }
        #expect(events == ["icons", "readout"] + Self.leaveOrder + ["name"])
    }

    /// In a pane about 390 wide the buttons are icons, nothing leaves, and the name keeps its minimum or more.
    @Test func aPaneOf390() {
        let f = Self.fit(Self.toolbar(pane: 390))
        #expect(f.icons && f.left.isEmpty)
        #expect(f.name >= 48)
        #expect(Self.used(f) <= Self.toolbar(pane: 390))
    }

    /// At the smallest width only the name's start, "…" and Close remain; with no room for even that, Close alone.
    @Test func narrowestKeepsCloseAndMore() {
        let f = Self.fit(100)
        #expect(f.shown.isEmpty && f.more && !f.counter)
        // 100 less the gap (8), "…" (20), Close (16) and three spacings (8 each).
        #expect(f.name == 32)
        let none = Self.fit(40)
        #expect(none.name == 0 && none.more)
    }

    /// A short name ("pic.png") has no shorter minimum: it stays whole until everything else has given up its room.
    @Test func aShortNameStaysWhole() {
        let p = Self.pieces(name: 50, nameMinimum: 50, counter: 40)
        for a in stride(from: CGFloat(500), through: 120, by: -1) {
            let f = Self.fit(a, p)
            #expect(f.name == 50, "width \(a)")
            #expect(Self.used(f, p) <= a, "width \(a)")
        }
        let f = Self.fit(140, p)
        #expect(!f.counter, "the counter leaves after the controls")
    }

    @Test func minimumName() {
        #expect(ZeroKitMediaToolbarFit.minimumName("pic.png") == nil)
        #expect(ZeroKitMediaToolbarFit.minimumName("landing-recording.png") == "lan…png")
    }
}
