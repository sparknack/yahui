import Foundation
import Testing
@testable import PhoneState

/// The background time: asked for once on entering the background, given
/// back exactly once (on return or when the system says it is up).
@MainActor @Suite struct BackgroundTimeTests {
    /// A fake system: hands out numbered tasks, keeps their expiry handlers.
    @MainActor final class System {
        var begun: [Int] = []
        var ended: [Int] = []
        var handlers: [Int: @MainActor @Sendable () -> Void] = [:]
        var gives = true

        func time() -> BackgroundTime {
            BackgroundTime(begin: { [unowned self] expired in
                guard gives else { return nil }
                let id = begun.count + 1
                begun.append(id)
                handlers[id] = expired
                return id
            }, end: { [unowned self] in ended.append($0) })
        }
    }

    @Test func askedForOnceAndGivenBackOnReturn() {
        let s = System()
        let t = s.time()
        t.enteredBackground()
        t.enteredBackground()
        #expect(s.begun == [1])
        #expect(s.ended.isEmpty)
        #expect(t.becameActive())
        #expect(s.ended == [1])
        // Inactive and back (Control Center): not a return from the background.
        #expect(!t.becameActive())
        #expect(s.ended == [1])
    }

    @Test func givenBackWhenTheSystemSaysItIsUp() {
        let s = System()
        let t = s.time()
        t.enteredBackground()
        s.handlers[1]?()
        #expect(s.ended == [1])
        // Suspended meanwhile: the return is still one from the background, with nothing more to give back.
        #expect(t.becameActive())
        #expect(s.ended == [1])
    }

    @Test func aLateExpiryDoesNotEndTheNextTask() {
        let s = System()
        let t = s.time()
        t.enteredBackground()
        t.becameActive()
        t.enteredBackground()
        #expect(s.begun == [1, 2])
        s.handlers[1]?()
        #expect(s.ended == [1])
        s.handlers[2]?()
        #expect(s.ended == [1, 2])
    }

    @Test func noTimeGivenNothingToGiveBack() {
        let s = System()
        s.gives = false
        let t = s.time()
        t.enteredBackground()
        #expect(t.becameActive())
        #expect(s.ended.isEmpty)
    }
}
