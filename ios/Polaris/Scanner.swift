import AVFoundation
import PolarisLink
import SwiftUI
import UIKit

/// Looks for a pairing link with the camera, once the user lets it.
struct CodeScanner: View {
    let found: (String) -> Void

    @Environment(\.openURL) private var openURL
    @State private var leave = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var sawOther = false

    private let hasCamera = AVCaptureDevice.default(for: .video) != nil

    init(found: @escaping (String) -> Void) {
        self.found = found
    }

    var body: some View {
        VStack(spacing: 12) {
            picture
                .frame(maxWidth: 420)
                .frame(height: 300)
                .background(Look.raised)
                .clipShape(.rect(cornerRadius: Look.corner))
                .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.line) }
            if leave == .authorized, hasCamera {
                Text(sawOther ? "That is another code. The one you need is in Polaris on your computer." : "Point the camera at the code.")
                    .font(.footnote)
                    .foregroundStyle(sawOther ? Look.amber : Color.secondary)
                    .multilineTextAlignment(.center)
            }
        }
        .task {
            guard leave == .notDetermined else { return }
            let allowed = await AVCaptureDevice.requestAccess(for: .video)
            leave = allowed ? .authorized : .denied
        }
    }

    @ViewBuilder
    private var picture: some View {
        if leave == .notDetermined {
            Color.clear
        } else if leave != .authorized {
            noLeave
        } else if hasCamera {
            CameraView { take($0) }
                .accessibilityLabel("Camera")
                .accessibilityHint("Point it at the code on your computer")
        } else {
            Text("This device has no camera. Copy the link on your computer and paste it here.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(24)
        }
    }

    private var noLeave: some View {
        VStack(spacing: 16) {
            Text("Polaris may not use the camera. Allow it in the settings of this device, or paste the link.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Button("Open settings") {
                if let settings = URL(string: UIApplication.openSettingsURLString) {
                    openURL(settings)
                }
            }
            .buttonStyle(SideButton())
        }
        .padding(24)
    }

    /// Whether this code is the one.
    private func take(_ text: String) -> Bool {
        guard isPairingLink(text: text) else {
            sawOther = true
            return false
        }
        found(text)
        return true
    }
}

private struct CameraView: UIViewControllerRepresentable {
    let seen: (String) -> Bool

    func makeUIViewController(context: Context) -> CameraController {
        CameraController()
    }

    func updateUIViewController(_ camera: CameraController, context: Context) {
        camera.seen = seen
    }
}

private final class CameraController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    /// Hears each code, and says whether it was the one: then there are no more.
    var seen: (String) -> Bool = { _ in false }

    private let session = AVCaptureSession()
    private let picture = AVCaptureVideoPreviewLayer()
    /// Starting and stopping take too long for the main thread.
    private let work = DispatchQueue(label: "polaris.camera")
    private var turn: AVCaptureDevice.RotationCoordinator?
    private var over = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        picture.session = session
        picture.videoGravity = .resizeAspectFill
        view.layer.addSublayer(picture)
        guard let camera = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: camera),
              session.canAddInput(input) else { return }
        session.addInput(input)
        turn = AVCaptureDevice.RotationCoordinator(device: camera, previewLayer: picture)
        let codes = AVCaptureMetadataOutput()
        guard session.canAddOutput(codes) else { return }
        session.addOutput(codes)
        codes.setMetadataObjectsDelegate(self, queue: .main)
        if codes.availableMetadataObjectTypes.contains(.qr) {
            codes.metadataObjectTypes = [.qr]
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        picture.frame = view.bounds
        if let angle = turn?.videoRotationAngleForHorizonLevelPreview,
           let connection = picture.connection,
           connection.isVideoRotationAngleSupported(angle) {
            connection.videoRotationAngle = angle
        }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        guard !over else { return }
        work.async { [session] in session.startRunning() }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        stop()
    }

    private func stop() {
        work.async { [session] in session.stopRunning() }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard !over else { return }
        let texts = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }
        if texts.contains(where: seen) {
            over = true
            stop()
        }
    }
}
