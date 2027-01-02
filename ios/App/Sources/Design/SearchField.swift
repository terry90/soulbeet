import SwiftUI

/// Where the words of a search are typed. A tap anywhere on the card starts it.
struct SearchField: View {
    let title: String
    let prompt: String
    /// What VoiceOver calls the button that empties it.
    let clear: String
    @Binding var words: String
    var isTyping: FocusState<Bool>.Binding
    var cleared: () -> Void = {}

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                .accessibilityHidden(true)
            TextField(title, text: $words, prompt: Text(prompt).foregroundStyle(Palette.textMuted))
                .role(.body).foregroundStyle(Palette.text)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .focused(isTyping)
                .accessibilityAddTraits(.isSearchField)
            if !words.isEmpty {
                Button {
                    words = ""
                    cleared()
                } label: {
                    Image(systemName: "xmark.circle.fill").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                        .frame(width: 44, height: 44).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(clear)
            }
        }
        .padding(.leading, 14).padding(.trailing, words.isEmpty ? 14 : 2)
        .frame(minHeight: 48)
        .card()
        .contentShape(.rect)
        .onTapGesture { isTyping.wrappedValue = true }
    }
}
