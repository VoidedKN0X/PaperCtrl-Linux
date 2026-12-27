// SPDX-License-Identifier: GPL-3.0-only
//! PDFs and images on the phone, natively:
//!
//! - **Showing PDFs** with poppler-glib (already on the phone with the GNOME stack): a document is
//!   opened on its own worker thread, which renders the pages asked for, one at a time.
//! - **Writing PDFs** from scanned pages (ImagePdf.kt): a minimal PDF with each page embedded as a JPEG,
//!   sized to its real paper size from the resolution.
//! - **Images**: decoding (with the EXIF rotation applied) and JPEG encoding through gdk-pixbuf.

use std::ffi::{CString, c_char, c_int, c_void};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Result;
use gtk::gdk_pixbuf;
use gtk::gdk_pixbuf::prelude::*;
use gtk::glib;

use crate::picsize;
use crate::scan::engine::Rgba;

unsafe extern "C" {
    fn poppler_document_new_from_file(uri: *const c_char, password: *const c_char, error: *mut *mut glib::ffi::GError) -> *mut c_void;
    fn poppler_document_get_n_pages(doc: *mut c_void) -> c_int;
    fn poppler_document_get_page(doc: *mut c_void, index: c_int) -> *mut c_void;
    fn poppler_page_get_size(page: *mut c_void, width: *mut f64, height: *mut f64);
    fn poppler_page_render(page: *mut c_void, cairo: *mut gtk::cairo::ffi::cairo_t);
}

/// One rendered page: RGBA-premultiplied (cairo ARGB32 in memory order BGRA) pixels.
pub struct Rendered {
    pub width: i32,
    pub height: i32,
    pub stride: usize,
    pub data: Vec<u8>,
}

impl Rendered {
    pub fn texture(self) -> gtk::gdk::Texture {
        gtk::gdk::MemoryTexture::new(self.width, self.height, gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied, &glib::Bytes::from_owned(self.data), self.stride).into()
    }
}

struct Doc(*mut c_void);
// Only ever used from the one worker thread that opened it.
unsafe impl Send for Doc {}
impl Drop for Doc {
    fn drop(&mut self) {
        unsafe { glib::gobject_ffi::g_object_unref(self.0 as *mut _) };
    }
}

fn open_doc(path: &Path) -> Option<Doc> {
    let uri = CString::new(glib::filename_to_uri(path, None).ok()?.as_str()).ok()?;
    let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
    let d = unsafe { poppler_document_new_from_file(uri.as_ptr(), std::ptr::null(), &mut err) };
    if !err.is_null() {
        unsafe { glib::ffi::g_error_free(err) };
    }
    if d.is_null() { None } else { Some(Doc(d)) }
}

fn page_size(doc: &Doc, i: usize) -> Option<(f64, f64)> {
    let p = unsafe { poppler_document_get_page(doc.0, i as c_int) };
    if p.is_null() {
        return None;
    }
    let (mut w, mut h) = (0.0, 0.0);
    unsafe {
        poppler_page_get_size(p, &mut w, &mut h);
        glib::gobject_ffi::g_object_unref(p as *mut _);
    }
    Some((w, h))
}

/// Renders page `i` `width` pixels wide (white paper), turned by `rotate` degrees (multiples of 90).
fn render_page(doc: &Doc, i: usize, width: i32, rotate: i32) -> Option<Rendered> {
    let p = unsafe { poppler_document_get_page(doc.0, i as c_int) };
    if p.is_null() {
        return None;
    }
    let (mut pw, mut ph) = (0.0, 0.0);
    unsafe { poppler_page_get_size(p, &mut pw, &mut ph) };
    let r = ((rotate % 360) + 360) % 360;
    let (vw, vh) = if r == 90 || r == 270 { (ph, pw) } else { (pw, ph) };
    let scale = width.max(1) as f64 / vw.max(1.0);
    let (w, h) = (width.max(1), ((vh * scale).round() as i32).max(1));
    let out = (|| {
        let mut surf = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w, h).ok()?;
        {
            let cr = gtk::cairo::Context::new(&surf).ok()?;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.paint().ok()?;
            cr.translate(w as f64 / 2.0, h as f64 / 2.0);
            cr.rotate((r as f64).to_radians());
            cr.scale(scale, scale);
            cr.translate(-pw / 2.0, -ph / 2.0);
            unsafe { poppler_page_render(p, cr.to_raw_none()) };
        }
        surf.flush();
        let stride = surf.stride() as usize;
        let data = surf.data().ok()?.to_vec();
        Some(Rendered { width: w, height: h, stride, data })
    })();
    unsafe { glib::gobject_ffi::g_object_unref(p as *mut _) };
    out
}

enum Req {
    Render { page: usize, width: i32, rotate: i32, reply: async_channel::Sender<Option<Rendered>> },
}

/// An open PDF on its own worker thread.
#[derive(Clone)]
pub struct Pdf {
    pub pages: usize,
    /// Page sizes in points.
    pub sizes: std::rc::Rc<Vec<(f64, f64)>>,
    tx: std::sync::mpsc::Sender<Req>,
}

