// SPDX-License-Identifier: GPL-3.0-only
//! Port of `scan/engine/QuadDetector.kt`: finds a sheet of paper in a photo, in plain Rust (no OpenCV).
//!
//! 1. scale down to at most [`WORK_SIDE`] pixels and blur;
//! 2. Canny-like edges: Sobel gradients, thinning to the strongest pixel across each edge, and two thresholds
//!    that follow weak edges only where they touch strong ones;
//! 3. candidates: every connected edge outline, and the largest bright area (paper is usually lighter than
//!    what it lies on, found with Otsu's threshold);
//! 4. each candidate's convex hull gives its largest four-cornered shape, which must be big enough, roughly
//!    rectangular in perspective, fill the hull, and lie on real edges for most of its outline.
//!
//! The best-scoring quad is returned as corners (fractions 0..1 of the image) in tl, tr, br, bl order.

use super::Gray;
use super::geometry::{self, Pt};

pub const WORK_SIDE: usize = 360;

/// A page fills at least this much of the frame.
const MIN_AREA: f64 = 0.15;
/// Corners closer to straight than this, or sharper, aren't a page (degrees).
const MIN_ANGLE: f64 = 35.0;
const MAX_ANGLE: f64 = 145.0;

pub fn detect(image: &Gray) -> Option<[Pt; 4]> {
    let small = image.downscale(WORK_SIDE).blur5();
    let (w, h) = (small.width, small.height);
    if w < 16 || h < 16 {
        return None;
    }
    let edges = canny_like(&small);
    let near = dilate(&edges, w, h);

    let mut candidates = components(&near, w, h, (w + h) / 2, true);
    if let Some(b) = bright_region(&small) {
        candidates.push(b);
    }

    let mut best: Option<[Pt; 4]> = None;
    let mut best_score = 0.0;
    let frame = w as f64 * h as f64;
    for outline in &candidates {
        let hull = geometry::simplify(&geometry::convex_hull(outline), 1.0);
        let Some(quad) = geometry::largest_quad(&hull).map(|q| geometry::order(&q)) else { continue };
        let area = geometry::area(&quad);
        if area < frame * MIN_AREA {
            continue;
        }
        if !geometry::is_convex(&quad) || !angles_ok(&quad) {
            continue;
        }
        // A page outline is (nearly) its own hull: a much bigger hull means something else is attached.
        if area < geometry::area(&hull) * 0.85 {
            continue;
        }
        let support = edge_support(&quad, &near, w, h);
        if support < 0.6 {
            continue;
        }
        let score = area * support * support;
        if score > best_score {
            best_score = score;
            best = Some(quad);
        }
    }
    let q = best?;
    Some(q.map(|p| Pt::new(((p.x + 0.5) / w as f64).clamp(0.0, 1.0), ((p.y + 0.5) / h as f64).clamp(0.0, 1.0))))
}

/// Every interior angle between MIN_ANGLE and MAX_ANGLE: a page seen at an angle, not a sliver.
fn angles_ok(q: &[Pt; 4]) -> bool {
    (0..4).all(|i| {
        let (p, c, n) = (q[(i + 3) % 4], q[i], q[(i + 1) % 4]);
        let (ax, ay, bx, by) = (p.x - c.x, p.y - c.y, n.x - c.x, n.y - c.y);
        let len = ax.hypot(ay) * bx.hypot(by);
        if len < 1e-9 {
            return false;
        }
        let deg = ((ax * bx + ay * by) / len).clamp(-1.0, 1.0).acos() * 180.0 / std::f64::consts::PI;
        (MIN_ANGLE..=MAX_ANGLE).contains(&deg)
    })
}

/// Share of points along the quad's sides that lie on (or next to) an edge.
pub(crate) fn edge_support(q: &[Pt; 4], near: &[bool], w: usize, h: usize) -> f64 {
    let (mut on, mut total) = (0usize, 0usize);
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let steps = (geometry::dist(a, b) as i64).max(1);
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let x = ((a.x + (b.x - a.x) * t) as i64).clamp(0, w as i64 - 1) as usize;
            let y = ((a.y + (b.y - a.y) * t) as i64).clamp(0, h as i64 - 1) as usize;
            total += 1;
            if near[y * w + x] {
                on += 1;
            }
        }
    }
    if total == 0 { 0.0 } else { on as f64 / total as f64 }
}

