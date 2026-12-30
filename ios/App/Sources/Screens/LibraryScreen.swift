import SwiftUI

/// The parts of the library, in the order of Soulbeet's website.
enum LibrarySection: String, MenuSection {
    case playlists, songs, albums, artists, favorites, discovery, downloaded, care, stats

    /// Where the phone remembers the one that was open.
    static let key = "librarySection"

    var title: String { rawValue.capitalized }

    var icon: String {
        switch self {
        case .playlists: "music.note.list"
        case .songs: "music.note"
        case .albums: "square.stack"
        case .artists: "music.mic"
        case .favorites: "heart.fill"
        case .discovery: "sparkles"
        case .downloaded: "arrow.down.circle"
        case .care: "cross.case"
        case .stats: "chart.bar"
        }
    }
}

/// The list of a section, in Library and on its own page.
struct SectionList: View {
    let section: LibrarySection

    var body: some View {
        switch section {
        case .playlists: PlaylistsList()
        case .songs: SongsList()
        case .albums: AlbumsList()
        case .artists: ArtistsList()
        case .favorites: FavoritesList()
        case .discovery: WaitingSongsList()
        case .downloaded: DownloadedList()
        case .care: CareScreen()
        case .stats: StatsPage()
        }
    }
}

struct LibraryScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @AppStorage(LibrarySection.key) private var section = LibrarySection.playlists
    @State private var isSigningIn = false

    var body: some View {
        SectionList(section: section)
            .pinnedAtTop {
                VStack(spacing: 10) {
                    if StatusNotes.isNeeded(services) { StatusCard(isSigningIn: $isSigningIn) }
                    SectionMenu(section: $section)
                }
            }
            .pageTop("Library", .first)
            .signInAgain(isPresented: $isSigningIn, account: account)
    }
}
