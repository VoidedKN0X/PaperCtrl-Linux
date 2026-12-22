// SPDX-License-Identifier: GPL-3.0-only
//! The phone's camera through GStreamer (PipeWire's libcamera nodes on postmarketOS): live frames for
//! the preview and page detection, the latest full frame for a capture, and barcodes through zbar and
//! datamatrix.rs for ASN labels. The flashlight is the phone's LED in /sys/class/leds.

use std::sync::{Arc, Mutex};

use gst::prelude::*;

use crate::scan::engine::{self, Corner, Rgba};

/// One camera frame, RGBA.
pub struct Frame {
    pub img: Rgba,
    pub corners: Option<[Corner; 4]>,
}

/// A running camera.
pub struct Camera {
    pipeline: gst::Pipeline,
    pub latest: Arc<Mutex<Option<Arc<Rgba>>>>,
}

impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// The back camera's source element: the PipeWire device called "Main Camera" (or the first camera),
/// then libcamera or V4L2 directly.
fn source() -> Option<(gst::Element, i32)> {
    gst::init().ok()?;
    let mon = gst::DeviceMonitor::new();
    mon.add_filter(Some("Video/Source"), None);
    if mon.start().is_ok() {
        let devices = mon.devices();
        mon.stop();
        let pick = devices.iter().find(|d| {
            let n = d.display_name().to_lowercase();
            n.contains("main") || n.contains("back") || n.contains("rear")
        });
        if let Some(d) = pick.or(devices.iter().next()) {
            // How the sensor sits in the phone: frames are turned upright by this much.
            let rot = d.properties().and_then(|p| p.get::<i32>("api.libcamera.rotation").ok().or_else(|| p.get::<String>("api.libcamera.rotation").ok().and_then(|s| s.parse().ok()))).unwrap_or(0);
            let rot = crate::hook!("PAPERCTRL_CAM_ROTATE").ok().and_then(|v| v.parse().ok()).unwrap_or(rot);
            if let Ok(e) = d.create_element(None) {
                return Some((e, rot));
            }
        }
    }
    ["libcamerasrc", "v4l2src"].iter().find_map(|n| gst::ElementFactory::make(n).build().ok()).map(|e| (e, 0))
}