/// Canny-like edge map: Sobel, non-maximum suppression, hysteresis with thresholds from the image itself.
pub(crate) fn canny_like(g: &Gray) -> Vec<bool> {
    let (w, h) = (g.width, g.height);
    let px = &g.px;
    let mut mag = vec![0f32; w * h];
    let mut dir = vec![0u8; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w - 1 {
            let i = y * w + x;
            let (tl, tc, tr) = (px[i - w - 1], px[i - w], px[i - w + 1]);
            let (ml, mr) = (px[i - 1], px[i + 1]);
            let (bl, bc, br) = (px[i + w - 1], px[i + w], px[i + w + 1]);
            let gx = (tr + 2 * mr + br) - (tl + 2 * ml + bl);
            let gy = (bl + 2 * bc + br) - (tl + 2 * tc + tr);
            mag[i] = ((gx * gx + gy * gy) as f32).sqrt();
            // 0: horizontal gradient (vertical edge), 1: 45 degrees, 2: vertical gradient, 3: 135 degrees.
            let (ax, ay) = (gx.abs(), gy.abs());
            dir[i] = if ay * 5 < ax * 2 {
                0
            } else if ax * 5 < ay * 2 {
                2
            } else if (gx > 0) == (gy > 0) {
                1
            } else {
                3
            };
        }
    }
    let mut thin = vec![0f32; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w - 1 {
            let i = y * w + x;
            let m = mag[i];
            if m == 0.0 {
                continue;
            }
            let (a, b) = match dir[i] {
                0 => (mag[i - 1], mag[i + 1]),
                2 => (mag[i - w], mag[i + w]),
                1 => (mag[i - w - 1], mag[i + w + 1]),
                _ => (mag[i - w + 1], mag[i + w - 1]),
            };
            if m >= a && m >= b {
                thin[i] = m;
            }
        }
    }
    // Thresholds from the strongest thinned edges, with a floor so flat, noisy frames find nothing.
    let mut non_zero: Vec<f32> = thin.iter().copied().filter(|&v| v > 0.0).collect();
    let mut out = vec![false; w * h];
    if non_zero.is_empty() {
        return out;
    }
    let k = ((non_zero.len() as f64 * 0.85) as usize).min(non_zero.len() - 1);
    // The k-th smallest value, exactly what sorting and indexing would give.
    let (_, kth, _) = non_zero.select_nth_unstable_by(k, f32::total_cmp);
    let high = kth.max(60.0);
    let low = high * 0.4;
    let mut stack = Vec::with_capacity(1024);
    for i in 0..thin.len() {
        if thin[i] < high || out[i] {
            continue;
        }
        out[i] = true;
        stack.push(i);
        while let Some(c) = stack.pop() {
            let (cx, cy) = ((c % w) as isize, (c / w) as isize);
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    if !out[n] && thin[n] >= low {
                        out[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
    }
    out
}

/// Edge map grown by one pixel, so small gaps in an outline close.
pub(crate) fn dilate(e: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; e.len()];
    for y in 0..h {
        for x in 0..w {
            if !e[y * w + x] {
                continue;
            }
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    out[ny * w + nx] = true;
                }
            }
        }
    }
    out
}

