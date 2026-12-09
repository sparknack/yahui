#if DEBUG
import AppKit
import AppState
import Foundation
import PaneLayout
import ShellUI

/// The performance driver's side in the app (debug builds with `--control`):
/// how busy the main thread is (every wake of its
/// run loop until it sleeps again, the frame's commit included), the view body
/// counters (`PerfProbe`), CPU time, and the synthetic fleet's load. The
/// driver resets, acts (the control socket's own ops or the ones here), waits,
/// then reads what the main thread did since the reset.
@MainActor enum PerfChannel {
    /// Main-thread busy periods: wake → sleep of the main run loop (ns, uptime clock).
    @MainActor final class Meter {
        static let shared = Meter()
        private(set) var periods: [(start: UInt64, end: UInt64)] = []
        private var wokeAt: UInt64 = 0
        private var observers: [CFRunLoopObserver] = []
        /// Launch milestones (ns, uptime clock).
        var launched: UInt64 = 0
        var firstRows: UInt64 = 0
        var firstIdleWithRows: UInt64 = 0
        var rowsCheck: (@MainActor () -> Bool)?

        static func now() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }

        func install() {
            guard observers.isEmpty else { return }
            PerfChannel.traceCrashes()
            // First thing after a wake, last thing before sleeping (after Core Animation's commit).
            let wake = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.afterWaiting.rawValue, true, CFIndex.min) { _, _ in
                MainActor.assumeIsolated { Meter.shared.wokeAt = Meter.now() }
            }
            let sleep = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, CFIndex.max) { _, _ in
                MainActor.assumeIsolated { Meter.shared.slept() }
            }
            for o in [wake, sleep].compactMap({ $0 }) {
                CFRunLoopAddObserver(CFRunLoopGetMain(), o, .commonModes)
                observers.append(o)
            }
        }

        private func slept() {
                let t = Meter.now()
                if self.wokeAt > 0 {
                    self.periods.append((self.wokeAt, t))
                    if self.periods.count > 200_000 { self.periods.removeFirst(100_000) }
                }
                self.wokeAt = 0
                if self.firstIdleWithRows == 0, self.rowsCheck?() == true {
                    if self.firstRows == 0 { self.firstRows = t }
                    self.firstIdleWithRows = t
                }
        }

        func since(_ t0: UInt64, until t1: UInt64) -> [(start: UInt64, end: UInt64)] {
            periods.filter { $0.end > t0 && $0.end <= t1 }
        }
    }

    nonisolated(unsafe) static var fleet: PerfFleetClient?
    static var t0: UInt64 = 0
    static var cpu0: Double = 0
    static var resizes0 = 0
    static var changes0 = 0
    static var timer: Timer?

    static func cpuSeconds() -> Double {
        var u = rusage()
        getrusage(RUSAGE_SELF, &u)
        return Double(u.ru_utime.tv_sec) + Double(u.ru_utime.tv_usec) / 1e6 + Double(u.ru_stime.tv_sec) + Double(u.ru_stime.tv_usec) / 1e6
    }

    /// The process's start (ns, uptime clock), from the kernel's start time.
    static func processStart() -> UInt64 {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return 0 }
        let tv = info.kp_proc.p_un.__p_starttime
        let started = Double(tv.tv_sec) + Double(tv.tv_usec) / 1e6
        let ago = Date().timeIntervalSince1970 - started
        return Meter.now() - UInt64(max(0, ago) * 1e9)
    }
    static var started: UInt64 = 0

    static func ms(_ ns: UInt64) -> Double { (Double(ns) / 1e4).rounded() / 100 }

    static func reset() {
        PerfProbe.enabled = true
        PerfProbe.reset()
        t0 = Meter.now()
        cpu0 = cpuSeconds()
        resizes0 = PerfCounters.resizes
        changes0 = fleet?.changeCount ?? 0
    }

    /// What the main thread did since the reset (the request being handled excluded).
    static func read(now: UInt64) -> [String: Any] {
        let ps = Meter.shared.since(t0, until: now)
        let durations = ps.map { $0.end - max($0.start, t0) }
        let busy = durations.reduce(0, +)
        let elapsed = now - t0
        let settle = ps.last.map { $0.end - t0 } ?? 0
        let sorted = durations.sorted()
        func pct(_ p: Double) -> Double { sorted.isEmpty ? 0 : ms(sorted[min(sorted.count - 1, Int(Double(sorted.count) * p))]) }
        return [
            "elapsed_ms": ms(elapsed), "busy_ms": ms(busy), "settle_ms": ms(settle), "wakes": ps.count,
            "max_ms": ms(sorted.last ?? 0), "p50_ms": pct(0.5), "p95_ms": pct(0.95),
            "hitches": durations.filter { $0 > 16_700_000 }.count,
            "cpu_s": ((cpuSeconds() - cpu0) * 1000).rounded() / 1000,
            "resizes": PerfCounters.resizes - resizes0,
            "changes": (fleet?.changeCount ?? 0) - changes0,
            "bodies": PerfProbe.snapshot(),
            "times": PerfProbe.timesSnapshot().mapValues { ($0 * 100).rounded() / 100 },
            // Each period since the reset (ms from the reset), for the driver's own settle rule.
            "periods": ps.suffix(5000).map { [ms(max($0.start, t0) - t0), ms($0.end - t0)] },
        ]
    }

    /// Runs `step(i)` `count` times at `hz` on the main run loop (a drag, a scroll, a live resize).
    static func animate(count: Int, hz: Double, _ step: @escaping @MainActor (Int) -> Void) {
        timer?.invalidate()
        final class Step: @unchecked Sendable { var i = 0 }
        let s = Step()
        nonisolated(unsafe) let step = step
        timer = Timer.scheduledTimer(withTimeInterval: 1 / hz, repeats: true) { t in
            let done = MainActor.assumeIsolated { () -> Bool in
                step(s.i)
                s.i += 1
                return s.i >= count
            }
            if done { t.invalidate() }
        }
    }

    /// The sidebar list's scroll view: the one under the middle of its frame (`sidebar-list`), else the leftmost.
    static func sidebarScrollView(_ window: NSWindow?) -> NSScrollView? {
        guard let content = window?.contentView else { return nil }
        var all: [NSScrollView] = []
        func find(_ v: NSView) {
            if let s = v as? NSScrollView { all.append(s) }
            v.subviews.forEach(find)
        }
        find(content)
        let inWindow = { (s: NSScrollView) in s.convert(s.bounds, to: nil) }
        if let r = DebugFrames.shared.frames["sidebar-list"] {
            let p = content.convert(content.isFlipped ? NSPoint(x: r.midX, y: r.midY) : NSPoint(x: r.midX, y: content.bounds.height - r.midY), to: nil)
            if let s = all.first(where: { inWindow($0).contains(p) }) { return s }
        }
        return all.min { inWindow($0).minX < inWindow($1).minX }
    }

    /// A crash prints its stack to stderr (the run's app.out), on a stack of its own.
    static func traceCrashes() {
        let size = 1 << 16
        var ss = stack_t(ss_sp: UnsafeMutableRawPointer.allocate(byteCount: size, alignment: 16), ss_size: size, ss_flags: 0)
        sigaltstack(&ss, nil)
        for sig in [SIGSEGV, SIGBUS, SIGILL, SIGTRAP, SIGABRT] {
            var act = sigaction()
            act.__sigaction_u.__sa_handler = { sig in
                var frames = [UnsafeMutableRawPointer?](repeating: nil, count: 128)
                let n = backtrace(&frames, 128)
                backtrace_symbols_fd(&frames, n, 2)
                signal(sig, SIG_DFL)
                raise(sig)
            }
            act.sa_flags = SA_ONSTACK
            sigaction(sig, &act, nil)
        }
    }

    static func handle(_ op: String, _ req: [String: Any], _ env: AppEnvironment) -> [String: Any]? {
        let model = env.model, shell = env.shell
        let now = Meter.now()
        switch op {
        case "perf_reset":
            reset()
            return ControlChannel.ok()
        case "perf_read":
            var r = read(now: now)
            r["window_visible"] = shell.windowVisible
            r["responder"] = shell.window?.firstResponder.map { String(describing: type(of: $0)) } ?? "none"
            return ControlChannel.ok(r)
        case "perf_launch":
            let m = Meter.shared
            return ControlChannel.ok(["start_to_launched_ms": ms(m.launched &- started), "start_to_rows_ms": ms(m.firstRows &- started),
                                      "start_to_idle_with_rows_ms": ms(m.firstIdleWithRows &- started)])
        case "perf_churn":
            guard let f = fleet else { return ControlChannel.fail("no fleet") }
            f.churn(rate: req["rate"] as? Double ?? 0, exclude: req["exclude"] as? String)
            return ControlChannel.ok()
        case "perf_burst":
            guard let f = fleet else { return ControlChannel.fail("no fleet") }
            f.burst(req["count"] as? Int ?? 1, machine: req["machine"] as? String)
            return ControlChannel.ok()
        case "perf_stream":
            guard let f = fleet else { return ControlChannel.fail("no fleet") }
            f.stream(linesPerSecond: req["lines"] as? Double ?? 0)
            return ControlChannel.ok()
        case "perf_collapse":
            guard let id = req["id"] as? String else { return ControlChannel.fail("no id") }
            model.sidebar.setCollapsed(id, req["on"] as? Bool ?? true)
            return ControlChannel.ok()
        case "perf_inspector":
            model.window.inspectorVisible = req["on"] as? Bool ?? !model.window.inspectorVisible
            return ControlChannel.ok()
        case "perf_sidebar":
            model.window.sidebarVisible = req["on"] as? Bool ?? !model.window.sidebarVisible
            return ControlChannel.ok()
        case "perf_split":
            guard let p = req["pane"] as? String, let m = model.window.selectedWorkspace?.machineId else { return ControlChannel.fail("no pane") }
            Task { await model.split(m, p, (req["direction"] as? String) == "down" ? .down : .right) }
            return ControlChannel.ok()
        case "perf_close":
            guard let p = req["pane"] as? String, let m = model.window.selectedWorkspace?.machineId else { return ControlChannel.fail("no pane") }
            Task { await model.requestClosePane(m, p) }
            return ControlChannel.ok()
        case "perf_drag_divider":
            // A divider dragged for `frames` frames at 60 Hz from 0.5 to `to`, then released (the gap's own callbacks).
            guard let tab = model.displayedTab else { return ControlChannel.fail("no tab") }
            let frames = req["frames"] as? Int ?? 60, to = req["to"] as? Double ?? 0.3
            let path = (req["path"] as? [String] ?? []).compactMap(SplitStep.init(rawValue:))
            animate(count: frames + 1, hz: 60) { i in
                let r = 0.5 + (to - 0.5) * Double(min(i, frames)) / Double(frames)
                if i < frames { shell.ratioDrag.changed(tabId: tab.id, path: path, ratio: r) }
                else { shell.ratioDrag.ended(tabId: tab.id, path: path, ratio: r) }
            }
            return ControlChannel.ok()
        case "perf_scroll_sidebar":
            // The sidebar list scrolled by `step` points per frame for `frames` frames, then back.
            guard let s = sidebarScrollView(shell.window) else { return ControlChannel.fail("no list") }
            let frames = req["frames"] as? Int ?? 120, step = req["step"] as? Double ?? 40
            let y0 = s.contentView.bounds.origin.y
            animate(count: frames, hz: 60) { i in
                let half = frames / 2
                let y = y0 + step * Double(i < half ? i : frames - i)
                s.contentView.scroll(to: NSPoint(x: 0, y: y))
                s.reflectScrolledClipView(s.contentView)
            }
            return ControlChannel.ok()
        case "perf_scroll_terminal":
            // Wheel events to the focused pane's terminal (its scrollback), `frames` at 60 Hz.
            guard let tab = model.displayedTab, let p = model.window.focusedPane(in: tab),
                  let tid = model.displayedCatalog?.pane(p)?.terminalId, let v = shell.surfaces.surface(tid)?.view else {
                return ControlChannel.fail("no terminal")
            }
            let frames = req["frames"] as? Int ?? 120
            animate(count: frames, hz: 60) { i in
                let dy: Int32 = i < frames / 2 ? 3 : -3
                if let cg = CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: dy, wheel2: 0, wheel3: 0),
                   let e = NSEvent(cgEvent: cg) {
                    v.scrollWheel(with: e)
                }
            }
            return ControlChannel.ok()
        case "perf_type":
            // `count` key presses at `hz` into the window's first responder (the focused terminal).
            guard let w = shell.window, let tab = model.displayedTab, let p = model.window.focusedPane(in: tab),
                  let tid = model.displayedCatalog?.pane(p)?.terminalId, let v = shell.surfaces.surface(tid)?.view else {
                return ControlChannel.fail("no terminal")
            }
            // The focused pane's terminal takes the keyboard first (as a click in it does).
            model.focusArea = .panes
            if w.firstResponder !== v { w.makeFirstResponder(v) }
            let count = req["count"] as? Int ?? 30, hz = req["hz"] as? Double ?? 20
            // count 0: only the keyboard to the terminal (before a measured run).
            guard count > 0 else { return ControlChannel.ok(["responder": w.firstResponder.map { String(describing: type(of: $0)) } ?? "none"]) }
            let chars = Array("the quick brown fox jumps over the lazy dog ")
            animate(count: count, hz: hz) { i in
                let c = String(chars[i % chars.count])
                for type in [NSEvent.EventType.keyDown, .keyUp] {
                    if let e = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                windowNumber: w.windowNumber, context: nil, characters: c, charactersIgnoringModifiers: c,
                                                isARepeat: false, keyCode: 0) {
                        w.sendEvent(e)
                    }
                }
            }
            return ControlChannel.ok(["responder": w.firstResponder.map { String(describing: type(of: $0)) } ?? "none"])
        case "perf_resize":
            // The window's content resized frame by frame (`frames` at 60 Hz) by `dw` points and back.
            guard let w = shell.window else { return ControlChannel.fail("no window") }
            let frames = req["frames"] as? Int ?? 60, dw = req["dw"] as? Double ?? 300
            let size = w.contentLayoutRect.size
            animate(count: frames + 1, hz: 60) { i in
                let half = Double(frames) / 2
                let f = Double(i) <= half ? Double(i) / half : Double(frames - i) / half
                w.setContentSize(NSSize(width: size.width - dw * f, height: size.height))
            }
            return ControlChannel.ok()
        case "perf_clock":
            // A clock in the window for screenshots: a hand turning clockwise once every `period`
            // seconds (Core Animation, linear) at `x`, `y` (points from the window's top left). Each
            // screenshot reads its own time from the hand (the working mark's speed, frame by frame).
            guard let w = shell.window, let v = w.contentView else { return ControlChannel.fail("no window") }
            let x = req["x"] as? Double ?? 100, y = req["y"] as? Double ?? 480, size = req["size"] as? Double ?? 60
            let period = req["period"] as? Double ?? 4
            let clock = NSView(frame: NSRect(x: x, y: v.isFlipped ? y : v.bounds.height - y - size, width: size, height: size))
            clock.wantsLayer = true
            clock.layer?.backgroundColor = NSColor.white.cgColor
            let hand = CALayer()
            hand.backgroundColor = NSColor.black.cgColor
            hand.bounds = CGRect(x: 0, y: 0, width: 3, height: size / 2 - 2)
            hand.anchorPoint = CGPoint(x: 0.5, y: 0)
            hand.position = CGPoint(x: size / 2, y: size / 2)
            clock.layer?.addSublayer(hand)
            let turn = CABasicAnimation(keyPath: "transform.rotation.z")
            turn.fromValue = 0
            turn.toValue = -2 * Double.pi
            turn.duration = period
            turn.repeatCount = .infinity
            hand.add(turn, forKey: "turn")
            // Above the window's content (beside it in its frame view: the content may lay out its own subviews).
            if let frame = v.superview {
                clock.frame = v.convert(clock.frame, to: frame)
                frame.addSubview(clock, positioned: .above, relativeTo: v)
            }
            return ControlChannel.ok()
        default:
            return nil
        }
    }
}
#endif
