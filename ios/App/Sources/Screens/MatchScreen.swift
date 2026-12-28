import SoulbeetCore
import SwiftUI

/// Chooses which release a finished download is.
struct MatchScreen: View {
    let title: String
    let picker: MatchPicker
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            PlainList {
                Group {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                        if let choices = picker.choices {
                            Text(hint(choices)).role(.small).foregroundStyle(Palette.textSecondary)
                        }
                    }
                    if let failure = picker.failure {
                        NoticeCard(
                            title: failure, isAway: picker.choices == nil,
                            retry: picker.choices == nil && !picker.isGone ? { Task { await picker.load() } } : nil,
                            isAsking: picker.isLoading)
                    } else if picker.isLoading {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Finding matches…").role(.small).foregroundStyle(Palette.textSecondary)
                        }
                    }
                    if let choices = picker.choices, !picker.isGone {
                        ForEach(Array(choices.candidates.enumerated()), id: \.offset) { row($1, choices.kind) }
                        Text("To use a MusicBrainz link, type your own tags or discard the download, open Activity on the Soulbeet website.")
                            .role(.small).foregroundStyle(Palette.textMuted)
                    }
                }
                .listRowSeparator(.hidden)
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if let choices = picker.choices, !choices.candidates.isEmpty, !picker.isGone { bar(choices.kind) }
            }
            .pageTop("Choose a Match", .sheet) { Button("Done") { dismiss() } }
        }
        .task { if picker.choices == nil { await picker.load() } }
    }

    private func hint(_ choices: FfiMatchChoices) -> String {
        let isAlbum = choices.kind == .album
        if choices.candidates.isEmpty {
            return choices.missingTags ? "The files have no tags, so no matches were found." : "No automatic matches found."
        }
        return isAlbum
            ? "Check the album and track list before importing." : "Check the artist and album before importing."
    }

    private func row(_ match: FfiMatchCandidate, _ kind: FfiMatchKind) -> some View {
        let isPicked = picker.picked == match
        return Button { picker.picked = match } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: isPicked ? "largecircle.fill.circle" : "circle").font(.system(size: 20))
                    .foregroundStyle(isPicked ? Palette.greenSolid : Palette.textMuted).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(match.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    Text(matchFacts(match, kind).joined(separator: " · ")).role(.small).foregroundStyle(Palette.textSecondary)
                    if let difference = match.difference?.unlessBlank {
                        Text(difference).role(.small).foregroundStyle(Palette.gold)
                    }
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading)
            .padding(14).card(isPicked ? Palette.surfaceHigh : Palette.surface).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(picker.isSending)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    private func bar(_ kind: FfiMatchKind) -> some View {
        let held = services.requests.whyHeld
        return VStack(alignment: .leading, spacing: 10) {
            if let held { Text(held).role(.small).foregroundStyle(Palette.textSecondary) }
            Button {
                Task {
                    guard await picker.importPicked() else { return }
                    dismiss()
                    await services.transfers.refresh()
                }
            } label: {
                HStack(spacing: 8) {
                    if picker.isSending { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                    Text(picker.isSending ? "Importing…" : kind == .album ? "Import Selected Edition" : "Import Selected Song")
                }
            }
            .buttonStyle(FilledButton())
            .disabled(picker.picked == nil || held != nil)
        }
        .bottomBar()
    }
}

extension View {
    /// Below a list, and always in sight.
    func bottomBar() -> some View {
        padding(.horizontal, 16).padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background { Palette.surface.ignoresSafeArea(edges: .bottom) }
            .overlay(alignment: .top) { Palette.border.frame(height: 1) }
            // Otherwise, nothing would be left of the list.
            .dynamicTypeSize(...DynamicTypeSize.accessibility2)
    }

    /// The page for choosing a source. Only what is in front can show it.
    func sourceSheet() -> some View { modifier(SourceSheet()) }
}

private struct SourceSheet: ViewModifier {
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        let picks = services.picks
        content.sheet(isPresented: Binding { picks.view != nil } set: { if !$0 { picks.hide() } }) {
            DownloadOptionsSheet(picks: picks)
        }
    }
}
