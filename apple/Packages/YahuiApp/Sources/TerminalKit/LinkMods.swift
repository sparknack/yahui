import GhosttyKit

/// The modifiers a terminal view gives Ghostty with the pointer, the same on every platform.
///
/// Link mode is ⌘ held without ⌃ and ⌥ (⇧ and Caps Lock do not count). In link mode Ghostty
/// gets exactly `super`, and `super` with `shift` while the program holds the mouse: Ghostty then
/// looks for links only with ⇧ held and drops ⇧ before it compares with its link modifier (⌘).
/// So the link under the pointer is underlined and reported in both view modes, also while the
/// program reads the mouse. Outside link mode Ghostty gets the real modifiers.
public enum LinkMods {
    /// Whether `real` (the modifiers held) is link mode.
    public static func linkMode(_ real: ghostty_input_mods_e) -> Bool {
        let m = real.rawValue
        return m & GHOSTTY_MODS_SUPER.rawValue != 0 && m & (GHOSTTY_MODS_CTRL.rawValue | GHOSTTY_MODS_ALT.rawValue) == 0
    }

    /// The modifiers for `ghostty_surface_mouse_pos` and `modsChanged`. `captured`: the program
    /// holds the mouse (`ghostty_surface_mouse_captured`).
    public static func forGhostty(real: ghostty_input_mods_e, captured: Bool) -> ghostty_input_mods_e {
        guard linkMode(real) else { return real }
        return ghostty_input_mods_e(GHOSTTY_MODS_SUPER.rawValue | (captured ? GHOSTTY_MODS_SHIFT.rawValue : 0))
    }
}
