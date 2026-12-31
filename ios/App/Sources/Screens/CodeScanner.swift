import AVFoundation
import SwiftUI
import VisionKit

/// Scans the pairing code on the Soulbeet website.
struct CodeScannerPage: View {
    let enterCode: () -> Void
    let onLink: (PairingLink) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var camera = Camera.asking
    @State private var isWrongCode = false

    private enum Camera { case asking, ready, refused, missing }

    var body: some View {
        Group {
            switch camera {
            case .asking: ProgressView()
            case .ready: scanner
            case .refused:
                unavailable(SignInWord.cameraRefused.text) {
                    Button(SignInWord.openSettings.text) {
                        if let settings = URL(string: UIApplication.openSettingsURLString) { openURL(settings) }
                    }
                    .buttonStyle(FilledButton())
                    Button(SignInWord.enterCodeInstead.text, action: enterCode).buttonStyle(OutlinedButton())
                }
            case .missing:
                unavailable(SignInWord.cameraMissing.text) {
                    Button(SignInWord.enterCodeInstead.text, action: enterCode).buttonStyle(FilledButton())
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .pageTop(SignInWord.scanCode.text, .sheet) { Button(SignInWord.cancel.text) { dismiss() } }
        .task {
            guard DataScannerViewController.isSupported else { return camera = .missing }
            camera = await AVCaptureDevice.requestAccess(for: .video) ? .ready : .refused
        }
    }

    private var scanner: some View {
        CodeScanner { text in
            if let link = PairingLink(text) { onLink(link) } else { isWrongCode = true }
        }
        .ignoresSafeArea(edges: .bottom)
        .overlay(alignment: .bottom) {
            Text((isWrongCode ? SignInWord.notACode : .pointTheCamera).text)
                .multilineTextAlignment(.center)
                .padding()
                .card(Palette.surfaceHighest)
                .padding()
        }
    }

    private func unavailable(_ text: String, @ViewBuilder actions: () -> some View) -> some View {
        Message(title: SignInWord.noCamera.text, icon: "camera", text: text) { VStack(spacing: 12, content: actions) }
    }
}

private struct CodeScanner: UIViewControllerRepresentable {
    let onText: (String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onText: onText) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])], isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        return scanner
    }

    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
        context.coordinator.onText = onText
        if !scanner.isScanning { try? scanner.startScanning() }
    }

    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) {
        scanner.stopScanning()
    }

    @MainActor
    final class Coordinator: DataScannerViewControllerDelegate {
        var onText: (String) -> Void

        init(onText: @escaping (String) -> Void) { self.onText = onText }

        func dataScanner(
            _ dataScanner: DataScannerViewController, didAdd addedItems: [RecognizedItem], allItems: [RecognizedItem]
        ) {
            for case .barcode(let code) in addedItems {
                if let text = code.payloadStringValue { return onText(text) }
            }
        }
    }
}
