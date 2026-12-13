const MAX_EXTEND_FRAMES: i32 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FitConfidence {
    Good,
    Low,
    VeryLow,
}

/// Least-squares polynomial through `(1, values[0]) .. (n, values[n-1])`; degree 1 to 3 chosen
/// by k-fold cross-validated RMSE (`k = 80%` of the points), stopping at `RMSE < 0.01`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PolynomialFit {
    /// Coefficients in ascending power order (constant term first).
    pub coefficients: Vec<f64>,
    pub rmse: f64,
}

impl PolynomialFit {
    pub fn degree(&self) -> i32 {
        (self.coefficients.len() as i32) - 1
    }

    pub fn at(&self, x: f64) -> f64 {
        evaluate(&self.coefficients, x)
    }

    pub fn confidence(&self) -> FitConfidence {
        if !self.rmse.is_finite() || self.rmse > 5.0 {
            FitConfidence::VeryLow
        } else if self.rmse > 0.2 {
            FitConfidence::Low
        } else {
            FitConfidence::Good
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendAt {
    Start,
    End,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extension {
    /// For `Start`: newly extrapolated values followed by the first given value.
    /// For `End`: the last given value followed by newly extrapolated values.
    pub values: Vec<f64>,
    pub fit: PolynomialFit,
}

fn least_squares(points: &[(f64, f64)], degree: usize) -> Option<Vec<f64>> {
    let size = degree.checked_add(1)?;
    if points.len() < size {
        return None;
    }
    if points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return None;
    }
    let mut a = vec![vec![0.0; size + 1]; size];
    let mut powers = vec![1.0; 2 * size - 1];
    for &(x, y) in points {
        powers[0] = 1.0;
        for i in 1..powers.len() {
            powers[i] = powers[i - 1] * x;
        }
        for r in 0..size {
            for c in 0..size {
                a[r][c] += powers[r + c];
            }
            a[r][size] += powers[r] * y;
        }
    }
    for col in 0..size {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            let cand = row[col].abs();
            if cand > pivot_abs {
                pivot_abs = cand;
                pivot_row = r;
            }
        }
        let scale = 1e-12 * a[0][0].abs().max(1.0);
        if !pivot_abs.is_finite() || pivot_abs < scale {
            return None;
        }
        a.swap(col, pivot_row);
        let diag = a[col][col];
        for r in 0..size {
            if r == col {
                continue;
            }
            let factor = a[r][col] / diag;
            for c in col..=size {
                let delta = factor * a[col][c];
                a[r][c] -= delta;
            }
        }
    }
    let mut out = Vec::with_capacity(size);
    for (i, row) in a.iter().enumerate().take(size) {
        let v = row[size] / row[i];
        if !v.is_finite() {
            return None;
        }
        out.push(v);
    }
    Some(out)
}

fn evaluate(coefficients: &[f64], x: f64) -> f64 {
    let mut y = 0.0;
    for &c in coefficients.iter().rev() {
        y = y * x + c;
    }
    y
}

fn cross_validated(points: &[(f64, f64)], k: usize, degree: usize) -> f64 {
    let n = points.len();
    if k == 0 || n == 0 {
        return f64::INFINITY;
    }
    let fold = n / k;
    let mut total = 0.0;
    for i in 0..k {
        let mut train = Vec::with_capacity(n);
        let mut test = Vec::with_capacity(fold + 1);
        for (j, &pt) in points.iter().enumerate() {
            if j >= i * fold && j < (i + 1) * fold {
                test.push(pt);
            } else {
                train.push(pt);
            }
        }
        let Some(fit) = least_squares(&train, degree) else {
            return f64::INFINITY;
        };
        if test.is_empty() {
            return f64::INFINITY;
        }
        let mut squared = 0.0;
        for &(x, y) in &test {
            let diff = y - evaluate(&fit, x);
            squared += diff * diff;
        }
        total += (squared / test.len() as f64).sqrt();
    }
    total / k as f64
}

pub fn fit_polynomial(values: &[f64]) -> PolynomialFit {
    let mut out = PolynomialFit::default();
    if values.len() < 2 || values.iter().any(|v| !v.is_finite()) {
        let first = values
            .first()
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        out.coefficients = vec![first];
        return out;
    }
    let points: Vec<(f64, f64)> = values
        .iter()
        .enumerate()
        .map(|(i, &v)| ((i + 1) as f64, v))
        .collect();
    let k = (points.len() * 4 / 5).max(1);
    let mut best_degree = 1usize;
    let mut best = f64::INFINITY;
    for d in 1..=3 {
        let rmse = cross_validated(&points, k, d);
        if rmse < best {
            best_degree = d;
            best = rmse;
        }
        if rmse < 0.01 {
            break;
        }
    }
    for d in (0..=best_degree).rev() {
        if let Some(fit) = least_squares(&points, d) {
            out.coefficients = fit;
            break;
        }
    }
    if out.coefficients.is_empty() {
        out.coefficients = vec![values[0]];
    }
    out.rmse = if best.is_finite() { best } else { 0.0 };
    out
}

/// Halves the window towards `at` while `fit.rmse >= 0.003` and at least 8 values remain,
/// then extrapolates `frames` values past the requested end.
pub fn extend_values(values: &[f64], frames: i32, at: ExtendAt) -> Extension {
    let mut out = Extension::default();
    let frames = frames.clamp(0, MAX_EXTEND_FRAMES);
    let mut data: Vec<f64> = values.to_vec();
    loop {
        out.fit = fit_polynomial(&data);
        if out.fit.rmse < 0.003 || data.len() * 2 < 15 {
            break;
        }
        let n = data.len();
        let mut half = Vec::with_capacity(n / 2 + 1);
        for (idx, &v) in data.iter().enumerate() {
            let i = idx + 1;
            let keep = match at {
                ExtendAt::Start => 2 * i < n,
                ExtendAt::End => 2 * i > n,
            };
            if keep {
                half.push(v);
            }
        }
        data = half;
    }
    let (Some(&first), Some(&last)) = (data.first(), data.last()) else {
        return out;
    };
    match at {
        ExtendAt::Start => {
            for x in (1 - frames)..=0 {
                out.values.push(out.fit.at(f64::from(x)));
            }
            out.values.push(first);
        }
        ExtendAt::End => {
            out.values.push(last);
            let n = data.len() as i32;
            for x in (n + 1)..=(n + frames) {
                out.values.push(out.fit.at(f64::from(x)));
            }
        }
    }
    out
}
