use hikari_seams::{CombineOp, JoinType, ShapeClipper};
use hikari_shape::{
    CombineOp as ShapeCombineOp, JoinType as ShapeJoinType, Point, combine, offset,
};

/// Pure-Rust [`ShapeClipper`] implementation backed by `hikari-shape` (`clipper2-rust`).
#[derive(Clone, Copy, Debug, Default)]
pub struct HikariShapeClipper;

impl HikariShapeClipper {
    pub const fn new() -> Self {
        Self
    }
}

fn map_op(op: CombineOp) -> ShapeCombineOp {
    match op {
        CombineOp::Unite => ShapeCombineOp::Unite,
        CombineOp::Subtract => ShapeCombineOp::Subtract,
        CombineOp::Intersect => ShapeCombineOp::Intersect,
        CombineOp::Exclude => ShapeCombineOp::Exclude,
    }
}

fn map_join(join: JoinType) -> ShapeJoinType {
    match join {
        JoinType::Miter => ShapeJoinType::Miter,
        JoinType::Round => ShapeJoinType::Round,
        JoinType::Square => ShapeJoinType::Square,
    }
}

impl ShapeClipper for HikariShapeClipper {
    fn combine(&self, a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>> {
        combine(a, b, map_op(op))
    }

    fn offset(
        &self,
        contours: &[Vec<Point>],
        delta: f64,
        join: JoinType,
        miter_limit: f64,
    ) -> Vec<Vec<Point>> {
        offset(contours, delta, map_join(join), miter_limit)
    }
}
