// SPDX-License-Identifier: GPL-3.0-only
//! Port of the pixel parts of `scan/ImageOps.kt` (`render`, the bitmap rotation and the decode-time downscale):
//! what Android's Canvas/Matrix/Bitmap did there is done here by hand.

use super::geometry::{self, Homography, Pt};
use super::{Corner, FULL_PAGE, Rgba, ScanFilter, filters, par_rows};

/// Straightens the page inside `corners`, applies `filter` and `rotation` (degrees clockwise), and scales the
/// result so its longest side is at most `max_side` pixels.
pub fn render(src: &Rgba, corners: &[Corner; 4], filter: ScanFilter, rotation: i32, max_side: usize) -> Rgba {
    let sw = src.width as f64;
    let sh = src.height as f64;
    let p: [Pt; 4] = corners.map(|c| Pt::new(c.x as f64 * sw, c.y as f64 * sh));
    let (out_w, out_h) = geometry::output_size(&p, max_side);
    let (ow, oh) = (out_w as f64, out_h as f64);
    let target = [Pt::new(0.0, 0.0), Pt::new(ow, 0.0), Pt::new(ow, oh), Pt::new(0.0, oh)];
    let fwd = if *corners == FULL_PAGE { None } else { Homography::between(&p, &target) };
    // Destination -> source: the inverse of what Kotlin hands to Canvas.drawBitmap (Skia inverts it too).
    let inv = fwd
        .and_then(|h| h.inverse())
        .unwrap_or(Homography { m: [sw / ow, 0.0, 0.0, 0.0, sh / oh, 0.0, 0.0, 0.0, 1.0] });
    let out = warp(src, &inv, out_w, out_h);
    let out = match filter {
        ScanFilter::Original => out,
        ScanFilter::Enhanced => filters::enhanced(&out),
        ScanFilter::Grey => filters::grey(&out),
        ScanFilter::BlackWhite => filters::black_and_white(&out, 12),
    };
    if rotation.rem_euclid(360) != 0 { rotate_rgba(&out, rotation) } else { out }
}

/// Draws `src` through the destination-to-source transform `inv` onto a white `out_w` x `out_h` image, with
/// bilinear filtering (Paint.FILTER_BITMAP_FLAG). Pixels whose centre maps outside the source stay white.
pub fn warp(src: &Rgba, inv: &Homography, out_w: usize, out_h: usize) -> Rgba {
    let mut out = Rgba::new(out_w, out_h);
    let (sw, sh) = (src.width, src.height);
    let (swf, shf) = (sw as f32, sh as f32);
    let m = inv.m;
    let spx = &src.px;
    par_rows(&mut out.px, out_w * 4, |y, row| {
        let yf = y as f64 + 0.5;
        // Row constants in f64, the per-pixel part in f32 (error well under 1/1000 px on 12 MP).
        let (ax, bx) = (m[0] as f32, (m[1] * yf + m[2]) as f32);
        let (ay, by) = (m[3] as f32, (m[4] * yf + m[5]) as f32);
        let (aw, bw) = (m[6] as f32, (m[7] * yf + m[8]) as f32);
        for (x, o) in row.chunks_exact_mut(4).enumerate() {
            let xf = x as f32 + 0.5;
            let w = aw * xf + bw;
            if w <= 0.0 {
                continue;
            }
            let sx = (ax * xf + bx) / w;
            let sy = (ay * xf + by) / w;
            if !(sx >= 0.0 && sy >= 0.0 && sx <= swf && sy <= shf) {
                continue;
            }
            // Bilinear between the four nearest pixel centres, clamped at the border (Skia's clamp tiling).
            let fx = sx - 0.5;
            let fy = sy - 0.5;
            let (x0f, y0f) = (fx.floor(), fy.floor());
            let wx = ((fx - x0f) * 256.0 + 0.5) as u32;
            let wy = ((fy - y0f) * 256.0 + 0.5) as u32;
            let (x0, y0) = (x0f as isize, y0f as isize);
            let xa = x0.clamp(0, sw as isize - 1) as usize;
            let xb = (x0 + 1).clamp(0, sw as isize - 1) as usize;
            let ya = y0.clamp(0, sh as isize - 1) as usize;
            let yb = (y0 + 1).clamp(0, sh as isize - 1) as usize;
            let (r0, r1) = (ya * sw, yb * sw);
            let (p00, p01, p10, p11) = ((r0 + xa) * 4, (r0 + xb) * 4, (r1 + xa) * 4, (r1 + xb) * 4);
            for c in 0..3 {
                let top = spx[p00 + c] as u32 * (256 - wx) + spx[p01 + c] as u32 * wx;
                let bottom = spx[p10 + c] as u32 * (256 - wx) + spx[p11 + c] as u32 * wx;
                o[c] = ((top * (256 - wy) + bottom * wy + 32768) >> 16) as u8;
            }
        }
    });
    out
}

