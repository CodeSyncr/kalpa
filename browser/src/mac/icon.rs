//! Site icons on the Mac: the page says where its icon is, NSURLSession
//! fetches it, ImageIO decodes it (PNG, ICO, JPEG, GIF, WebP; not SVG).

use super::{post, Ev};
use kalpa_browser::browser::{TabId, WebEvent};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSData, NSDictionary, NSError, NSNumber, NSString, NSURLResponse, NSURLSession, NSURL};
use objc2_web_kit::WKWebView;
use std::ffi::c_void;

/// The page's best icon that isn't SVG, else /favicon.ico.
const FIND_ICON: &str = r#"(() => {
  const ls = [...document.querySelectorAll('link[rel~="icon"], link[rel="apple-touch-icon"], link[rel="shortcut icon"]')];
  const score = l => {
    if (/svg/.test(l.type || "") || /\.svg(\?|#|$)/i.test(l.href)) return -1;
    const s = parseInt(((l.sizes && l.sizes.value) || "").split("x")[0]) || 16;
    return 1000 - Math.abs(s - 64);
  };
  ls.sort((a, b) => score(b) - score(a));
  return ls.length && score(ls[0]) >= 0 ? ls[0].href : location.origin + "/favicon.ico";
})()"#;

const SIZE: usize = 64;

pub fn fetch(tab: TabId, v: &WKWebView) {
    let done = block2::RcBlock::new(move |result: *mut AnyObject, _err: *mut NSError| {
        let Some(href) = (unsafe { result.as_ref() }).and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string()) else { return };
        download(tab, &href);
    });
    unsafe { v.evaluateJavaScript_completionHandler(&NSString::from_str(FIND_ICON), Some(&done)) };
}

fn download(tab: TabId, href: &str) {
    let Some(url) = NSURL::URLWithString(&NSString::from_str(href)) else { return };
    // NSURLSession answers on its own thread. The image is decoded there
    // (ImageIO and CoreGraphics may be used from any thread), so a large
    // icon doesn't hold up the browser; only the pixels go to the event loop.
    let done = block2::RcBlock::new(move |data: *mut NSData, resp: *mut NSURLResponse, _err: *mut NSError| {
        let ok = unsafe { resp.as_ref() }
            .and_then(|r| r.downcast_ref::<objc2_foundation::NSHTTPURLResponse>())
            .map_or(true, |h| (200..300).contains(&h.statusCode()));
        let Some(bytes) = unsafe { data.as_ref() }.map(|d| d.to_vec()) else { return };
        if !ok || bytes.is_empty() || bytes.len() > 2_000_000 {
            return;
        }
        let Some((width, height, rgba)) = decode(&bytes) else { return };
        let _ = slint::invoke_from_event_loop(move || post(Ev::Web(tab, WebEvent::Icon { width, height, rgba })));
    });
    let task = unsafe { NSURLSession::sharedSession().dataTaskWithURL_completionHandler(&url, &done) };
    task.resume();
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    fn CGImageSourceCreateWithData(data: *const c_void, opts: *const c_void) -> *mut c_void;
    fn CGImageSourceCreateThumbnailAtIndex(src: *mut c_void, index: usize, opts: *const c_void) -> *mut c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetWidth(img: *mut c_void) -> usize;
    fn CGImageGetHeight(img: *mut c_void) -> usize;
    fn CGImageRelease(img: *mut c_void);
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(cs: *mut c_void);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, cs: *mut c_void, info: u32) -> *mut c_void;
    fn CGContextDrawImage(ctx: *mut c_void, r: Rect, img: *mut c_void);
    fn CGContextRelease(ctx: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(p: *const c_void);
}

/// Any image ImageIO reads, as straight RGBA at most SIZE square.
fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let data = NSData::with_bytes(bytes);
    let keys = [
        &*NSString::from_str("kCGImageSourceCreateThumbnailFromImageAlways"),
        &*NSString::from_str("kCGImageSourceThumbnailMaxPixelSize"),
        &*NSString::from_str("kCGImageSourceCreateThumbnailWithTransform"),
    ];
    let yes = NSNumber::new_bool(true);
    let max = NSNumber::new_usize(SIZE);
    let opts: Retained<NSDictionary<NSString, NSNumber>> = NSDictionary::from_slices(&keys, &[&*yes, &*max, &*yes]);
    unsafe {
        let src = CGImageSourceCreateWithData(Retained::as_ptr(&data) as *const c_void, std::ptr::null());
        if src.is_null() {
            return None;
        }
        let img = CGImageSourceCreateThumbnailAtIndex(src, 0, Retained::as_ptr(&opts) as *const c_void);
        CFRelease(src);
        if img.is_null() {
            return None;
        }
        let (iw, ih) = (CGImageGetWidth(img), CGImageGetHeight(img));
        let side = iw.max(ih).clamp(1, SIZE);
        let mut px = vec![0u8; side * side * 4];
        let cs = CGColorSpaceCreateDeviceRGB();
        // RGBA, premultiplied (CoreGraphics draws no other way).
        let ctx = CGBitmapContextCreate(px.as_mut_ptr() as *mut c_void, side, side, 8, side * 4, cs, 1 | (4 << 12));
        if !ctx.is_null() {
            let scale = side as f64 / iw.max(ih) as f64;
            let (w, h) = (iw as f64 * scale, ih as f64 * scale);
            CGContextDrawImage(ctx, Rect { x: (side as f64 - w) / 2.0, y: (side as f64 - h) / 2.0, w, h }, img);
            CGContextRelease(ctx);
        }
        CGColorSpaceRelease(cs);
        CGImageRelease(img);
        if ctx.is_null() {
            return None;
        }
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Some((side as u32, side as u32, px))
    }
}

#[cfg(test)]
mod tests {
    /// A red picture, 4 wide and 2 high.
    const PNG: [u8; 75] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 127, 168, 125, 99, 0, 0, 0, 18, 73,
        68, 65, 84, 120, 218, 99, 184, 99, 163, 241, 31, 25, 51, 160, 11, 0, 0, 48, 85, 17, 249, 89, 234, 12, 96, 0, 0, 0, 0, 73, 69, 78, 68,
        174, 66, 96, 130,
    ];

    #[test]
    fn icons_decode_off_the_main_thread() {
        // On another thread, as NSURLSession's: square, the picture centred.
        let (w, h, px) = std::thread::spawn(|| super::decode(&PNG)).join().unwrap().expect("decoded");
        assert_eq!((w, h), (4, 4));
        let at = |x: usize, y: usize| px[(y * 4 + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0)[3], 0, "above a wide picture is clear");
        let mid = at(1, 1);
        assert!(mid[3] == 255 && mid[0] > 200 && mid[1] < 90, "{mid:?}");
        assert!(super::decode(b"not an image").is_none());
    }
}