impl Pdf {
    /// Opens `path`; None when it isn't a PDF poppler can read (or it needs a password).
    pub async fn open(path: PathBuf) -> Option<Pdf> {
        let (tx, rx) = std::sync::mpsc::channel::<Req>();
        let (info_tx, info_rx) = async_channel::bounded::<Option<Vec<(f64, f64)>>>(1);
        std::thread::spawn(move || {
            let Some(doc) = open_doc(&path) else {
                let _ = info_tx.send_blocking(None);
                return;
            };
            let n = unsafe { poppler_document_get_n_pages(doc.0) }.max(0) as usize;
            let sizes: Vec<(f64, f64)> = (0..n).map(|i| page_size(&doc, i).unwrap_or((595.0, 842.0))).collect();
            let _ = info_tx.send_blocking(Some(sizes));
            while let Ok(req) = rx.recv() {
                match req {
                    Req::Render { page, width, rotate, reply } => {
                        let _ = reply.send_blocking(render_page(&doc, page, width, rotate));
                    }
                }
            }
        });
        let sizes = info_rx.recv().await.ok().flatten()?;
        Some(Pdf { pages: sizes.len(), sizes: std::rc::Rc::new(sizes), tx })
    }

    pub async fn render(&self, page: usize, width: i32, rotate: i32) -> Option<Rendered> {
        let (reply, rx) = async_channel::bounded(1);
        self.tx.send(Req::Render { page, width, rotate, reply }).ok()?;
        rx.recv().await.ok().flatten()
    }
}

// ---------------------------------------------------------------- images

/// Whether a picture has more pixels than PaperCtrl opens (one that is damaged hasn't).
pub fn too_large(path: &Path) -> bool {
    !picsize::file_opens(path, picsize::OWN) && std::fs::read(path).is_ok_and(|b| picsize::size(&b).is_some_and(|(w, h)| !picsize::fits(w, h, picsize::OWN)))
}

/// Decodes an image file (JPEG, PNG, HEIC, WebP…) with its EXIF rotation applied.
pub fn decode(path: &Path, max_side: Option<usize>) -> Result<Rgba> {
    anyhow::ensure!(picsize::file_opens(path, picsize::OWN), "too large, or not a picture");
    let pb = gdk_pixbuf::Pixbuf::from_file(path)?;
    let pb = pb.apply_embedded_orientation().unwrap_or(pb);
    let pb = match max_side {
        Some(m) if (pb.width().max(pb.height()) as usize) > m => {
            let s = m as f64 / pb.width().max(pb.height()) as f64;
            pb.scale_simple(((pb.width() as f64 * s).round() as i32).max(1), ((pb.height() as f64 * s).round() as i32).max(1), gdk_pixbuf::InterpType::Bilinear).unwrap_or(pb)
        }
        _ => pb,
    };
    Ok(from_pixbuf(&pb))
}

pub fn decode_bytes(bytes: &[u8]) -> Result<Rgba> {
    decode_bytes_max(bytes, usize::MAX)
}

/// Like decode_bytes, scaled down (if larger) so its longer side is at most `max_side` pixels.
pub fn decode_bytes_max(bytes: &[u8], max_side: usize) -> Result<Rgba> {
    anyhow::ensure!(picsize::opens(bytes, picsize::OWN), "too large, or not a picture");
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.write(bytes)?;
    loader.close()?;
    let pb = loader.pixbuf().ok_or_else(|| anyhow::anyhow!("not an image"))?;
    let pb = pb.apply_embedded_orientation().unwrap_or(pb);
    let long = pb.width().max(pb.height()) as usize;
    let pb = if long > max_side {
        let s = max_side as f64 / long as f64;
        pb.scale_simple(((pb.width() as f64 * s).round() as i32).max(1), ((pb.height() as f64 * s).round() as i32).max(1), gdk_pixbuf::InterpType::Bilinear).unwrap_or(pb)
    } else {
        pb
    };
    Ok(from_pixbuf(&pb))
}

