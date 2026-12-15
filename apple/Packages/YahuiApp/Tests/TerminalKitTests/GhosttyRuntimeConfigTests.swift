import GhosttyKit
import Testing
@testable import TerminalKit

/// The iPhone's screens and the iPad's window share the app's one runtime, and each applies the
/// theme when it shows: the config text in use already makes no new config (a size-class change
/// back and forth adds nothing).
@MainActor @Suite("Ghostty runtime config")
struct GhosttyRuntimeConfigTests {
    @Test func theTextInUseMakesNoNewConfig() throws {
        let r = try GhosttyRuntime()
        let text = GhosttyRuntime.configText(foreground: "#d0d0d0", background: "#101010", cursor: nil, palette: [])
        r.updateConfig(text)
        let applied = r.config
        r.updateConfig(text)
        #expect(r.config == applied, "the same text again keeps the config")
        r.updateConfig(GhosttyRuntime.configText(foreground: "#d0d0d0", background: "#101010", cursor: nil, palette: [], fontSize: 15))
        #expect(r.config != applied, "another text makes a new one")
    }

    /// Ghostty finds plain URLs and paths and OSC 8 hyperlinks, and always reports the one
    /// under the mouse (`link-previews`), in every config the apps make.
    @Test func linksAreFoundAndTheHoveredOneIsReported() throws {
        let text = GhosttyRuntime.configText(foreground: "#d0d0d0", background: "#101010", cursor: nil, palette: [])
        let lines = Set(text.split(separator: "\n").map(String.init))
        #expect(lines.isSuperset(of: ["link-url = true", "link-osc8 = true", "link-previews = true"]), "\(text)")
        let r = try GhosttyRuntime(configText: text)
        var on = false
        #expect(ghostty_config_get(r.config, &on, "link-url", 8) && on)
        on = false
        #expect(ghostty_config_get(r.config, &on, "link-osc8", 9) && on)
        var previews: UnsafePointer<CChar>?
        #expect(ghostty_config_get(r.config, &previews, "link-previews", 13))
        #expect(previews.map { String(cString: $0) } == "true")
    }
}
