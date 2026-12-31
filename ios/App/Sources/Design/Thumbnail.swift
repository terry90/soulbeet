import ImageIO
import UIKit

/// Decoded here, so that the main thread only draws it. Nil when it is not a picture.
func thumbnail(of data: Data, pixels: Int, scale: CGFloat) -> UIImage? {
    thumbnail(CGImageSourceCreateWithData(data as CFData, nil), pixels: pixels, scale: scale)
}

func thumbnail(ofFile path: String, pixels: Int, scale: CGFloat) -> UIImage? {
    thumbnail(CGImageSourceCreateWithURL(URL(filePath: path) as CFURL, nil), pixels: pixels, scale: scale)
}

private func thumbnail(_ source: CGImageSource?, pixels: Int, scale: CGFloat) -> UIImage? {
    let options: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: pixels,
    ]
    guard let source, let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
    return UIImage(cgImage: image, scale: scale, orientation: .up)
}