fn from_pixbuf(pb: &gdk_pixbuf::Pixbuf) -> Rgba {
    let (w, h) = (pb.width() as usize, pb.height() as usize);
    let n = pb.n_channels() as usize;
    let rs = pb.rowstride() as usize;
    let alpha = pb.has_alpha();
    let bytes = pb.read_pixel_bytes();
    let src: &[u8] = &bytes;
    let mut px = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let s = y * rs + x * n;
            let d = (y * w + x) * 4;
            if s + 2 >= src.len() {
                continue;
            }
            if alpha && n == 4 {
                // Transparent areas become white.
                let a = src[s + 3] as u32;
                for c in 0..3 {
                    px[d + c] = ((src[s + c] as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
            } else {
                px[d] = src[s];
                px[d + 1] = src[s + 1];
                px[d + 2] = src[s + 2];
            }
        }
    }
    Rgba { width: w, height: h, px }
}

/// RGBA → JPEG bytes.
pub fn jpeg(img: &Rgba, quality: u8) -> Result<Vec<u8>> {
    let mut rgb = Vec::with_capacity(img.width * img.height * 3);
    for p in img.px.chunks_exact(4) {
        rgb.extend_from_slice(&p[..3]);
    }
    let pb = gdk_pixbuf::Pixbuf::from_bytes(&glib::Bytes::from_owned(rgb), gdk_pixbuf::Colorspace::Rgb, false, 8, img.width as i32, img.height as i32, (img.width * 3) as i32);
    Ok(pb.save_to_bufferv("jpeg", &[("quality", &quality.to_string())])?)
}

/// A texture to show an RGBA image.
pub fn texture(img: &Rgba) -> gtk::gdk::Texture {
    gtk::gdk::MemoryTexture::new(img.width as i32, img.height as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from(&img.px[..]), img.width * 4).into()
}

/// The pixel size of an image file without decoding it.
// ---------------------------------------------------------------- writing PDFs

/// A page ready to go into a PDF: a JPEG and its size in pixels.
pub struct JpegPage {
    pub jpeg: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

/// Writes a PDF of `count` pages, each produced in turn by `page` so only one image is in memory.
pub fn write_pdf(target: &Path, count: usize, dpi: u32, mut page: impl FnMut(usize) -> Result<JpegPage>) -> Result<()> {
    anyhow::ensure!(count > 0, "no pages");
    let mut out = std::io::BufWriter::new(std::fs::File::create(target)?);
    let mut pos: u64 = 0;
    let total = 3 + count * 3;
    let mut offsets = vec![0u64; total];
    let w = |out: &mut std::io::BufWriter<std::fs::File>, pos: &mut u64, b: &[u8]| -> Result<()> {
        out.write_all(b)?;
        *pos += b.len() as u64;
        Ok(())
    };
    w(&mut out, &mut pos, b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
    offsets[1] = pos;
    w(&mut out, &mut pos, b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")?;
    offsets[2] = pos;
    let kids: Vec<String> = (0..count).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    w(&mut out, &mut pos, format!("2 0 obj\n<< /Type /Pages /Kids [{}] /Count {count} >>\nendobj\n", kids.join(" ")).as_bytes())?;
    for i in 0..count {
        let p = page(i)?;
        let pw = format!("{:.2}", p.width as f64 * 72.0 / dpi as f64);
        let ph = format!("{:.2}", p.height as f64 * 72.0 / dpi as f64);
        let n = 3 + i * 3;
        offsets[n] = pos;
        w(&mut out, &mut pos, format!("{n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im0 {} 0 R >> >> /Contents {} 0 R >>\nendobj\n", n + 1, n + 2).as_bytes())?;
        offsets[n + 1] = pos;
        w(&mut out, &mut pos, format!("{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", n + 1, p.width, p.height, p.jpeg.len()).as_bytes())?;
        w(&mut out, &mut pos, &p.jpeg)?;
        w(&mut out, &mut pos, b"\nendstream\nendobj\n")?;
        let content = format!("q {pw} 0 0 {ph} 0 0 cm /Im0 Do Q");
        offsets[n + 2] = pos;
        w(&mut out, &mut pos, format!("{} 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n", n + 2, content.len()).as_bytes())?;
    }
    let xref = pos;
    let mut tail = format!("xref\n0 {total}\n0000000000 65535 f \n");
    for o in offsets.iter().skip(1) {
        tail.push_str(&format!("{o:010} 00000 n \n"));
    }
    tail.push_str(&format!("trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"));
    w(&mut out, &mut pos, tail.as_bytes())?;
    out.flush()?;
    Ok(())
}

/// An image file as a PDF page: scaled to fit `max_side`, compressed as JPEG.
pub fn page_from_image(path: &Path, max_side: usize, quality: u8) -> Result<JpegPage> {
    let img = decode(path, Some(max_side))?;
    Ok(JpegPage { jpeg: jpeg(&img, quality)?, width: img.width, height: img.height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_too_large_is_never_decoded() {
        let png = |w: u32, h: u32| [b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR".as_slice(), &w.to_be_bytes(), &h.to_be_bytes(), &[8, 0, 0, 0, 0]].concat();
        let p = std::env::temp_dir().join(format!("paperctrl-size-{}.png", std::process::id()));
        for (b, large) in [(png(60000, 60000), true), (png(9000, 7000), false), (b"hello".to_vec(), false), (vec![], false)] {
            std::fs::write(&p, &b).unwrap();
            assert_eq!(too_large(&p), large);
            assert!(decode(&p, Some(100)).is_err() && decode_bytes(&b).is_err());
        }
        std::fs::remove_file(&p).unwrap();
        assert!(!too_large(&p));
        // A real one, made smaller.
        let img = Rgba { width: 40, height: 20, px: vec![200; 40 * 20 * 4] };
        let j = jpeg(&img, 90).unwrap();
        assert_eq!(decode_bytes_max(&j, 10).map(|i| (i.width, i.height)).unwrap(), (10, 5));
    }
}
