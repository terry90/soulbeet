import SwiftUI

/// A field for a password that can be made readable.
struct SecretInput: View {
    @Binding var text: String
    let isShown: Bool
    var prompt: Text?

    var body: some View {
        if isShown {
            TextField("", text: $text, prompt: prompt).textInputAutocapitalization(.never).autocorrectionDisabled()
        } else {
            SecureField("", text: $text, prompt: prompt)
        }
    }
}

struct EyeButton: View {
    let title: String
    let isShown: Bool
    let toggle: () -> Void

    init(_ title: String, isShown: Bool, toggle: @escaping () -> Void) {
        self.title = title
        self.isShown = isShown
        self.toggle = toggle
    }

    var body: some View {
        Button(title, systemImage: isShown ? "eye.slash" : "eye", action: toggle)
            .labelStyle(.iconOnly)
            // Larger, it would not fit in the field.
            .font(.system(size: 17))
            .buttonStyle(.plain)
            .foregroundStyle(Palette.textMuted)
            .frame(width: 44, height: 44)
            .contentShape(.rect)
            // As large as a finger, without making the field larger.
            .padding(.vertical, -8)
    }
}