/// `src` turned clockwise by `degrees` (a multiple of 90; anything else leaves it as it is).
pub fn rotate_rgba(src: &Rgba, degrees: i32) -> Rgba {
    let (w, h) = (src.width, src.height);
    let turn = degrees.rem_euclid(360);
    let (ow, oh) = if turn == 90 || turn == 270 { (h, w) } else { (w, h) };
    let mut out = Rgba { width: ow, height: oh, px: vec![0; ow * oh * 4] };
    let s = &src.px;
    match turn {
        90 => par_rows(&mut out.px, ow * 4, |y, row| {
            // out(x, y) = src(y, h - 1 - x)
            for (x, o) in row.chunks_exact_mut(4).enumerate() {
                let i = ((h - 1 - x) * w + y) * 4;
                o.copy_from_slice(&s[i..i + 4]);
            }
        }),
        270 => par_rows(&mut out.px, ow * 4, |y, row| {
            // out(x, y) = src(w - 1 - y, x)
            for (x, o) in row.chunks_exact_mut(4).enumerate() {
                let i = (x * w + (w - 1 - y)) * 4;
                o.copy_from_slice(&s[i..i + 4]);
            }
        }),
        180 => par_rows(&mut out.px, ow * 4, |y, row| {
            let srow = &s[(h - 1 - y) * w * 4..(h - y) * w * 4];
            for (o, p) in row.chunks_exact_mut(4).zip(srow.chunks_exact(4).rev()) {
                o.copy_from_slice(p);
            }
        }),
        _ => out.px.copy_from_slice(s),
    }
    out
}

