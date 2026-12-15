import GhosttyKit
import Testing
@testable import TerminalKit

/// The modifiers the views give Ghostty with the pointer: ⌘ alone (⇧ and Caps Lock aside) is link
/// mode, `super` for Ghostty, with `shift` while the program holds the mouse; anything else as held.
@Suite("Link modifiers")
struct LinkModsTests {
    private func mods(_ bits: ghostty_input_mods_e...) -> ghostty_input_mods_e {
        ghostty_input_mods_e(bits.reduce(UInt32(0)) { $0 | $1.rawValue })
    }

    @Test func commandIsLinkMode() {
        let cmd = mods(GHOSTTY_MODS_SUPER)
        #expect(LinkMods.forGhostty(real: cmd, captured: false) == cmd)
        #expect(LinkMods.forGhostty(real: mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_SHIFT), captured: false) == cmd, "⇧ is ignored")
        #expect(LinkMods.forGhostty(real: cmd, captured: true) == mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_SHIFT),
                "the program holds the mouse")
        #expect(LinkMods.forGhostty(real: mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_SUPER_RIGHT, GHOSTTY_MODS_CAPS), captured: false) == cmd,
                "the right ⌘ and Caps Lock: exactly super, which Ghostty compares with its link modifier")
        #expect(LinkMods.linkMode(mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_SHIFT)))
    }

    @Test func otherModifiersAreAsHeld() {
        for real in [mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_ALT), mods(GHOSTTY_MODS_SUPER, GHOSTTY_MODS_CTRL),
                     mods(GHOSTTY_MODS_SHIFT), GHOSTTY_MODS_NONE, mods(GHOSTTY_MODS_CTRL)] {
            #expect(!LinkMods.linkMode(real))
            #expect(LinkMods.forGhostty(real: real, captured: false) == real)
            #expect(LinkMods.forGhostty(real: real, captured: true) == real)
        }
    }
}
