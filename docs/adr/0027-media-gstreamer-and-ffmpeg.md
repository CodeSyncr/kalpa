# ADR-0027: Media in Kalpa Browser: GStreamer with FFmpeg's decoders, every common format

- Status: Accepted
- Date: 2026-12-18
- Changes: ADR-0021 (Kalpa Browser had no media)

## Context

WPE WebKit plays audio and video through GStreamer. Kalpa Browser was built without it, so
`<video>` and `<audio>` didn't play, and neither did YouTube or any other streaming site. Kalpa
had to choose between every common format, which includes patented ones (H.264, H.265, AAC), and
royalty-free formats only (VP8, VP9, AV1, Opus, Vorbis), which leaves many sites without video.
The project's owner chose every format.

## Decision

**GStreamer 1.28 plays the media, and FFmpeg 8.1 decodes it.** All of it is built from source in
`recipes/media/`:

- **gstreamer**, **gst-plugins-base**, **-good** and **-bad**: each built with
  `auto_features=disabled` and only the plugins named in the recipe. That is what WebKit asks for
  by name (parsers, `qtdemux`, `matroskademux`, `scaletempo`, `fakevideosink`, the GL elements
  and the rest), plus the demuxers around them.
- **ffmpeg**: LGPL, not built with `--enable-gpl` or `--enable-nonfree`. It is built with FFmpeg's
  own decoders and without autodetection, so the result doesn't depend on what else is in the
  sysroot.
- **gst-libav**: GStreamer's bridge to FFmpeg's decoders.
- **dav1d**: AV1. FFmpeg's own AV1 decoder needs hardware. gst-libav refuses FFmpeg decoders that
  wrap outside libraries, and GStreamer's own dav1d plugin is Rust (gst-plugins-rs). So a small
  Kalpa patch lets gst-libav use FFmpeg's dav1d decoder (`avdec_libdav1d`) and ranks it primary.
  The same patch fixes how gst-libav hands dav1d's pictures on: dav1d allocates its own pictures,
  and without the fix gst-libav dropped every AV1 frame.
- **libvorbis**, **libtheora** and **mpg123**: gst-libav leaves Vorbis, Theora and MP1/MP2 to
  GStreamer's own decoders (`vorbisdec`, `theoradec`, `mpg123audiodec`), which need these
  libraries.
- **opus**, **libogg**, **orc**, and **nasm** (to build FFmpeg and dav1d on x86-64).

What plays:

- **Containers:** MP4/MOV, WebM/Matroska, Ogg, MPEG-TS, MPEG-PS, FLV, AVI, WAV, and raw MP3,
  AAC and FLAC.
- **Streaming:** Media Source Extensions, which most streaming sites use. HLS and DASH play
  through the site's own player (hls.js, dash.js, Shaka) over Media Source. Opening an `.m3u8` or
  `.mpd` address directly doesn't play: WebKit keeps that off, and with it turned on, an HLS
  stream in fragmented MP4 froze when its quality changed.
- **Video:** H.264, H.265 (HEVC), VP8, VP9, AV1, MPEG-2 and MPEG-4, and the older codecs FFmpeg
  has.
- **Audio:** AAC, MP3, Opus, Vorbis, FLAC, AC-3 and E-AC-3, ALAC, PCM, and the rest of FFmpeg's
  decoders.
- **Other:** Web Audio, captions, and the camera and microphone. A site must ask for the camera
  or microphone, and Kalpa asks you first (ADR-0021).

**Sound goes out through PulseAudio's protocol, answered by PipeWire.** WebKit runs pages in a
bubblewrap sandbox that lets the web process reach `$XDG_RUNTIME_DIR/pulse/native` and `/dev/snd`,
but not PipeWire's own socket. So gst-plugins-good builds `pulsesink` against **libpulse**
(PulseAudio's client library only, no daemon), and `pipewire-pulse`, already on in the session,
plays it. `autoaudiosink` picks `pulsesink`.

**YouTube checks the browser, not only the codecs.** Its server sends about the first minute of a
video, then stops unless it accepts the token its page script made ("Something went wrong. Refresh
or try again later."). Kalpa was accepted in about 1 run in 10 until pages were told there is a
mouse, and in 12 of 12 after (ADR-0021, update of 2026-12-19). That is with the computer's own time
zone: with the clock on UTC it was 2 of 5, and Firefox has the same trouble in UTC (Mozilla bug
2101361). The check is YouTube's and can change, so a stop at about 60 seconds points there first,
not to the decoders.

**Sound waits for a click.** A page can start a muted video by itself, but one with sound only
after the user has clicked or typed on the page, as in Chrome and Safari.

**Video frames use GStreamer's GL** (GLES 2 over EGL, as WebKit uses it) where there is a GPU,
and Mesa's software GL in the VM.

## Consequences

- **Patents.** H.264, H.265, AAC and some other formats are covered by patents in some countries.
  Kalpa builds and ships these decoders as source-built LGPL code, as most Linux distributions
  that include FFmpeg do. Anyone shipping Kalpa commercially needs a licensing review first.
  Building FFmpeg without `--enable-gpl` and `--enable-nonfree` keeps every media library LGPL.
- **No DRM.** Encrypted Media Extensions stay off. Widevine is proprietary and is only licensed to
  partners, so Netflix, Disney+, Prime Video and other DRM-protected streams won't play. Their
  free previews and every unprotected site do.
- **No WebRTC yet** (video calls in the browser): it needs libnice, SRTP and more.
- **Decoding is in software.** Hardware decoding comes later: VA-API on the PC and V4L2 stateless
  decoding on the Raspberry Pi 5. High-resolution video can drop frames on slower machines and
  in the VM.
- **Recording** (MediaRecorder) has Opus for audio but no video encoder yet. That needs libvpx,
  or an H.264 encoder, which has the same patent question.
- **Size.** The media libraries take about 55 MB installed, half of it FFmpeg. WebKit is rebuilt
  with GStreamer, a build of about four hours on the Mac.
