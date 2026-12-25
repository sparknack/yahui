#if os(macOS)
import AppKit
import SwiftUI
import Testing
@testable import ShellUI

extension ShellWindowSuites {
/// `TruncationProbe` says whether a one-line text is cut off where it is drawn: a row's help tag then has
/// its title and line 2 in full.
@Suite("Truncation probe", .serialized) @MainActor
struct TruncationProbeTests {
    @Observable final class Probe {
        var cut: Bool
        var width: CGFloat
        init(cut: Bool, width: CGFloat) { self.cut = cut; self.width = width }
    }

    private struct Probed: View {
        @Bindable var probe: Probe
        var body: some View {
            Text(String(repeating: "a title longer than its row ", count: 6)).lineLimit(1)
                .modifier(TruncationProbe(cut: $probe.cut))
                .frame(width: probe.width, alignment: .leading)
                .frame(width: TruncationProbeTests.wide + 40, height: 60, alignment: .leading)
        }
    }

    static let narrow: CGFloat = 80
    static let wide: CGFloat = 1600

    private func host(_ probe: Probe) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: Self.wide + 40, height: 60), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: Probed(probe: probe))
        window.orderFront(nil)
        return window
    }

    /// Lets the main actor run: layout passes and the probe's actions are jobs on it.
    private func settle(_ window: NSWindow) async {
        for _ in 0..<6 {
            window.contentView?.layoutSubtreeIfNeeded()
            try? await Task.sleep(for: .seconds(0.05))
        }
    }

    @Test func aLongTextIsCutInANarrowWidthAndWholeInAWideOne() async {
        let narrow = Probe(cut: false, width: Self.narrow)
        let w1 = host(narrow)
        await settle(w1)
        #expect(narrow.cut)
        w1.close()

        let wide = Probe(cut: true, width: Self.wide)
        let w2 = host(wide)
        await settle(w2)
        #expect(!wide.cut)
        w2.close()
    }

    @Test func narrowWideNarrowFlipsTheFlagBothWays() async {
        let probe = Probe(cut: false, width: Self.narrow)
        let window = host(probe)
        await settle(window)
        #expect(probe.cut)
        probe.width = Self.wide
        await settle(window)
        #expect(!probe.cut)
        probe.width = Self.narrow
        await settle(window)
        #expect(probe.cut)
        window.close()
    }
}
}
#endif
