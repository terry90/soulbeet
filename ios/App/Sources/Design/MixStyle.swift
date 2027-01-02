import SwiftUI

/// The colors of a mix, from Soulbeet's Android app.
struct MixStyle: Equatable {
    let start, middle, end: Color
    /// Where the middle color stands, from 0 to 1.
    let middleStop: Double
    let border, tagFill, tag: Color

    /// `border` and `tagFill` begin with their opacity.
    fileprivate init(
        _ start: UInt32, _ middle: UInt32, _ end: UInt32, middle stop: Double, border: UInt32, tagFill: UInt32, tag: UInt32
    ) {
        func clear(_ argb: UInt32) -> Color { Color(rgb: argb & 0xFFFFFF, opacity: Double(argb >> 24) / 255) }
        self.start = Color(rgb: start)
        self.middle = Color(rgb: middle)
        self.end = Color(rgb: end)
        middleStop = stop
        self.border = clear(border)
        self.tagFill = clear(tagFill)
        self.tag = Color(rgb: tag)
    }

    var gradient: LinearGradient {
        LinearGradient(
            stops: [.init(color: start, location: 0), .init(color: middle, location: middleStop), .init(color: end, location: 1)],
            startPoint: .topLeading, endPoint: .bottomTrailing)
    }
}

func mixStyle(_ slug: String) -> MixStyle { styles[plainSlug(slug)] ?? otherStyle }

/// Match playback aliases to the same image and motion track without changing the mix's identity.
func illustrationName(_ slug: String?) -> String? {
    guard let slug, !slug.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().hasPrefix("mix.custom.") else { return nil }
    let name = plainSlug(slug)
    switch name {
    case "adventurous": return "deep_cuts"
    case "drive_mix": return "drive"
    case "deep_focus", "focus_flow": return "focus"
    case "late_night", "sunny_day", "focus", "deep_cuts", "drive", "rainy_day",
        "taste_island_core_1", "taste_island_core_2", "taste_island_core_3",
        "taste_island_core_4", "taste_island_core_5", "taste_island_core_6":
        return name
    default: return nil
    }
}

/// Keep square thumbnails clear. Only darken the part of a card behind its text.
struct MixIllustration: View {
    enum Caption { case none, leading, bottom }
    let name: String
    let image: UIImage
    let active: Bool
    let caption: Caption

    init?(slug: String?, active: Bool, caption: Caption = .none) {
        guard let name = illustrationName(slug), let image = UIImage(named: "sleeve_\(name).jpg") else { return nil }
        self.name = name
        self.image = image
        self.active = active
        self.caption = caption
    }

    var body: some View {
        GeometryReader { bounds in
            Image(uiImage: image).resizable().scaledToFill()
                .frame(width: bounds.size.width, height: bounds.size.height).clipped()
                .overlay { SleeveMotion(name: name, active: active).id(name) }
                .overlay {
                    switch caption {
                    case .none: EmptyView()
                    case .leading:
                        LinearGradient(colors: [.black.opacity(0.78), .black.opacity(0.06)], startPoint: .leading, endPoint: .trailing)
                    case .bottom:
                        LinearGradient(colors: [.black.opacity(0.14), .black.opacity(0.84)], startPoint: .top, endPoint: .bottom)
                    }
                }
        }
        .accessibilityHidden(true)
    }
}

private let otherStyle = MixStyle(0x24103A, 0x190C2E, 0x110720, middle: 0.56, border: 0x38D8C2F5, tagFill: 0x24F472F4, tag: 0xF472F4)

