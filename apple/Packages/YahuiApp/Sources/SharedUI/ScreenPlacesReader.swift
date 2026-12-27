#if os(iOS)
import AppState
import SwiftUI
import UIKit

// The one place that asks the system where it stands its bar on a side and where the fold is (`ScreenPlaces`).
// Those questions exist from the iOS 27.1 SDK on: everything that names them is in this file, inside
// `#if compiler(>=6.4)` (false for a toolchain whose SDK is older) and `if #available`. Built with an older SDK, or
// run on an older system, the places are `ScreenPlaces.none` and nothing else in the app differs.

extension EnvironmentValues {
    /// The system's bar on a side, the fold and the hinge, in the window's coordinates (`readsScreenPlaces`).
    @Entry public var screenPlaces = ScreenPlaces.none
}

extension View {
    /// The app's root: reads the system's places for the window and keeps them in the environment.
    public func readsScreenPlaces() -> some View { modifier(ScreenPlacesReader()) }
}

private struct ScreenPlacesReader: ViewModifier {
    /// The bar on a side and the hinge (UIKit's), and the fold (SwiftUI's, which says when it changes).
    @State private var places = ScreenPlaces.none
    @State private var fold: ScreenPlaces.Fold?

    func body(content: Content) -> some View {
        var all = places
        all.fold = fold
        return content
            .environment(\.screenPlaces, all)
            .background { ScreenPlacesProbe { if places != $0 { places = $0 } }.ignoresSafeArea().accessibilityHidden(true) }
            .background { FoldReader { fold = $0 }.ignoresSafeArea().accessibilityHidden(true) }
            .onChange(of: all, initial: true) { _, p in ScreenPlacesLog.record(p) }
    }
}

/// As large as the window: the fold in the window's coordinates, as it is and whenever the system changes it.
private struct FoldReader: View {
    let report: (ScreenPlaces.Fold?) -> Void

    var body: some View {
        GeometryReader { proxy in
            Color.clear.onChange(of: Self.fold(proxy), initial: true) { _, f in report(f) }
        }
    }

    #if compiler(>=6.4)
    static func fold(_ proxy: GeometryProxy) -> ScreenPlaces.Fold? {
        guard #available(iOS 27.1, *) else { return nil }
        // The window's own sides, whatever the layout direction: the fold is where the hardware has it.
        return proxy.reservedRegions(kind: .division, options: .includeInactive, layoutDirectionBehavior: .fixed).first
            .map { ScreenPlaces.Fold(frame: $0.frame, active: $0.isActive) }
    }
    #else
    static func fold(_ proxy: GeometryProxy) -> ScreenPlaces.Fold? { nil }
    #endif
}

/// A view as large as the window that reports the places whenever the system changes them.
private struct ScreenPlacesProbe: UIViewRepresentable {
    let report: (ScreenPlaces) -> Void

    func makeUIView(context: Context) -> ScreenPlacesView {
        let v = ScreenPlacesView()
        v.report = report
        return v
    }

    func updateUIView(_ v: ScreenPlacesView, context: Context) { v.report = report }
}

@MainActor public enum ScreenPlacesLog {
    /// The places read last (diagnostics, the UI tests).
    public private(set) static var last = ScreenPlaces.none
    /// How often they changed.
    public private(set) static var changes = 0

    static func record(_ p: ScreenPlaces) {
        last = p
        changes += 1
    }
}

final class ScreenPlacesView: UIView {
    var report: (ScreenPlaces) -> Void = { _ in }
    private var sent: ScreenPlaces?
    private var readScheduled = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        watch()
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError("not in a nib") }

    override func layoutSubviews() {
        super.layoutSubviews()
        readSoon()
    }

    override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        readSoon()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        readSoon()
    }

    /// After the layout pass under way: the bar's room is a layout guide's frame.
    private func readSoon() {
        guard !readScheduled else { return }
        readScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.readScheduled = false
            self.read()
        }
    }

    private func read() {
        guard window != nil else { return }
        let places = current()
        guard places != sent else { return }
        sent = places
        report(places)
    }

    #if compiler(>=6.4)
    private var hinge: ScreenPlaces.Hinge?
    /// How long after the hinge's last step the layout counts as at rest: the system's own motion to the display
    /// it changes to, and the plates' spring around a fold that starts or stops dividing the window.
    private static let hingeRest: Duration = .milliseconds(600)

    private func watch() {
        guard #available(iOS 27.1, *) else { return }
        registerForTraitChanges(UITraitCollection.systemTraitsAffectingVerticalBarEdge) { (self: Self, _) in self.readSoon() }
        addInteraction(UIHingeInteraction { [weak self] _, update in
            guard let self else { return }
            // The hinge turning holds the layout, each step anew: a terminal's size is reported once it has stopped.
            LayoutRest.shared.hold(.hinge, for: Self.hingeRest)
            self.hinge = update.hinge.flatMap { h in
                switch h.status {
                case .closed: .closed
                case .partiallyOpen: .partlyOpen
                case .fullyOpen: .open
                default: nil
                }
            }
            self.readSoon()
        })
    }

    private func current() -> ScreenPlaces {
        guard #available(iOS 27.1, *) else { return .none }
        var places = ScreenPlaces(hinge: hinge)
        let edge = traitCollection.verticalBarEdge
        if edge == .leading || edge == .trailing {
            let leading = edge == .leading
            let onRight = leading == (effectiveUserInterfaceLayoutDirection == .rightToLeft)
            let side: NSDirectionalRectEdge = leading ? .leading : .trailing
            // The form without an extent came with the iOS 27.2 SDK (Swift 6.4.2); the 27.1 SDK has only this one.
            #if compiler(>=6.4.2)
            let region: UIView.LayoutRegion = if #available(iOS 27.2, *) { .bar(onEdge: side) } else { .bar(onEdge: side, extent: 0) }
            #else
            let region: UIView.LayoutRegion = .bar(onEdge: side, extent: 0)
            #endif
            let frame = layoutGuide(for: region).layoutFrame
            if frame.width > 0, frame.height > 0 { places.sideBar = .init(frame: frame, onRight: onRight) }
        }
        return places
    }
    #else
    private func watch() {}
    private func current() -> ScreenPlaces { .none }
    #endif
}
#endif
