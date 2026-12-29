import SoulbeetCore

/// How far the own request for a song or an album is.
enum Asked {
    case no
    /// The server has not said what becomes of it.
    case running
    /// The server has nothing more to say, so its files tell.
    case sent
    case choose, failed
}

/// What the button in the row of a song or an album stands for.
enum CatalogSlot: Equatable {
    case get
    /// `isOld` while nobody knows how far it is by now.
    case getting(percent: Int?, isOld: Bool)
    /// Several sources were found, and none is clearly the right one.
    case choose
    case failed(String?)
    /// Downloaded with something left to do. Another download would bring it twice.
    case inTransfers(needsAttention: Bool)
    /// It is in the library.
    case ready
}

/// The rule of `decide` in Soulbeet's `lib/shared/src/standing.rs`. `own` is what the files of the own request say,
/// `named` what anything with the same name does.
func catalogSlot(
    asked: Asked, own: FfiStanding?, named: FfiStanding?, inLibrary: Bool, reason: String? = nil
) -> CatalogSlot {
    if case .getting(let percent)? = own { return .getting(percent: percent.map(Int.init), isOld: false) }
    if case .getting(let percent)? = named { return .getting(percent: percent.map(Int.init), isOld: false) }
    let namedLeft = named.flatMap(\.left)
    if asked == .running, own == nil, inLibrary || namedLeft == nil { return .getting(percent: nil, isOld: false) }
    if inLibrary || own == .ready { return .ready }
    if let left = own?.left ?? namedLeft { return .inTransfers(needsAttention: left != .imported) }
    if asked == .choose { return .choose }
    if asked == .failed { return .failed(reason) }
    if case .failed? = own { return .failed(reason) }
    return .get
}

extension FfiStanding {
    /// Itself when it is downloaded with something left to do.
    var left: FfiStanding? {
        switch self {
        case .needsMatch, .notShown, .imported: self
        case .free, .getting, .failed, .ready: nil
        }
    }

    var isGetting: Bool { if case .getting = self { true } else { false } }
}
