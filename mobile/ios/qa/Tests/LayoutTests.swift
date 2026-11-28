import CoreGraphics
import UIKit
import XCTest

final class LayoutTests: XCTestCase {
    func testGameFillsIPadInBothOrientations() {
        let app = XCUIApplication()
        app.launchArguments = ["--qa-layout"]
        XCUIDevice.shared.orientation = .portrait
        app.launch()

        verifyLayout("portrait", wide: false)
        XCUIDevice.shared.orientation = .landscapeLeft
        verifyLayout("landscape", wide: true)
        XCUIDevice.shared.orientation = .portrait
        verifyLayout("portrait-after-rotation", wide: false)
    }

    private func verifyLayout(_ orientation: String, wide: Bool) {
        var shot = XCUIScreen.main.screenshot()
        for _ in 0..<30 {
            let image = shot.image
            if (image.size.width > image.size.height) == wide && edgesArePainted(image) { break }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.4))
            shot = XCUIScreen.main.screenshot()
        }
        let screenshot = XCTAttachment(screenshot: shot)
        screenshot.name = orientation
        screenshot.lifetime = .keepAlways
        add(screenshot)
        XCTAssertEqual(shot.image.size.width > shot.image.size.height, wide, orientation)
        XCTAssertTrue(edgesArePainted(shot.image), "The game background must fill the window in \(orientation)")
    }

    private func edgesArePainted(_ image: UIImage) -> Bool {
        guard let raster = image.cgImage else { return false }
        let samples = [(0.08, 0.38), (0.92, 0.38), (0.08, 0.77), (0.92, 0.77), (0.52, 0.90)]
        return samples.allSatisfy { x, y in
            guard let crop = raster.cropping(to: CGRect(
                x: Int(Double(raster.width) * x), y: Int(Double(raster.height) * y), width: 1, height: 1
            )) else { return false }
            var rgba = [UInt8](repeating: 0, count: 4)
            return rgba.withUnsafeMutableBytes { buffer in
                guard let context = CGContext(data: buffer.baseAddress, width: 1, height: 1,
                    bitsPerComponent: 8, bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
                context.draw(crop, in: CGRect(x: 0, y: 0, width: 1, height: 1))
                let values = buffer.bindMemory(to: UInt8.self)
                return (230...255).contains(values[0]) && (228...255).contains(values[1])
                    && (219...253).contains(values[2])
            }
        }
    }
}