/// `src` scaled down (keeping its aspect) so its longest side is at most `max_side`, averaging the source
/// pixels each output pixel covers. A copy when it's already small enough. The target size is computed like
/// ImageOps.decode / ImageDecoder.setTargetSize.
pub fn scale_rgba(src: &Rgba, max_side: usize) -> Rgba {
    let (w, h) = (src.width, src.height);
    let s = max_side as f32 / w.max(h) as f32;
    if s >= 1.0 {
        return src.clone();
    }
    let tw = ((w as f32 * s).round() as usize).max(1);
    let th = ((h as f32 * s).round() as usize).max(1);
    let xs = AreaWeights::new(w, tw);
    let ys = AreaWeights::new(h, th);
    let mut out = Rgba { width: tw, height: th, px: vec![0; tw * th * 4] };
    par_rows(&mut out.px, tw * 4, |oy, row| {
        // Vertical pass into one row of floats, then horizontal pass out of it.
        let mut acc = vec![0f32; w * 4];
        for (sy, wt) in ys.taps(oy) {
            for (a, &v) in acc.iter_mut().zip(&src.px[sy * w * 4..(sy + 1) * w * 4]) {
                *a += v as f32 * wt;
            }
        }
        for (ox, o) in row.chunks_exact_mut(4).enumerate() {
            let mut sum = [0f32; 4];
            for (sx, wt) in xs.taps(ox) {
                for c in 0..4 {
                    sum[c] += acc[sx * 4 + c] * wt;
                }
            }
            for c in 0..4 {
                o[c] = (sum[c] + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}

/// For each output index along one axis, the source indices it covers and their share (summing to 1).
struct AreaWeights {
    start: Vec<usize>,
    offsets: Vec<usize>,
    weights: Vec<f32>,
}

impl AreaWeights {
    fn new(src: usize, dst: usize) -> Self {
        let scale = src as f64 / dst as f64;
        let mut start = Vec::with_capacity(dst);
        let mut offsets = Vec::with_capacity(dst + 1);
        let mut weights = Vec::new();
        offsets.push(0);
        for i in 0..dst {
            let (a, b) = (i as f64 * scale, ((i + 1) as f64 * scale).min(src as f64));
            let first = a.floor() as usize;
            let last = ((b.ceil() as usize).max(first + 1)).min(src);
            start.push(first);
            for j in first..last {
                let cover = (b.min((j + 1) as f64) - a.max(j as f64)).max(0.0);
                weights.push((cover / (b - a)) as f32);
            }
            offsets.push(weights.len());
        }
        AreaWeights { start, offsets, weights }
    }

    fn taps(&self, i: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let ws = &self.weights[self.offsets[i]..self.offsets[i + 1]];
        ws.iter().enumerate().map(move |(k, &w)| (self.start[i] + k, w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::quad::tests::inside;
    use super::super::{Gray, detect, detect_rgba, rotate_corners};

    /// A tilted white page with grey "text" on a dark, textured table.
    fn synthetic(w: usize, h: usize, page: &[Pt; 4]) -> Rgba {
        let mut img = Rgba::new(w, h);
        let c = Pt::new(page.iter().map(|p| p.x).sum::<f64>() / 4.0, page.iter().map(|p| p.y).sum::<f64>() / 4.0);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                let rgb = if inside(page, fx, fy) {
                    let text = (y / 8) % 3 == 0 && (x / 11) % 4 != 0 && (fx - c.x).abs() < 120.0 && (fy - c.y).abs() < 100.0;
                    if text { [50, 50, 60] } else { [235, 232, 220] }
                } else {
                    let t = ((x * 7 + y * 3) % 40) as u8 / 2;
                    [45 + t, 35 + t, 30 + t]
                };
                let i = (y * w + x) * 4;
                img.px[i..i + 3].copy_from_slice(&rgb);
            }
        }
        img
    }

    #[test]
    fn renders_a_detected_tilted_page() {
        let (w, h) = (900, 700);
        let page = [Pt::new(200.0, 120.0), Pt::new(700.0, 170.0), Pt::new(650.0, 600.0), Pt::new(150.0, 560.0)];
        let img = synthetic(w, h, &page);
        let corners = detect(&Gray::from_rgba(&img)).expect("page found");
        for (c, p) in corners.iter().zip(&page) {
            let d = (c.x as f64 - p.x / w as f64).hypot(c.y as f64 - p.y / h as f64);
            assert!(d < 0.02, "corner {c:?} vs {p:?} off by {d}");
        }
        let via_rgba = detect_rgba(&img).expect("page found from RGBA");
        for (a, b) in via_rgba.iter().zip(&corners) {
            assert!((a.x - b.x).abs() < 0.02 && (a.y - b.y).abs() < 0.02);
        }

        let px = corners.map(|c| Pt::new(c.x as f64 * w as f64, c.y as f64 * h as f64));
        let (ew, eh) = geometry::output_size(&px, 400);
        assert_eq!(ew, 400); // the top/bottom edges (~500 px) are the longest sides
        assert!((eh as i64 - 351).abs() <= 6, "height {eh}");

        let out = render(&img, &corners, ScanFilter::Original, 0, 400);
        assert_eq!((out.width, out.height), (ew, eh));
        assert_eq!(out.px.len(), ew * eh * 4);
        // Inside the straightened page it's paper everywhere outside the text block: check a frame 5% in.
        let px_at = |x: usize, y: usize| out.px[(y * out.width + x) * 4] as i32;
        for (fx, fy) in [(0.05, 0.05), (0.95, 0.05), (0.95, 0.95), (0.05, 0.95), (0.5, 0.05), (0.05, 0.5)] {
            let (x, y) = ((fx * ew as f64) as usize, (fy * eh as f64) as usize);
            assert!(px_at(x, y) > 200, "paper at {x},{y} is {}", px_at(x, y));
        }
        assert!(out.px.chunks_exact(4).all(|p| p[3] == 255));

        let turned = render(&img, &corners, ScanFilter::Original, 90, 400);
        assert_eq!((turned.width, turned.height), (eh, ew));
        assert_eq!(turned.px, rotate_rgba(&out, 90).px);
        for f in ScanFilter::ALL {
            let r = render(&img, &corners, f, -90, 300);
            assert_eq!(r.width.max(r.height), 300);
            assert!(r.width < r.height);
        }
        let bw = render(&img, &corners, ScanFilter::BlackWhite, 0, 400);
        assert!(bw.px.chunks_exact(4).all(|p| (p[0] == 0 || p[0] == 255) && p[0] == p[1] && p[1] == p[2]));
    }

    #[test]
    fn full_page_render_is_a_plain_scale() {
        let mut img = Rgba::new(40, 20);
        for (i, p) in img.px.chunks_exact_mut(4).enumerate() {
            p[0] = (i % 40 * 6) as u8;
        }
        let out = render(&img, &FULL_PAGE, ScanFilter::Original, 0, 1000);
        assert_eq!((out.width, out.height), (40, 20));
        assert_eq!(out.px, img.px); // identity mapping samples exactly the pixel centres
    }

    #[test]
    fn rotations() {
        let img = Rgba { width: 3, height: 2, px: (0..6).flat_map(|i| [i as u8, 0, 0, 255]).collect() };
        let red = |r: &Rgba| r.px.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>();
        // 0 1 2      90:  3 0     180: 5 4 3    270: 2 5
        // 3 4 5           4 1          2 1 0         1 4
        //                 5 2                        0 3
        assert_eq!(red(&rotate_rgba(&img, 90)), vec![3, 0, 4, 1, 5, 2]);
        assert_eq!(red(&rotate_rgba(&img, 180)), vec![5, 4, 3, 2, 1, 0]);
        assert_eq!(red(&rotate_rgba(&img, 270)), vec![2, 5, 1, 4, 0, 3]);
        assert_eq!(red(&rotate_rgba(&img, -90)), red(&rotate_rgba(&img, 270)));
        assert_eq!((rotate_rgba(&img, 90).width, rotate_rgba(&img, 90).height), (2, 3));
        // Corners rotate the same way as the pixels.
        let c = rotate_corners(&[Corner { x: 0.2, y: 0.7 }; 4], 90)[0];
        assert!((c.x - 0.3).abs() < 1e-6 && (c.y - 0.2).abs() < 1e-6);
    }

    #[test]
    fn scaling_averages_and_keeps_aspect() {
        let mut img = Rgba::new(400, 100);
        for (i, p) in img.px.chunks_exact_mut(4).enumerate() {
            let v = if (i % 400 + i / 400) % 2 == 0 { 0 } else { 200 };
            p[..3].fill(v);
        }
        let s = scale_rgba(&img, 100);
        assert_eq!((s.width, s.height), (100, 25));
        assert!(s.px.chunks_exact(4).all(|p| p[0] == 100 && p[3] == 255));
        let odd = scale_rgba(&img, 130);
        assert!(odd.width == 130 && (32..=33).contains(&odd.height));
        assert!(odd.px.chunks_exact(4).all(|p| (80..=120).contains(&p[0])));
        assert_eq!(scale_rgba(&img, 400).px, img.px);
    }
}
