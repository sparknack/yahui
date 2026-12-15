import AppState
import Foundation
import Observation
import PaneLayout
import ShellUI
import SwiftUI
import TerminalKit
import YahuiBridge

/// The Test Run window (a developer tool, `TestRunGate`): a recorded agent
/// conversation played into a fake terminal by `yahui-gateway testrun hub`
/// and drawn by a second shell of the app (core/yahui-testrun/data/README.md);
/// its controls are a panel under the window (`TestRunControlsPanel`).
///
/// Opening the window makes a short temporary directory (unix socket paths
/// stay under 104 bytes), starts `testrun hub --home DIR` with its stdin
/// held open, connects a second `AppModel` (in-memory storage) and `Shell`
/// to the invite of its ready line, follows `testrun watch` and runs one
/// `testrun ctl` per action. Closing it ends the watch, shuts the test shell
/// down while its hub still answers, closes the hub's stdin (the hub stops
/// its source), waits for it to exit (killed after a timeout) and removes
/// the directory. The main window's model, the user's preferences and the
/// app's own hub are never touched.
@MainActor @Observable final class TestRunController {
    /// The window's scene id.
    static let windowId = "testrun"

    @ObservationIgnored let gateway: URL
    @ObservationIgnored let runtime: GhosttyRuntime
    /// The main window's preferences: the test shell starts from a copy of the ones it displays with.
    @ObservationIgnored let preferences: PreferenceStorage
    /// The open window's session (nil while it is closed).
    private(set) var session: TestRunSession?
    @ObservationIgnored private var run: TestRunProcesses?
    /// The `ctl` calls run one after another, in the order of the actions.
    @ObservationIgnored private var queue: Task<Void, Never>?
    @ObservationIgnored private let keys = TestRunKeyGuard()

    init(gateway: URL, runtime: GhosttyRuntime, preferences: PreferenceStorage) {
        self.gateway = gateway
        self.runtime = runtime
        self.preferences = preferences
    }

    /// The window appeared: a new session, its hub and its shell.
    func open() {
        guard session == nil else { return }
        keys.install(windowId: TestRunWindow.windowIdentifier)
        let storage = MemoryStorage()
        for key in [PreferenceKey.appearance, PreferenceKey.shortcuts, PreferenceKey.terminalAppearance] {
            storage.set(preferences.data(forKey: key), forKey: key)
        }
        let model = AppModel(storage: storage, windowId: "testrun")
        model.openExternal = AppEnvironment.openExternal
        let shell = Shell(model: model, runtime: runtime, windowIdentifier: TestRunWindow.windowIdentifier)
        model.connecting()
        let s = TestRunSession(shell: shell)
        session = s
        guard let dir = TestRunProcesses.makeDirectory() else {
            Self.fail(s, "Test Run could not create its directory in /private/tmp.")
            return
        }
        let run = TestRunProcesses(gateway: gateway, dir: dir, environment: BuiltInHub.environment())
        self.run = run
        s.perform = { [weak self, weak s] action in self?.perform(action, run: run, session: s) }
        Task { await start(run, s) }
    }

    private func start(_ run: TestRunProcesses, _ s: TestRunSession) async {
        let line = await Task.detached { run.startHub() }.value
        guard self.run === run else { return }
        switch line.flatMap(TestRunHubLine.init) {
        case let .ready(gatewayId, socket)?:
            let invite = LocalHubInvite.text(gatewayId: gatewayId, socket: socket)
            s.shell.model.start(invites: invite, source: nil) { try LiveClient(invites: $0) }
            run.startWatch { [weak self, weak s] state in
                Task { @MainActor in if self?.run === run { s?.state = state } }
            } ended: { [weak self, weak s] why in
                Task { @MainActor in if self?.run === run { s?.problem = why ?? "The player's feed ended (testrun watch)." } }
            }
            s.ready = true
            let catalog = await run.ctl(TestRunCall("catalog"))
            guard self.run === run else { return }
            switch catalog {
            case .success(let text):
                if let c = try? TestRunCatalog.decode(Data(text.utf8)) { s.menu = TestRunMenu(c) } else { s.problem = "The catalog could not be read." }
            case .failure(let message):
                s.problem = message
            }
        case let .error(code, message)?:
            Self.fail(s, message.isEmpty ? code : message, remedy: run.errorText())
        case nil:
            Self.fail(s, "The test hub did not start (\(gateway.path)).", remedy: run.errorText())
        }
    }

    private static func fail(_ s: TestRunSession, _ message: String, remedy: String = "") {
        s.shell.model.hubProblem = SetupProblem(code: "testrun", message: message, remedy: remedy)
        s.shell.model.failed(message)
    }

    private func perform(_ action: TestRunAction, run: TestRunProcesses, session: TestRunSession?) {
        let previous = queue
        queue = Task { [weak self, weak session] in
            await previous?.value
            for call in action.calls {
                guard self?.run === run else { return }
                if case .failure(let message) = await run.ctl(call) {
                    if self?.run === run { session?.problem = message }
                    return
                }
            }
        }
    }

    /// The window closed (`wait`: the app quits, so the hub is stopped before returning).
    func close(wait: Bool) {
        guard let s = session else { return }
        keys.uninstall()
        session = nil
        let run = self.run
        self.run = nil
        queue?.cancel()
        queue = nil
        s.perform = { _ in }
        s.controls.close()
        run?.endWatch()
        s.shell.shutdown()
        ChatViewRegistry.shared.remove(model: s.shell.model)
        guard let run else { return }
        // The hub stops its source before it exits (seconds at most).
        if wait {
            run.stop(timeout: 6)
        } else {
            Task.detached { run.stop(timeout: 10) }
        }
    }
}

/// The window's content: the session's view while the window is open.
struct TestRunHost: View {
    let controller: TestRunController

    var body: some View {
        Group {
            if let s = controller.session { TestRunWindow(session: s) } else { Color.clear }
        }
        .onAppear { controller.open() }
        .onDisappear { controller.close(wait: false) }
    }
}

/// Window › Test Run… (offered: `TestRunGate`), and the Test Run menu (the
/// playback controls with their shortcuts) while the Test Run window is key.
struct TestRunCommands: Commands {
    let offered: Bool
    @Environment(\.openWindow) private var openWindow
    /// The key window's Test Run session (`TestRunWindow` publishes it).
    @FocusedValue(TestRunSession.self) private var session

    var body: some Commands {
        CommandGroup(before: .windowList) {
            if offered {
                Button("Test Run…") { openWindow(id: TestRunController.windowId) }
                Divider()
            }
        }
        // Only while the Test Run window is key: a menu item keeps its key even when disabled, and a
        // focused terminal hands every key a menu item has to the menu, so the main window's
        // terminals would lose these keys.
        if offered, let session {
            CommandMenu("Test Run") {
                ForEach(TestRunControl.allCases, id: \.self) { c in
                    Button(c.title(session.state)) { if let a = session.action(c) { session.send(a) } }
                        .keyboardShortcut(c.chord.keyboardShortcut)
                        .disabled(session.action(c) == nil)
                }
            }
        }
    }
}