private let styles: [String: MixStyle] = [
    "rainy_day": MixStyle(0x0E213D, 0x161836, 0x110921, middle: 0.52, border: 0x427DB9FF, tagFill: 0x247DB9FF, tag: 0x93C5FD),
    "snow_day": MixStyle(0x15263A, 0x1C1A38, 0x130B24, middle: 0.56, border: 0x47BAE6FD, tagFill: 0x24E0F2FE, tag: 0xBAE6FD),
    "storm_night": MixStyle(0x0D0A1F, 0x19133A, 0x0E172E, middle: 0.48, border: 0x4DA78BFA, tagFill: 0x29A78BFA, tag: 0xC4B5FD),
    "sunny_day": MixStyle(0x3C1E14, 0x2A1328, 0x160922, middle: 0.56, border: 0x4DFBBF24, tagFill: 0x26FBBF24, tag: 0xFCD34D),
    "drive": MixStyle(0x121C2E, 0x1B0E30, 0x120720, middle: 0.58, border: 0x3833FFB0, tagFill: 0x1F00FF9D, tag: 0x33FFB0),
    "drive_mix": MixStyle(0x121C2E, 0x1B0E30, 0x120720, middle: 0.58, border: 0x3833FFB0, tagFill: 0x1F00FF9D, tag: 0x33FFB0),
    "evening_unwind": MixStyle(0x2D1426, 0x1D0D2D, 0x120720, middle: 0.55, border: 0x3DFB923C, tagFill: 0x24FB923C, tag: 0xFDBA74),
    "friday_night": MixStyle(0x2D0D3D, 0x1D0C35, 0x110722, middle: 0.55, border: 0x47F472F4, tagFill: 0x24FF00FF, tag: 0xF472F4),
    "morning": MixStyle(0x341926, 0x221030, 0x120820, middle: 0.56, border: 0x42FDA4AF, tagFill: 0x24FB9278, tag: 0xFDA4AF),
    "focus": MixStyle(0x0F2034, 0x151434, 0x100820, middle: 0.55, border: 0x3D2DD4BF, tagFill: 0x212DD4BF, tag: 0x5EEAD4),
    "dinner_groove": MixStyle(0x341322, 0x220E2E, 0x130820, middle: 0.56, border: 0x42F59E0B, tagFill: 0x24F59E0B, tag: 0xFBBF24),
    "late_night": MixStyle(0x230D38, 0x160A2C, 0x0C051A, middle: 0.52, border: 0x42C084FC, tagFill: 0x24C084FC, tag: 0xD8B4FE),
    "sunday_morning": MixStyle(0x2E1B16, 0x1E1129, 0x120820, middle: 0.58, border: 0x40FBBF78, tagFill: 0x24FBBF78, tag: 0xFED7AA),
    "forgotten_gems": MixStyle(0x2D1E17, 0x1C1028, 0x140920, middle: 0.64, border: 0x42FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "fresh_arrivals": MixStyle(0x0D2825, 0x15102B, 0x110820, middle: 0.64, border: 0x4233FFB0, tagFill: 0x2400FF9D, tag: 0x33FFB0),
    "decade_80s": MixStyle(0x32103D, 0x1A1038, 0x0F162E, middle: 0.56, border: 0x42F472F4, tagFill: 0x24F472F4, tag: 0xF472F4),
    "decade_90s": MixStyle(0x2A181E, 0x1D1228, 0x13091F, middle: 0.62, border: 0x42FB7185, tagFill: 0x24FB7185, tag: 0xFDA4AF),
    "decade_2000s": MixStyle(0x13233E, 0x1A1236, 0x130922, middle: 0.58, border: 0x427DD3FC, tagFill: 0x2438BDF8, tag: 0x7DD3FC),
    "conservative": MixStyle(0x122826, 0x16112D, 0x110820, middle: 0.62, border: 0x4033FFB0, tagFill: 0x2100FF9D, tag: 0x33FFB0),
    "comfort": MixStyle(0x122826, 0x16112D, 0x110820, middle: 0.62, border: 0x4033FFB0, tagFill: 0x2100FF9D, tag: 0x33FFB0),
    "balanced": MixStyle(0x271238, 0x190F32, 0x101628, middle: 0.58, border: 0x40F472F4, tagFill: 0x24F472F4, tag: 0xF472F4),
    "weekly_radar": MixStyle(0x271238, 0x190F32, 0x101628, middle: 0.58, border: 0x40F472F4, tagFill: 0x24F472F4, tag: 0xF472F4),
    "adventurous": MixStyle(0x2F1038, 0x1C0C34, 0x110722, middle: 0.58, border: 0x47E879F9, tagFill: 0x26E879F9, tag: 0xF0ABFC),
    "deep_cuts": MixStyle(0x2F1038, 0x1C0C34, 0x110722, middle: 0.58, border: 0x47E879F9, tagFill: 0x26E879F9, tag: 0xF0ABFC),
    "winter_holiday": MixStyle(0x2C1220, 0x181A2E, 0x0F1920, middle: 0.55, border: 0x47FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "noel": MixStyle(0x2C1220, 0x181A2E, 0x0F1920, middle: 0.55, border: 0x47FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "christmas": MixStyle(0x2C1220, 0x181A2E, 0x0F1920, middle: 0.55, border: 0x47FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "new_years_eve": MixStyle(0x2A1834, 0x1A0F32, 0x110720, middle: 0.56, border: 0x47FDE047, tagFill: 0x24FDE047, tag: 0xFDE047),
    "nye": MixStyle(0x2A1834, 0x1A0F32, 0x110720, middle: 0.56, border: 0x47FDE047, tagFill: 0x24FDE047, tag: 0xFDE047),
    "cozy_winter": MixStyle(0x2A191A, 0x1A1530, 0x110922, middle: 0.56, border: 0x42FBBF92, tagFill: 0x24FBBF92, tag: 0xFDBA74),
    "lunar_new_year": MixStyle(0x3A111C, 0x240E2A, 0x13071E, middle: 0.58, border: 0x4DFBBF24, tagFill: 0x29FB7185, tag: 0xFDA4AF),
    "valentines": MixStyle(0x381028, 0x230D2F, 0x130720, middle: 0.56, border: 0x47F472B6, tagFill: 0x24F472B6, tag: 0xF9A8D4),
    "carnival": MixStyle(0x2D1438, 0x1B1838, 0x0F2128, middle: 0.52, border: 0x47FACC15, tagFill: 0x24FACC15, tag: 0xFDE047),
    "celtic_spring": MixStyle(0x0D2B22, 0x131B30, 0x100920, middle: 0.56, border: 0x4734D399, tagFill: 0x2434D399, tag: 0x6EE7B7),
    "spring": MixStyle(0x172A28, 0x211433, 0x130822, middle: 0.56, border: 0x426EE7B7, tagFill: 0x246EE7B7, tag: 0x6EE7B7),
    "summer": MixStyle(0x3A1D16, 0x26122C, 0x130922, middle: 0.56, border: 0x47FB923C, tagFill: 0x26FB923C, tag: 0xFDBA74),
    "summer_solstice": MixStyle(0x3A2114, 0x281332, 0x140822, middle: 0.54, border: 0x47FDE047, tagFill: 0x24FDE047, tag: 0xFDE047),
    "late_summer_reset": MixStyle(0x2F1728, 0x1D1234, 0x120820, middle: 0.56, border: 0x40F472B6, tagFill: 0x24E879F9, tag: 0xF0ABFC),
    "autumn": MixStyle(0x331914, 0x221128, 0x130820, middle: 0.56, border: 0x47F59E0B, tagFill: 0x24F59E0B, tag: 0xFBBF24),
    "halloween": MixStyle(0x250E33, 0x1A0B28, 0x170D16, middle: 0.54, border: 0x47F97316, tagFill: 0x26F97316, tag: 0xFB923C),
    "taste_island_core_1": MixStyle(0x391254, 0x21103C, 0x120822, middle: 0.54, border: 0x47F472F4, tagFill: 0x26FF00FF, tag: 0xF472F4),
    "taste_island_core_2": MixStyle(0x0E3331, 0x151936, 0x100820, middle: 0.56, border: 0x4233FFB0, tagFill: 0x2400FF9D, tag: 0x33FFB0),
    "taste_island_core_3": MixStyle(0x3D2114, 0x261230, 0x130820, middle: 0.56, border: 0x47FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "taste_island_core_4": MixStyle(0x112945, 0x18143A, 0x100822, middle: 0.55, border: 0x457DD3FC, tagFill: 0x2438BDF8, tag: 0x7DD3FC),
    "taste_island_core_5": MixStyle(0x3D132B, 0x230F32, 0x120820, middle: 0.55, border: 0x47FF668C, tagFill: 0x26FF668C, tag: 0xFF85A3),
    "taste_island_core_6": MixStyle(0x26174A, 0x19123B, 0x100822, middle: 0.55, border: 0x47C084FC, tagFill: 0x24C084FC, tag: 0xD8B4FE),
    "taste_island_specialty_musical": MixStyle(0x421226, 0x291130, 0x140820, middle: 0.56, border: 0x4DFBBF24, tagFill: 0x26FBBF24, tag: 0xFDE047),
    "taste_island_specialty_holiday": MixStyle(0x143428, 0x24162E, 0x130920, middle: 0.55, border: 0x47FFD166, tagFill: 0x24FFD166, tag: 0xFFD166),
    "taste_island_specialty_kids": MixStyle(0x142D42, 0x1E193E, 0x130922, middle: 0.55, border: 0x476EE7B7, tagFill: 0x2434D399, tag: 0x6EE7B7),
]
