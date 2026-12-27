// Draws the app's icon: swift scripts/icon.swift FOLDER.iconset
import AppKit

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try! FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

func draw(_ side: CGFloat) {
    let c = NSGraphicsContext.current!.cgContext
    c.scaleBy(x: side / 1024, y: side / 1024)
    // The rounded square of a Mac icon, with the margin Apple's own icons have.
    let tile = CGPath(roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824), cornerWidth: 186, cornerHeight: 186, transform: nil)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -10 * side / 1024), blur: 24 * side / 1024, color: CGColor(gray: 0, alpha: 0.3))
    c.addPath(tile); c.setFillColor(CGColor(red: 0.09, green: 0.41, blue: 0.86, alpha: 1)); c.fillPath()
    c.restoreGState()
    c.saveGState()
    c.addPath(tile); c.clip()
    let blues = [CGColor(red: 0.27, green: 0.58, blue: 0.98, alpha: 1), CGColor(red: 0.05, green: 0.32, blue: 0.75, alpha: 1)]
    let shade = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: blues as CFArray, locations: [0, 1])!
    c.drawLinearGradient(shade, start: CGPoint(x: 0, y: 924), end: CGPoint(x: 0, y: 100), options: [])
    c.restoreGState()
    // A page with lines of text and a cursor in the middle one.
    c.setShadow(offset: CGSize(width: 0, height: -8 * side / 1024), blur: 30 * side / 1024, color: CGColor(gray: 0, alpha: 0.35))
    c.addPath(CGPath(roundedRect: CGRect(x: 292, y: 212, width: 440, height: 600), cornerWidth: 26, cornerHeight: 26, transform: nil))
    c.setFillColor(CGColor(gray: 1, alpha: 1)); c.fillPath()
    c.setShadow(offset: .zero, blur: 0, color: nil)
    func bar(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ color: CGColor) {
        c.addPath(CGPath(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerWidth: min(w, h) / 2, cornerHeight: min(w, h) / 2, transform: nil))
        c.setFillColor(color); c.fillPath()
    }
    let gray = CGColor(red: 0.76, green: 0.79, blue: 0.84, alpha: 1)
    let blue = CGColor(red: 0.09, green: 0.41, blue: 0.86, alpha: 1)
    bar(352, 700, 220, 34, gray); bar(352, 630, 320, 34, gray)
    bar(352, 497, 190, 34, CGColor(red: 0.2, green: 0.23, blue: 0.3, alpha: 1)); bar(566, 454, 18, 120, blue)
    bar(352, 364, 320, 34, gray); bar(352, 294, 260, 34, gray)
}

for (points, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let pixels = points * scale
    let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
                                 hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
    draw(CGFloat(pixels))
    NSGraphicsContext.restoreGraphicsState()
    let name = scale == 1 ? "icon_\(points)x\(points).png" : "icon_\(points)x\(points)@2x.png"
    try! image.representation(using: .png, properties: [:])!.write(to: folder.appendingPathComponent(name))
}
