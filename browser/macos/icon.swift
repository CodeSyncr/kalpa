// Draws Kalpa Browser's app icon (1024 px PNG): a jharokha, the arched
// window of an Indian palace, open on a saffron sunrise over Kalpa's green
// hills, on a deep green tile. A browser is a window you look out of.
// swift icon.swift OUT.png
import AppKit

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255, blue: CGFloat(hex & 0xFF) / 255, alpha: a)
}

let size: CGFloat = 1024
let img = NSImage(size: NSSize(width: size, height: size))
img.lockFocus()
let ctx = NSGraphicsContext.current!.cgContext

// The shape macOS icons share: 824 px, corner radius 185, centred.
let tile = NSRect(x: 100, y: 100, width: 824, height: 824)
let shape = NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 28, color: NSColor(white: 0, alpha: 0.28).cgColor)
rgb(0x1E4A36).setFill()
shape.fill()
ctx.restoreGState()
ctx.saveGState()
shape.addClip()
NSGradient(colors: [rgb(0x2C6449), rgb(0x173A2A)])!.draw(in: tile, angle: -90)
// A soft glow from the window, as if the sun lit the wall.
NSGradient(colors: [rgb(0xF2B866, 0.30), rgb(0xF2B866, 0)])!.draw(fromCenter: NSPoint(x: 512, y: 470), radius: 0, toCenter: NSPoint(x: 512, y: 470), radius: 470, options: [])

// The arch: straight sides, then an ogee curve up to a point.
let left: CGFloat = 300, right: CGFloat = 724, sill: CGFloat = 250, spring: CGFloat = 560, apex: CGFloat = 836
func arch(inset d: CGFloat) -> NSBezierPath {
    let p = NSBezierPath()
    let l = left + d, r = right - d, top = apex - d * 1.25
    p.move(to: NSPoint(x: l, y: sill))
    p.line(to: NSPoint(x: l, y: spring))
    p.curve(to: NSPoint(x: 512, y: top), controlPoint1: NSPoint(x: l, y: spring + 150), controlPoint2: NSPoint(x: 512 - 70, y: top - 120))
    p.curve(to: NSPoint(x: r, y: spring), controlPoint1: NSPoint(x: 512 + 70, y: top - 120), controlPoint2: NSPoint(x: r, y: spring + 150))
    p.line(to: NSPoint(x: r, y: sill))
    p.close()
    return p
}

// The view through it.
let opening = arch(inset: 0)
ctx.saveGState()
opening.addClip()
NSGradient(colors: [rgb(0xFBE3AE), rgb(0xF4B26A), rgb(0xD9774B)], atLocations: [0, 0.45, 1], colorSpace: .sRGB)!
    .draw(in: NSRect(x: left, y: 380, width: right - left, height: apex - 380), angle: 90)
// The sun, rising.
let sun = NSPoint(x: 512, y: 452)
NSGradient(colors: [rgb(0xFFF6DF, 0.85), rgb(0xFFF6DF, 0)])!.draw(fromCenter: sun, radius: 100, toCenter: sun, radius: 100, options: [])
NSGradient(colors: [rgb(0xFFF8E6), rgb(0xFFDC8A)])!.draw(in: NSBezierPath(ovalIn: NSRect(x: sun.x - 96, y: sun.y - 96, width: 192, height: 192)), angle: -90)
// Far hills, then near ones.
let far = NSBezierPath()
far.move(to: NSPoint(x: left - 10, y: 300))
far.line(to: NSPoint(x: left - 10, y: 450))
far.curve(to: NSPoint(x: 560, y: 400), controlPoint1: NSPoint(x: 380, y: 500), controlPoint2: NSPoint(x: 470, y: 380))
far.curve(to: NSPoint(x: right + 10, y: 470), controlPoint1: NSPoint(x: 630, y: 415), controlPoint2: NSPoint(x: 680, y: 480))
far.line(to: NSPoint(x: right + 10, y: 300))
far.close()
rgb(0x6FA27A).setFill()
far.fill()
let near = NSBezierPath()
near.move(to: NSPoint(x: left - 10, y: sill - 10))
near.line(to: NSPoint(x: left - 10, y: 360))
near.curve(to: NSPoint(x: 470, y: 380), controlPoint1: NSPoint(x: 360, y: 420), controlPoint2: NSPoint(x: 410, y: 410))
near.curve(to: NSPoint(x: right + 10, y: 330), controlPoint1: NSPoint(x: 560, y: 335), controlPoint2: NSPoint(x: 650, y: 300))
near.line(to: NSPoint(x: right + 10, y: sill - 10))
near.close()
rgb(0x2F6B4F).setFill()
near.fill()
ctx.restoreGState()

// The carved frame, in sandstone, with a finial above and a sill below.
let stone = rgb(0xF6EBD6)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -6), blur: 16, color: NSColor(white: 0, alpha: 0.30).cgColor)
stone.setStroke()
let frame = arch(inset: -16)
frame.lineWidth = 34
frame.lineJoinStyle = .round
frame.stroke()
stone.setFill()
NSBezierPath(roundedRect: NSRect(x: left - 64, y: sill - 54, width: right - left + 128, height: 46), xRadius: 18, yRadius: 18).fill()
NSBezierPath(ovalIn: NSRect(x: 512 - 22, y: apex + 34, width: 44, height: 44)).fill()
ctx.restoreGState()
// A thin inner line, the carving's edge.
rgb(0xD9C3A0).setStroke()
let edge = arch(inset: 3)
edge.lineWidth = 6
edge.stroke()
ctx.restoreGState()

img.unlockFocus()
let rep = NSBitmapImageRep(data: img.tiffRepresentation!)!
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