/// Outlines of connected pixel groups in `mask` with at least `min_pixels` pixels. Each comes back as the
/// leftmost and rightmost pixel of every row (enough for its convex hull).
pub(crate) fn components(mask: &[bool], w: usize, h: usize, min_pixels: usize, eight: bool) -> Vec<Vec<Pt>> {
    let mut seen = vec![false; mask.len()];
    let mut stack: Vec<usize> = Vec::with_capacity(1024);
    let mut result = Vec::new();
    let mut row_min = vec![usize::MAX; h];
    let mut row_max = vec![-1isize; h];
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        row_min.fill(usize::MAX);
        row_max.fill(-1);
        let mut count = 0usize;
        stack.push(start);
        seen[start] = true;
        while let Some(c) = stack.pop() {
            let (cx, cy) = (c % w, c / w);
            count += 1;
            if cx < row_min[cy] {
                row_min[cy] = cx;
            }
            if cx as isize > row_max[cy] {
                row_max[cy] = cx as isize;
            }
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    if (dx == 0 && dy == 0) || (!eight && dx != 0 && dy != 0) {
                        continue;
                    }
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    if mask[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if count < min_pixels {
            continue;
        }
        let mut pts = Vec::new();
        for y in 0..h {
            if row_max[y] >= 0 {
                pts.push(Pt::new(row_min[y] as f64, y as f64));
                if row_max[y] as usize != row_min[y] {
                    pts.push(Pt::new(row_max[y] as f64, y as f64));
                }
            }
        }
        result.push(pts);
    }
    result
}

/// The largest area lighter than Otsu's threshold (the paper), as its row outline; None if there's none.
pub(crate) fn bright_region(g: &Gray) -> Option<Vec<Pt>> {
    let t = otsu(&g.px);
    let mask: Vec<bool> = g.px.iter().map(|&v| v > t).collect();
    let min = (g.width as f64 * g.height as f64 * MIN_AREA) as usize;
    let parts = components(&mask, g.width, g.height, min, false);
    // First of the largest, like Kotlin's maxByOrNull.
    let mut best: Option<Vec<Pt>> = None;
    for p in parts {
        if best.as_ref().is_none_or(|b| p.len() > b.len()) {
            best = Some(p);
        }
    }
    best
}

/// Otsu's threshold: the grey level that best splits the image into two groups.
pub fn otsu(px: &[i32]) -> i32 {
    let mut hist = [0u64; 256];
    for &v in px {
        hist[v.clamp(0, 255) as usize] += 1;
    }
    let total = px.len() as f64;
    let mut sum_all = 0.0;
    for (i, &c) in hist.iter().enumerate() {
        sum_all += i as f64 * c as f64;
    }
    let (mut sum_b, mut w_b, mut best) = (0.0, 0.0, 0.0);
    let mut threshold = 127;
    for t in 0..256usize {
        w_b += hist[t] as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * hist[t] as f64;
        let m_b = sum_b / w_b;
        let m_f = (sum_all - sum_b) / w_f;
        let between = w_b * w_f * (m_b - m_f) * (m_b - m_f);
        if between > best {
            best = between;
            threshold = t as i32;
        }
    }
    threshold
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Kotlin's `kotlin.random.Random(seed)` (XorWow), so the synthetic photos get the very same noise.
    pub(crate) struct KotlinRandom {
        x: i32,
        y: i32,
        z: i32,
        w: i32,
        v: i32,
        addend: i32,
    }

    impl KotlinRandom {
        pub(crate) fn new(seed: i32) -> Self {
            let (s1, s2) = (seed, seed >> 31);
            let mut r = KotlinRandom { x: s1, y: s2, z: 0, w: 0, v: !s1, addend: (s1 << 10) ^ ((s2 as u32) >> 4) as i32 };
            for _ in 0..64 {
                r.next_int();
            }
            r
        }

        fn next_int(&mut self) -> i32 {
            let mut t = self.x;
            t ^= ((t as u32) >> 2) as i32;
            self.x = self.y;
            self.y = self.z;
            self.z = self.w;
            let v0 = self.v;
            self.w = v0;
            t = (t ^ (t << 1)) ^ v0 ^ (v0 << 4);
            self.v = t;
            self.addend = self.addend.wrapping_add(362437);
            t.wrapping_add(self.addend)
        }

        /// `nextInt(from, until)`.
        pub(crate) fn range(&mut self, from: i32, until: i32) -> i32 {
            let n = until - from;
            if n & n.wrapping_neg() == n {
                let bits = 31 - n.leading_zeros() as i32;
                let r = ((self.next_int() as u32) >> (32 - bits)) as i32 & (bits.wrapping_neg() >> 31);
                return from + r;
            }
            loop {
                let bits = ((self.next_int() as u32) >> 1) as i32;
                let v = bits % n;
                if bits.wrapping_sub(v).wrapping_add(n - 1) >= 0 {
                    return from + v;
                }
            }
        }
    }

    fn centroid(q: &[Pt]) -> Pt {
        Pt::new(q.iter().map(|p| p.x).sum::<f64>() / q.len() as f64, q.iter().map(|p| p.y).sum::<f64>() / q.len() as f64)
    }

    pub(crate) fn inside(q: &[Pt], x: f64, y: f64) -> bool {
        let mut sign = 0;
        for i in 0..q.len() {
            let (a, b) = (q[i], q[(i + 1) % q.len()]);
            let c = (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
            let s = if c > 0.0 { 1 } else if c < 0.0 { -1 } else { 0 };
            if s != 0 {
                if sign == 0 {
                    sign = s;
                } else if s != sign {
                    return false;
                }
            }
        }
        true
    }

    struct Photo {
        paper: i32,
        background: i32,
        noise: i32,
        text: bool,
        seed: i32,
        shade: bool,
    }
    const DEFAULT: Photo = Photo { paper: 215, background: 70, noise: 12, text: true, seed: 1, shade: false };

    /// Draws `quad` (pixels) filled with paper on a background, with noise, shading and "text" lines.
    fn photo(w: usize, h: usize, quad: &[Pt; 4], o: Photo) -> Gray {
        let mut rnd = KotlinRandom::new(o.seed);
        let mut img = Gray::new(w, h);
        let c = centroid(quad);
        for y in 0..h {
            for x in 0..w {
                let ins = inside(quad, x as f64 + 0.5, y as f64 + 0.5);
                let mut v = if ins { o.paper } else { o.background + (((x * 7 + y * 3) % 40) / 4) as i32 };
                if ins && o.shade {
                    v -= (60.0 * x as f64 / w as f64) as i32;
                }
                if ins && o.text && (y / 6) % 3 == 0 && (x / 9) % 4 != 0 {
                    if (x as f64 - c.x).abs() < w as f64 * 0.15 && (y as f64 - c.y).abs() < h as f64 * 0.15 {
                        v = 40;
                    }
                }
                img.set(x, y, (v + rnd.range(-o.noise, o.noise + 1)).clamp(0, 255));
            }
        }
        img
    }

    fn assert_corners(expected: &[Pt; 4], w: usize, h: usize, found: Option<[Pt; 4]>, tol: f64) -> [Pt; 4] {
        let found = found.expect("no page found");
        let exp = geometry::order(expected).map(|p| Pt::new(p.x / w as f64, p.y / h as f64));
        for i in 0..4 {
            let d = geometry::dist(exp[i], found[i]);
            assert!(d < tol, "corner {i} off by {d}: expected {:?}, got {:?}", exp[i], found[i]);
        }
        found
    }

    fn q(p: [(f64, f64); 4]) -> [Pt; 4] {
        p.map(|(x, y)| Pt::new(x, y))
    }

    #[test]
    fn kotlin_random_ranges() {
        let mut r = KotlinRandom::new(1);
        for _ in 0..1000 {
            let v = r.range(-12, 13);
            assert!((-12..13).contains(&v));
            let p = r.range(0, 16);
            assert!((0..16).contains(&p));
        }
    }

    #[test]
    fn finds_an_upright_page() {
        let qd = q([(120.0, 80.0), (520.0, 80.0), (520.0, 640.0), (120.0, 640.0)]);
        assert_corners(&qd, 640, 720, detect(&photo(640, 720, &qd, DEFAULT)), 0.025);
    }

    #[test]
    fn finds_a_page_seen_at_an_angle() {
        let qd = q([(180.0, 110.0), (610.0, 160.0), (560.0, 880.0), (90.0, 800.0)]);
        assert_corners(&qd, 720, 960, detect(&photo(720, 960, &qd, Photo { seed: 7, ..DEFAULT })), 0.025);
    }

    #[test]
    fn finds_a_page_with_shadow_and_low_contrast() {
        let qd = q([(70.0, 60.0), (420.0, 90.0), (400.0, 560.0), (50.0, 530.0)]);
        let img = photo(480, 640, &qd, Photo { paper: 190, background: 110, noise: 8, shade: true, seed: 3, ..DEFAULT });
        assert_corners(&qd, 480, 640, detect(&img), 0.03);
    }

    #[test]
    fn corners_come_back_in_order_whatever_the_input_order() {
        let qd = q([(500.0, 600.0), (100.0, 120.0), (110.0, 610.0), (530.0, 100.0)]);
        let found = assert_corners(&qd, 640, 720, detect(&photo(640, 720, &geometry::order(&qd), DEFAULT)), 0.025);
        assert!(found[0].x < found[1].x && found[0].y < found[3].y);
        assert!(found[2].x > found[3].x && found[2].y > found[1].y);
    }

    #[test]
    fn no_page_in_plain_noise() {
        let mut rnd = KotlinRandom::new(42);
        let px = (0..400 * 300).map(|_| 120 + rnd.range(-20, 21)).collect();
        assert!(detect(&Gray { width: 400, height: 300, px }).is_none());
    }

    #[test]
    fn no_page_when_the_shape_is_too_small() {
        let qd = q([(300.0, 300.0), (360.0, 300.0), (360.0, 380.0), (300.0, 380.0)]);
        assert!(detect(&photo(640, 720, &qd, Photo { text: false, ..DEFAULT })).is_none());
    }

    #[test]
    fn no_page_for_a_circle() {
        let (w, h) = (500, 500);
        let mut img = Gray::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let d = (x as f64 - 250.0).hypot(y as f64 - 250.0);
                img.set(x, y, if d < 200.0 { 220 } else { 60 });
            }
        }
        assert!(detect(&img).is_none());
    }

    #[test]
    fn otsu_splits_two_levels() {
        let px: Vec<i32> = (0..1000).map(|i| if i < 600 { 50 } else { 200 }).collect();
        let t = otsu(&px);
        assert!((50..200).contains(&t));
    }
}
