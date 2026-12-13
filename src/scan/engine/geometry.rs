// SPDX-License-Identifier: GPL-3.0-only
//! Port of `scan/engine/Geometry.kt`: points, polygons, output size and the four-point perspective transform.

use std::cmp::Ordering;

/// A point in pixels (or in 0..1 fractions of an image, depending on where it's used).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

impl Pt {
    pub const fn new(x: f64, y: f64) -> Self {
        Pt { x, y }
    }
}

pub fn dist(a: Pt, b: Pt) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Twice the signed area of triangle a-b-c (positive when counter-clockwise in y-up maths).
pub fn cross(a: Pt, b: Pt, c: Pt) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Area of a simple polygon (shoelace formula), always positive.
pub fn area(poly: &[Pt]) -> f64 {
    let mut s = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        s += a.x * b.y - b.x * a.y;
    }
    s.abs() / 2.0
}

/// Four corners as top-left, top-right, bottom-right, bottom-left (image coordinates, y down).
pub fn order(p: &[Pt; 4]) -> [Pt; 4] {
    // Sort around the centre, then start at the corner closest to the top-left.
    let cx = p.iter().fold(0.0, |s, q| s + q.x) / 4.0;
    let cy = p.iter().fold(0.0, |s, q| s + q.y) / 4.0;
    let mut around = *p;
    // Stable sort with Double.compareTo semantics (total order), like Kotlin's sortedBy.
    around.sort_by(|a, b| (a.y - cy).atan2(a.x - cx).total_cmp(&(b.y - cy).atan2(b.x - cx)));
    let mut start = 0;
    for i in 1..4 {
        if (around[i].x + around[i].y).total_cmp(&(around[start].x + around[start].y)) == Ordering::Less {
            start = i;
        }
    }
    std::array::from_fn(|i| around[(start + i) % 4])
}

/// True when the quad's corners (in order) make a convex shape.
pub fn is_convex(q: &[Pt]) -> bool {
    let mut sign = 0;
    for i in 0..4 {
        let c = cross(q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        if c.abs() < 1e-9 {
            return false;
        }
        let s = if c > 0.0 { 1 } else { -1 };
        if sign == 0 {
            sign = s;
        } else if s != sign {
            return false;
        }
    }
    true
}

/// Convex hull (Andrew's monotone chain), counter-clockwise in y-up maths, without repeated points.
pub fn convex_hull(points: &[Pt]) -> Vec<Pt> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits());
    if p.len() < 3 {
        return p;
    }
    let mut lower: Vec<Pt> = Vec::with_capacity(p.len());
    for &pt in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], pt) <= 0.0 {
            lower.pop();
        }
        lower.push(pt);
    }
    let mut upper: Vec<Pt> = Vec::with_capacity(p.len());
    for &pt in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], pt) <= 0.0 {
            upper.pop();
        }
        upper.push(pt);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Drops hull vertices that lie within `tolerance` of the line through their neighbours.
