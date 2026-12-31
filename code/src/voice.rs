//! Hearing and speaking, with what the Mac has for it. Nothing of that is loaded before it is first used,
//! and nothing listens unless someone asked for it: dropping an `Ear` closes the microphone.
/// What an ear says of what it hears.
#[derive(Debug, PartialEq)]
pub enum Heard { /// All that was said so far. It can still change until the end.
    Text(String), /// How loud it is, from 0 to 1.
    Level(f32), /// It hears no more, and why, if that wasn't meant to be.
    End(Option<String>) }

/// Markdown as someone would read it out. Code and tables are for the eyes.
pub fn aloud(md: &str) -> String {
    let (mut out, mut code) = (vec![], false);
    let link = regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap();
    let web = regex::Regex::new(r"https?://([^\s/)>]+)[^\s)>]*").unwrap();
    for l in md.lines() {
        let l = l.trim();
        if l.starts_with("```") || l.starts_with("~~~") { code = !code; if code { out.push("The code is on the screen.".to_string()); } continue; }
        if code || l.starts_with('|') || l.starts_with("<!--") || !l.is_empty() && l.chars().all(|c| "-*_= ".contains(c)) { continue; }
        let l = l.trim_start_matches(['#', '>', ' ']);
        let l = ["- [ ] ", "- [x] ", "- ", "* ", "+ "].iter().find_map(|p| l.strip_prefix(p)).unwrap_or(l);
        let l = web.replace_all(&link.replace_all(l, "$1"), "$1").replace("**", "").replace("__", "").replace(['`', '*'], "");
        let l = l.trim();
        if l.is_empty() { continue; }
        // Without a stop at its end, a line runs into the next one.
        out.push(if l.ends_with(['.', '!', '?', ':', ';', ',', '。', '।']) { l.into() } else { format!("{l}.") });
    }
    out.join("\n")
}

