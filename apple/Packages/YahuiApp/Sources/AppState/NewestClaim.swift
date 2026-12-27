/// One thing that several views may ask to show while only one can show it: a chat's or a viewer's canvas or kept web
/// page, a terminal's surface, the terminal view of a session pool. While the interface changes between two layouts (a
/// foldable iPhone unfolded or folded, an iPad window resized across the width that changes it), the views of both
/// layouts are alive for a moment, and SwiftUI updates and takes them down in an order nothing can rely on.
///
/// The rule: the newest live claimant holds it. A claimant already in the list never takes it back from a newer one,
/// however often it claims again; when the holder lets go, the newest remaining claimant holds it at once.
///
/// `Claimant` is a class or a class-bound protocol (claimants are told apart by identity and held weakly).
@MainActor public final class NewestClaim<Claimant> {
    private struct Entry { weak var object: AnyObject? }
    /// Oldest first.
    private var claimants: [Entry] = []
    private weak var holding: AnyObject?
    /// The holder changed: the one that let go (nil: none, or gone) and the one that holds it now (nil: none left).
    public var onChange: (_ old: Claimant?, _ new: Claimant?) -> Void

    public init(onChange: @escaping (_ old: Claimant?, _ new: Claimant?) -> Void = { _, _ in }) {
        self.onChange = onChange
    }

    /// The newest live claimant.
    public var holder: Claimant? { holding as? Claimant }

    public func holds(_ c: Claimant) -> Bool { holding === (c as AnyObject) }

    /// `c` would show it: a new claimant holds it from now on; one already claiming keeps its place.
    public func claim(_ c: Claimant) {
        let o = c as AnyObject
        if !claimants.contains(where: { $0.object === o }) { claimants.append(Entry(object: o)) }
        settle()
    }

    /// `c` no longer shows it (taken down, or showing another): when it held it, the newest remaining claimant does.
    public func release(_ c: Claimant) {
        let o = c as AnyObject
        claimants.removeAll { $0.object === o }
        settle()
    }

    private func settle() {
        claimants.removeAll { $0.object == nil }
        let newest = claimants.last?.object
        guard newest !== holding else { return }
        let old = holding
        holding = newest
        onChange(old as? Claimant, newest as? Claimant)
    }
}
