import Foundation
import Testing
@testable import SharedUI

/// The hub's payload for a synthetic code (the same bytes as
/// core/yahui-protocol `pairing::tests::SWIFT_FIXTURE` and PhoneStateTests'
/// fixture): drawn as the Mac draws it, read as the iPhone reads it.
private let fixture = "yahui-pair:1:eyJnIjoiZ3dfMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYiLCJuIjoiVGVzdCBNYWMiLCJmIjoiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYiIsImEiOlsiMTkyLjAuMi4xMDo3NDQzIiwiMTAwLjY0LjAuNzo3NDQzIiwidGVzdC1tYWMubG9jYWw6NzQ0MyJdLCJjIjoiVEVTVENPREUwMDAwMDAwMDAwMDAwMDAwQUIiLCJlIjoxOTAwMDAwMDAwfQ"

@Suite struct QRCodeTests {
    @Test func thePngTheMacDrawsReadsBackAsTheSameText() throws {
        let png = try #require(QRCode.pngData(for: fixture, scale: 6))
        #expect(png.starts(with: [0x89, 0x50, 0x4E, 0x47]))
        #expect(QRCode.decode(data: png) == [fixture])
    }

    @Test func anImageWithoutACodeHasNone() throws {
        // A blank PNG: the code of an empty string still is a code, so draw nothing.
        let png = try #require(QRCode.pngData(for: "x", scale: 1))
        #expect(QRCode.decode(data: Data(png.prefix(8))).isEmpty)
    }
}
