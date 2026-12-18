// Draws Kalpa Browser's app icon (1024 px PNG): the Mac's rounded square in
// Kalpa green, a white globe, and a saffron point on its orbit.
// swift icon.swift OUT.png
import AppKit

let size: CGFloat = 1024
let img = NSImage(size: NSSize(width: size, height: size))
img.lockFocus()
let ctx = NSGraphicsContext.current!.cgContext

// The shape macOS icons share: 824 px, corner radius 185, centred.
let tile = NSRect(x: 100, y: 100, width: 824, height: 824)
let shape = NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 28, color: NSColor(white: 0, alpha: 0.28).cgColor)
NSColor(red: 0.18, green: 0.42, blue: 0.31, alpha: 1).setFill()
shape.fill()
ctx.restoreGState()
shape.addClip()
let gradient = NSGradient(colors: [
    NSColor(red: 0.25, green: 0.52, blue: 0.39, alpha: 1),
    NSColor(red: 0.12, green: 0.32, blue: 0.23, alpha: 1),
])!
gradient.draw(in: tile, angle: -90)

// The globe.
let c = NSPoint(x: 512, y: 512)
let r: CGFloat = 250
NSColor.white.setStroke()
let ring = NSBezierPath(ovalIn: NSRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
ring.lineWidth = 40
ring.stroke()
let meridian = NSBezierPath(ovalIn: NSRect(x: c.x - r * 0.45, y: c.y - r, width: r * 0.9, height: 2 * r))
meridian.lineWidth = 30
meridian.stroke()
for dy in [-0.5, 0.0, 0.5] as [CGFloat] {
    let y = c.y + dy * r
    let half = sqrt(max(0, r * r - (dy * r) * (dy * r)))
    let line = NSBezierPath()
    line.move(to: NSPoint(x: c.x - half + 18, y: y))
    line.line(to: NSPoint(x: c.x + half - 18, y: y))
    line.lineWidth = 26
    line.lineCapStyle = .round
    line.stroke()
}

// The orbit, tilted, and its point.
ctx.saveGState()
ctx.translateBy(x: c.x, y: c.y)
ctx.rotate(by: -0.42)
let orbit = NSBezierPath(ovalIn: NSRect(x: -r * 1.42, y: -r * 0.46, width: r * 2.84, height: r * 0.92))
orbit.lineWidth = 18
NSColor(white: 1, alpha: 0.85).setStroke()
orbit.stroke()
let p = NSPoint(x: r * 1.42 * cos(0.55), y: r * 0.46 * sin(0.55))
NSColor(red: 0.85, green: 0.60, blue: 0.17, alpha: 1).setFill()
NSBezierPath(ovalIn: NSRect(x: p.x - 46, y: p.y - 46, width: 92, height: 92)).fill()
ctx.restoreGState()

img.unlockFocus()
let rep = NSBitmapImageRep(data: img.tiffRepresentation!)!
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
