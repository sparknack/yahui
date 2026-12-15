#if os(macOS)
import AppKit
import AppState
#else
import UIKit
#endif
import SwiftUI

// The few platform calls the shared shell views make (sidebar, tab strip,
// plates, inspector, settings, sheets), so those views are written once for
// the Mac and the iPad: the pasteboard,
// "select all" in the field being edited, the Option key held, Esc in a
// field, resize cursors. Everything else AppKit-only stays in the Mac's
// window shell (window chrome, the menu bar, key monitors, the toast panel).
@MainActor public enum Platform {
    /// Puts text on the general pasteboard (Copy Path, Copy in the inspector).
    public static func copy(_ text: String) {
        #if os(macOS)
        NSPasteboard.yahui.clearContents()
        NSPasteboard.yahui.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    /// Selects everything in the text field being edited (a rename field, a
    /// sheet's first field), so typing replaces it.
    public static func selectAllInFocusedField() {
        #if os(macOS)
        NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil)
        #else
        UIApplication.shared.sendAction(#selector(UIResponder.selectAll(_:)), to: nil, from: nil, for: nil)
        #endif
    }

    /// The text field being edited holds marked text (an input method is composing): the arrows,
    /// Return, Tab and Esc belong to the input method then. iPad: false.
    public static func focusedFieldHasMarkedText() -> Bool {
        #if os(macOS)
        (NSApp.keyWindow?.firstResponder as? NSTextView)?.hasMarkedText() ?? false
        #else
        false
        #endif
    }

    /// Where the pointer is on the screen now (to tell whether it has moved). iPad: nil.
    public static var pointerLocation: CGPoint? {
        #if os(macOS)
        NSEvent.mouseLocation
        #else
        nil
        #endif
    }

    /// The Option key is held now (Close Pane ⌥: also end the terminal).
    /// iPad: false (a hardware keyboard's ⌥ is not readable outside an event).
    public static var optionKeyHeld: Bool {
        #if os(macOS)
        NSEvent.modifierFlags.contains(.option)
        #else
        false
        #endif
    }

    /// A gap between plates is hovered by the pointer: the resize cursor.
    /// iPad: the pointer keeps its shape (hover still highlights).
    public static func resizeCursor(_ on: Bool, columns: Bool) {
        #if os(macOS)
        if on { (columns ? NSCursor.columnResize : NSCursor.rowResize).push() } else { NSCursor.pop() }
        #endif
    }

    /// A light haptic tick (a dragged gap catching a snap point). Mac: nothing.
    public static func tick() {
        #if os(iOS)
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        #endif
    }

    /// The Mac's sizes and the iPad's touch sizes for the same control.
    public static func touch(_ mac: CGFloat, pad: CGFloat = 44) -> CGFloat {
        #if os(macOS)
        mac
        #else
        max(mac, pad)
        #endif
    }

    public static var isMac: Bool {
        #if os(macOS)
        true
        #else
        false
        #endif
    }
}

extension Platform {
    /// The edges the window content runs under: on the Mac the title bar
    /// (the tab strip sits in it); on iPad none (the status bar stays clear).
    public static var titleBarEdges: Edge.Set {
        #if os(macOS)
        .top
        #else
        []
        #endif
    }
}

extension View {
    /// iPad: the split view's columns have no navigation bar (the tab strip
    /// and the sidebar's own header are the chrome, as on the Mac).
    public func hidesNavigationBarOnPad() -> some View {
        #if os(macOS)
        return self
        #else
        return toolbar(.hidden, for: .navigationBar)
        #endif
    }

    /// Esc in this view (a field being edited, a sheet). The Mac's
    /// `onExitCommand`; on iPad a hardware keyboard's Escape.
    public func onEscape(_ action: @escaping () -> Void) -> some View {
        #if os(macOS)
        return onExitCommand(perform: action)
        #else
        return onKeyPress(.escape) { action(); return .handled }
        #endif
    }
}

extension View {
    /// A text button drawn as a link (the Mac's `.link` style; iPad: a
    /// borderless button in the link colour).
    public func linkButtonStyle() -> some View {
        #if os(macOS)
        return buttonStyle(.link)
        #else
        return buttonStyle(.borderless)
        #endif
    }
}

/// Opens Settings: the Mac's `SettingsLink` (its Settings window); iPad:
/// the shell's `openSettings` (a sheet).
public struct SettingsButton<Label: View>: View {
    let label: Label
    #if os(iOS)
    @Environment(\.openSettings) private var openSettings
    #endif
    public init(@ViewBuilder label: () -> Label) { self.label = label() }

    public var body: some View {
        #if os(macOS)
        SettingsLink { label }
        #else
        Button { openSettings() } label: { label }
        #endif
    }
}

#if os(iOS)
/// iPad: there is no Settings scene; the shell presents Settings as a sheet
/// and puts the action here, under the Mac's name, so the shared views call
/// `openSettings()` the same way.
public struct OpenSettingsShim: Sendable {
    let action: @MainActor @Sendable () -> Void
    public init(_ action: @escaping @MainActor @Sendable () -> Void) { self.action = action }
    @MainActor public func callAsFunction() { action() }
}

extension EnvironmentValues {
    @Entry public var openSettings = OpenSettingsShim {}
}
#endif
