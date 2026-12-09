import SwiftUI

/// A native type token: a SwiftUI text style or a fixed point size, with a weight.
public struct TypeStyle: Equatable, Sendable {
    public let textStyle: Font.TextStyle?
    public let size: CGFloat?
    public let weight: Font.Weight
    public let design: Font.Design

    init(textStyle: Font.TextStyle, weight: Font.Weight, design: Font.Design = .default) {
        self.textStyle = textStyle; self.size = nil; self.weight = weight; self.design = design
    }

    init(size: CGFloat, weight: Font.Weight, design: Font.Design = .default) {
        self.textStyle = nil; self.size = size; self.weight = weight; self.design = design
    }

    public var font: Font {
        if let textStyle { return .system(textStyle, design: design, weight: weight) }
        return .system(size: size ?? 0, weight: weight, design: design)
    }
}

extension Font {
    /// `.font(.yahui(.macTabLabel))`
    public static func yahui(_ token: TypeToken) -> Font { token.style.font }
}