#[cfg(target_os = "macos")]
pub use mac::{Ear, Mouth, allow, listen};
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use block2::RcBlock;
    use objc2::{msg_send, rc::{Allocated, Retained, autoreleasepool}, runtime::{AnyClass, AnyObject, Bool}};
    use objc2_foundation::{NSError, NSString};
    use std::{cell::Cell, ffi::CStr, ptr::null_mut, sync::Once, time::{Duration, Instant}};

    type Obj = Retained<AnyObject>;
    /// A class of the speech libraries, which are loaded for the first one.
    fn class(name: &CStr) -> Result<&'static AnyClass, String> {
        static LOAD: Once = Once::new();
        LOAD.call_once(|| for f in [c"/System/Library/Frameworks/AVFoundation.framework/AVFoundation", c"/System/Library/Frameworks/Speech.framework/Speech"] {
            // Safety: these are libraries of the system.
            unsafe { libc::dlopen(f.as_ptr(), libc::RTLD_LAZY); }
        });
        AnyClass::get(name).ok_or_else(|| "This version of macOS can't do that".into())
    }
    /// macOS ends a program that asks for the microphone without having said what for.
    fn may_ask() -> bool {
        // Safety: both messages are as Foundation declares them.
        unsafe {
            let b: Obj = msg_send![AnyClass::get(c"NSBundle").unwrap(), mainBundle];
            ["NSMicrophoneUsageDescription", "NSSpeechRecognitionUsageDescription"].iter().all(|k| { let v: Option<Obj> = msg_send![&*b, objectForInfoDictionaryKey: &*NSString::from_str(k)]; v.is_some() })
        }
    }
    /// Asks the user for the microphone and for speech recognition. macOS remembers the answer. It can come on any thread.
    pub fn allow(done: impl Fn(Result<(), String>) + Clone + Send + 'static) {
        #[cfg(feature = "shot")]
        if std::env::var_os("KALPA_CODE_HEAR").is_some() { return done(Ok(())); }
        if !may_ask() { return done(Err("The microphone only works in the installed Kalpa Code app".into())); }
        let go = || -> Result<(), String> {
            let (speech, device) = (class(c"SFSpeechRecognizer")?, class(c"AVCaptureDevice")?);
            let done = done.clone();
            let heard = RcBlock::new(move |status: isize| {
                if status != 3 { return done(Err("Kalpa Code may not use speech recognition. Allow it in System Settings, Privacy & Security, Speech Recognition".into())); }
                let done = done.clone();
                let open = RcBlock::new(move |yes: Bool| done(if yes.as_bool() { Ok(()) } else { Err("Kalpa Code may not use the microphone. Allow it in System Settings, Privacy & Security, Microphone".into()) }));
                // Safety: the kind of media is the one AVFoundation has for sound, and the block takes a BOOL.
                unsafe { let _: () = msg_send![device, requestAccessForMediaType: &*NSString::from_str("soun"), completionHandler: &*open]; }
            });
            // Safety: the block takes the status, a whole number.
            unsafe { let _: () = msg_send![speech, requestAuthorization: &*heard]; }
            Ok(())
        };
        if let Err(e) = go() { done(Err(e)); }
    }

    pub struct Ear { #[allow(dead_code)] on: Option<On>, /// Whether what is said stays on this Mac.
        pub here: bool }
    struct On { engine: Obj, input: Obj, request: Obj, task: Option<Obj>, _who: Obj }
    /// Opens the microphone. What it hears goes to `tell`, on any thread, until the ear is dropped. `lang` is like `en-US`, or empty for the Mac's own.
    pub fn listen(lang: &str, tell: impl Fn(Heard) + Clone + Send + 'static) -> Result<Ear, String> {
        // For tests: these words come instead, one by one.
        #[cfg(feature = "shot")]
        if let Ok(t) = std::env::var("KALPA_CODE_HEAR") {
            std::thread::spawn(move || { let mut s = String::new(); for (i, w) in t.split(' ').enumerate() { std::thread::sleep(Duration::from_millis(250)); tell(Heard::Level([0.9, 0.4, 0.7][i % 3])); s = format!("{s} {w}"); tell(Heard::Text(s.clone())); } });
            return Ok(Ear { on: None, here: true });
        }
        let speech = class(c"SFSpeechRecognizer")?;
        // Safety: all messages are as the libraries declare them, and what they give is kept as long as it is used.
        autoreleasepool(|_| unsafe {
            let a: Allocated<AnyObject> = msg_send![speech, alloc];
            let who: Option<Obj> = if lang.is_empty() { msg_send![a, init] } else {
                let l: Obj = msg_send![AnyClass::get(c"NSLocale").unwrap(), localeWithLocaleIdentifier: &*NSString::from_str(lang)];
                msg_send![a, initWithLocale: &*l]
            };
            let who = who.ok_or("macOS can't recognise speech in this language. Set another in kalpa.voiceLanguage, such as en-US")?;
            let ready: Bool = msg_send![&*who, isAvailable];
            if !ready.as_bool() { return Err("Speech recognition isn't ready. Turn on Dictation in System Settings, Keyboard".into()); }
            let here: Bool = msg_send![&*who, supportsOnDeviceRecognition];
            let request: Obj = msg_send![class(c"SFSpeechAudioBufferRecognitionRequest")?, new];
            let _: () = msg_send![&*request, setShouldReportPartialResults: Bool::YES];
            let _: () = msg_send![&*request, setRequiresOnDeviceRecognition: here];
            let dots: Bool = msg_send![&*request, respondsToSelector: objc2::sel!(setAddsPunctuation:)];
            if dots.as_bool() { let _: () = msg_send![&*request, setAddsPunctuation: Bool::YES]; }

            let engine = {
                let engine: Obj = msg_send![class(c"AVAudioEngine")?, new];
                let input: Obj = msg_send![&*engine, inputNode];
                let format: Obj = msg_send![&*input, outputFormatForBus: 0usize];
                // Without a microphone there is a format of no channels, and going on with it would end the app.
                let (rate, channels): (f64, u32) = (msg_send![&*format, sampleRate], msg_send![&*format, channelCount]);
                if rate <= 0. || channels == 0 { return Err("There is no microphone".into()); }
                let (to, tell) = (request.clone(), tell.clone());
                let tap = RcBlock::new(move |b: *mut AnyObject, _: *mut AnyObject| {
                    let _: () = msg_send![&*to, appendAudioPCMBuffer: b];
                    let (n, d): (u32, *const *mut f32) = (msg_send![b, frameLength], msg_send![b, floatChannelData]);
                    if n == 0 || d.is_null() { return; }
                    let s = std::slice::from_raw_parts(*d, n as usize);
                    let loud = (s.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
                    tell(Heard::Level((loud * 9.).min(1.)));
                });
                let _: () = msg_send![&*input, installTapOnBus: 0usize, bufferSize: 4096u32, format: &*format, block: &*tap];
                let _: () = msg_send![&*engine, prepare];
                let mut e: *mut NSError = null_mut();
                let ok: Bool = msg_send![&*engine, startAndReturnError: &mut e];
                if !ok.as_bool() { let _: () = msg_send![&*input, removeTapOnBus: 0usize]; return Err(format!("The microphone couldn't be opened: {}", why(e))); }
                (engine, input)
            };
            let said = RcBlock::new(move |r: *mut AnyObject, e: *mut NSError| {
                if !r.is_null() {
                    let t: Obj = msg_send![r, bestTranscription];
                    let t: Retained<NSString> = msg_send![&*t, formattedString];
                    tell(Heard::Text(t.to_string()));
                    let last: Bool = msg_send![r, isFinal];
                    if last.as_bool() { tell(Heard::End(None)); }
                }
                if !e.is_null() { tell(Heard::End(Some(why(e)))); }
            });
            let task: Option<Obj> = msg_send![&*who, recognitionTaskWithRequest: &*request, resultHandler: &*said];
            Ok(Ear { on: Some(On { engine: engine.0, input: engine.1, request, task, _who: who }), here: here.as_bool() })
        })
    }
    fn why(e: *mut NSError) -> String { if e.is_null() { "no reason given".into() } else { unsafe { (*e).localizedDescription().to_string() } } }
    impl Drop for On {
        fn drop(&mut self) {
            // Safety: as above. The tap goes first, so nothing is added to a request that is over.
            unsafe {
                let _: () = msg_send![&*self.input, removeTapOnBus: 0usize];
                let _: () = msg_send![&*self.engine, stop];
                let _: () = msg_send![&*self.request, endAudio];
                if let Some(t) = &self.task { let _: () = msg_send![&**t, cancel]; }
            }
        }
    }

    /// Reads out, one text after the other, until it is dropped.
    pub struct Mouth { it: Obj, pub loud: f32, began: Cell<Option<Instant>> }
    impl Mouth {
        pub fn new() -> Result<Mouth, String> { let c = class(c"AVSpeechSynthesizer")?; Ok(Mouth { it: unsafe { msg_send![c, new] }, loud: if cfg!(feature = "shot") { 0. } else { 1. }, began: Cell::new(None) }) }
        pub fn say(&self, text: &str, lang: &str) {
            if text.trim().is_empty() { return; }
            let (Ok(words), Ok(voice)) = (class(c"AVSpeechUtterance"), class(c"AVSpeechSynthesisVoice")) else { return };
            // Safety: as above.
            autoreleasepool(|_| unsafe {
                let u: Obj = msg_send![words, speechUtteranceWithString: &*NSString::from_str(text)];
                let v: Option<Obj> = if lang.is_empty() { None } else { msg_send![voice, voiceWithLanguage: &*NSString::from_str(lang)] };
                if let Some(v) = v { let _: () = msg_send![&*u, setVoice: &*v]; }
                let _: () = msg_send![&*u, setVolume: self.loud];
                let _: () = msg_send![&*self.it, speakUtterance: &*u];
            });
            self.began.set(Some(Instant::now()));
        }
        /// It takes a moment until the first word, and that counts.
        pub fn talking(&self) -> bool { if self.began.get().is_some_and(|t| t.elapsed() < Duration::from_millis(700)) { return true; } let b: Bool = unsafe { msg_send![&*self.it, isSpeaking] }; b.as_bool() }
        pub fn hush(&self) { self.began.set(None); let _: Bool = unsafe { msg_send![&*self.it, stopSpeakingAtBoundary: 0isize] }; }
    }
    impl Drop for Mouth { fn drop(&mut self) { self.hush(); } }
}

