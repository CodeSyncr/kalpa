//! zwlr_screencopy_manager_v1: screenshot and screen-recording tools (grim,
//! wf-recorder) copy what an output shows into a shared-memory buffer.
//!
//! Each copy draws the output again, offscreen, from the same elements the
//! screen gets, and reads that back. So a copy matches the screen (the lock
//! screen while locked) without reading the scanout buffers, and the client
//! chooses whether the pointer is in it. `copy_with_damage` waits for the
//! output's next frame that changed something, so a recorder gets one copy
//! per change instead of spinning. Only wl_shm XRGB8888/ARGB8888 buffers;
//! dmabuf copies can come later.
//!
//! Every client may capture for now. Sandboxed (Flatpak) apps arrive in
//! Phase 6 and will go through the screenshot and screencast portal, with
//! this global hidden from them.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use crate::{render, state::Kalpa};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker,
            element::{Element, Kind},
            gles::GlesTexture,
            Bind, ExportMem, Offscreen,
        },
    },
    output::Output,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_shm},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    utils::{Buffer as BufferCoord, Logical, Physical, Rectangle, Size, Transform},
    wayland::shm,
};

pub struct Screencopy {
    /// copy_with_damage requests waiting for their output's next changed frame.
    waiting: Vec<(ZwlrScreencopyFrameV1, WlBuffer)>,
}

impl Screencopy {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Kalpa, ZwlrScreencopyManagerV1, ()>(3, ());
        Screencopy { waiting: Vec::new() }
    }
}

pub struct FrameData {
    /// None when the output was gone or the region empty: the frame failed.
    output: Option<Output>,
    /// What to copy, in the output's pixels.
    region: Rectangle<i32, Physical>,
    cursor: bool,
    /// A frame may be copied once.
    used: AtomicBool,
}

/// The output's size in pixels, the way it is shown.
fn output_size(o: &Output) -> Option<Size<i32, Physical>> {
    let mode = o.current_mode()?;
    Some(o.current_transform().transform_size(mode.size))
}

/// `region` (logical, relative to the output) in the output's pixels,
/// grown to whole pixels and kept on the output.
fn region_px(o: &Output, region: Option<Rectangle<i32, Logical>>) -> Option<Rectangle<i32, Physical>> {
    let full = Rectangle::<i32, Physical>::from_size(output_size(o)?);
    let Some(r) = region else { return Some(full) };
    let s = o.current_scale().fractional_scale();
    let x0 = (r.loc.x as f64 * s).floor() as i32;
    let y0 = (r.loc.y as f64 * s).floor() as i32;
    let x1 = ((r.loc.x + r.size.w) as f64 * s).ceil() as i32;
    let y1 = ((r.loc.y + r.size.h) as f64 * s).ceil() as i32;
    let r = Rectangle::<i32, Physical>::new((x0, y0).into(), (x1 - x0, y1 - y0).into());
    r.intersection(full).filter(|r| r.size.w > 0 && r.size.h > 0)
}

