import Foundation

/// The time iOS gives an app that goes to the background when it asks (a
/// background task, about 30 s); after it the app is suspended and its
/// connections die. The app asks for it on entering the background and keeps
/// its connections through it, so a short switch to another app comes back to
/// a live screen; it gives the time back on return, or when the system says it
/// is up (an app that holds on past it is killed). The system calls come in as
/// `begin` and `end` (UIKit in the app, a fake in tests).
@MainActor public final class BackgroundTime {
    /// Asks for the time; `expired` runs when it is up. Nil: none given.
    public typealias Begin = @MainActor (_ expired: @escaping @MainActor @Sendable () -> Void) -> Int?
    /// Gives back the time `begin` returned.
    public typealias End = @MainActor (Int) -> Void

    private let begin: Begin
    private let end: End
    /// The time held now.
    private var task: Int?
    /// Which request an expiry answers (a late one for a task already given
    /// back must not end the next).
    private var generation = 0
    private var inBackground = false

    public init(begin: @escaping Begin, end: @escaping End) {
        self.begin = begin
        self.end = end
    }

    /// Into the background: asks for the time, once.
    public func enteredBackground() {
        inBackground = true
        guard task == nil else { return }
        generation += 1
        let g = generation
        task = begin { [weak self] in self?.expired(g) }
    }

    /// Active again: gives the time back. True when the app comes back from
    /// the background (its links may have died meanwhile), false when it was
    /// only inactive (Control Center, a system prompt).
    @discardableResult public func becameActive() -> Bool {
        giveBack()
        defer { inBackground = false }
        return inBackground
    }

    private func expired(_ g: Int) {
        guard g == generation else { return }
        giveBack()
    }

    private func giveBack() {
        guard let t = task else { return }
        task = nil
        end(t)
    }
}
