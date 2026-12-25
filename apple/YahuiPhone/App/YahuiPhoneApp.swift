import AppState
import PhoneState
import PhoneUI
import SwiftUI

// YahuiPhone: the iPhone app (portrait). Everything but this entry point is in
// apple/Packages/YahuiPhone (PhoneState, PhoneUI) over the shared targets of
// apple/Packages/YahuiApp. Launch arguments (checks only):
//   -YahuiReset         start unpaired with fresh preferences (UI tests)
//   -YahuiReduceMotion  the tab pager as with Reduce Motion (UI tests)
//   YAHUI_CTL (env)     debug builds: the UI tests' script bridge (PhoneDebugBridge)
//   YAHUI_UITEST_DEMO (env)  debug builds: a made-up fleet instead of a hub (DemoClient; PhoneTabsTests)

@main
struct YahuiPhoneApp: App {
    @State private var env: PhoneEnvironment
    // The orientations (landscape on the iPhone only while the full-screen player is up).
    @UIApplicationDelegateAdaptor(PhoneAppDelegate.self) private var appDelegate

    init() {
        // The pairings with their owner (PhoneState's OwnedVault): deleting the app forgets them.
        let vault = OwnedVault(KeychainVault(), owner: KeychainVault(service: "local.yahui.phone.invites.owner"),
                               mark: InstallMark(directory: FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first))
        if ProcessInfo.processInfo.arguments.contains("-YahuiReset") {
            if let id = Bundle.main.bundleIdentifier { UserDefaults.standard.removePersistentDomain(forName: id) }
            vault.clear()
        }
        // Pairings left by an installation whose app was deleted are forgotten before anything uses them.
        vault.launched()
        let env = PhoneEnvironment(storage: DefaultsStorage(), vault: vault)
        env.start()
        env.startDebugBridge()
        _env = State(initialValue: env)
    }

    var body: some Scene {
        let env = env
        WindowGroup {
            PhoneRoot(env: env)
        }
        // iPad with a hardware keyboard: the Mac's menu bar commands.
        .commands { PadCommands() }
        // The usage widget's background refresh: one reading, written for the widget, within 20 s.
        .backgroundTask(.appRefresh(PhoneEnvironment.usageRefreshTask)) { _ = await env.refreshUsageWidget() }
    }
}
