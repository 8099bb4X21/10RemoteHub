//! Pure-Rust four-corner projective homography and bilinear photo rectification.
//!
//! Replaces 713 lines of `photo_hotspots.py` + `numpy` + Qt `QTransform` with
//! ~110 lines of dependency-free math shared across desktop, Android, and iOS.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_PHOTO_EDGE: u32 = 1600;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PhotoError {
    #[error("image dimensions must be positive")]
    EmptyImage,
    #[error("corners must stay inside image bounds")]
    OutOfBounds,
    #[error("corners must form a clockwise convex quadrilateral")]
    NotConvexClockwise,
    #[error("selected region is too small")]
    TooSmall,
    #[error("singular perspective matrix")]
    SingularMatrix,
}

/// Compute validated output `(width, height)` for four ordered corners `[TL, TR, BR, BL]`.
pub fn rectified_size(
    img_w: u32,
    img_h: u32,
    corners: [Point2; 4],
) -> Result<(u32, u32), PhotoError> {
    if img_w == 0 || img_h == 0 {
        return Err(PhotoError::EmptyImage);
    }
    let fw = f64::from(img_w);
    let fh = f64::from(img_h);
    if corners
        .iter()
        .any(|p| !p.x.is_finite() || !p.y.is_finite() || p.x < 0.0 || p.x > fw || p.y < 0.0 || p.y > fh)
    {
        return Err(PhotoError::OutOfBounds);
    }

    let mut edges = [(0.0_f64, 0.0_f64); 4];
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        edges[i] = (b.x - a.x, b.y - a.y);
    }
    for i in 0..4 {
        let e1 = edges[i];
        let e2 = edges[(i + 1) % 4];
        let cross = e1.0 * e2.1 - e1.1 * e2.0;
        if cross <= 1.0 {
            return Err(PhotoError::NotConvexClockwise);
        }
    }

    let lens: [f64; 4] = edges.map(|(dx, dy)| dx.hypot(dy));
    if lens.iter().copied().fold(f64::INFINITY, f64::min) < 2.0 {
        return Err(PhotoError::TooSmall);
    }
    let width = (lens[0] + lens[2]) * 0.5;
    let height = (lens[1] + lens[3]) * 0.5;
    let scale = (f64::from(MAX_PHOTO_EDGE) / width.max(height)).min(1.0);
    Ok(((width * scale).round() as u32, (height * scale).round() as u32))
}

/// 3x3 projective homography matrix mapping rectified target `(u, v)` -> source `(x, y)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Homography {
    pub m: [f64; 9],
}

impl Homography {
    /// Solve inverse homography mapping rectangle `[0..dst_w, 0..dst_h]` to `src_corners`.
    pub fn from_rect_to_quad(
        dst_w: f64,
        dst_h: f64,
        src: [Point2; 4],
    ) -> Result<Self, PhotoError> {
        let dst = [
            Point2 { x: 0.0, y: 0.0 },
            Point2 { x: dst_w, y: 0.0 },
            Point2 { x: dst_w, y: dst_h },
            Point2 { x: 0.0, y: dst_h },
        ];
        // Build 8x8 linear system A * h = b where h = [h0..h7], h8 = 1.
        let mut a = [[0.0_f64; 9]; 8];
        for i in 0..4 {
            let (u, v) = (dst[i].x, dst[i].y);
            let (x, y) = (src[i].x, src[i].y);
            a[2 * i] = [u, v, 1.0, 0.0, 0.0, 0.0, -x * u, -x * v, x];
            a[2 * i + 1] = [0.0, 0.0, 0.0, u, v, 1.0, -y * u, -y * v, y];
        }
        // Gaussian elimination with partial pivoting.
        for col in 0..8 {
            let mut pivot_row = col;
            let mut best = a[col][col].abs();
            for (row, vals) in a.iter().enumerate().skip(col + 1) {
                let cand = vals[col].abs();
                if cand > best {
                    best = cand;
                    pivot_row = row;
                }
            }
            if best < 1e-12 {
                return Err(PhotoError::SingularMatrix);
            }
            a.swap(col, pivot_row);
            let piv = a[col][col];
            for item in &mut a[col][col..9] {
                *item /= piv;
            }
            let pivot_copy = a[col];
            for (row, vals) in a.iter_mut().enumerate() {
                if row == col {
                    continue;
                }
                let factor = vals[col];
                for (dst_val, &piv_val) in vals[col..9].iter_mut().zip(&pivot_copy[col..9]) {
                    *dst_val -= factor * piv_val;
                }
            }
        }
        Ok(Self {
            m: [
                a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
            ],
        })
    }

    pub fn map(&self, u: f64, v: f64) -> Point2 {
        let w = self.m[6] * u + self.m[7] * v + self.m[8];
        Point2 {
            x: (self.m[0] * u + self.m[1] * v + self.m[2]) / w,
            y: (self.m[3] * u + self.m[4] * v + self.m[5]) / w,
        }
    }
}

/// Rectify an RGBA8 buffer using bilinear sampling.
pub fn rectify_rgba8(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    corners: [Point2; 4],
) -> Result<(u32, u32, Vec<u8>), PhotoError> {
    if src_rgba.len() != (src_w as usize) * (src_h as usize) * 4 {
        return Err(PhotoError::EmptyImage);
    }
    let (dst_w, dst_h) = rectified_size(src_w, src_h, corners)?;
    let h = Homography::from_rect_to_quad(f64::from(dst_w), f64::from(dst_h), corners)?;
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let max_x = (src_w - 1) as f64;
    let max_y = (src_h - 1) as f64;

    for y in 0..dst_h {
        for x in 0..dst_w {
            let p = h.map(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let sx = p.x.clamp(0.0, max_x);
            let sy = p.y.clamp(0.0, max_y);
            let x0 = sx.floor() as u32;
            let y0 = sy.floor() as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let y1 = (y0 + 1).min(src_h - 1);
            let fx = sx - f64::from(x0);
            let fy = sy - f64::from(y0);

            let idx = |px: u32, py: u32| ((py as usize) * (src_w as usize) + (px as usize)) * 4;
            let (i00, i10, i01, i11) = (idx(x0, y0), idx(x1, y0), idx(x0, y1), idx(x1, y1));
            let out_i = ((y as usize) * (dst_w as usize) + (x as usize)) * 4;
            for c in 0..4 {
                let v00 = f64::from(src_rgba[i00 + c]);
                let v10 = f64::from(src_rgba[i10 + c]);
                let v01 = f64::from(src_rgba[i01 + c]);
                let v11 = f64::from(src_rgba[i11 + c]);
                let top = v00 + (v10 - v00) * fx;
                let bot = v01 + (v11 - v01) * fx;
                out[out_i + c] = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok((dst_w, dst_h, out))
}
