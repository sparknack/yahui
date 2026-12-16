import AppState
import Testing

/// What the system player's loading requests are streamed (`MediaRange`), and the content type it is told for each
/// MIME type the source names audio or video (`MediaType`).
@Suite struct MediaStreamTests {
    static let size: UInt64 = 178_200_482

    static func plan(_ offset: Int64, _ length: Int, toEnd: Bool = false, current: Int64? = nil, size: UInt64 = size) -> MediaRange {
        MediaRange.plan(requestedOffset: offset, requestedLength: length, toEnd: toEnd, currentOffset: current ?? offset, size: size)
    }

    /// The request shapes the player was seen to make with a resource loader.
    @Test func theRequestsThePlayerMakes() {
        let size = Self.size
        #expect(Self.plan(0, 2) == MediaRange(offset: 0, length: 2), "two bytes with the content information")
        #expect(Self.plan(0, Int.max, toEnd: true) == MediaRange(offset: 0, length: nil), "open-ended from 0: to the end")
        #expect(Self.plan(131_072, Int.max, toEnd: true) == MediaRange(offset: 131_072, length: nil))
        #expect(Self.plan(65_536, Int(size) - 65_536) == MediaRange(offset: 65_536, length: size - 65_536),
                "an explicit length to the end, not flagged as to the end")
        #expect(Self.plan(Int64(size) - 72_000, 72_000) == MediaRange(offset: size - 72_000, length: 72_000), "the tail")
    }

    /// A request already given some bytes (a new client): only the rest.
    @Test func fromWhereTheBytesGivenEnd() {
        #expect(Self.plan(100, 1000, current: 600) == MediaRange(offset: 600, length: 500))
        #expect(Self.plan(100, 1000, toEnd: true, current: 600) == MediaRange(offset: 600, length: nil))
        #expect(Self.plan(100, 1000, current: 1100) == MediaRange(offset: 1100, length: 0), "all given: nothing left")
        #expect(Self.plan(100, 1000, current: 50) == MediaRange(offset: 100, length: 1000), "never before what was asked")
    }

    /// Clamped to the file: `length` 0 is nothing left to give.
    @Test func clampedToTheFile() {
        let size = Self.size
        #expect(Self.plan(Int64(size) - 10, 100) == MediaRange(offset: size - 10, length: 10))
        #expect(Self.plan(Int64(size), 2) == MediaRange(offset: size, length: 0))
        #expect(Self.plan(Int64(size), Int.max, toEnd: true) == MediaRange(offset: size, length: 0))
        #expect(Self.plan(Int64(size) + 5, 2) == MediaRange(offset: size, length: 0))
        #expect(Self.plan(10, Int.max) == MediaRange(offset: 10, length: size - 10), "a length past any end")
    }

    /// Every MIME type the source names audio or video (`media_mime`, core/yahui-source/src/files.rs) has a type here.
    @Test(arguments: [
        ("video/mp4", "public.mpeg-4"), ("audio/mp4", "public.mpeg-4-audio"), ("video/quicktime", "com.apple.quicktime-movie"),
        ("video/3gpp", "public.3gpp"), ("video/3gpp2", "public.3gpp2"), ("audio/mpeg", "public.mp3"), ("audio/aac", "public.aac-audio"),
        ("audio/wav", "com.microsoft.waveform-audio"), ("audio/aiff", "public.aiff-audio"), ("audio/x-caf", "com.apple.coreaudio-format"),
        ("audio/flac", "org.xiph.flac"), ("audio/amr", "org.3gpp.adaptive-multi-rate-audio"),
    ])
    func everyMediaTypeTheSourceNamesHasAType(mime: String, uti: String) {
        #expect(MediaType.uti(mime: mime) == uti)
    }

    /// Any other type has none, audio and video the system knows included: a playlist type would have the player
    /// read the file as a list of URLs to load. Before, every type the system knew as audio or video had one.
    @Test(arguments: [
        "application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl", "audio/x-scpls",
        "video/mpeg", "video/mp2t", "video/x-msvideo", "video/x-m4v", "audio/x-m4a", "audio/x-wav", "audio/mp3",
        "video/x-unknown-to-this-device", "application/octet-stream", "text/plain", "image/png", "",
    ])
    func aTypeTheSourceDoesNotNameIsNone(mime: String) {
        #expect(MediaType.uti(mime: mime) == nil)
    }
}
