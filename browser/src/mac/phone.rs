//! Passkeys on a phone, on the Mac (hybrid.rs, ADR-0028): the QR code on a
//! sheet over the page, CoreBluetooth to hear the phone's advert, and the
//! phone's tunnel over wss:// on a thread of its own.

use super::{post, Ev};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use kalpa_browser::hybrid::{Found, Phone, Tunnel, PROTOCOL, SERVICE_UUIDS};
use kalpa_browser::passkeys::{Fail, Prompt};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertStyle, NSColor, NSImage, NSImageView, NSModalResponse, NSRectFill, NSTextAlignment, NSTextField, NSView};
use objc2_core_bluetooth::{
    CBAdvertisementDataServiceDataKey, CBCentralManager, CBCentralManagerDelegate, CBCentralManagerScanOptionAllowDuplicatesKey, CBManagerState, CBPeripheral, CBUUID,
};
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::WKWebView;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A request's phone sheet, while it's up.
struct Showing {
    alert: Retained<NSAlert>,
    status: Retained<NSTextField>,
    central: Retained<CBCentralManager>,
    _finder: Retained<Finder>,
    /// Until the phone is found; then the tunnel's thread has it.
    phone: Option<Phone>,
    /// Tells the tunnel's thread to give up.
    stop: Arc<AtomicBool>,
}

thread_local! {
    static SHOWING: RefCell<HashMap<u64, Showing>> = RefCell::new(HashMap::new());
}

define_class!(
    /// Hears Bluetooth for one request's phone.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KalpaPhoneFinder"]
    #[ivars = u64]
    struct Finder;

    unsafe impl NSObjectProtocol for Finder {}

    unsafe impl CBCentralManagerDelegate for Finder {
        #[unsafe(method(centralManagerDidUpdateState:))]
        fn did_update_state(&self, central: &CBCentralManager) {
            bluetooth(*self.ivars(), central);
        }

        #[unsafe(method(centralManager:didDiscoverPeripheral:advertisementData:RSSI:))]
        fn did_discover(&self, _central: &CBCentralManager, _peripheral: &CBPeripheral, data: &NSDictionary<NSString, AnyObject>, _rssi: &NSNumber) {
            advert(*self.ivars(), data);
        }
    }
);

impl Finder {
    fn new(mtm: MainThreadMarker, req: u64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(req);
        unsafe { msg_send![super(this), init] }
    }
}

/// The QR code, drawn crisp at whole points per module, with its quiet
/// zone; and its side.
fn qr_image(phone: &Phone) -> (Retained<NSImage>, f64) {
    let (width, modules) = phone.qr_modules();
    let quiet = 4;
    let n = width + 2 * quiet;
    let unit = (260 / n.max(1)).clamp(3, 8) as f64;
    let side = unit * n as f64;
    let draw = RcBlock::new(move |rect: NSRect| -> Bool {
        NSColor::whiteColor().set();
        NSRectFill(rect);
        NSColor::blackColor().set();
        for (i, _) in modules.iter().enumerate().filter(|(_, &dark)| dark) {
            let (x, y) = ((i % width + quiet) as f64, (i / width + quiet) as f64);
            NSRectFill(NSRect::new(NSPoint::new(x * unit, y * unit), NSSize::new(unit, unit)));
        }
        Bool::YES
    });
    (NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), true, &draw), side)
}

/// The sheet with `phone`'s QR code over the page of `v`; Bluetooth starts
/// looking for the phone.
pub(crate) fn start(mtm: MainThreadMarker, v: &WKWebView, req: u64, p: &Prompt, phone: Phone) {
    let (heading, message) = p.phone_words();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&heading));
    alert.setInformativeText(&NSString::from_str(&message));
    alert.setAlertStyle(NSAlertStyle::Informational);
    if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str("iphone.radiowaves.left.and.right"), Some(&NSString::from_str("Phone"))) {
        icon.setSize(NSSize::new(48.0, 48.0));
        unsafe { alert.setIcon(Some(&icon)) };
    }
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));

    // The QR code, and under it a line saying how it's going.
    let (image, side) = qr_image(&phone);
    let wide = side.max(300.0);
    let status_height = 44.0;
    let accessory = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(wide, side + status_height + 8.0)));
    let code = NSImageView::imageViewWithImage(&image, mtm);
    code.setFrame(NSRect::new(NSPoint::new((wide - side) / 2.0, status_height + 8.0), NSSize::new(side, side)));
    accessory.addSubview(&code);
    let status = NSTextField::wrappingLabelWithString(&NSString::from_str("Starting Bluetooth…"), mtm);
    status.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(wide, status_height)));
    status.setAlignment(NSTextAlignment::Center);
    accessory.addSubview(&status);
    alert.setAccessoryView(Some(&accessory));

    let finder = Finder::new(mtm, req);
    let central = unsafe { CBCentralManager::initWithDelegate_queue(CBCentralManager::alloc(), Some(ProtocolObject::from_ref(&*finder)), None) };
    debug_show(&phone);
    SHOWING.with(|s| {
        s.borrow_mut().insert(req, Showing { alert: alert.clone(), status, central, _finder: finder, phone: Some(phone), stop: Arc::new(AtomicBool::new(false)) })
    });

    // Cancel (or Close, after a failure): the page hears no.
    let done = move |r: NSModalResponse| {
        eprintln!("kalpa-browser: phone sheet {req} ended ({r})");
        if let Some(s) = SHOWING.with(|s| s.borrow_mut().remove(&req)) {
            stop(&s);
            post(Ev::PasskeyPhone(req, Err(Fail::not_allowed())));
        }
    };
    match v.window() {
        Some(w) => alert.beginSheetModalForWindow_completionHandler(&w, Some(&RcBlock::new(done))),
        None => done(alert.runModal()),
    }
}