pub fn simplify(hull: &[Pt], tolerance: f64) -> Vec<Pt> {
    let mut pts = hull.to_vec();
    let mut changed = true;
    while changed && pts.len() > 4 {
        changed = false;
        let mut i = 0;
        while i < pts.len() && pts.len() > 4 {
            let n = pts.len();
            let a = pts[(i + n - 1) % n];
            let b = pts[i];
            let c = pts[(i + 1) % n];
            let len = dist(a, c);
            let d = if len < 1e-9 { 0.0 } else { cross(a, c, b).abs() / len };
            if d < tolerance {
                pts.remove(i);
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    pts
}

/// The largest quadrilateral whose corners are vertices of the convex polygon `hull`.
pub fn largest_quad(hull: &[Pt]) -> Option<[Pt; 4]> {
    let n = hull.len();
    if n < 4 {
        return None;
    }
    if n == 4 {
        return Some([hull[0], hull[1], hull[2], hull[3]]);
    }
    let mut best = -1.0;
    let mut best_q = None;
    // Split by the diagonal i-k; on each side the farthest vertex makes the biggest triangle.
    for i in 0..n {
        for k in i + 2..n {
            if i == 0 && k == n - 1 {
                continue;
            }
            let (mut t1, mut j1) = (0.0, usize::MAX);
            for j in i + 1..k {
                let a = cross(hull[i], hull[j], hull[k]).abs();
                if a > t1 {
                    t1 = a;
                    j1 = j;
                }
            }
            let (mut t2, mut j2) = (0.0, usize::MAX);
            let mut j = (k + 1) % n;
            while j != i {
                let a = cross(hull[i], hull[j], hull[k]).abs();
                if a > t2 {
                    t2 = a;
                    j2 = j;
                }
                j = (j + 1) % n;
            }
            if j1 == usize::MAX || j2 == usize::MAX {
                continue;
            }
            if t1 + t2 > best {
                best = t1 + t2;
                best_q = Some([hull[i], hull[j1], hull[k], hull[j2]]);
            }
        }
    }
    best_q
}

/// Size in pixels of the straightened page for `corners` (tl, tr, br, bl, in pixels): the longer of each pair
/// of opposite sides, scaled down so the longest side is at most `max_side`. At least 16 px each way.
pub fn output_size(corners: &[Pt; 4], max_side: usize) -> (usize, usize) {
    let w = dist(corners[0], corners[1]).max(dist(corners[3], corners[2]));
    let h = dist(corners[0], corners[3]).max(dist(corners[1], corners[2]));
    let scale = 1.0f64.min(max_side as f64 / w.max(h).max(1.0));
    let r = |v: f64| ((v * scale + 0.5).floor().max(0.0) as usize).max(16); // Math.round
    (r(w), r(h))
}

/// Fractions (0..1) of a frame rotated by `degrees` clockwise to make it upright.
pub fn rotate_fraction(p: Pt, degrees: i32) -> Pt {
    match degrees.rem_euclid(360) {
        90 => Pt::new(1.0 - p.y, p.x),
        180 => Pt::new(1.0 - p.x, 1.0 - p.y),
        270 => Pt::new(p.y, 1.0 - p.x),
        _ => p,
    }
}

/// A perspective transform (3x3 matrix, last entry 1) that maps four points onto four others: the maths behind
/// straightening a photographed page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homography {
    pub m: [f64; 9],
}

impl Homography {
    pub fn map(&self, p: Pt) -> Pt {
        let m = &self.m;
        let w = m[6] * p.x + m[7] * p.y + m[8];
        Pt::new((m[0] * p.x + m[1] * p.y + m[2]) / w, (m[3] * p.x + m[4] * p.y + m[5]) / w)
    }

    /// The transform taking each of `from` to the matching point of `to`. None if degenerate.
    pub fn between(from: &[Pt; 4], to: &[Pt; 4]) -> Option<Homography> {
        // Eight equations a·x = b for the eight unknowns h0..h7 (h8 = 1).
        let mut a = [[0.0f64; 8]; 8];
        let mut b = [0.0f64; 8];
        for i in 0..4 {
            let Pt { x, y } = from[i];
            let Pt { x: u, y: v } = to[i];
            a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y];
            b[2 * i] = u;
            a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y];
            b[2 * i + 1] = v;
        }
        let h = solve(&mut a, &mut b)?;
        Some(Homography { m: [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0] })
    }

    /// The inverse matrix (adjugate / determinant), or None when singular.
    pub fn inverse(&self) -> Option<Homography> {
        let m = &self.m;
        let c00 = m[4] * m[8] - m[5] * m[7];
        let c01 = m[5] * m[6] - m[3] * m[8];
        let c02 = m[3] * m[7] - m[4] * m[6];
        let det = m[0] * c00 + m[1] * c01 + m[2] * c02;
        if det.abs() < 1e-300 || !det.is_finite() {
            return None;
        }
        let d = 1.0 / det;
        Some(Homography {
            m: [
                c00 * d,
                (m[2] * m[7] - m[1] * m[8]) * d,
                (m[1] * m[5] - m[2] * m[4]) * d,
                c01 * d,
                (m[0] * m[8] - m[2] * m[6]) * d,
                (m[2] * m[3] - m[0] * m[5]) * d,
                c02 * d,
                (m[1] * m[6] - m[0] * m[7]) * d,
                (m[0] * m[4] - m[1] * m[3]) * d,
            ],
        })
    }
}

