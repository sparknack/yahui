import QuartzCore

/// A working agent's ring on its coin, the same on the Mac's sidebar and the touch lists: a stroke on the disc's edge
/// whose end grows from 12 o'clock clockwise to the full circle, holds, then whose start follows it round, eased in
/// and out, one round a `period`, every ring in step with the others (one clock). Key frames on a shape layer, run
/// by the render server: no view is evaluated or drawn for it per frame. Reduce Motion: the full ring pulsing slowly
/// in opacity. Stopped, a still picture: most of a circle from the top (`stillEnd`), full with Reduce Motion.
public enum AgentWorkingRing {
    public static let ringKey = "yahui.ring"
    public static let pulseKey = "yahui.pulse"
    /// One grow, hold and shrink.
    public static let period: CFTimeInterval = 1.6
    /// The ring between its frames' runs: most of a circle from the top.
    public static let stillEnd: CGFloat = 0.7

    /// The circle the stroke runs along: from 12 o'clock, clockwise on screen. `yUp`: the layer's y axis points up
    /// (AppKit's), else down (UIKit's).
    public static func path(centre: CGPoint, radius: CGFloat, yUp: Bool) -> CGPath {
        let p = CGMutablePath()
        let top: CGFloat = yUp ? .pi / 2 : -.pi / 2
        p.addArc(center: centre, radius: radius, startAngle: top, endAngle: yUp ? top - 2 * .pi : top + 2 * .pi, clockwise: yUp)
        return p
    }

    /// Starts `ring`'s motion (`on`: the turn, with Reduce Motion the pulse) or stops it.
    public static func run(_ ring: CALayer, _ on: Bool, reduceMotion: Bool) {
        ring.removeAnimation(forKey: ringKey)
        ring.removeAnimation(forKey: pulseKey)
        guard on else { return }
        if reduceMotion {
            ring.add(pulse(), forKey: pulseKey)
        } else {
            ring.add(turn(), forKey: ringKey)
        }
    }

    /// The turn: the stroke's end grows from the top clockwise to the full circle, holds, then its start follows it
    /// round. Its phase is the media clock's, so a ring started at any time is in step with the others.
    public static func turn() -> CAAnimationGroup {
        let ease = CAMediaTimingFunction(name: .easeInEaseOut), linear = CAMediaTimingFunction(name: .linear)
        let end = CAKeyframeAnimation(keyPath: "strokeEnd")
        end.values = [0.0, 1.0, 1.0]
        end.keyTimes = [0, 0.45, 1]
        end.timingFunctions = [ease, linear]
        let start = CAKeyframeAnimation(keyPath: "strokeStart")
        start.values = [0.0, 0.0, 1.0]
        start.keyTimes = [0, 0.55, 1]
        start.timingFunctions = [linear, ease]
        let group = CAAnimationGroup()
        group.animations = [end, start]
        group.duration = period
        group.repeatCount = .infinity
        group.isRemovedOnCompletion = false
        group.timeOffset = CACurrentMediaTime().truncatingRemainder(dividingBy: period)
        return group
    }

    /// Reduce Motion: the full ring fading slowly down and back.
    public static func pulse() -> CABasicAnimation {
        let p = CABasicAnimation(keyPath: "opacity")
        p.fromValue = 1
        p.toValue = 0.35
        p.duration = 1.2
        p.autoreverses = true
        p.repeatCount = .infinity
        p.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        p.isRemovedOnCompletion = false
        return p
    }
}