fn stop(s: &Showing) {
    s.stop.store(true, Ordering::Relaxed);
    unsafe {
        s.central.stopScan();
        s.central.setDelegate(None);
    }
}

fn set_status(req: u64, text: &str) {
    SHOWING.with(|s| {
        if let Some(s) = s.borrow().get(&req) {
            s.status.setStringValue(&NSString::from_str(text));
        }
    });
}

/// Bluetooth came on, went off, or was refused: say so, and look while on.
fn bluetooth(req: u64, central: &CBCentralManager) {
    let state = unsafe { central.state() };
    eprintln!("kalpa-browser: phone {req}: Bluetooth state {}", state.0);
    let text = if state == CBManagerState::PoweredOn {
        let yes = NSNumber::new_bool(true);
        let options = NSDictionary::from_slices(&[unsafe { CBCentralManagerScanOptionAllowDuplicatesKey }], &[yes.as_ref() as &AnyObject]);
        unsafe { central.scanForPeripheralsWithServices_options(None, Some(&options)) };
        "Waiting for your phone…"
    } else if state == CBManagerState::PoweredOff {
        "Bluetooth is off. Turn it on in Control Center to use your phone."
    } else if state == CBManagerState::Unauthorized {
        "Kalpa Browser isn't allowed to use Bluetooth. Allow it in System Settings › Privacy & Security › Bluetooth."
    } else if state == CBManagerState::Unsupported {
        "This Mac has no Bluetooth to find your phone with."
    } else {
        "Starting Bluetooth…"
    };
    set_status(req, text);
}

/// An advert heard: if it is this request's phone, join its tunnel.
fn advert(req: u64, data: &NSDictionary<NSString, AnyObject>) {
    let Some(services) = data.objectForKey(unsafe { CBAdvertisementDataServiceDataKey }) else { return };
    let Ok(services) = services.downcast::<NSDictionary>() else { return };
    let (keys, values) = services.to_vecs();
    for (key, value) in keys.into_iter().zip(values) {
        let Ok(uuid) = key.downcast::<CBUUID>() else { continue };
        if !SERVICE_UUIDS.contains(&unsafe { uuid.UUIDString() }.to_string().as_str()) {
            continue;
        }
        if let Ok(bytes) = value.downcast::<NSData>() {
            heard(req, &bytes.to_vec());
        }
    }
}

fn heard(req: u64, advert: &[u8]) {
    SHOWING.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.get_mut(&req) else { return };
        let Some(found) = s.phone.as_ref().and_then(|p| p.find(advert)) else { return };
        let Some(phone) = s.phone.take() else { return };
        unsafe { s.central.stopScan() };
        s.status.setStringValue(&NSString::from_str("Connecting to your phone…"));
        let stop = s.stop.clone();
        std::thread::spawn(move || {
            let result = exchange(req, &phone, &found, stop);
            DispatchQueue::main().exec_async(move || finished(req, result));
        });
    });
}

/// On the tunnel's thread: join it, and run the request through.
fn exchange(req: u64, phone: &Phone, found: &Found, stop: Arc<AtomicBool>) -> Result<Vec<u8>, String> {
    let mut tunnel = Wss::connect(&phone.url(found), stop)?;
    phone.run(found, &mut tunnel, &mut |step| {
        if step == "ready" {
            DispatchQueue::main().exec_async(move || set_status(req, "Continue on your phone."));
        }
    })
}

fn finished(req: u64, result: Result<Vec<u8>, String>) {
    match result {
        Ok(reply) => {
            if let Some(s) = SHOWING.with(|s| s.borrow_mut().remove(&req)) {
                stop(&s);
                close(&s.alert);
                post(Ev::PasskeyPhone(req, Ok(reply)));
            }
        }
        // The sheet says what went wrong until the user closes it.
        Err(why) => {
            eprintln!("kalpa-browser: phone: {why}");
            SHOWING.with(|s| {
                if let Some(s) = s.borrow().get(&req) {
                    let text = format!("Couldn't finish with your phone: {why} Close this and try again.");
                    s.status.setStringValue(&NSString::from_str(&text));
                    if let Some(button) = s.alert.buttons().firstObject() {
                        button.setTitle(&NSString::from_str("Close"));
                    }
                }
            });
        }
    }
}

fn close(alert: &NSAlert) {
    let sheet = alert.window();
    match sheet.sheetParent() {
        Some(parent) => parent.endSheet(&sheet),
        None => sheet.orderOut(None),
    }
}

