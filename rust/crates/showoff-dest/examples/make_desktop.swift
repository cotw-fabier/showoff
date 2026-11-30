// Draws a desktop-like test picture for the encode benchmark: a system
// wallpaper, two text windows with shadows (real anti-aliased text taken from
// files given on the command line) and a flat sidebar.
//
//   swift make_desktop.swift <out.png> <width> <height> <scale> <text file>...
import AppKit

let args = CommandLine.arguments
guard args.count >= 6, let width = Int(args[2]), let height = Int(args[3]),
      let scale = Double(args[4]) else {
    print("usage: make_desktop.swift <out.png> <width> <height> <scale> <text file>...")
    exit(2)
}
let texts = args[5...].map { (try? String(contentsOfFile: $0, encoding: .utf8)) ?? "" }
let space = CGColorSpace(name: CGColorSpace.displayP3)!
let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                    bytesPerRow: width * 4, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                        | CGBitmapInfo.byteOrder32Little.rawValue)!
let g = NSGraphicsContext(cgContext: ctx, flipped: false)
NSGraphicsContext.current = g
let w = CGFloat(width), h = CGFloat(height)
let s = CGFloat(scale)

// Wallpaper: the first system picture that loads, else a gradient.
let dir = "/System/Library/Desktop Pictures"
let names = ((try? FileManager.default.contentsOfDirectory(atPath: dir)) ?? [])
    .filter { $0.hasSuffix(".heic") || $0.hasSuffix(".jpg") }
    // A photograph first (hardest to compress), then whatever is there.
    .sorted { ($0.hasPrefix("Sonoma") ? 0 : 1, $0) < ($1.hasPrefix("Sonoma") ? 0 : 1, $1) }
if let name = names.first, let image = NSImage(contentsOfFile: "\(dir)/\(name)") {
    image.draw(in: CGRect(x: 0, y: 0, width: w, height: h), from: .zero, operation: .copy,
               fraction: 1)
} else {
    NSGradient(starting: .systemIndigo, ending: .systemTeal)!
        .draw(in: CGRect(x: 0, y: 0, width: w, height: h), angle: 60)
}

func window(_ frame: CGRect, text: String, font: NSFont, dark: Bool) {
    let shadow = NSShadow()
    shadow.shadowBlurRadius = 40 * s
    shadow.shadowOffset = CGSize(width: 0, height: -18 * s)
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.45)
    NSGraphicsContext.saveGraphicsState()
    shadow.set()
    let path = NSBezierPath(roundedRect: frame, xRadius: 12 * s, yRadius: 12 * s)
    (dark ? NSColor(white: 0.12, alpha: 1) : NSColor.white).setFill()
    path.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGraphicsContext.saveGraphicsState()
    path.addClip()
    // Title bar and sidebar.
    (dark ? NSColor(white: 0.18, alpha: 1) : NSColor(white: 0.93, alpha: 1)).setFill()
    CGRect(x: frame.minX, y: frame.maxY - 38 * s, width: frame.width, height: 38 * s).fill()
    CGRect(x: frame.minX, y: frame.minY, width: 180 * s, height: frame.height - 38 * s).fill()
    for (i, color) in [NSColor.systemRed, .systemYellow, .systemGreen].enumerated() {
        color.setFill()
        NSBezierPath(ovalIn: CGRect(x: frame.minX + (14 + CGFloat(i) * 20) * s,
                                    y: frame.maxY - 26 * s, width: 12 * s, height: 12 * s)).fill()
    }
    let attrs: [NSAttributedString.Key: Any] = [
        .font: font,
        .foregroundColor: dark ? NSColor(white: 0.88, alpha: 1) : NSColor(white: 0.1, alpha: 1),
    ]
    let body = CGRect(x: frame.minX + 196 * s, y: frame.minY + 12 * s,
                      width: frame.width - 212 * s, height: frame.height - 62 * s)
    (text as NSString).draw(with: body, options: [.usesLineFragmentOrigin], attributes: attrs)
    NSGraphicsContext.restoreGraphicsState()
}

window(CGRect(x: w * 0.04, y: h * 0.08, width: w * 0.52, height: h * 0.84),
       text: texts.first ?? "", font: .monospacedSystemFont(ofSize: 12 * s, weight: .regular),
       dark: true)
window(CGRect(x: w * 0.50, y: h * 0.16, width: w * 0.40, height: h * 0.70),
       text: texts.count > 1 ? texts[1] : (texts.first ?? ""),
       font: .systemFont(ofSize: 13 * s), dark: false)
// Menu bar.
NSColor(white: 1, alpha: 0.8).setFill()
CGRect(x: 0, y: h - 24 * s, width: w, height: 24 * s).fill(using: .sourceOver)

let image = ctx.makeImage()!
let rep = NSBitmapImageRep(cgImage: image)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: args[1]))
print("wrote \(args[1]) \(width)x\(height)")
