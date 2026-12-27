import Testing
@testable import AppState

/// The newest live claimant holds; an older one never takes it back; the holder letting go hands it on at once.
@Suite("Newest claim") @MainActor
struct NewestClaimTests {
    final class View {}

    @Test func anOlderClaimantClaimingAgainTakesNothingBack() {
        var changes: [(View?, View?)] = []
        let claim = NewestClaim<View> { changes.append(($0, $1)) }
        let old = View(), new = View()
        claim.claim(old)
        claim.claim(new)
        claim.claim(old)
        #expect(claim.holder === new)
        claim.release(old)
        #expect(claim.holder === new)
        #expect(changes.count == 2 && changes[1].0 === old && changes[1].1 === new)
    }

    @Test func theNewestRemainingClaimantHoldsWhenTheHolderLetsGo() {
        var changes: [(View?, View?)] = []
        let claim = NewestClaim<View> { changes.append(($0, $1)) }
        let a = View(), b = View(), c = View()
        claim.claim(a)
        claim.claim(b)
        claim.claim(c)
        claim.release(c)
        #expect(claim.holder === b && changes.last?.0 === c && changes.last?.1 === b)
        claim.release(b)
        #expect(claim.holder === a)
        claim.release(a)
        #expect(claim.holder == nil && changes.last?.1 == nil)
    }

    @Test func aClaimantThatLeftAndClaimsAgainIsTheNewest() {
        let claim = NewestClaim<View>()
        let a = View(), b = View()
        claim.claim(a)
        claim.claim(b)
        claim.release(a)
        claim.claim(a)
        #expect(claim.holder === a)
    }
}
