#if os(iOS)
import AppState
import Observation
import PhoneState
import QuartzCore
import SwiftUI
import UIKit

/// The iPhone's tab pager (design: Tabs › iPhone, the swipe frame; feel:
/// Safari's address bar): a drag that starts on the tab capsule moves the
/// capsule strip and the pane under it with the finger, the neighbouring
/// tab's capsule and pane coming in beside them. On release the selected
/// tab changes at once when the drag says so, in the same update as the
/// pages are rebased on it (nothing moves on screen), and a spring brings
/// them to rest; a touch during the spring catches it where it is and drags
/// on from the new tab, so quick swipes each move on one tab. The motion is
/// `PhoneState.TabPagerMotion` (unit tested); this class runs its frames
/// (a display link, so a catch knows the position on screen, which a
/// SwiftUI animation does not tell).
@MainActor @Observable final class TabPager {
    /// The pages' offset on screen (points; negative toward the next tab).
    private(set) var offset: CGFloat = 0
    /// A finger is on the capsule, or the spring runs.
    private(set) var moving = false
    /// The pane area's width (one page).
    @ObservationIgnored var width: CGFloat {
        get { CGFloat(motion.width) }
        set { motion.width = Double(newValue) }
    }
    /// Reduce Motion: nothing slides; a release that changes tab cross-fades.
    @ObservationIgnored var reduceMotion: Bool {
        get { motion.reduceMotion }
        set { motion.reduceMotion = newValue }
    }
    /// Tab changes by the pager, and touches that caught a running spring
    /// (diagnostics for the UI tests, debug builds: `pane.pagerState`).
    private(set) var commits = 0
    private(set) var catches = 0

    @ObservationIgnored private var motion = TabPagerMotion()
    @ObservationIgnored private var link: CADisplayLink?
    @ObservationIgnored private var lastFrame: CFTimeInterval = 0

    var settling: Bool { motion.settling }

    /// A finger came down on the capsule (or the drag was recognised): the
    /// keyboard goes; a running spring stops where it is.
    func begin(hasPrevious: Bool, hasNext: Bool) {
        stopLink()
        motion.begin(hasPrevious: hasPrevious, hasNext: hasNext)
        publish()
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }

    /// The finger moved `dx` from where it came down.
    func change(_ dx: CGFloat) {
        motion.change(Double(dx))
        publish()
    }

    /// The finger lifted with `velocity` (points per second): `commit` now
    /// with the tab change, if any, then the spring to rest.
    func end(velocity v: CGFloat, commit: (TabSwipe.Settle) -> Void) {
        let change = motion.end(velocity: Double(v))
        if motion.reduceMotion {
            publish()
            if let change { withAnimation(.easeInOut(duration: 0.25)) { commit(change) } }
            return
        }
        // One update: the new selection and the pages rebased on it.
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) {
            if let change { commit(change) }
            publish()
        }
        startLink()
    }

    /// The offset, the motion flag and the counters as the views read them (each only when it changed).
    private func publish() {
        let o = CGFloat(motion.offset)
        if offset != o { offset = o }
        if moving != motion.moving { moving = motion.moving }
        if commits != motion.commits { commits = motion.commits }
        if catches != motion.catches { catches = motion.catches }
    }

    private func startLink() {
        stopLink()
        lastFrame = CACurrentMediaTime()
        let l = CADisplayLink(target: Proxy(self), selector: #selector(Proxy.frame(_:)))
        l.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        l.add(to: .main, forMode: .common)
        link = l
    }

    private func stopLink() {
        link?.invalidate()
        link = nil
    }

    fileprivate func frame(_ l: CADisplayLink) {
        let now = l.timestamp
        let dt = min(max(now - lastFrame, 1.0 / 240), 1.0 / 20)
        lastFrame = now
        guard motion.step(dt: dt) else {
            publish()
            return
        }
        stopLink()
        // At rest: the neighbours' pages load now (PagerPage), in one update.
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) { publish() }
    }

    /// The display link holds its target strongly.
    @MainActor private final class Proxy: NSObject {
        weak var pager: TabPager?
        init(_ p: TabPager) { pager = p }
        /// The main run loop calls it (the link is added there).
        @objc func frame(_ l: CADisplayLink) { pager?.frame(l) }
    }
}

/// Places a page (or a capsule) at its slot plus the pager's offset; only
/// this modifier reads the offset, so a frame moves views without asking
/// the pages for a new body.
struct PagerSlot: ViewModifier {
    let pager: TabPager
    let slot: Int
    /// The slot's pitch (a page: the width; a capsule: its width and gap).
    let pitch: CGFloat
    let reduceMotion: Bool

    func body(content: Content) -> some View {
        let x = reduceMotion ? 0 : CGFloat(slot) * pitch
            + CGFloat(TabSwipe.capsuleOffset(pageOffset: Double(pager.offset), pageWidth: Double(pager.width), pitch: Double(pitch)))
        content
            .offset(x: x)
            .opacity(reduceMotion ? (slot == 0 ? 1 : 0) : 1)
    }
}

/// A pager page: its pane (chat page, terminal) once the pager has been at
/// rest with the page in it, then for as long as the page stays one of the
/// three. A tab that only passes by during quick swipes makes no web view
/// and opens no terminal view; the tab they stop on loads when they stop.
struct PagerPage<Content: View>: View {
    /// The pager is at rest (no finger on the capsule, no spring).
    let atRest: Bool
    @ViewBuilder let content: () -> Content
    @State private var loaded = false

    var body: some View {
        ZStack {
            if loaded || atRest {
                content()
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityIdentifier("pane.pending")
            }
        }
        .onAppear { if atRest { loaded = true } }
        .onChange(of: atRest) { _, rest in if rest { loaded = true } }
    }
}
#endif
