import Foundation
import QuartzCore
import Testing
@testable import ShellUI

/// A working agent's ring (`AgentWorkingRing`), the one definition the Mac's sidebar and the touch lists draw: its key
/// frames, its period, its phase on the media clock, its circle in either y direction, and the Reduce Motion pulse.
@Suite("Agent working ring") @MainActor
struct AgentWorkingRingTests {
    private func curve(_ f: CAMediaTimingFunction) -> [Float] {
        var out: [Float] = []
        for i in 1...2 {
            var v: [Float] = [0, 0]
            f.getControlPoint(at: i, values: &v)
            out += v
        }
        return out
    }

    private func points(_ path: CGPath) -> [CGPoint] {
        var out: [CGPoint] = []
        path.applyWithBlock { e in
            let el = e.pointee
            switch el.type {
            case .moveToPoint, .addLineToPoint: out.append(el.points[0])
            case .addQuadCurveToPoint: out.append(el.points[1])
            case .addCurveToPoint: out.append(el.points[2])
            default: break
            }
        }
        return out
    }

    /// The stroke's end grows to the full circle by 0.45 of the round, eased, and holds; its start holds until 0.55 and
    /// then follows it round, eased; 1.6 s a round, without end.
    @Test func theTurnGrowsHoldsAndItsTailCatchesUp() throws {
        let group = AgentWorkingRing.turn()
        let frames = (group.animations ?? []).compactMap { $0 as? CAKeyframeAnimation }
        let end = try #require(frames.first { $0.keyPath == "strokeEnd" })
        let start = try #require(frames.first { $0.keyPath == "strokeStart" })
        #expect(end.values as? [Double] == [0, 1, 1] && end.keyTimes == [0, 0.45, 1])
        #expect(start.values as? [Double] == [0, 0, 1] && start.keyTimes == [0, 0.55, 1])
        let eased = curve(CAMediaTimingFunction(name: .easeInEaseOut)), linear = curve(CAMediaTimingFunction(name: .linear))
        #expect(end.timingFunctions?.map(curve) == [eased, linear])
        #expect(start.timingFunctions?.map(curve) == [linear, eased])
        #expect(AgentWorkingRing.period == 1.6 && group.duration == AgentWorkingRing.period)
        #expect(group.repeatCount == .infinity && !group.isRemovedOnCompletion)
        #expect(AgentWorkingRing.stillEnd == 0.7)
    }

    /// Every ring in step: a turn made at any moment starts at the media clock's phase in the round, so two rings
    /// started apart show the same point of it.
    @Test func ringsStartedApartAreInStep() {
        let p = AgentWorkingRing.period
        for _ in 0..<3 {
            let now = CACurrentMediaTime()
            let a = AgentWorkingRing.turn()
            #expect(a.timeOffset >= 0 && a.timeOffset < p)
            #expect(abs(remainder(a.timeOffset - now, p)) < 0.05, "\(a.timeOffset) at \(now)")
            usleep(370_000)
            let later = CACurrentMediaTime()
            let b = AgentWorkingRing.turn()
            // The phase each shows at one moment: its offset plus the time since it began.
            let phaseA = (a.timeOffset + (later - now)).truncatingRemainder(dividingBy: p)
            #expect(abs(remainder(b.timeOffset - phaseA, p)) < 0.05, "\(b.timeOffset) vs \(phaseA)")
        }
    }

    /// The circle starts at 12 o'clock and its first quarter ends at 3 o'clock, in a layer whose y axis points up (the
    /// Mac's) and in one whose y axis points down (touch).
    @Test func theCircleRunsClockwiseFromTheTopEitherWay() throws {
        let c = CGPoint(x: 13, y: 13), r: CGFloat = 12
        for yUp in [true, false] {
            let p = points(AgentWorkingRing.path(centre: c, radius: r, yUp: yUp))
            try #require(p.count >= 5, "\(yUp)")
            let top = CGPoint(x: c.x, y: yUp ? c.y + r : c.y - r)
            #expect(abs(p[0].x - top.x) < 0.01 && abs(p[0].y - top.y) < 0.01, "\(yUp) \(p[0])")
            #expect(abs(p[1].x - (c.x + r)) < 0.01 && abs(p[1].y - c.y) < 0.01, "\(yUp) \(p[1])")
            let last = try #require(p.last)
            #expect(abs(last.x - top.x) < 0.01 && abs(last.y - top.y) < 0.01, "\(yUp): a full circle, back at the top")
        }
    }

    /// `run`: the turn, or with Reduce Motion the full ring fading slowly down and back; off, nothing runs.
    @Test func runStartsTheTurnOrThePulseAndStops() throws {
        let ring = CAShapeLayer()
        AgentWorkingRing.run(ring, true, reduceMotion: false)
        #expect(ring.animationKeys() == [AgentWorkingRing.ringKey])
        AgentWorkingRing.run(ring, true, reduceMotion: true)
        #expect(ring.animationKeys() == [AgentWorkingRing.pulseKey])
        let pulse = try #require(ring.animation(forKey: AgentWorkingRing.pulseKey) as? CABasicAnimation)
        #expect(pulse.keyPath == "opacity" && pulse.autoreverses && pulse.duration >= 1 && pulse.repeatCount == .infinity)
        AgentWorkingRing.run(ring, false, reduceMotion: true)
        #expect(ring.animationKeys() == nil)
    }
}
