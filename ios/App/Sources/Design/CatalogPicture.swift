import ImageIO
import SwiftUI

/// Only from an encrypted address.
func pictureURL(_ address: String?) -> URL? {
    guard let url = address.flatMap(URL.init), url.scheme?.lowercased() == "https", url.host() != nil else { return nil }
    return url
}

/// A picture of the online catalog, from the catalog's own server. Nothing of it stays on the phone.
struct WebPicture: View {
    let address: String?
    let side: CGFloat
    var icon = "music.note"
    var isRound = false
    @Environment(\.displayScale) private var scale
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            Rectangle().fill(Palette.surfaceHighest)
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                Image(systemName: icon).font(.system(size: side * 0.35)).foregroundStyle(Palette.textMuted)
            }
        }
        .frame(width: side, height: side)
        .clipShape(.rect(cornerRadius: isRound ? side / 2 : side < 64 ? Corner.xs : Corner.md))
        .accessibilityHidden(true)
        .task(id: address) {
            image = nil
            guard let url = pictureURL(address) else { return }
            let new = await WebPictures.image(url, pixels: Int(side * scale), scale: scale)
            if !Task.isCancelled { image = new }
        }
    }
}

private enum WebPictures {
    /// Without cookies, and in memory only.
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.httpMaximumConnectionsPerHost = 4
        configuration.timeoutIntervalForRequest = 20
        configuration.urlCache = URLCache(memoryCapacity: 30_000_000, diskCapacity: 0)
        configuration.requestCachePolicy = .returnCacheDataElseLoad
        return URLSession(configuration: configuration)
    }()

    nonisolated static func image(_ url: URL, pixels: Int, scale: CGFloat) async -> UIImage? {
        guard let (data, answer) = try? await session.data(from: url), (answer as? HTTPURLResponse)?.statusCode == 200 else {
            return nil
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: pixels,
        ]
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
            let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
        else { return nil }
        return UIImage(cgImage: small, scale: scale, orientation: .up)
    }
}
