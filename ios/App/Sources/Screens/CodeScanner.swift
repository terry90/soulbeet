import AVFoundation
import SwiftUI
import VisionKit

/// Scans the pairing code on the Soulbeet website.
struct CodeScannerSheet: View {
    let onLink: (PairingLink) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var camera = Camera.asking
    @State private var isWrongCode = false

    private enum Camera { case asking, ready, refused, missing }

    var body: some View {
        NavigationStack {
            Group {
                switch camera {
                case .asking: ProgressView()
                case .ready: scanner
                case .refused:
                    unavailable("Soulbeet may not use the camera. Allow it in Settings, or use the pairing code instead.") {
                        Button("Open Settings") {
                            if let settings = URL(string: UIApplication.openSettingsURLString) { openURL(settings) }
                        }
                        .buttonStyle(FilledButton())
                    }
                case .missing:
                    unavailable("Scanning does not work on this device. Use the pairing code instead.") {}
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .pageTop("Scan a Code", .sheet) { Button("Cancel") { dismiss() } }
        }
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
            Text(isWrongCode ? "This is not a Soulbeet code." : "Point the camera at the code on the Soulbeet website.")
                .multilineTextAlignment(.center)
                .padding()
                .card(Palette.surfaceHighest)
                .padding()
        }
    }

    private func unavailable(_ text: String, @ViewBuilder actions: () -> some View) -> some View {
        Message(
            title: "No Camera", icon: "camera",
            text: text + "\n\nEnter your server address first, then tap Use a Pairing Code.", actions: actions)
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
