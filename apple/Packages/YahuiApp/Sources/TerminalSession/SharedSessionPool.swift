import AppState
import Foundation
import Observation

/// A screen that shows the views of a `SharedSessionPool`: the Mac's and the iPad's window
/// (`Shell`), the iPhone's pane screen.
@MainActor public protocol SessionScreen: AnyObject {
    /// A terminal of the view this screen shows took the keyboard (a click or a tap in it).
    func terminalFocused(_ terminalId: String)
}

/// One session pool that the screens of an app or a window show in turn. On iOS the iPhone's
/// screens and the iPad's window share the app's one pool, and a size-class change swaps them;
/// the Mac's window is the only screen of its pool.
///
/// The screens that display claim the pool's view (`NewestClaim`): the newest screen that displays
/// and has not left holds it, whatever order the two layouts' screens report in. Its terminals'
/// focus goes to that screen, and only what it displays is shown. A screen already claiming never
/// takes the view back from a newer one; what it asks to display is kept for when it holds the view
/// again. When the holder leaves, the newest remaining screen holds the view at once and its tab is
/// shown; with none left the view is hidden (kept connected) or closed.
///
/// Views and kept surfaces belong to the client that made them: another client (or none)
/// closes them all, once, whichever screen sees it first.
@MainActor @Observable public final class SharedSessionPool {
    public let pool: TerminalSessionPool
    /// The screen that holds the view (its identity, so that a screen's view of the pool follows it).
    public private(set) var owner: ObjectIdentifier?
    @ObservationIgnored private let claims = NewestClaim<any SessionScreen>()
    /// What each claiming screen asked to display last.
    @ObservationIgnored private var asked: [ObjectIdentifier: Asked] = [:]
    /// A new client closed every view: the kept surfaces go too (`SurfaceRegistry.dropKept`).
    @ObservationIgnored public var onNewClient: (() -> Void)?
    @ObservationIgnored private var clientId: ObjectIdentifier?

    private struct Asked {
        let client: (any ClientAPI)?
        let machineId: String?
        let tabId: String?
        let theme: TerminalThemeValue
    }

    public init(pool: TerminalSessionPool) {
        self.pool = pool
        claims.onChange = { [weak self] _, new in self?.handed(to: new) }
    }

    /// Whether `screen` holds the pool's view.
    public func shows(_ screen: any SessionScreen) -> Bool {
        owner == ObjectIdentifier(screen) && claims.holds(screen)
    }

    /// The pool's shown view, while `screen` holds it.
    public func current(for screen: any SessionScreen) -> TabTerminalSession? {
        shows(screen) ? pool.current : nil
    }

    /// Follows the app's client: a different one (or none) closes every view and kept surface.
    public func follow(_ client: (any ClientAPI)?) {
        let id = client.map { ObjectIdentifier($0 as AnyObject) }
        guard id != clientId else { return }
        pool.closeAll()
        onNewClient?()
        clientId = id
        // What the screens asked for was the old client's: a screen holding the view next shows nothing until it
        // displays again.
        asked.removeAll()
    }

    /// Shows `tabId`'s view for `screen` (nil: none; a nil client: none, as for a read-only
    /// device) with the screen's terminal theme while it holds the pool's view; a screen that displays
    /// for the first time since it left holds it from now on. Nil while a newer screen holds it.
    @discardableResult
    public func display(for screen: any SessionScreen, client: (any ClientAPI)?, machineId: String?, tabId: String?,
                        theme: TerminalThemeValue) -> TabTerminalSession? {
        asked[ObjectIdentifier(screen)] = Asked(client: client, machineId: machineId, tabId: tabId, theme: theme)
        claims.claim(screen)
        guard shows(screen) else { return nil }
        return pool.display(client: client, machineId: machineId, tabId: tabId, theme: theme)
    }

    /// `screen` left or went out of sight. When it held the view, the newest remaining screen holds
    /// it and its tab is shown; with none left the view is hidden (kept connected) or closed.
    public func leave(_ screen: any SessionScreen) {
        asked[ObjectIdentifier(screen)] = nil
        claims.release(screen)
    }

    /// The holder changed to `screen`: what it asked for is shown (nil: none holds it, nothing is).
    private func handed(to screen: (any SessionScreen)?) {
        owner = screen.map { ObjectIdentifier($0) }
        guard let a = screen.flatMap({ asked[ObjectIdentifier($0)] }) else {
            pool.parkCurrent()
            return
        }
        pool.display(client: a.client, machineId: a.machineId, tabId: a.tabId, theme: a.theme)
    }

    /// The screen draws none of the tab's terminals (each pane it shows shows its chat): every view
    /// of the tab closes, shown, hidden or still opening, so the runtime's size and focus of the tab
    /// are left to the clients still viewing it (`TerminalSessionPool.closeTab`).
    public func release(machineId: String, tabId: String) {
        pool.closeTab(machineId: machineId, tabId: tabId)
    }

    /// A terminal took the keyboard: the screen that holds the view hears of it.
    public func terminalFocused(_ terminalId: String) {
        claims.holder?.terminalFocused(terminalId)
    }
}
