#if os(iOS) && DEBUG
import AppState
import Foundation

/// The demo's ticker terminal (DemoClient, `YAHUI_UITEST_DEMO_TICKER`): a view of one terminal that prints a numbered
/// line every half second (Tick 1, Tick 2, …), as a busy program does. The number counts half seconds from `since`, so a
/// view opened again goes on where the last one was.
final class DemoTicker: TerminalViewHandle, @unchecked Sendable {
    private let lock = NSLock()
    private let terminalId: String
    private let since: Date
    private var pending: [ViewEventValue]
    private var waiter: CheckedContinuation<[ViewEventValue]?, Never>?
    private var closed = false
    private var timer: DispatchSourceTimer?
    private var item: UInt64 = 0

    init(terminalId: String, since: Date) {
        self.terminalId = terminalId
        self.since = since
        pending = [.output(terminalId: terminalId, full: true, cols: nil, rows: nil, data: Data("\u{1b}[2J\u{1b}[H".utf8))]
        let t = DispatchSource.makeTimerSource(queue: .global())
        t.schedule(deadline: .now() + 0.5, repeating: .milliseconds(500))
        t.setEventHandler { [weak self] in self?.tick() }
        timer = t
        t.resume()
    }

    private func tick() {
        let n = Int(Date().timeIntervalSince(since) * 2)
        push(.output(terminalId: terminalId, full: false, cols: nil, rows: nil, data: Data("Tick \(n)\r\n".utf8)))
    }

    private func push(_ e: ViewEventValue) {
        lock.lock()
        guard !closed else { lock.unlock(); return }
        pending.append(e)
        guard let w = waiter else { lock.unlock(); return }
        waiter = nil
        let out = pending
        pending = []
        lock.unlock()
        w.resume(returning: out)
    }

    func describe() -> ViewDescription {
        ViewDescription(viewId: "demo-ticker", mode: .stream, members: [ViewMemberSize(terminalId: terminalId)], visibility: true)
    }

    func nextEvents() async -> [ViewEventValue]? {
        await withCheckedContinuation { (c: CheckedContinuation<[ViewEventValue]?, Never>) in
            lock.lock()
            if closed { lock.unlock(); c.resume(returning: nil); return }
            if !pending.isEmpty {
                let out = pending
                pending = []
                lock.unlock()
                c.resume(returning: out)
                return
            }
            waiter = c
            lock.unlock()
        }
    }

    func close() async {
        let w: CheckedContinuation<[ViewEventValue]?, Never>? = lock.withLock {
            closed = true
            timer?.cancel()
            timer = nil
            defer { waiter = nil }
            return waiter
        }
        w?.resume(returning: nil)
    }

    private func next() -> UInt64 { lock.withLock { item += 1; return item } }
    func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 { next() }
    func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { next() }
    func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { next() }
    func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { next() }
    func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { next() }
    func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 { next() }
    func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 { next() }
    func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64 { next() }
    func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 { next() }
    func setTheme(_ theme: TerminalThemeValue) async {}
}
#endif
