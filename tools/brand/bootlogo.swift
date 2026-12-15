// Renders Kalpa's boot logo, the wordmark कल्प in Noto Sans Devanagari Bold
// on black, into the three forms the boot uses (ADR-0019):
//
//   kernel/logo_kalpa_clut224.ppm                       the kernel's fbcon logo
//   recipes/desktop/kalpa-desktop/files/usr/lib/kalpa/boot/splash.bmp
//                                                       systemd-stub's UKI splash
//   compositor/assets/boot-logo.a8                      the compositor's copy
//
// All three are the same pixels, centred on a black screen, so the logo stays
// put from firmware to desktop. Devanagari needs shaping (the ल्प conjunct), so
// this uses Core Text and runs on a Mac:
//
//   swift tools/brand/bootlogo.swift NotoSansDevanagari-Bold.ttf
//
// from the repository root. The font is font-noto-devanagari's release file.

import CoreGraphics
import CoreText
import Foundation

let text = "कल्प"
let pointSize: CGFloat = 92
// Kalpa Dawn's warm paper colour (#F4ECE1), drawn on black.
let ink: (r: Double, g: Double, b: Double) = (0xF4, 0xEC, 0xE1)

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write("usage: swift tools/brand/bootlogo.swift FONT.ttf\n".data(using: .utf8)!)
    exit(2)
}
let fontURL = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
guard let descs = CTFontManagerCreateFontDescriptorsFromURL(fontURL) as? [CTFontDescriptor], let desc = descs.first else {
    fatalError("cannot read \(CommandLine.arguments[1])")
}
let font = CTFontCreateWithFontDescriptor(desc, pointSize, nil)
let attr = NSAttributedString(string: text, attributes: [
    NSAttributedString.Key(kCTFontAttributeName as String): font,
    NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
])
let line = CTLineCreateWithAttributedString(attr)

// Size the canvas from the ink bounds, with a margin, at even dimensions.
let probe = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)!
let ink_ = CTLineGetImageBounds(line, probe)
let margin: CGFloat = 8
var w = Int((ink_.width + 2 * margin).rounded(.up))
var h = Int((ink_.height + 2 * margin).rounded(.up))
w += w % 2
h += h % 2

let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                    space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)!
ctx.setFillColor(gray: 0, alpha: 1)
ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
ctx.setFillColor(gray: 1, alpha: 1)
ctx.setShouldSmoothFonts(false)
ctx.setAllowsFontSmoothing(false)
ctx.textPosition = CGPoint(x: (CGFloat(w) - ink_.width) / 2 - ink_.minX, y: (CGFloat(h) - ink_.height) / 2 - ink_.minY)
CTLineDraw(line, ctx)

// Coverage, top row first. Quantise to 200 levels so the kernel's 224-colour
// palette holds every shade.
let raw = ctx.data!.bindMemory(to: UInt8.self, capacity: w * h)
var alpha = [UInt8](repeating: 0, count: w * h)
for i in 0..<(w * h) {
    let q = (Int(raw[i]) * 199 + 127) / 255
    alpha[i] = UInt8((q * 255 + 99) / 199)
}
func rgb(_ a: UInt8) -> (UInt8, UInt8, UInt8) {
    let f = Double(a) / 255
    return (UInt8((ink.r * f).rounded()), UInt8((ink.g * f).rounded()), UInt8((ink.b * f).rounded()))
}

func write(_ path: String, _ data: Data) {
    let url = URL(fileURLWithPath: path)
    try! FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try! data.write(to: url)
    print("\(path)  \(w)x\(h)")
}

// The kernel's logo: plain (P3) PPM.
var ppm = "P3\n# Kalpa boot logo (tools/brand/bootlogo.swift)\n\(w) \(h)\n255\n"
for y in 0..<h {
    var row: [String] = []
    for x in 0..<w {
        let (r, g, b) = rgb(alpha[y * w + x])
        row.append("\(r) \(g) \(b)")
    }
    ppm += row.joined(separator: "  ") + "\n"
}
write("kernel/logo_kalpa_clut224.ppm", ppm.data(using: .ascii)!)

// systemd-stub's splash: 24-bit BMP, bottom row first, rows padded to 4 bytes.
let stride = (w * 3 + 3) & ~3
var bmp = Data()
func le32(_ v: Int) { var x = UInt32(v).littleEndian; bmp.append(Data(bytes: &x, count: 4)) }
func le16(_ v: Int) { var x = UInt16(v).littleEndian; bmp.append(Data(bytes: &x, count: 2)) }
bmp.append(contentsOf: [0x42, 0x4D])
le32(14 + 40 + stride * h); le16(0); le16(0); le32(14 + 40)
le32(40); le32(w); le32(h); le16(1); le16(24); le32(0); le32(stride * h); le32(2835); le32(2835); le32(0); le32(0)
for y in (0..<h).reversed() {
    var row = Data(count: stride)
    for x in 0..<w {
        let (r, g, b) = rgb(alpha[y * w + x])
        row[x * 3] = b; row[x * 3 + 1] = g; row[x * 3 + 2] = r
    }
    bmp.append(row)
}
write("recipes/desktop/kalpa-desktop/files/usr/lib/kalpa/boot/splash.bmp", bmp)

// The compositor's copy: "KA8\0", width and height (u32 little-endian), coverage.
var a8 = Data([0x4B, 0x41, 0x38, 0x00])
var lw = UInt32(w).littleEndian, lh = UInt32(h).littleEndian
a8.append(Data(bytes: &lw, count: 4)); a8.append(Data(bytes: &lh, count: 4))
a8.append(contentsOf: alpha)
write("compositor/assets/boot-logo.a8", a8)
