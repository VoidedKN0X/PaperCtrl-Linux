// SPDX-License-Identifier: GPL-3.0-only
//! Port of `scan/engine/Filters.kt`: the page filters (grey, black and white, enhanced colour) on RGBA pixels.
//! Every function returns a new image and leaves its input alone.

use super::gray::luma;
use super::{Rgba, par_rows};

/// Grey: luma, with the darkest and lightest half percent stretched to black and white.
pub fn grey(src: &Rgba) -> Rgba {
    let l: Vec<u8> = src.px.chunks_exact(4).map(|p| luma(p[0], p[1], p[2]) as u8).collect();
    let mut hist = [0u64; 256];
    for &v in &l {
        hist[v as usize] += 1;
    }
    let (lo, hi) = percentiles_hist(&hist, l.len(), 0.005, 0.995);
    let lut: [u8; 256] = std::array::from_fn(|v| stretch(v as i32, lo, hi) as u8);
    let mut px = vec![255u8; l.len() * 4];
    for (o, &v) in px.chunks_exact_mut(4).zip(&l) {
        let g = lut[v as usize];
        o[0] = g;
        o[1] = g;
        o[2] = g;
    }
    Rgba { width: src.width, height: src.height, px }
}

/// Black and white: each pixel against the mean of the block around it (adaptive threshold), so shadows and
/// uneven light don't turn into black areas. `offset` (12 in the app) keeps faint paper texture white.
pub fn black_and_white(src: &Rgba, offset: i32) -> Rgba {
    let (w, h) = (src.width, src.height);
    let luma_px: Vec<i32> = src.px.chunks_exact(4).map(|p| luma(p[0], p[1], p[2])).collect();
    let g = if w >= 8 && h >= 8 { blur3(&luma_px, w, h) } else { luma_px };
    let mut block = (w.max(h) / 60) as i64;
    if block % 2 == 0 {
        block += 1;
    }
    let r = block.clamp(15, 61) as usize / 2;
    // Kotlin uses a summed-area table; this computes the very same block sums with a running column sum
    // (memory O(width) instead of a 8-byte-per-pixel table on 12 MP pages).
    let mut col = vec![0i64; w];
    for y in 0..=r.min(h - 1) {
        for (c, &v) in col.iter_mut().zip(&g[y * w..(y + 1) * w]) {
            *c += v as i64;
        }
    }
    let mut prefix = vec![0i64; w + 1];
    let mut px = vec![255u8; w * h * 4];
    for y in 0..h {
        if y > 0 {
            if y + r < h {
                for (c, &v) in col.iter_mut().zip(&g[(y + r) * w..(y + r + 1) * w]) {
                    *c += v as i64;
                }
            }
            if y > r {
                let old = y - r - 1;
                for (c, &v) in col.iter_mut().zip(&g[old * w..(old + 1) * w]) {
                    *c -= v as i64;
                }
            }
        }
        let rows = ((y + r).min(h - 1) - y.saturating_sub(r) + 1) as i64;
        for x in 0..w {
            prefix[x + 1] = prefix[x] + col[x];
        }
        let grow = &g[y * w..(y + 1) * w];
        let orow = &mut px[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r).min(w - 1);
            let sum = prefix[x1 + 1] - prefix[x0];
            let mean = sum / ((x1 - x0 + 1) as i64 * rows);
            let v = if grow[x] as i64 > mean - offset as i64 { 255 } else { 0 };
            let o = &mut orow[x * 4..x * 4 + 3];
            o.fill(v);
        }
    }
    Rgba { width: w, height: h, px }
}

