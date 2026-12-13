// SPDX-License-Identifier: GPL-3.0-only
//! Port of `scan/engine/GrayImage.kt`: an 8-bit greyscale image with box downscaling and a 5x5 blur.

use super::{Gray, Rgba};

/// Luma of an RGB pixel, as `GrayImage.luma` (integer BT.601-ish weights).
#[inline]
pub fn luma(r: u8, g: u8, b: u8) -> i32 {
    (77 * r as i32 + 150 * g as i32 + 29 * b as i32) >> 8
}

impl Gray {
    /// A black image of the given size.
    pub fn new(width: usize, height: usize) -> Gray {
        assert!(width > 0 && height > 0);
        Gray { width, height, px: vec![0; width * height] }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> i32 {
        self.px[y * self.width + x]
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, v: i32) {
        self.px[y * self.width + x] = v;
    }

    /// Luma of every pixel of an RGBA image (as `GrayImage.fromArgb`).
    pub fn from_rgba(img: &Rgba) -> Gray {
        let px = img.px.chunks_exact(4).map(|p| luma(p[0], p[1], p[2])).collect();
        Gray { width: img.width, height: img.height, px }
    }

    /// A luma (Y) plane at full resolution; `stride` is the distance in bytes between rows.
    pub fn from_luma(width: usize, height: usize, data: &[u8], stride: usize) -> Gray {
        Gray::from_plane(width, height, stride, usize::MAX, data)
    }

    /// A luma plane averaged down so its longest side is at most `max_side` (as `GrayImage.fromPlane`).
    /// Use with `quad::WORK_SIDE` for camera preview frames: cheaper than `from_luma` + detect, same result.
    pub fn from_plane(width: usize, height: usize, row_stride: usize, max_side: usize, data: &[u8]) -> Gray {
        let k = width.max(height).div_ceil(max_side.max(1)).max(1);
        let w = (width / k).max(1);
        let h = (height / k).max(1);
        let n = (k * k) as i32;
        let mut out = vec![0i32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0i32;
                for dy in 0..k {
                    let row = (y * k + dy) * row_stride + x * k;
                    sum += data[row..row + k].iter().map(|&b| b as i32).sum::<i32>();
                }
                out[y * w + x] = sum / n;
            }
        }
        Gray { width: w, height: h, px: out }
    }

    /// Box-averaged copy whose longest side is at most `max_side` (a plain copy when it's already small).
    pub fn downscale(&self, max_side: usize) -> Gray {
        let k = self.width.max(self.height).div_ceil(max_side.max(1));
        if k <= 1 {
            return self.clone();
        }
        let w = (self.width / k).max(1);
        let h = (self.height / k).max(1);
        let n = (k * k) as i32;
        let mut out = vec![0i32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0i32;
                for dy in 0..k {
                    // Clamped only for degenerate slivers narrower than k (Kotlin would read out of bounds).
                    let sy = (y * k + dy).min(self.height - 1);
                    let row = sy * self.width;
                    for dx in 0..k {
                        sum += self.px[row + (x * k + dx).min(self.width - 1)];
                    }
                }
                out[y * w + x] = sum / n;
            }
        }
        Gray { width: w, height: h, px: out }
    }

    /// 5x5 Gaussian blur (binomial 1-4-6-4-1, applied across and down). Edges repeat the border pixel.
    pub fn blur5(&self) -> Gray {
        let (w, h) = (self.width, self.height);
        let mut tmp = vec![0i32; w * h];
        let mut out = vec![0i32; w * h];
        for y in 0..h {
            let src = &self.px[y * w..(y + 1) * w];
            let dst = &mut tmp[y * w..(y + 1) * w];
            let p = |i: isize| src[i.clamp(0, w as isize - 1) as usize];
            for x in 0..w {
                let x = x as isize;
                dst[x as usize] = p(x - 2) + 4 * p(x - 1) + 6 * p(x) + 4 * p(x + 1) + p(x + 2);
            }
        }
        for y in 0..h {
            let r = |d: isize| (y as isize + d).clamp(0, h as isize - 1) as usize * w;
            let (r0, r1, r2, r3, r4) = (r(-2), r(-1), r(0), r(1), r(2));
            for x in 0..w {
                out[y * w + x] =
                    (tmp[r0 + x] + 4 * tmp[r1 + x] + 6 * tmp[r2 + x] + 4 * tmp[r3 + x] + tmp[r4 + x] + 128) / 256;
            }
        }
        Gray { width: w, height: h, px: out }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_averages_blocks() {
        let img = Gray { width: 4, height: 2, px: vec![0, 100, 200, 200, 100, 0, 200, 200] };
        let s = img.downscale(2);
        assert_eq!(2, s.width);
        assert_eq!(1, s.height);
        assert_eq!(50, s.get(0, 0));
        assert_eq!(200, s.get(1, 0));
    }

    #[test]
    fn camera_plane_with_row_padding() {
        // 4x2 frame stored with 6 bytes per row (2 bytes of padding that must be skipped).
        let bytes = [10u8, 20, 30, 40, 255, 255, 50, 60, 70, 80, 255, 255];
        let g = Gray::from_plane(4, 2, 6, 10, &bytes);
        assert_eq!(vec![10, 20, 30, 40, 50, 60, 70, 80], g.px);
        assert_eq!(g.px, Gray::from_luma(4, 2, &bytes, 6).px);
    }

    #[test]
    fn plane_scaling_matches_downscale() {
        let (w, h) = (1000, 700);
        let bytes: Vec<u8> = (0..w * h).map(|i| ((i * 37) % 251) as u8).collect();
        let a = Gray::from_plane(w, h, w, 360, &bytes);
        let b = Gray::from_luma(w, h, &bytes, w).downscale(360);
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_eq!(a.px, b.px);
    }

    #[test]
    fn blur_keeps_flat_images_flat() {
        let g = Gray { width: 7, height: 5, px: vec![99; 35] };
        assert_eq!(g.blur5().px, vec![99; 35]);
    }
}