/// The page went away: the sheet goes, and the phone is let go.
pub(crate) fn dismiss(req: u64) {
    if let Some(s) = SHOWING.with(|s| s.borrow_mut().remove(&req)) {
        eprintln!("kalpa-browser: phone sheet {req} dismissed");
        stop(&s);
        close(&s.alert);
    }
}

// ----------------------------------------------------------- the tunnel

/// The phone's tunnel: a WebSocket on its relay, over TLS (rustls, with
/// the web's root certificates).
struct Wss {
    ws: Socket,
    stop: Arc<AtomicBool>,
    /// The phone has this long to finish (its user may take a while).
    until: Instant,
}

impl Wss {
    fn connect(url: &str, stop: Arc<AtomicBool>) -> Result<Wss, String> {
        let (ws, same) = dial(url).map_err(|e| {
            eprintln!("kalpa-browser: phone tunnel {url}: {e}");
            "the relay it uses couldn't be reached.".to_string()
        })?;
        // From here, reads wake often enough to notice a stop.
        let _ = same.set_read_timeout(Some(Duration::from_millis(500)));
        Ok(Wss { ws, stop, until: Instant::now() + Duration::from_secs(180) })
    }
}

type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

/// Opens the WebSocket at `url` (fido.cable), and gives the TCP stream too
/// (to change its timeout).
fn dial(url: &str) -> Result<(Socket, TcpStream), String> {
    use tungstenite::client::IntoClientRequest;
    let e = |e: &dyn std::fmt::Display| e.to_string();
    let mut request = url.into_client_request().map_err(|x| e(&x))?;
    request.headers_mut().insert("Sec-WebSocket-Protocol", tungstenite::http::HeaderValue::from_static(PROTOCOL));
    let host = request.uri().host().unwrap_or_default().to_string();
    let addr = (host.as_str(), 443).to_socket_addrs().map_err(|x| e(&x))?.next().ok_or("no address")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|x| e(&x))?;
    tcp.set_read_timeout(Some(Duration::from_secs(20))).map_err(|x| e(&x))?;
    let same = tcp.try_clone().map_err(|x| e(&x))?;
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    // ring (no post-quantum key exchange, which rustls warns of): it builds
    // anywhere, and the tunnel's own Noise layer protects the passkey
    // exchange either way.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|x| e(&x))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = tungstenite::Connector::Rustls(Arc::new(config));
    let (ws, response) = tungstenite::client_tls_with_config(request, tcp, None, Some(connector)).map_err(|x| e(&x))?;
    if response.headers().get("Sec-WebSocket-Protocol").and_then(|v| v.to_str().ok()) != Some(PROTOCOL) {
        return Err("the relay doesn't speak fido.cable".into());
    }
    Ok((ws, same))
}

impl Tunnel for Wss {
    fn send(&mut self, data: &[u8]) -> Result<(), String> {
        self.ws.send(tungstenite::Message::binary(data.to_vec())).map_err(|e| {
            eprintln!("kalpa-browser: phone tunnel: {e}");
            "the connection to it broke.".to_string()
        })
    }

    fn recv(&mut self) -> Result<Vec<u8>, String> {
        use tungstenite::{Error, Message};
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err("stopped.".into());
            }
            if Instant::now() > self.until {
                return Err("it didn't answer in time.".into());
            }
            match self.ws.read() {
                Ok(Message::Binary(b)) => return Ok(b.to_vec()),
                Ok(Message::Close(_)) => return Err("it closed the connection.".into()),
                Ok(_) => {}
                Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => {
                    eprintln!("kalpa-browser: phone tunnel: {e}");
                    return Err("the connection to it broke.".into());
                }
            }
        }
    }
}

// ------------------------------------------------------------- testing

/// With KALPA_BROWSER_DEBUG, what the QR code says goes to phone-qr.txt
/// there, to check the code on screen against.
fn debug_show(phone: &Phone) {
    if let Some(dir) = super::debug::dir() {
        let _ = std::fs::write(dir.join("phone-qr.txt"), &phone.qr);
    }
}

/// The phone sheet on screen, for the debug driver's screenshots.
pub(crate) fn debug_shot(base: &std::path::Path) {
    if let Some(alert) = SHOWING.with(|s| s.borrow().values().next().map(|s| s.alert.clone())) {
        super::debug::capture_window(alert.window().windowNumber() as u32, &base.with_extension("phone.png"));
    }
}

#[cfg(test)]
mod tests {
    /// Apple's and Google's relays answer over TLS, and turn away a tunnel
    /// no phone opened (needs the internet: cargo test -- --ignored).
    #[test]
    #[ignore]
    fn the_relays_answer() {
        for relay in ["cable.auth.com", "cable.ua5v.com"] {
            let url = format!("wss://{relay}/cable/connect/000000/{}", "0".repeat(32));
            let e = super::dial(&url).err().expect("no tunnel without a phone");
            assert!(e.starts_with("HTTP error: 4"), "{relay}: {e}");
        }
    }
}
