import CoreGraphics
import CoreImage
import CoreImage.CIFilterBuiltins
import Foundation
import ImageIO
import SwiftUI
import UniformTypeIdentifiers
import Vision

/// The pairing QR code: drawn on the Mac from the pairing text (CoreImage),
/// read on the iPhone from a camera frame or a still image (Vision). Both
/// ends live here so one test runs the whole round trip
/// (Tests/SharedUITests: text → PNG → detection → the same text).
public enum QRCode {
    /// The code as a bitmap, `scale` pixels per module, black on white with
    /// the quiet zone CoreImage adds. Error correction M: a dense payload
    /// stays readable from a screen.
    public static func cgImage(for text: String, scale: Int = 10) -> CGImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8)
        f.correctionLevel = "M"
        guard let out = f.outputImage else { return nil }
        let scaled = out.transformed(by: CGAffineTransform(scaleX: CGFloat(scale), y: CGFloat(scale)))
        return CIContext(options: [.useSoftwareRenderer: false]).createCGImage(scaled, from: scaled.extent)
    }

    /// The code as PNG data (exported by the Mac app's debug control
    /// channel for the Simulator check, and by tests).
    public static func pngData(for text: String, scale: Int = 10) -> Data? {
        guard let img = cgImage(for: text, scale: scale) else { return nil }
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, img, nil)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return data as Data
    }

    /// Every QR code's text in a still image (a screenshot, a photo, a
    /// PNG). Empty when there is none.
    public static func decode(_ image: CGImage) -> [String] {
        let request = VNDetectBarcodesRequest()
        request.symbologies = [.qr]
        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        do { try handler.perform([request]) } catch { return [] }
        return (request.results ?? []).compactMap(\.payloadStringValue)
    }

    /// Every QR code's text in image data (PNG, JPEG, HEIC).
    public static func decode(data: Data) -> [String] {
        guard let src = CGImageSourceCreateWithData(data as CFData, nil),
              let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return [] }
        return decode(img)
    }
}

/// The QR code as a view, crisp at any size (no interpolation).
public struct QRCodeView: View {
    let text: String
    public init(text: String) { self.text = text }

    public var body: some View {
        if let img = QRCode.cgImage(for: text, scale: 8) {
            Image(decorative: img, scale: 1)
                .interpolation(.none)
                .resizable()
                .aspectRatio(1, contentMode: .fit)
                .accessibilityLabel(Text("Pairing code"))
                .accessibilityIdentifier("addDevice.qr")
        } else {
            Color.clear
        }
    }
}
