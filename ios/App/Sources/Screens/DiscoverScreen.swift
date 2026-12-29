import SoulbeetCore
import SwiftUI

/// New songs to review, and the mixes of the server.
struct DiscoverScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize
    @State private var mixes = MixSections()
    @State private var isSigningIn = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                if StatusNotes.isNeeded(services) { StatusCard(isSigningIn: $isSigningIn).padding(.horizontal, 16) }
                NewPicks()
                if services.offersMoods { MoodCard() }
                rightNow
                yourSound
                vault
            }
            .padding(.vertical, 12)
        }
        .pageTop("Discover", .first)
        .refreshable { await services.sync.syncNow() }
        .task(id: services.moment) {
            guard let new = try? await services.library.playlists(), !Task.isCancelled else { return }
            mixes = MixSections(new)
        }
        .signInAgain(isPresented: $isSigningIn, account: account)
    }

    @ViewBuilder private var rightNow: some View {
        if mixes.seasonal != nil || !mixes.moments.isEmpty {
            part("Right Now", hasMore: mixes.moments.count > mixes.topMoments.count) {
                if let mix = mixes.seasonal { MixCard(mix: mix, shape: .strip).padding(.horizontal, 16) }
                if !mixes.topMoments.isEmpty { MixRow(mixes: mixes.topMoments) }
            }
        }
    }

    @ViewBuilder private var yourSound: some View {
        let daily = mixes.dailyMixes + mixes.specialtyMixes
        if !daily.isEmpty || !mixes.rolling.isEmpty {
            part("Your Sound") {
                if !daily.isEmpty { MixRow(mixes: daily, shape: .small) }
                if !mixes.rolling.isEmpty { MixRow(mixes: mixes.rolling) }
            }
        }
    }

    @ViewBuilder private var vault: some View {
        let old = [mixes.forgottenGems, mixes.freshArrivals].compactMap { $0 }
        if !old.isEmpty || !mixes.decades.isEmpty {
            part("From Your Vault") {
                if !old.isEmpty { MixRow(mixes: old) }
                if !mixes.decades.isEmpty { MixRow(mixes: mixes.decades, shape: .small) }
            }
        }
    }

    private func part(_ title: String, hasMore: Bool = false, @ViewBuilder content: () -> some View) -> some View {
        let heading = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout())
        return VStack(alignment: .leading, spacing: 12) {
            heading {
                Heading(title)
                if hasMore {
                    if !textSize.isAccessibilitySize { Spacer() }
                    NavigationLink(value: Route.moments) {
                        Text("All Moments").role(.small, weight: .semibold).foregroundStyle(Palette.green)
                            .frame(minHeight: 44).contentShape(.rect)
                    }
                }
            }
            .padding(.horizontal, 16)
            content()
        }
    }
}

struct MomentsScreen: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        Loaded(
            emptyText: "No Moments Right Now", emptyIcon: "sparkles",
            load: { MixSections(try await services.library.playlists()).moments }, isEmpty: \.isEmpty
        ) { moments in
            ScrollView {
                LazyVStack(spacing: 12) { ForEach(moments, id: \.id) { MixCard(mix: $0, shape: .strip) } }.padding(16)
            }
        }
        .pageTop("All Moments")
    }
}