/// Whether there's a camera at all.
/// Starts the camera at about `width`×`height` (4:3). Every frame goes to `on_frame` on the streaming
/// thread (with the page found in it when `detect`), barcodes to `on_barcode`.
pub fn start(width: i32, height: i32, detect: bool, barcodes: bool, on_frame: impl Fn(Frame) + Send + Sync + 'static, on_barcode: impl Fn(String) + Send + Sync + 'static) -> Option<Camera> {
    let on_frame = Arc::new(on_frame);
    let on_barcode = Arc::new(on_barcode);
    // For checking the scanner on a device without pointing it at paper: a still image as the camera.
    if let Ok(f) = crate::hook!("PAPERCTRL_CAM_FILE") {
        gst::init().ok()?;
        let img = Arc::new(crate::pdf::decode(std::path::Path::new(&f), Some(width.max(height) as usize)).ok()?);
        let latest: Arc<Mutex<Option<Arc<Rgba>>>> = Arc::new(Mutex::new(Some(img.clone())));
        let pipeline = gst::Pipeline::new();
        let weak = Arc::downgrade(&latest);
        std::thread::spawn(move || {
            while weak.upgrade().is_some() {
                let corners = if detect { engine::detect_rgba(&img) } else { None };
                on_frame(Frame { img: engine::scale_rgba(&img, 960), corners });
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        });
        if barcodes {
            let look = crate::scan::datamatrix::watch(move |s| on_barcode(s));
            let weak = Arc::downgrade(&latest);
            std::thread::spawn(move || {
                while let Some(img) = weak.upgrade().and_then(|l| l.lock().ok().and_then(|l| l.clone())) {
                    if look.send(img).is_err() {
                        return;
                    }
                }
            });
        }
        return Some(Camera { pipeline, latest });
    }
    for sized in [true, false] {
        let (src, rotation) = source()?;
        let pipeline = gst::Pipeline::new();
        let conv = gst::ElementFactory::make("videoconvert").build().ok()?;
        let mut chain: Vec<gst::Element> = vec![src.clone(), conv.clone()];
        if barcodes {
            if let Ok(z) = gst::ElementFactory::make("zbar").property("cache", true).build() {
                let conv2 = gst::ElementFactory::make("videoconvert").build().ok()?;
                chain.push(z);
                chain.push(conv2);
            }
        }
        let caps = if sized {
            gst::Caps::builder("video/x-raw").field("format", "RGBA").field("width", width).field("height", height).build()
        } else {
            gst::Caps::builder("video/x-raw").field("format", "RGBA").build()
        };
        let sink = gst_app::AppSink::builder().caps(&caps).max_buffers(1).drop(true).sync(false).build();
        chain.push(sink.clone().upcast());
        if pipeline.add_many(&chain).is_err() || gst::Element::link_many(&chain).is_err() {
            continue;
        }
        let latest: Arc<Mutex<Option<Arc<Rgba>>>> = Arc::new(Mutex::new(None));
        let l2 = latest.clone();
        let on_frame = on_frame.clone();
        // Codes zbar doesn't know, on a thread that ends with this sink.
        let look = barcodes.then(|| {
            let on_barcode = on_barcode.clone();
            crate::scan::datamatrix::watch(move |s| on_barcode(s))
        });
        let frame_no = Arc::new(std::sync::atomic::AtomicU64::new(0));
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let caps = sample.caps().ok_or(gst::FlowError::Error)?;
                    let st = caps.structure(0).ok_or(gst::FlowError::Error)?;
                    let w = st.get::<i32>("width").map_err(|_| gst::FlowError::Error)? as usize;
                    let h = st.get::<i32>("height").map_err(|_| gst::FlowError::Error)? as usize;
                    let buf = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let map = buf.map_readable().map_err(|_| gst::FlowError::Error)?;
                    let data = map.as_slice();
                    let stride = if h > 0 { data.len() / h } else { w * 4 };
                    let mut px = vec![0u8; w * h * 4];
                    for y in 0..h {
                        let s = y * stride;
                        if s + w * 4 <= data.len() {
                            px[y * w * 4..(y + 1) * w * 4].copy_from_slice(&data[s..s + w * 4]);
                        }
                    }
                    for a in px.chunks_exact_mut(4) {
                        a[3] = 255;
                    }
                    let raw = Rgba { width: w, height: h, px };
                    let img = Arc::new(if rotation % 360 != 0 { engine::rotate_rgba(&raw, rotation) } else { raw });
                    if let Ok(mut l) = l2.lock() {
                        *l = Some(img.clone());
                    }
                    let n = frame_no.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if n < 6 {
                        let fmt = st.get::<String>("format").unwrap_or_default();
                        tracing::info!("camera: format {fmt}, buffer {} bytes, stride {stride}", data.len());
                        let mean = img.px.iter().step_by(97).map(|v| *v as u64).sum::<u64>() / (img.px.len() / 97).max(1) as u64;
                        tracing::info!("camera: first frame {}x{}, mean level {mean}", img.width, img.height);
                        if let Some(p) = crate::hook!("PAPERCTRL_DUMP_FRAME").ok().filter(|_| n == 5) {
                            if let Ok(j) = crate::pdf::jpeg(&img, 80) {
                                let _ = std::fs::write(p, j);
                            }
                        }
                    }
                    let _ = n;
                    if let Some(l) = &look {
                        let _ = l.try_send(img.clone());
                    }
                    let corners = if detect { engine::detect_rgba(&img) } else { None };
                    // A small copy for the screen; the full frame stays in `latest` for a capture.
                    let shown = engine::scale_rgba(&img, 960);
                    on_frame(Frame { img: shown, corners });
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        if let Some(bus) = pipeline.bus() {
            let on_barcode = on_barcode.clone();
            bus.set_sync_handler(move |_, msg| {
                if let gst::MessageView::Element(e) = msg.view() {
                    if let Some(s) = e.structure() {
                        if s.name() == "barcode" {
                            if let Ok(sym) = s.get::<String>("symbol") {
                                on_barcode(sym);
                            }
                        }
                    }
                }
                gst::BusSyncReply::Drop
            });
        }
        if pipeline.set_state(gst::State::Playing).is_err() {
            let _ = pipeline.set_state(gst::State::Null);
            continue;
        }
        let (r, _, _) = pipeline.state(gst::ClockTime::from_seconds(6));
        if r.is_err() {
            let _ = pipeline.set_state(gst::State::Null);
            continue;
        }
        return Some(Camera { pipeline, latest });
    }
    None
}

/// The flashlight LEDs the user may switch (white:flash, …:torch).
fn torch_leds() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/sys/class/leds")
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                    (n.contains("flash") || n.contains("torch")) && std::fs::OpenOptions::new().write(true).open(p.join("brightness")).is_ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn has_torch() -> bool {
    !torch_leds().is_empty()
}

pub fn set_torch(on: bool) {
    for l in torch_leds() {
        let max = std::fs::read_to_string(l.join("max_brightness")).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1);
        // A gentle torch: a quarter of the flash LED's full power is plenty for a page.
        let v = if on { (max / 4).max(1) } else { 0 };
        let _ = std::fs::write(l.join("brightness"), v.to_string());
    }
}

/// "ASN00042", "asn 42", "42" → 42. Anything without digits isn't an ASN.
pub fn parse_asn(text: &str) -> Option<i64> {
    let t = text.trim();
    let mut last: Option<String> = None;
    let mut cur = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            last = Some(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        last = Some(cur);
    }
    let digits = last?;
    // The last match of (\d{1,9}), as the Android app's pattern finds it.
    let n = digits.len();
    let tail = if n > 9 { if n % 9 == 0 { 9 } else { n % 9 } } else { n };
    let digits = digits[n - tail..].to_string();
    if t.chars().count() > 20 && !t.to_uppercase().starts_with("ASN") {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn asn() {
        assert_eq!(super::parse_asn("ASN00042"), Some(42));
        assert_eq!(super::parse_asn("asn 42"), Some(42));
        assert_eq!(super::parse_asn("hello"), None);
    }
}
