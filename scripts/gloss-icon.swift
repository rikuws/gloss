// Draws Gloss's mark, the glint: two slanted strokes, white on black. They are the shine on a
// glossy surface and the `//` that opens a comment, which is what a gloss is: a note beside the
// text. Writes every icon the app uses:
//
//   swift scripts/gloss-icon.swift
//
//   crates/gloss_app/resources/AppIcon.icns          the macOS app (scripts/bundle-gloss)
//   crates/gloss_app/resources/app-icon{,@2x}.png    Linux
//   crates/gloss_app/resources/app-icon.ico          Windows
//
// Black and white only: a black tile, a long thick stroke and a short thin one.
import AppKit

let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let resources = root.appendingPathComponent("crates/gloss_app/resources")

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
    color(0x000000).setFill()
    NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185).fill()

    /// A stroke cut level at both ends, leaning right by half its height.
    func slash(x: CGFloat, bottom: CGFloat, top: CGFloat, width: CGFloat) {
        let lean = (top - bottom) / 2
        let path = NSBezierPath()
        path.move(to: NSPoint(x: x, y: bottom))
        path.line(to: NSPoint(x: x + width, y: bottom))
        path.line(to: NSPoint(x: x + width + lean, y: top))
        path.line(to: NSPoint(x: x + lean, y: top))
        path.close()
        color(0xffffff).setFill()
        path.fill()
    }
    slash(x: 300, bottom: 292, top: 732, width: 116)
    slash(x: 556, bottom: 372, top: 612, width: 60)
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
