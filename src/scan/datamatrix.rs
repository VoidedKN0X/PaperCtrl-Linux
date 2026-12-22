// SPDX-License-Identifier: GPL-3.0-only
//! Data Matrix codes on ASN labels, which zbar can't read: with rxing (the Rust port of ZXing, the
//! library the Android app uses), on a thread of its own while the label scanner is open.

use std::sync::Arc;

use crate::scan::engine::Rgba;

/// How long it rests between two pictures: a label is held still for a moment anyway.
const REST: std::time::Duration = std::time::Duration::from_millis(250);

/// The middle of the picture, where the label is held, as brightness: at most 960 × 720.
fn middle(img: &Rgba) -> (Vec<u8>, usize, usize) {
    let (w, h) = (img.width.min(960), img.height.min(720));
    let (x0, y0) = ((img.width - w) / 2, (img.height - h) / 2);
    let mut out = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        let row = &img.px[(y * img.width + x0) * 4..(y * img.width + x0 + w) * 4];
        out.extend(row.chunks_exact(4).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8));
    }
    (out, w, h)
}

/// The text of a Data Matrix code in the middle of the picture.
pub fn read(img: &Rgba) -> Option<String> {
    let (luma, w, h) = middle(img);
    if w < 16 || h < 16 {
        return None;
    }
    let formats = [rxing::BarcodeFormat::DATA_MATRIX].into_iter().collect();
    let mut hints = rxing::DecodeHints { PossibleFormats: Some(formats), TryHarder: Some(true), ..Default::default() };
    let r = rxing::helpers::detect_in_luma_with_hints(luma, w as u32, h as u32, Some(rxing::BarcodeFormat::DATA_MATRIX), &mut hints).ok()?;
    Some(r.getText().to_string()).filter(|t| !t.is_empty())
}

/// Looks at the pictures given to the returned sender (one waits at most, others are skipped) until
/// it is dropped.
pub fn watch(on: impl Fn(String) + Send + 'static) -> std::sync::mpsc::SyncSender<Arc<Rgba>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Arc<Rgba>>(1);
    std::thread::spawn(move || {
        while let Ok(img) = rx.recv() {
            // A picture libraries can't make sense of must not end the scanner.
            if let Ok(Some(text)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&img))) {
                on(text);
            }
            std::thread::sleep(REST);
        }
    });
    tx
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rxing::Writer;

    /// A photo-like picture: a grey table, a white label with the code, turned a little.
    pub fn label(text: &str, module: usize, degrees: f64) -> Rgba {
        let m = rxing::datamatrix::DataMatrixWriter {}.encode(text, &rxing::BarcodeFormat::DATA_MATRIX, 0, 0).unwrap();
        let (n, k) = (m.getWidth() as f64 * module as f64, m.getHeight() as f64 * module as f64);
        let (w, h) = (1280usize, 960usize);
        let (s, c) = degrees.to_radians().sin_cos();
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f64 - 640.0, y as f64 - 480.0);
                let (u, v) = (dx * c + dy * s + n / 2.0, -dx * s + dy * c + k / 2.0);
                let quiet = 4.0 * module as f64;
                let g = if u < -quiet || v < -quiet || u >= n + quiet || v >= k + quiet {
                    120 + ((x * 7 + y * 13) % 11) as u8
                } else if u >= 0.0 && v >= 0.0 && u < n && v < k && m.get(u as u32 / module as u32, v as u32 / module as u32) {
                    35
                } else {
                    225
                };
                px.extend([g, g, g, 255]);
            }
        }
        Rgba { width: w, height: h, px }
    }

    #[test]
    fn reads_labels() {
        for (module, degrees) in [(5, 0.0), (8, 0.0), (8, 12.0), (10, -20.0), (6, 90.0)] {
            assert_eq!(read(&label("ASN00042", module, degrees)).as_deref(), Some("ASN00042"), "module {module}, {degrees} degrees");
        }
        assert_eq!(read(&Rgba { width: 640, height: 480, px: vec![128; 640 * 480 * 4] }), None);
        assert_eq!(read(&Rgba { width: 8, height: 8, px: vec![0; 256] }), None);
    }

    /// Writes the picture the check on a phone uses (PAPERCTRL_CAM_FILE): DM_OUT=file cargo test -- --ignored label_picture
    #[test]
    #[ignore]
    fn label_picture() {
        let img = label("ASN00042", 9, 8.0);
        std::fs::write(std::env::var("DM_OUT").unwrap(), crate::pdf::jpeg(&img, 92).unwrap()).unwrap();
    }
}
