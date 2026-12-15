import Foundation
import Observation

// What is drawn as chat, for the order in which a machine's watches ask
// again after its connection comes back (03.03 §8.2): the focused pane's
// conversation first, then the others on screen, then the rest in the order
// they were first watched. The client library keeps that order; the app
// tells it what is on screen (`ClientAPI.setVisibleConversations`) whenever
// that changes, and before the watch of a newly shown pane is opened, so the
// watch's first request is already in its class. Nothing is told again on a
// reconnect: the library keeps the last value.
//
// One model draws one window and has a client of its own (the Mac's main
// window; the Test Run window has its own model and client; the iPhone and
// the iPad run one scene), so what the model reads is everything its client's
// conversations are drawn in.
//
// What is on screen is pure (`OnScreen.window`, the iPhone's
// `PhoneOnScreen`); `AppModel.followOnScreen` reads it, follows every state
// it read and makes the one call.

/// The conversations drawn as chat now.
public struct OnScreen: Equatable, Sendable {
    /// The conversation of the chat pane that has the focus; nil: no chat pane has it.
    public var focused: PreloadTarget?
    /// The other conversations drawn as chat, in the tab's pane order (a pane's sub-agent right after
    /// it), each once.
    public var visible: [PreloadTarget]

    public init(focused: PreloadTarget?, visible: [PreloadTarget]) { self.focused = focused; self.visible = visible }

    /// Nothing drawn as chat: the watches ask again in the order they were first asked for.
    public static let nothing = OnScreen(focused: nil, visible: [])

    /// The Mac's and the iPad's window: every plate of the displayed tab (only
    /// `alone` when a pane is shown alone: maximized, or a tab zoomed in Herdr)
    /// whose pane shows its chat; the focused plate's conversation is focused.
    /// A pane showing its terminal counts for nothing. The sub-agent a drawn
    /// chat pane shows with it (`subagents`, by pane) is visible.
    public static func window(machineId: String, tab: PreloadScene.Tab, alone: String?, subagents: [String: String]) -> OnScreen {
        let drawn = tab.panes.filter { alone == nil || $0.id == alone }
        func target(_ c: String?) -> PreloadTarget? { c.map { PreloadTarget(machineId: machineId, conversationId: $0) } }
        let focused = target(drawn.first { $0.id == tab.current }?.conversationId)
        var visible: [PreloadTarget] = []
        func add(_ t: PreloadTarget?) {
            guard let t, t != focused, !visible.contains(t) else { return }
            visible.append(t)
        }
        for p in drawn where p.conversationId != nil {
            add(target(p.conversationId))
            add(target(subagents[p.id]))
        }
        return OnScreen(focused: focused, visible: visible)
    }
}

extension AppModel {
    /// The conversation a pane draws as chat; nil: it shows its terminal, or has no conversation.
    public func chatConversation(_ machineId: String, _ paneId: String) -> String? {
        paneMode(machineId, paneId) == .chat ? chatBinding(machineId, paneId)?.conversationId : nil
    }

    /// What this window draws as chat (`OnScreen.window`). It reads only what
    /// decides that: whether the window is shown (and nothing else while it is
    /// not), the selected workspace's displayed tab (`displayedTab(of:)`), the
    /// conversation each of its panes draws as chat, its focused pane, the
    /// pane it shows alone and the sub-agents its panes show (`showSubagent`).
    /// Not the connection: while its machine is unreachable a chat pane still
    /// counts, it is what shows once the machine is back. No other tab is read.
    public func windowOnScreen() -> OnScreen {
        guard window.windowVisible, let ref = window.selectedWorkspace, let tab = displayedTab(of: ref) else { return .nothing }
        return OnScreen.window(machineId: ref.machineId, tab: sceneTab(ref.machineId, tab), alone: shownAlone(in: tab),
                               subagents: chats.subagents(machineId: ref.machineId))
    }

    /// Pane `paneId`'s chat shows sub-agent `conversationId` with it (nil:
    /// none): the chat page's side view, or on touch the top level of the
    /// sheet opened from it. It is visible while its pane draws its chat.
    /// Called before the sub-agent's watch opens: the client is told now, so
    /// that watch's first request is already in its class.
    public func showSubagent(_ conversationId: String?, machineId: String, paneId: String) {
        chats.setSubagent(conversationId, machineId: machineId, paneId: paneId)
        tellOnScreenBeforeWatch()
    }

    /// What is on screen now: the platform's reader (`onScreenReader`), else this window.
    func onScreenNow() -> OnScreen { onScreenReader?() ?? windowOnScreen() }

    /// Reads what is on screen, tells the client when it differs from what
    /// it was told last, and reads it again whenever anything it read
    /// changes: the one place that follows it. Also run when a client is
    /// attached, when the reader is replaced, and before the links are
    /// checked on a return to the foreground (`resumed`).
    func followOnScreen() {
        onScreenFollow += 1
        let follow = onScreenFollow
        onScreenChanged = false
        let now = withObservationTracking {
            onScreenNow()
        } onChange: { [weak self] in
            // Called before the change is made, on the main actor (everything read is the main actor's):
            // marked now (`tellOnScreenBeforeWatch`), read after it. A later follow replaces this one.
            MainActor.assumeIsolated {
                guard let self, self.onScreenFollow == follow else { return }
                self.onScreenChanged = true
                Task { @MainActor [weak self] in
                    guard let self, self.onScreenFollow == follow else { return }
                    self.followOnScreen()
                }
            }
        }
        tellOnScreen(now)
    }

    /// Before a new watch is opened (`ChatStore.beforeWatch`), most often
    /// inside a view's body. The client has what is on screen unless
    /// something it was read from changed and the follow has not read it
    /// again yet; then it is read and told now, so the watch's first request
    /// is already in its class. Nothing is followed here (`followOnScreen`
    /// does, in its own turn). While nothing changed nothing is read, so the
    /// view gains no dependency; after such a change it does until its next
    /// evaluation: a read of observed state inside a body counts for that
    /// body, and Swift has no way to read it without.
    func tellOnScreenBeforeWatch() {
        guard onScreenChanged else { return }
        tellOnScreen(onScreenNow())
    }

    private func tellOnScreen(_ now: OnScreen) {
        guard let client, onScreenTold != now else { return }
        onScreenTold = now
        client.setVisibleConversations(focused: now.focused, visible: now.visible)
    }
}
