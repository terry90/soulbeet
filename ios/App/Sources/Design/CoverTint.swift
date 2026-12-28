import SwiftUI
import UIKit

/// 0 to 255 each.
struct RGB: Equatable {
    var red: Int
    var green: Int
    var blue: Int

    init(red: Int, green: Int, blue: Int) {
        self.red = red
        self.green = green
        self.blue = blue
    }

    /// Ignores the first byte.
    init(_ argb: UInt32) { self.init(red: Int(argb >> 16 & 0xFF), green: Int(argb >> 8 & 0xFF), blue: Int(argb & 0xFF)) }

    var color: Color { Color(rgb: UInt32(red << 16 | green << 8 | blue)) }

    /// How bright it looks, from 0 to 1.
    var luminance: Double {
        func linear(_ value: Int) -> Double {
            let part = Double(value) / 255
            return part <= 0.04045 ? part / 12.92 : pow((part + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    func over(_ other: RGB, strength: Double) -> RGB {
        func mix(_ a: Int, _ b: Int) -> Int { Int((Double(a) * strength + Double(b) * (1 - strength)).rounded()) }
        return RGB(red: mix(red, other.red), green: mix(green, other.green), blue: mix(blue, other.blue))
    }
}

/// The color a cover is remembered by. Nil for an empty picture. As in Soulbeet's Android app.
func mainColor(of pixels: [UInt32]) -> RGB? {
    struct Swatch {
        var count = 0
        var weight = 0.0
        var red = 0
        var green = 0
        var blue = 0
    }
    let hues = 24
    // Light and dark shades separately, so that a vivid detail can stand out against a plain cover.
    var swatches = Array(repeating: Swatch(), count: 2 * hues + 4)
    for pixel in pixels where pixel >> 24 >= 128 {
        let color = RGB(pixel)
        let (red, green, blue) = (color.red, color.green, color.blue)
        let (high, low) = (max(red, green, blue), min(red, green, blue))
        let chroma = high - low
        let lightness = Double(high + low) / 2
        let bucket: Int
        if chroma < 18 {
            bucket = 2 * hues + Int(lightness) / 64
        } else {
            let hue =
                switch high {
                case red: Double(green - blue) / Double(chroma)
                case green: 2 + Double(blue - red) / Double(chroma)
                default: 4 + Double(red - green) / Double(chroma)
                }
            let bin = (Int((hue * Double(hues) / 6).rounded()) + hues) % hues
            bucket = lightness > 170 ? bin + hues : bin
        }
        swatches[bucket].count += 1
        swatches[bucket].red += red
        swatches[bucket].green += green
        swatches[bucket].blue += blue
        swatches[bucket].weight += (0.024 + pow(Double(chroma) / 100, 1.6)) * (0.36 + sin(lightness * .pi / 255))
    }
    guard let best = swatches.max(by: { $0.weight < $1.weight }), best.count > 0 else { return nil }
    return RGB(red: best.red / best.count, green: best.green / best.count, blue: best.blue / best.count)
}

/// The background of the player, from its start to its end. Text on it stays readable with every cover.
func panelColors(tint: RGB) -> [RGB] {
    let surface = RGB(0x1A102A)
    let brightness = min(max(2 * tint.luminance - 1, 0), 1)
    return [
        tint.over(surface, strength: 0.33 + (0.26 - 0.33) * brightness), tint.over(surface, strength: 0.07), RGB(0x0F0518),
    ]
}

extension UIImage {
    /// 48 by 48 pixels of the square in the middle.
    func sample() -> [UInt32] {
        let side = 48
        guard let cgImage, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return [] }
        let cut = min(cgImage.width, cgImage.height)
        let square = CGRect(x: (cgImage.width - cut) / 2, y: (cgImage.height - cut) / 2, width: cut, height: cut)
        var pixels = [UInt32](repeating: 0, count: side * side)
        // Alpha first in a number read by this processor, which is little-endian.
        let layout = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        pixels.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4, space: space,
                bitmapInfo: layout)
            if let part = cgImage.cropping(to: square) {
                context?.draw(part, in: CGRect(x: 0, y: 0, width: side, height: side))
            }
        }
        return pixels
    }
}