#[cfg(not(target_os = "macos"))]
pub use none::{Ear, Mouth, allow, listen};
/// Elsewhere there is nothing to hear or speak with yet.
#[cfg(not(target_os = "macos"))]
mod none {
    use super::*;
    const NOT: &str = "Voice only works on a Mac so far";
    pub struct Ear { pub here: bool }
    pub struct Mouth;
    pub fn allow(done: impl Fn(Result<(), String>) + Clone + Send + 'static) { done(Err(NOT.into())); }
    pub fn listen(_: &str, _: impl Fn(Heard) + Clone + Send + 'static) -> Result<Ear, String> { Err(NOT.into()) }
    impl Mouth { pub fn new() -> Result<Mouth, String> { Err(NOT.into()) } pub fn say(&self, _: &str, _: &str) {} pub fn talking(&self) -> bool { false } pub fn hush(&self) {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_out_what_is_for_the_ears() {
        assert_eq!(aloud("## Done\n\nI fixed **both** [tests](a/b.rs#L3) in `main.rs`:\n- first\n* second!\n\n```rust\nfn x() {}\n```\n| a | b |\n|---|---|\n---\nReady?"),
            "Done.\nI fixed both tests in main.rs:\nfirst.\nsecond!\nThe code is on the screen.\nReady?");
        assert_eq!(aloud("```\nonly code"), "The code is on the screen.");
        assert_eq!(aloud("See https://claude.ai/settings/usage?from=x, then go on"), "See claude.ai then go on.");
        assert_eq!(aloud(""), "");
    }
    /// Without a sound, but all the way through the Mac's voices.
    #[cfg(target_os = "macos")]
    #[test]
    fn speaks_and_stops() {
        use std::{thread::sleep, time::{Duration, Instant}};
        let mut m = Mouth::new().unwrap();
        m.loud = 0.;
        assert!(!m.talking());
        m.say("One two three four five six seven eight nine ten.", "en-US");
        for _ in 0..30 { assert!(m.talking()); sleep(Duration::from_millis(40)); }
        m.hush();
        let t = Instant::now();
        while m.talking() { assert!(t.elapsed().as_secs() < 2); sleep(Duration::from_millis(10)); }
    }
    /// A test isn't an app that said what it needs the microphone for, so it is told no, and not ended.
    #[cfg(target_os = "macos")]
    #[test]
    fn asks_only_as_an_app() {
        let (tx, rx) = std::sync::mpsc::channel();
        allow(move |r| { let _ = tx.send(r); });
        assert!(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap().unwrap_err().contains("installed"));
    }
}
