// Draws Kalpa Code's app icon (1024 px PNG): Ketu, the comet with two text
// cursors for eyes, crossing the night sky. The same shapes as src/comet.rs.
// swift icon.swift OUT.png
import AppKit

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255, blue: CGFloat(hex & 0xFF) / 255, alpha: a)
}
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1024, pixelsHigh: 1024, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
let ctx = NSGraphicsContext.current!.cgContext

// The shape macOS icons share: 824 px, corner radius 185, centred.
let tile = NSRect(x: 100, y: 100, width: 824, height: 824)
let shape = NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 28, color: NSColor(white: 0, alpha: 0.3).cgColor)
rgb(0x141A2B).setFill()
shape.fill()
ctx.restoreGState()
shape.addClip()
NSGradient(colors: [rgb(0x0E1220), rgb(0x2B3557)])!.draw(in: tile, angle: -60)
for (x, y, r, a) in [(230, 800, 7, 0.9), (380, 850, 4, 0.6), (180, 610, 4, 0.5), (300, 700, 3, 0.5), (840, 330, 6, 0.8), (720, 210, 4, 0.6), (860, 520, 3, 0.5), (560, 175, 3, 0.45)] as [(CGFloat, CGFloat, CGFloat, CGFloat)] {
    rgb(0xFFF1D0, a).setFill()
    NSBezierPath(ovalIn: NSRect(x: x - r, y: y - r, width: r * 2, height: r * 2)).fill()
}

// Ketu, on the 100-unit grid the app draws on (y goes down there).
let k: CGFloat = 7.3
func at(_ x: CGFloat, _ y: CGFloat) -> NSPoint { NSPoint(x: 512 + (x - 50.5) * k, y: 512 - (y - 51) * k) }
let (cx, cy, r): (CGFloat, CGFloat, CGFloat) = (38, 62, 25)
let (ux, uy): (CGFloat, CGFloat) = (0.735, -0.678)
let (nx, ny) = (-uy, ux)
for (w, l, c0, c1, a) in [(24.5, 71, 0xB9502B, 0xF2944A, 0.8), (17, 59, 0xF2944A, 0xFFC76B, 0.9), (9.5, 45, 0xFFC76B, 0xFFEBBE, 1)] as [(CGFloat, CGFloat, UInt32, UInt32, CGFloat)] {
    func p(_ along: CGFloat, _ across: CGFloat) -> NSPoint { at(cx + ux * along + nx * across, cy + uy * along + ny * across) }
    let f = NSBezierPath()
    f.move(to: p(0, -w))
    f.curve(to: p(l, 7), controlPoint1: p(l * 0.45, -w * 1.02), controlPoint2: p(l * 0.68, -w * 0.30))
    f.curve(to: p(0, w), controlPoint1: p(l * 0.80, w * 0.62), controlPoint2: p(l * 0.38, w * 1.12))
    f.close()
    NSGradient(colors: [rgb(c1), rgb(c0, a)])!.draw(in: f, angle: 43)
}
func ball(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) -> NSBezierPath { let c = at(x, y); return NSBezierPath(ovalIn: NSRect(x: c.x - r * k, y: c.y - r * k, width: r * 2 * k, height: r * 2 * k)) }
func pill(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ c: NSColor) { let p = at(x, y); let q = min(w, h) * k / 2; c.setFill(); NSBezierPath(roundedRect: NSRect(x: p.x - w * k / 2, y: p.y - h * k / 2, width: w * k, height: h * k), xRadius: q, yRadius: q).fill() }
NSGradient(colors: [rgb(0xFFC56F), rgb(0xEE8344)])!.draw(in: ball(cx, cy, r), angle: -70)
NSGradient(colors: [rgb(0xFFDF9E), rgb(0xF9AE62)])!.draw(in: ball(cx - 1.5, cy + 2, r - 4.5), angle: -70)
let (ex, ey) = (cx - 2, cy - 1)
for s in [-1, 1] as [CGFloat] {
    pill(ex + s * 7.6, ey, 4.4, 13, rgb(0x33201A))
    pill(ex + s * 7.6 + 0.5, ey - 3.1, 1.7, 2.7, rgb(0xFFEBBE))
    pill(ex + s * 14, ey + 8, 5.5, 3.4, rgb(0xE8602F, 0.38))
}
let m = NSBezierPath()
m.move(to: at(ex - 3.4, ey + 9))
m.curve(to: at(ex + 3.4, ey + 9), controlPoint1: at(ex - 1.2, ey + 12), controlPoint2: at(ex + 1.2, ey + 12))
m.lineWidth = 1.9 * k
m.lineCapStyle = .round
rgb(0x33201A).setStroke()
m.stroke()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