/// Gaussian elimination with partial pivoting; None for a singular system.
pub(crate) fn solve(a: &mut [[f64; 8]; 8], b: &mut [f64; 8]) -> Option<[f64; 8]> {
    let n = 8;
    for col in 0..n {
        let mut pivot = col; // first row with the largest |value|, like Kotlin's maxBy
        for r in col + 1..n {
            if a[r][col].abs() > a[pivot][col].abs() {
                pivot = r;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        if pivot != col {
            a.swap(pivot, col);
            b.swap(pivot, col);
        }
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            if f == 0.0 {
                continue;
            }
            for c in col..n {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0f64; 8];
    for r in (0..n).rev() {
        let mut s = b[r];
        for c in r + 1..n {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Pt, b: Pt, tol: f64) {
        assert!(dist(a, b) < tol, "expected {a:?}, got {b:?}");
    }

    const PHOTO: [Pt; 4] = [Pt::new(120.0, 80.0), Pt::new(900.0, 140.0), Pt::new(860.0, 1210.0), Pt::new(60.0, 1120.0)];
    const PAGE: [Pt; 4] = [Pt::new(0.0, 0.0), Pt::new(800.0, 0.0), Pt::new(800.0, 1100.0), Pt::new(0.0, 1100.0)];

    #[test]
    fn homography_maps_the_four_corners() {
        let h = Homography::between(&PHOTO, &PAGE).expect("transform");
        for i in 0..4 {
            near(PAGE[i], h.map(PHOTO[i]), 1e-6);
        }
    }

    #[test]
    fn homography_keeps_straight_lines_and_maps_the_diagonals_crossing() {
        let h = Homography::between(&PHOTO, &PAGE).unwrap();
        let p = PHOTO;
        let d = (p[0].x - p[2].x) * (p[1].y - p[3].y) - (p[0].y - p[2].y) * (p[1].x - p[3].x);
        let a = p[0].x * p[2].y - p[0].y * p[2].x;
        let b = p[1].x * p[3].y - p[1].y * p[3].x;
        let crossing = Pt::new(
            (a * (p[1].x - p[3].x) - (p[0].x - p[2].x) * b) / d,
            (a * (p[1].y - p[3].y) - (p[0].y - p[2].y) * b) / d,
        );
        near(Pt::new(400.0, 550.0), h.map(crossing), 1e-6);
        let third = Pt::new(p[0].x + (p[1].x - p[0].x) / 3.0, p[0].y + (p[1].y - p[0].y) / 3.0);
        assert!(h.map(third).y.abs() < 1e-6);
    }

    #[test]
    fn inverse_undoes_the_transform() {
        let fwd = Homography::between(&PHOTO, &PAGE).unwrap();
        let back = Homography::between(&PAGE, &PHOTO).unwrap();
        let inv = fwd.inverse().unwrap();
        for pt in [Pt::new(10.0, 20.0), Pt::new(400.0, 700.0), Pt::new(790.0, 1090.0)] {
            near(pt, fwd.map(back.map(pt)), 1e-6);
            near(back.map(pt), inv.map(pt), 1e-6);
        }
    }

    #[test]
    fn identity_and_scale() {
        let sq = [Pt::new(0.0, 0.0), Pt::new(1.0, 0.0), Pt::new(1.0, 1.0), Pt::new(0.0, 1.0)];
        let id = Homography::between(&sq, &sq).unwrap();
        near(Pt::new(0.3, 0.7), id.map(Pt::new(0.3, 0.7)), 1e-6);
        let big = Homography::between(&sq, &sq.map(|p| Pt::new(p.x * 200.0, p.y * 100.0))).unwrap();
        near(Pt::new(60.0, 70.0), big.map(Pt::new(0.3, 0.7)), 1e-6);
    }

    #[test]
    fn collinear_corners_have_no_transform() {
        let line = [Pt::new(0.0, 0.0), Pt::new(1.0, 1.0), Pt::new(2.0, 2.0), Pt::new(3.0, 3.0)];
        assert!(Homography::between(&line, &PAGE).is_none());
    }

    #[test]
    fn order_gives_top_left_top_right_bottom_right_bottom_left() {
        let shuffled = [PHOTO[2], PHOTO[0], PHOTO[3], PHOTO[1]];
        assert_eq!(PHOTO, order(&shuffled));
        let mut tilted = [Pt::new(50.0, 10.0), Pt::new(90.0, 50.0), Pt::new(50.0, 90.0), Pt::new(10.0, 50.0)];
        tilted.reverse();
        let o = order(&tilted);
        assert!(is_convex(&o));
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(o[i], o[j]);
            }
        }
    }

    #[test]
    fn output_size_uses_the_longer_sides_and_the_limit() {
        assert_eq!((800, 1100), output_size(&PAGE, 2000));
        assert_eq!((800, 1100), output_size(&PAGE, 1100));
        assert_eq!((400, 550), output_size(&PAGE, 550));
        let (w, h) = output_size(&PHOTO, 4000);
        let expect = dist(PHOTO[0], PHOTO[1]).max(dist(PHOTO[3], PHOTO[2]));
        assert!((expect - w as f64).abs() <= 0.5);
        assert!(h > w);
        let unit = [Pt::new(0.0, 0.0), Pt::new(1.0, 0.0), Pt::new(1.0, 1.0), Pt::new(0.0, 1.0)];
        assert_eq!((16, 16), output_size(&unit, 100));
    }

    #[test]
    fn rotating_fractions_four_times_is_identity() {
        let p = Pt::new(0.2, 0.7);
        near(Pt::new(0.3, 0.2), rotate_fraction(p, 90), 1e-6);
        near(Pt::new(0.8, 0.3), rotate_fraction(p, 180), 1e-6);
        near(Pt::new(0.7, 0.8), rotate_fraction(p, 270), 1e-6);
        let mut q = p;
        for _ in 0..4 {
            q = rotate_fraction(q, 90);
        }
        near(p, q, 1e-6);
        near(p, rotate_fraction(p, -360), 1e-6);
    }

    #[test]
    fn hull_and_largest_quad() {
        let mut pts = Vec::new();
        for i in 0..=10 {
            let v = i as f64 * 10.0;
            pts.extend([Pt::new(v, 0.0), Pt::new(v, 100.0), Pt::new(0.0, v), Pt::new(100.0, v)]);
        }
        pts.push(Pt::new(50.0, 50.0));
        let hull = simplify(&convex_hull(&pts), 0.5);
        assert_eq!(4, hull.len());
        let oct = [
            Pt::new(10.0, 0.0),
            Pt::new(90.0, 0.0),
            Pt::new(100.0, 10.0),
            Pt::new(100.0, 90.0),
            Pt::new(90.0, 100.0),
            Pt::new(10.0, 100.0),
            Pt::new(0.0, 90.0),
            Pt::new(0.0, 10.0),
        ];
        let q = largest_quad(&convex_hull(&oct)).unwrap();
        assert!(area(&q) > 0.8 * area(&convex_hull(&oct)));
        assert!(is_convex(&order(&q)));
        assert!(!is_convex(&[Pt::new(0.0, 0.0), Pt::new(10.0, 10.0), Pt::new(10.0, 0.0), Pt::new(0.0, 10.0)]));
    }
}
