use hikari_seams::ShapeClipper;
use hikari_shape::{CombineOp, JoinType, Point, combine, offset};

/// Pure-Rust [`ShapeClipper`] implementation backed by `hikari-shape` (`clipper2-rust`).
#[derive(Clone, Copy, Debug, Default)]
pub struct HikariShapeClipper;

impl HikariShapeClipper {
    pub const fn new() -> Self {
        Self
    }
}

impl ShapeClipper for HikariShapeClipper {
    fn combine(&self, a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>> {
        combine(a, b, op)
    }

    fn offset(
        &self,
        contours: &[Vec<Point>],
        delta: f64,
        join: JoinType,
        miter_limit: f64,
    ) -> Vec<Vec<Point>> {
        offset(contours, delta, join, miter_limit)
    }
}
