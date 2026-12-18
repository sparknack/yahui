#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI
import Testing
@testable import ShellUI

@MainActor @Suite struct MachineResourceViewTests {
    @Test func gaugesRenderInBothThemesAndNarrowColumns() throws {
        let json = #"{"sampled_at_unix_ms":1,"sample_age_ms":0,"cpu_percent":27,"cpu_count":8,"memory_used_bytes":1264,"memory_total_bytes":1600}"#
        let sample = try JSONDecoder().decode(MachineResourceSample.self, from: Data(json.utf8))
        for scheme in [ColorScheme.light, .dark] {
            for width in [170.0, 260.0] {
                let theme = Theme.system(for: scheme)
                let view = MachineResourceGauges(sample: sample, history: [3, 4, 6, 5, 10, 18, 22, 27])
                    .frame(width: width, height: 30, alignment: .leading)
                    .background(theme.color(.nativeCanvas))
                    .environment(\.theme, theme)
                    .environment(\.colorScheme, scheme)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                let image = try #require(renderer.cgImage)
                #expect(image.width == Int(width * 2))
                #expect(image.height == 60)
                if let output = ProcessInfo.processInfo.environment["YAHUI_RESOURCE_PREVIEWS"] {
                    let bitmap = NSBitmapImageRep(cgImage: image)
                    let png = try #require(bitmap.representation(using: .png, properties: [:]))
                    let name = "resources-\(scheme == .dark ? "dark" : "light")-\(Int(width)).png"
                    try png.write(to: URL(fileURLWithPath: output).appendingPathComponent(name))
                }
            }
        }
    }
}
#endif
