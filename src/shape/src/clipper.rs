use crate::Point;
use clipper2_rust::{
    ClipType, EndType, FillRule, JoinType as C2JoinType, PathD, PathsD, PointD, boolean_op_d,
    inflate_paths_d, union_subjects_d,
};

const CLIPPER_DECIMALS: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombineOp {
    Unite,
    Subtract,
    Intersect,
    Exclude,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinType {
    Miter,
    Round,
    Square,
}

pub trait ShapeClipper: Send + Sync {
    fn combine(&self, a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>>;
    fn offset(
        &self,
        contours: &[Vec<Point>],
        delta: f64,
        join: JoinType,
        miter_limit: f64,
    ) -> Vec<Vec<Point>>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PureRustClipper;

fn to_paths_d(contours: &[Vec<Point>]) -> PathsD {
    let mut out = PathsD::with_capacity(contours.len());
    for contour in contours {
        if contour.len() < 3 {
            continue;
        }
        let mut path = PathD::with_capacity(contour.len());
        for p in contour {
            if p.x.is_finite() && p.y.is_finite() {
                path.push(PointD::new(p.x, p.y));
            }
        }
        if path.len() >= 3 {
            out.push(path);
        }
    }
    out
}

fn from_paths_d(paths: PathsD) -> Vec<Vec<Point>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if path.len() < 3 {
            continue;
        }
        let mut contour = Vec::with_capacity(path.len());
        for p in path {
            contour.push(Point { x: p.x, y: p.y });
        }
        out.push(contour);
    }
    out
}

impl ShapeClipper for PureRustClipper {
    fn combine(&self, a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>> {
        let subject = to_paths_d(a);
        let clip = to_paths_d(b);
        let clip_type = match op {
            CombineOp::Unite => ClipType::Union,
            CombineOp::Subtract => ClipType::Difference,
            CombineOp::Intersect => ClipType::Intersection,
            CombineOp::Exclude => ClipType::Xor,
        };
        from_paths_d(boolean_op_d(
            clip_type,
            FillRule::NonZero,
            &subject,
            &clip,
            CLIPPER_DECIMALS,
        ))
    }

    fn offset(
        &self,
        contours: &[Vec<Point>],
        delta: f64,
        join: JoinType,
        miter_limit: f64,
    ) -> Vec<Vec<Point>> {
        if !delta.is_finite() || !miter_limit.is_finite() {
            return Vec::new();
        }
        let filled = union_subjects_d(&to_paths_d(contours), FillRule::NonZero, CLIPPER_DECIMALS);
        if delta == 0.0 {
            return from_paths_d(filled);
        }
        let jt = match join {
            JoinType::Miter => C2JoinType::Miter,
            JoinType::Round => C2JoinType::Round,
            JoinType::Square => C2JoinType::Square,
        };
        from_paths_d(inflate_paths_d(
            &filled,
            delta,
            jt,
            EndType::Polygon,
            miter_limit,
            CLIPPER_DECIMALS,
            0.0,
        ))
    }
}

pub fn combine(a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>> {
    PureRustClipper.combine(a, b, op)
}

pub fn offset(
    contours: &[Vec<Point>],
    delta: f64,
    join: JoinType,
    miter_limit: f64,
) -> Vec<Vec<Point>> {
    PureRustClipper.offset(contours, delta, join, miter_limit)
}
