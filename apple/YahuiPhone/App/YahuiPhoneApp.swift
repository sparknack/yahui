import AppState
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

    init() {
        let vault = KeychainVault()
        if ProcessInfo.processInfo.arguments.contains("-YahuiReset") {
            if let id = Bundle.main.bundleIdentifier { UserDefaults.standard.removePersistentDomain(forName: id) }
            vault.clear()
        }
        let env = PhoneEnvironment(storage: DefaultsStorage(), vault: vault)
        env.start()
        env.startDebugBridge()
        _env = State(initialValue: env)
    }

    var body: some Scene {
        WindowGroup {
            PhoneRoot(env: env)
        }
    }
}