fn buffer_fits(buffer: &WlBuffer, region: Rectangle<i32, Physical>) -> bool {
    shm::with_buffer_contents(buffer, |_, len, d| {
        matches!(d.format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888)
            && d.width == region.size.w
            && d.height == region.size.h
            && d.stride >= region.size.w * 4
            && d.offset >= 0
            && (d.offset as usize) + (d.stride as usize) * (d.height as usize) <= len
    })
    .unwrap_or(false)
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for Kalpa {
    fn bind(
        _state: &mut Kalpa,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _data: &(),
        init: &mut DataInit<'_, Kalpa>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Kalpa {
    fn request(
        _state: &mut Kalpa,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        init: &mut DataInit<'_, Kalpa>,
    ) {
        use zwlr_screencopy_manager_v1::Request;
        let (frame, cursor, output, region) = match request {
            Request::CaptureOutput { frame, overlay_cursor, output } => (frame, overlay_cursor, output, None),
            Request::CaptureOutputRegion { frame, overlay_cursor, output, x, y, width, height } => {
                (frame, overlay_cursor, output, Some(Rectangle::new((x, y).into(), (width, height).into())))
            }
            _ => return,
        };
        let target = Output::from_resource(&output).and_then(|o| region_px(&o, region).map(|r| (o, r)));
        let data = FrameData {
            output: target.as_ref().map(|(o, _)| o.clone()),
            region: target.as_ref().map(|(_, r)| *r).unwrap_or_default(),
            cursor: cursor != 0,
            used: AtomicBool::new(false),
        };
        let frame = init.init(frame, data);
        match target {
            Some((_, r)) => {
                frame.buffer(wl_shm::Format::Xrgb8888, r.size.w as u32, r.size.h as u32, (r.size.w * 4) as u32);
                if frame.version() >= 3 {
                    frame.buffer_done();
                }
            }
            None => frame.failed(),
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for Kalpa {
    fn request(
        state: &mut Kalpa,
        _client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &FrameData,
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Kalpa>,
    ) {
        use zwlr_screencopy_frame_v1::{Error, Request};
        let (buffer, wait) = match request {
            Request::Copy { buffer } => (buffer, false),
            Request::CopyWithDamage { buffer } => (buffer, true),
            Request::Destroy => {
                state.screencopy.waiting.retain(|(f, _)| f != frame);
                return;
            }
            _ => return,
        };
        if data.used.swap(true, Ordering::Relaxed) {
            frame.post_error(Error::AlreadyUsed, "this frame was already copied");
            return;
        }
        if data.output.is_none() {
            frame.failed();
            return;
        }
        if !buffer_fits(&buffer, data.region) {
            frame.post_error(Error::InvalidBuffer, "needs a wl_shm XRGB8888 buffer of the advertised size");
            return;
        }
        if wait {
            state.screencopy.waiting.push((frame.clone(), buffer));
        } else {
            state.capture(frame, &buffer, data, false);
        }
    }

    fn destroyed(state: &mut Kalpa, _client: ClientId, frame: &ZwlrScreencopyFrameV1, _data: &FrameData) {
        state.screencopy.waiting.retain(|(f, _)| f != frame);
    }
}

impl Kalpa {
    /// An output just showed a frame that changed something: answer the
    /// copy_with_damage requests waiting for it.
    pub fn screencopy_frame_shown(&mut self, output: &Output) {
        if self.screencopy.waiting.is_empty() {
            return;
        }
        let (now, later) = std::mem::take(&mut self.screencopy.waiting)
            .into_iter()
            .partition::<Vec<_>, _>(|(f, _)| f.data::<FrameData>().and_then(|d| d.output.as_ref()) == Some(output));
        self.screencopy.waiting = later;
        for (frame, buffer) in now {
            if !frame.is_alive() || !buffer.is_alive() {
                continue;
            }
            if let Some(d) = frame.data::<FrameData>() {
                self.capture(&frame, &buffer, d, true);
            }
        }
    }

    fn capture(&mut self, frame: &ZwlrScreencopyFrameV1, buffer: &WlBuffer, data: &FrameData, with_damage: bool) {
        let copied = data.output.as_ref().is_some_and(|o| self.copy_output(o, data.region, data.cursor, buffer));
        if !copied {
            frame.failed();
            return;
        }
        frame.flags(zwlr_screencopy_frame_v1::Flags::empty());
        if with_damage {
            // The whole region: the output's damage is not tracked per client.
            frame.damage(0, 0, data.region.size.w as u32, data.region.size.h as u32);
        }
        let t = Duration::from(self.clock.now());
        let secs = t.as_secs();
        frame.ready((secs >> 32) as u32, secs as u32, t.subsec_nanos());
    }

    /// Draw `output` offscreen and copy `region` of it into `buffer`.
    fn copy_output(&mut self, output: &Output, region: Rectangle<i32, Physical>, cursor: bool, buffer: &WlBuffer) -> bool {
        let Some(size) = output_size(output) else { return false };
        let scale = output.current_scale().fractional_scale();
        let Some(mut backend) = self.backend.take() else { return false };
        let pixels = backend.parts().and_then(|(renderer, shaders, arrow)| {
            let (mut elems, _) = render::output_elements(renderer, shaders, arrow, self, output, crate::colour::Target::Sdr);
            if !cursor {
                elems.retain(|e| e.kind() != Kind::Cursor);
            }
            let mut tex: GlesTexture =
                Offscreen::<GlesTexture>::create_buffer(renderer, Fourcc::Abgr8888, (size.w, size.h).into()).ok()?;
            let mut fb = renderer.bind(&mut tex).ok()?;
            let mut damage = OutputDamageTracker::new(size, scale, Transform::Normal);
            damage.render_output(renderer, &mut fb, 0, &elems, render::CLEAR).ok()?;
            let rect = Rectangle::<i32, BufferCoord>::new((region.loc.x, region.loc.y).into(), (region.size.w, region.size.h).into());
            let mapping = renderer.copy_framebuffer(&fb, rect, Fourcc::Abgr8888).ok()?;
            renderer.map_texture(&mapping).ok().map(|b| b.to_vec())
        });
        self.backend = Some(backend);
        let Some(pixels) = pixels else { return false };
        let (w, h) = (region.size.w as usize, region.size.h as usize);
        if pixels.len() < w * h * 4 {
            return false;
        }
        // GL reads RGBA bytes, top row first; wl_shm XRGB8888 is BGRX in memory.
        shm::with_buffer_contents_mut(buffer, |ptr, len, d| {
            let (off, stride) = (d.offset as usize, d.stride as usize);
            if off + stride * h > len {
                return false;
            }
            let dst = unsafe { std::slice::from_raw_parts_mut(ptr.add(off), stride * h) };
            for (y, src) in pixels.chunks_exact(w * 4).take(h).enumerate() {
                let row = &mut dst[y * stride..y * stride + w * 4];
                for (d, s) in row.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 0xff;
                }
            }
            true
        })
        .unwrap_or(false)
    }
}
