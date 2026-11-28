import AVFoundation
import Foundation
import UIKit

func presenter() -> UIViewController? {
    let scene = UIApplication.shared.connectedScenes
        .compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
    var current = scene?.windows.first(where: { $0.isKeyWindow })?.rootViewController
        ?? UIApplication.shared.windows.first(where: { $0.isKeyWindow })?.rootViewController
    while let next = current?.presentedViewController { current = next }
    return current
}

@_cdecl("duet_show_input")
func duetShowInput(_ title: UnsafePointer<CChar>, _ value: UnsafePointer<CChar>) {
    let label = String(cString: title)
    let previous = String(cString: value)
    DispatchQueue.main.async {
        guard let host = presenter() else { duet_input_result(nil); return }
        let prompt = UIAlertController(title: label, message: nil, preferredStyle: .alert)
        prompt.addTextField { $0.text = previous; $0.autocorrectionType = .no }
        prompt.addAction(UIAlertAction(title: "Отмена", style: .cancel) { _ in duet_input_result(nil) })
        prompt.addAction(UIAlertAction(title: "Сохранить", style: .default) { _ in
            (prompt.textFields?.first?.text ?? "").withCString { duet_input_result($0) }
        })
        host.present(prompt, animated: true)
    }
}

@_cdecl("duet_copy_invite")
func duetCopyInvite(_ value: UnsafePointer<CChar>) {
    let string = String(cString: value)
    DispatchQueue.main.async { UIPasteboard.general.string = string }
}

@_cdecl("duet_ask_microphone")
func duetAskMicrophone() {
    DispatchQueue.main.async {
        let audio = AVAudioSession.sharedInstance()
        audio.requestRecordPermission { allowed in
            guard allowed else { duet_microphone_result(false); return }
            DispatchQueue.main.async {
                do {
                    try audio.setCategory(.playAndRecord, mode: .voiceChat, options: [.allowBluetooth, .defaultToSpeaker])
                    try audio.setActive(true)
                    duet_microphone_result(true)
                } catch { duet_microphone_result(false) }
            }
        }
    }
}

@_cdecl("duet_release_audio_session")
func duetReleaseAudioSession() {
    DispatchQueue.main.async { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
}

@_cdecl("duet_scan_invite")
func duetScanInvite() {
    AVCaptureDevice.requestAccess(for: .video) { allowed in
        DispatchQueue.main.async {
            guard allowed, let host = presenter() else { duet_input_result(nil); return }
            let scanner = Scanner()
            scanner.modalPresentationStyle = .fullScreen
            host.present(scanner, animated: true)
        }
    }
}

final class Scanner: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    let camera = AVCaptureSession()
    var preview: AVCaptureVideoPreviewLayer?
    var delivered = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device), camera.canAddInput(input) else {
            DispatchQueue.main.async { self.complete(nil) }; return
        }
        camera.addInput(input)
        let metadata = AVCaptureMetadataOutput()
        guard camera.canAddOutput(metadata) else { DispatchQueue.main.async { self.complete(nil) }; return }
        camera.addOutput(metadata)
        metadata.setMetadataObjectsDelegate(self, queue: .main)
        metadata.metadataObjectTypes = [.qr]
        let preview = AVCaptureVideoPreviewLayer(session: camera)
        preview.videoGravity = .resizeAspectFill
        view.layer.addSublayer(preview)
        self.preview = preview
        let cancel = UIButton(type: .system)
        cancel.setTitle("Отмена", for: .normal)
        cancel.backgroundColor = .white
        cancel.layer.cornerRadius = 12
        cancel.addTarget(self, action: #selector(close), for: .touchUpInside)
        cancel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(cancel)
        NSLayoutConstraint.activate([
            cancel.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 16),
            cancel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            cancel.widthAnchor.constraint(equalToConstant: 120),
            cancel.heightAnchor.constraint(equalToConstant: 48)
        ])
        camera.startRunning()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview?.frame = view.bounds
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput values: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard let qr = (values.first as? AVMetadataMachineReadableCodeObject)?.stringValue,
              ["http://", "https://"].contains(where: { qr.hasPrefix($0) }), qr.contains("#room=") else { return }
        complete(qr)
    }

    @objc private func close() { complete(nil) }

    private func complete(_ value: String?) {
        guard !delivered else { return }
        delivered = true
        camera.stopRunning()
        dismiss(animated: true) {
            if let value = value { value.withCString { duet_input_result($0) } }
            else { duet_input_result(nil) }
        }
    }
}

let dataDirectory = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
dataDirectory.path.withCString { duet_set_data_dir($0) }
duet_main()
