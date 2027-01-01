//! A 2D affine transform in the SVG `matrix(a b c d e f)` layout.
//!
//! `x' = a*x + c*y + e`, `y' = b*x + d*y + f`. The same six values map
//! directly to [`eikogram::Matrix`] (`m11 = a`, `m12 = b`, `m21 = c`,
//! `m22 = d`, `dx = e`, `dy = f`), so a composed transform drops into
//! `Item::GroupOpen` unchanged.

use eikogram::Matrix;

/// A 2D affine transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    /// Translation by `(tx, ty)`.
    #[must_use]
    pub fn translate(tx: f64, ty: f64) -> Self {
        Affine {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    /// Axis scaling.
    #[must_use]
    pub fn scale(sx: f64, sy: f64) -> Self {
        Affine {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Counter-clockwise rotation in a y-up coordinate system (the Visio
    /// local frame), by `radians`.
    #[must_use]
    pub fn rotate(radians: f64) -> Self {
        let (sin, cos) = radians.sin_cos();
        Affine {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Composition: applies `other` first, then `self`.
    #[must_use]
    pub fn mul(self, other: &Affine) -> Self {
        Affine {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    /// Transforms a point.
    #[must_use]
    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// The uniform length scale this transform applies. Visio shape
    /// transforms are rotations, flips and translation only, so this is the
    /// 96 px/in page scale everywhere; it is computed as the area-preserving
    /// geometric mean of the two axis scales for safety.
    #[must_use]
    pub fn length_scale(self) -> f64 {
        let sx = self.a.hypot(self.b);
        let sy = self.c.hypot(self.d);
        (sx * sy).sqrt()
    }

    /// The transform in the Eikogram Drawing Model's matrix layout.
    #[must_use]
    pub fn to_matrix(self) -> Matrix {
        Matrix {
            m11: self.a,
            m12: self.b,
            m21: self.c,
            m22: self.d,
            dx: self.e,
            dy: self.f,
        }
    }
}