/// Enhanced colour: removes shadows and the paper's tint by dividing each channel by its estimated background
/// (the brightest values nearby, smoothed), then stretches the contrast.
pub fn enhanced(src: &Rgba) -> Rgba {
    const CELL: usize = 16;
    let (w, h) = (src.width, src.height);
    let gw = w.div_ceil(CELL);
    let gh = h.div_ceil(CELL);
    let mut out = vec![255u8; w * h * 4];
    // Column lookups for the bilinear step between cell centres (same float maths as Kotlin, done once).
    let cols: Vec<(usize, usize, f32)> = (0..w)
        .map(|x| {
            let fx = ((x as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
            let x0 = fx as usize;
            (x0, (x0 + 1).min(gw - 1), fx - x0 as f32)
        })
        .collect();
    // One channel at a time, in one reused buffer, to keep memory low on full-size pages.
    let mut dst = vec![0u8; w * h];
    for ch in 0..3 {
        // Background per cell: the brightest pixel in it, grown and smoothed over the neighbouring cells.
        let mut grid = vec![0i32; gw * gh];
        for y in 0..h {
            let row = &src.px[y * w * 4..(y + 1) * w * 4];
            let grow = &mut grid[(y / CELL) * gw..(y / CELL + 1) * gw];
            for (x, p) in row.chunks_exact(4).enumerate() {
                let v = p[ch] as i32;
                let gi = x / CELL;
                if v > grow[gi] {
                    grow[gi] = v;
                }
            }
        }
        let neighbours = |i: usize, f: &mut dyn FnMut(usize)| {
            let (gx, gy) = ((i % gw) as isize, (i / gw) as isize);
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (gx + dx, gy + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < gw && (ny as usize) < gh {
                        f(ny as usize * gw + nx as usize);
                    }
                }
            }
        };
        let grown: Vec<i32> = (0..grid.len())
            .map(|i| {
                let mut m = 0;
                neighbours(i, &mut |j| m = m.max(grid[j]));
                m
            })
            .collect();
        let smooth: Vec<f32> = (0..grid.len())
            .map(|i| {
                let (mut s, mut n) = (0i32, 0i32);
                neighbours(i, &mut |j| {
                    s += grown[j];
                    n += 1;
                });
                s as f32 / n as f32
            })
            .collect();
        let (smooth, cols) = (&smooth, &cols);
        par_rows(&mut dst, w, |y, drow| {
            let fy = ((y as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
            let y0 = fy as usize;
            let y1 = (y0 + 1).min(gh - 1);
            let ty = fy - y0 as f32;
            let s0 = &smooth[y0 * gw..(y0 + 1) * gw];
            let s1 = &smooth[y1 * gw..(y1 + 1) * gw];
            let srow = &src.px[y * w * 4..(y + 1) * w * 4];
            for (x, d) in drow.iter_mut().enumerate() {
                let (x0, x1, tx) = cols[x];
                let top = s0[x0] * (1.0 - tx) + s0[x1] * tx;
                let bottom = s1[x0] * (1.0 - tx) + s1[x1] * tx;
                let bg = (top * (1.0 - ty) + bottom * ty).max(16.0);
                let v = srow[x * 4 + ch] as f32;
                *d = 255.0f32.min(v * 255.0 / bg) as u8;
            }
        });
        let mut hist = [0u64; 256];
        for &v in &dst {
            hist[v as usize] += 1;
        }
        let (lo, hi) = percentiles_hist(&hist, dst.len(), 0.005, 1.0);
        let lut: [u8; 256] = std::array::from_fn(|v| stretch(v as i32, lo, hi) as u8);
        for (o, &v) in out.chunks_exact_mut(4).zip(&dst) {
            o[ch] = lut[v as usize];
        }
    }
    Rgba { width: w, height: h, px: out }
}

/// 3x3 weighted blur (1-2-1 / 2-4-2 / 1-2-1), normalised by the weights that fall inside the image.
fn blur3(g: &[i32], w: usize, h: usize) -> Vec<i32> {
    let mut out = vec![0i32; g.len()];
    for y in 0..h {
        let inner_y = y > 0 && y + 1 < h;
        for x in 0..w {
            if inner_y && x > 0 && x + 1 < w {
                let (a, b, c) = ((y - 1) * w + x, y * w + x, (y + 1) * w + x);
                let s = g[a - 1] + 2 * g[a] + g[a + 1] + 2 * g[b - 1] + 4 * g[b] + 2 * g[b + 1] + g[c - 1] + 2 * g[c] + g[c + 1];
                out[b] = s / 16;
                continue;
            }
            let (mut s, mut n) = (0i32, 0i32);
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (x as isize + dx, y as isize + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        let wgt = if dx == 0 && dy == 0 { 4 } else if dx == 0 || dy == 0 { 2 } else { 1 };
                        s += g[ny as usize * w + nx as usize] * wgt;
                        n += wgt;
                    }
                }
            }
            out[y * w + x] = s / n;
        }
    }
    out
}

/// The values at the `low` and `high` quantiles of `v` (clamped to 0..255).
pub fn percentiles(v: &[i32], low: f64, high: f64) -> (i32, i32) {
    let mut hist = [0u64; 256];
    for &x in v {
        hist[x.clamp(0, 255) as usize] += 1;
    }
    percentiles_hist(&hist, v.len(), low, high)
}

fn percentiles_hist(hist: &[u64; 256], size: usize, low: f64, high: f64) -> (i32, i32) {
    let at = |q: f64| -> i32 {
        let target = ((size as f64 * q) as i64).min(size as i64 - 1);
        let mut acc = 0i64;
        for (i, &c) in hist.iter().enumerate() {
            acc += c as i64;
            if acc > target {
                return i as i32;
            }
        }
        255
    };
    (at(low), at(high))
}

fn stretch(v: i32, lo: i32, hi: i32) -> i32 {
    if hi - lo < 8 { v } else { ((v - lo) * 255 / (hi - lo)).clamp(0, 255) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argb_to_rgba(w: usize, h: usize, argb: &[u32]) -> Rgba {
        let px = argb.iter().flat_map(|&c| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]).collect();
        Rgba { width: w, height: h, px }
    }
    fn r(img: &Rgba, i: usize) -> i32 {
        img.px[i * 4] as i32
    }

    /// A page with dark text strokes and a shadow from left (dim) to right (bright).
    fn shaded_page(w: usize, h: usize) -> Rgba {
        let argb: Vec<u32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let light = 120 + 120 * x / w;
                let text = (y / 10) % 3 == 0 && (x / 7) % 3 != 0;
                let v = if text { light / 4 } else { light };
                let (g, b) = ((v as f64 * 0.95) as u32, (v as f64 * 0.85) as u32);
                0xFF00_0000 | (v as u32) << 16 | g << 8 | b
            })
            .collect();
        argb_to_rgba(w, h, &argb)
    }

    #[test]
    fn grey_is_neutral_and_stretched() {
        let argb: Vec<u32> = (0..100u32).map(|i| 0xFF00_0000 | (i + 50) << 16 | 30 << 8 | (200 - i)).collect();
        let out = grey(&argb_to_rgba(100, 1, &argb));
        let mut lo = 255;
        let mut hi = 0;
        for p in out.px.chunks_exact(4) {
            assert!(p[0] == p[1] && p[1] == p[2] && p[3] == 255);
            lo = lo.min(p[0]);
            hi = hi.max(p[0]);
        }
        assert!(lo <= 5);
        assert!(hi >= 250);
    }

    #[test]
    fn black_and_white_keeps_text_and_ignores_the_shadow() {
        let (w, h) = (300, 200);
        let out = black_and_white(&shaded_page(w, h), 12);
        for i in 0..w * h {
            assert!(r(&out, i) == 0 || r(&out, i) == 255);
        }
        for x in [20, 280] {
            assert_eq!(255, r(&out, 15 * w + x));
            let text_x = (x / 21) * 21 + 10;
            assert_eq!(0, r(&out, 2 * w + text_x));
        }
    }

    /// The running-column-sum threshold gives exactly what the Kotlin summed-area table gives.
    #[test]
    fn black_and_white_matches_summed_area_table() {
        for (w, h) in [(300usize, 200usize), (9, 40), (5, 5), (1300, 70)] {
            let src = shaded_page(w, h);
            let out = black_and_white(&src, 12);
            let l: Vec<i32> = src.px.chunks_exact(4).map(|p| luma(p[0], p[1], p[2])).collect();
            let g = if w >= 8 && h >= 8 { blur3(&l, w, h) } else { l };
            let mut block = w.max(h) / 60;
            if block % 2 == 0 {
                block += 1;
            }
            let r = block.clamp(15, 61) / 2;
            let mut sat = vec![0i64; (w + 1) * (h + 1)];
            for y in 0..h {
                let mut row = 0i64;
                for x in 0..w {
                    row += g[y * w + x] as i64;
                    sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
                }
            }
            for y in 0..h {
                for x in 0..w {
                    let (x0, x1) = (x.saturating_sub(r), (x + r).min(w - 1));
                    let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
                    let sum = sat[(y1 + 1) * (w + 1) + x1 + 1] - sat[y0 * (w + 1) + x1 + 1] - sat[(y1 + 1) * (w + 1) + x0]
                        + sat[y0 * (w + 1) + x0];
                    let mean = sum / ((x1 - x0 + 1) * (y1 - y0 + 1)) as i64;
                    let v = if g[y * w + x] as i64 > mean - 12 { 255 } else { 0 };
                    assert_eq!(v, out.px[(y * w + x) * 4] as i32, "{w}x{h} at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn enhanced_evens_out_the_shadow() {
        let (w, h) = (320, 240);
        let out = enhanced(&shaded_page(w, h));
        let dim = 15 * w + 10;
        let bright = 15 * w + 310;
        let (rd, rb) = (r(&out, dim), r(&out, bright));
        assert!((rd - rb).abs() < 30, "dim {rd} vs bright {rb}");
        assert!(rd > 200);
        assert!((rb - out.px[bright * 4 + 2] as i32).abs() < 30);
        assert!(r(&out, 2 * w + 10) < 120);
    }

    #[test]
    fn percentiles_of_a_flat_image_stay_flat() {
        assert_eq!((128, 128), percentiles(&[128; 50], 0.01, 0.99));
        let out = grey(&argb_to_rgba(50, 1, &[0xFF80_8080; 50]));
        for p in out.px.chunks_exact(4) {
            assert_eq!(128, p[0]);
        }
    }
}
