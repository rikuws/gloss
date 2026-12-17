// Draws Reviewal's mark, the reticle: two corner brackets framing one lime line, a range of
// code under review. Writes every icon the app uses:
//
//   swift scripts/reviewal-icon.swift
//
//   crates/reviewal_app/resources/AppIcon.icns          the macOS app (scripts/bundle-reviewal)
//   crates/reviewal_app/resources/app-icon{,@2x}.png    Linux
//   crates/reviewal_app/resources/app-icon.ico          Windows
//
// Graphite tile, a light neutral for the brackets, and the one signal colour (lime #d4ff3a)
// for the line.
import AppKit

let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let resources = root.appendingPathComponent("crates/reviewal_app/resources")

func color(_ hex: UInt32, alpha: CGFloat = 1) -> NSColor {
    NSColor(
        srgbRed: CGFloat((hex >> 16) & 0xff) / 255,
        green: CGFloat((hex >> 8) & 0xff) / 255,
        blue: CGFloat(hex & 0xff) / 255,
        alpha: alpha)
}

/// The mark on a 1024-unit canvas, y up.
func drawMark() {
    // macOS icon grid: an 824-unit tile centred on the canvas.
    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
    NSGradient(starting: color(0x26282b), ending: color(0x141516))!.draw(in: tile, angle: -90)
    color(0xffffff, alpha: 0.08).setStroke()
    let hairline = NSBezierPath(roundedRect: NSRect(x: 101.5, y: 101.5, width: 821, height: 821), xRadius: 184, yRadius: 184)
    hairline.lineWidth = 3
    hairline.stroke()

    func bracket(_ points: [NSPoint]) {
        let path = NSBezierPath()
        path.move(to: points[0])
        points.dropFirst().forEach(path.line(to:))
        path.lineWidth = 56
        path.lineCapStyle = .butt
        path.lineJoinStyle = .miter
        color(0xe8e8e3).setStroke()
        path.stroke()
    }
    bracket([NSPoint(x: 296, y: 560), NSPoint(x: 296, y: 728), NSPoint(x: 464, y: 728)])
    bracket([NSPoint(x: 728, y: 464), NSPoint(x: 728, y: 296), NSPoint(x: 560, y: 296)])

    color(0xd4ff3a).setFill()
    NSRect(x: 384, y: 486, width: 256, height: 52).fill()
}

func png(pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    let context = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = context
    context.cgContext.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
    drawMark()
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

/// An .ico whose images are PNGs, which Windows has read since Vista.
func ico(sizes: [Int]) -> Data {
    let images = sizes.map(png(pixels:))
    var data = Data()
    func u16(_ v: Int) { data.append(contentsOf: [UInt8(v & 0xff), UInt8(v >> 8 & 0xff)]) }
    func u32(_ v: Int) { u16(v & 0xffff); u16(v >> 16) }
    u16(0); u16(1); u16(images.count)
    var offset = 6 + 16 * images.count
    for (size, image) in zip(sizes, images) {
        data.append(UInt8(size >= 256 ? 0 : size)); data.append(UInt8(size >= 256 ? 0 : size))
        data.append(0); data.append(0)
        u16(1); u16(32); u32(image.count); u32(offset)
        offset += image.count
    }
    images.forEach { data.append($0) }
    return data
}

func write(_ data: Data, _ path: String) throws {
    try data.write(to: resources.appendingPathComponent(path))
    print(path)
}

let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("AppIcon-\(getpid()).iconset")
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
for points in [16, 32, 128, 256, 512] {
    try png(pixels: points).write(to: iconset.appendingPathComponent("icon_\(points)x\(points).png"))
    try png(pixels: points * 2).write(to: iconset.appendingPathComponent("icon_\(points)x\(points)@2x.png"))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconset.path, "-o", resources.appendingPathComponent("AppIcon.icns").path]
try iconutil.run()
iconutil.waitUntilExit()
guard iconutil.terminationStatus == 0 else { fatalError("iconutil failed") }
try FileManager.default.removeItem(at: iconset)
print("AppIcon.icns")

try write(png(pixels: 512), "app-icon.png")
try write(png(pixels: 1024), "app-icon@2x.png")
try write(ico(sizes: [16, 24, 32, 48, 64, 256]), "app-icon.ico")
