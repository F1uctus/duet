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
        var layout = inspect(shot.image)
        let deadline = Date(timeIntervalSinceNow: 35)
        while (layout.wide != wide || !layout.edges || !layout.card || !layout.actions) && Date() < deadline {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.4))
            shot = XCUIScreen.main.screenshot()
            layout = inspect(shot.image)
        }
        let image = shot.image
        let screenshot = XCTAttachment(image: render(image, size: image.size, scale: image.scale))
        screenshot.name = orientation
        screenshot.lifetime = .keepAlways
        add(screenshot)
        XCTAssertEqual(layout.wide, wide, orientation)
        XCTAssertTrue(layout.edges, "The game background must fill the window in \(orientation)")
        XCTAssertTrue(layout.card, "The game card must be visible in \(orientation)")
        XCTAssertTrue(layout.actions, "Both scoring buttons must be visible in the lower half in \(orientation)")
    }

    private func inspect(_ image: UIImage) -> (wide: Bool, edges: Bool, card: Bool, actions: Bool) {
        let wide = image.size.width > image.size.height
        let sampled = render(image, size: CGSize(width: 100, height: 100), scale: 1)
        guard let raster = sampled.cgImage else { return (wide, false, false, false) }
        let edges = [(1, 38), (99, 38), (1, 77), (99, 77), (4, 98)].allSatisfy { x, y in
            guard let (red, green, blue) = pixel(in: raster, x: x, y: y) else { return false }
            return (230...255).contains(red) && (228...255).contains(green) && (219...253).contains(blue)
        }
        let card = [(36, 11), (40, 14), (39, 17), (34, 19)].contains { x, y in
            guard let (red, green, blue) = pixel(in: raster, x: x, y: y) else { return false }
            return (22...55).contains(red) && (26...62).contains(green) && (56...96).contains(blue)
        }
        let pass = pixel(in: raster, x: wide ? 37 : 25, y: 82)
        let guessed = pixel(in: raster, x: wide ? 63 : 75, y: 82)
        let actions = pass.map { Int($0.0) - Int($0.1) > 10 } == true
            && guessed.map { Int($0.1) - Int($0.0) > 25 } == true
        return (wide, edges, card, actions)
    }

    private func render(_ image: UIImage, size: CGSize, scale: CGFloat) -> UIImage {
        let format = UIGraphicsImageRendererFormat()
        format.scale = scale
        format.preferredRange = .standard
        // Drawing UIImage applies the orientation metadata stored in iPad screenshots.
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }
    }

    private func pixel(in raster: CGImage, x: Int, y: Int) -> (UInt8, UInt8, UInt8)? {
        guard let crop = raster.cropping(to: CGRect(x: x, y: y, width: 1, height: 1)) else { return nil }
        var rgba = [UInt8](repeating: 0, count: 4)
        return rgba.withUnsafeMutableBytes { buffer in
            guard let context = CGContext(data: buffer.baseAddress, width: 1, height: 1,
                bitsPerComponent: 8, bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
            context.draw(crop, in: CGRect(x: 0, y: 0, width: 1, height: 1))
            let values = buffer.bindMemory(to: UInt8.self)
            return (values[0], values[1], values[2])
        }
    }
}
