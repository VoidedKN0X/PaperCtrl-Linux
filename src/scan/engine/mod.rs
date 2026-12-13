// SPDX-License-Identifier: GPL-3.0-only
//! Port of `scan/engine/*` and the image maths of `scan/ImageOps.kt`: page detection, perspective
//! correction, filters and rotation, in plain Rust with no dependencies.
#![allow(dead_code, unused_imports)]

pub mod filters;
pub mod geometry;
pub mod gray;
pub mod quad;
pub mod render;

pub use geometry::{Homography, Pt};
pub use quad::WORK_SIDE;
pub use render::{render, rotate_rgba, scale_rgba};

/// How a scanned page looks in the PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanFilter {
    Original,
    Enhanced,
    Grey,
    BlackWhite,
}

impl ScanFilter {
    pub const ALL: [ScanFilter; 4] = [ScanFilter::Original, ScanFilter::Enhanced, ScanFilter::Grey, ScanFilter::BlackWhite];

    /// The Kotlin enum constant's name (as stored by the Android app): ORIGINAL, ENHANCED, GREY, BW.
    pub fn name(self) -> &'static str {
        match self {
            ScanFilter::Original => "ORIGINAL",
            ScanFilter::Enhanced => "ENHANCED",
            ScanFilter::Grey => "GREY",
            ScanFilter::BlackWhite => "BW",
        }
    }

    /// The filter for a Kotlin enum name; "BLACK_WHITE" is accepted as an alias of "BW".
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "ORIGINAL" => Some(ScanFilter::Original),
            "ENHANCED" => Some(ScanFilter::Enhanced),
            "GREY" => Some(ScanFilter::Grey),
            "BW" | "BLACK_WHITE" => Some(ScanFilter::BlackWhite),
            _ => None,
        }
    }
}

/// A corner of the page, as a fraction (0..1) of the image's width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub x: f32,
    pub y: f32,
}

/// The whole image: tl, tr, br, bl (ImageOps.FULL_PAGE). Rendering with exactly these corners just scales.
pub const FULL_PAGE: [Corner; 4] =
    [Corner { x: 0.0, y: 0.0 }, Corner { x: 1.0, y: 0.0 }, Corner { x: 1.0, y: 1.0 }, Corner { x: 0.0, y: 1.0 }];

/// An 8-bit greyscale image, one value 0..255 per pixel, row by row (GrayImage).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub px: Vec<i32>,
}

/// 8-bit RGBA, tightly packed rows, alpha 255.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub px: Vec<u8>,
}

impl Rgba {
    /// An opaque white image.
    pub fn new(width: usize, height: usize) -> Rgba {
        Rgba { width, height, px: vec![255; width * height * 4] }
    }
}

/// Finds the largest four-sided shape (a sheet of paper) in a greyscale image, as corners in top-left,
/// top-right, bottom-right, bottom-left order. None when nothing page-like is found.
pub fn detect(gray: &Gray) -> Option<[Corner; 4]> {
    quad::detect(gray).map(|q| q.map(|p| Corner { x: p.x as f32, y: p.y as f32 }))
}

/// The same for a full colour image (ImageOps.detect(Bitmap)): scaled to WORK_SIDE first, then luma.
pub fn detect_rgba(img: &Rgba) -> Option<[Corner; 4]> {
    detect(&Gray::from_rgba(&scale_rgba(img, WORK_SIDE)))
}

/// The same for a camera frame's luma plane (`stride` bytes per row), averaged down on the way in.
pub fn detect_luma(width: usize, height: usize, data: &[u8], stride: usize) -> Option<[Corner; 4]> {
    detect(&Gray::from_plane(width, height, stride, WORK_SIDE, data))
}

/// Converts normalised corners from a sensor-oriented frame to an upright one.
pub fn rotate_corners(corners: &[Corner; 4], rotation_degrees: i32) -> [Corner; 4] {
    corners.map(|c| {
        let p = geometry::rotate_fraction(Pt::new(c.x as f64, c.y as f64), rotation_degrees);
        Corner { x: p.x as f32, y: p.y as f32 }
    })
}

/// Runs `f(row_index, row)` over the rows of `data` (rows of `row_len` items), split over a few threads when
/// the image is big enough to be worth it.
pub(crate) fn par_rows<T: Send>(data: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if row_len == 0 || data.is_empty() {
        return;
    }
    let rows = data.len() / row_len;
    let threads = if data.len() < 1 << 18 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(rows)
    };
    if threads <= 1 {
        for (y, row) in data.chunks_mut(row_len).enumerate() {
            f(y, row);
        }
        return;
    }
    let per = rows.div_ceil(threads);
    let f = &f;
    std::thread::scope(|s| {
        for (i, chunk) in data.chunks_mut(per * row_len).enumerate() {
            s.spawn(move || {
                for (j, row) in chunk.chunks_mut(row_len).enumerate() {
                    f(i * per + j, row);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_names_round_trip() {
        for f in ScanFilter::ALL {
            assert_eq!(ScanFilter::from_name(f.name()), Some(f));
        }
        assert_eq!(ScanFilter::from_name("BLACK_WHITE"), Some(ScanFilter::BlackWhite));
        assert_eq!(ScanFilter::from_name("nope"), None);
    }

    #[test]
    fn par_rows_visits_every_row_once() {
        let mut v = vec![0u32; 1000 * 600];
        par_rows(&mut v, 1000, |y, row| row.iter_mut().for_each(|p| *p += y as u32 + 1));
        for (y, row) in v.chunks(1000).enumerate() {
            assert!(row.iter().all(|&p| p == y as u32 + 1));
        }
    }
}
