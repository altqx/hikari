const PI_F32: f32 = std::f32::consts::PI;

pub const SPECTRUM_LINE_LENGTH: usize = 1 << 10;
pub const SPECTRUM_DOUBLE_LENGTH: usize = SPECTRUM_LINE_LENGTH * 2;

fn sin_cos_series(m: u32, n: u32, b: u32, a: u32) -> f64 {
    if m == n {
        return 1.0;
    }
    let term = f64::from(a as f32 * PI_F32 / b as f32);
    1.0 - (term * term) / f64::from(m) / f64::from(m + 1) * sin_cos_series(m + 2, n, b, a)
}

fn legacy_sin(b: u32, a: u32) -> f32 {
    (f64::from(a as f32 * PI_F32 / b as f32) * sin_cos_series(2, 24, b, a)) as f32
}

fn danielson_lanczos(n: usize, data: &mut [f32]) {
    if n == 4 {
        let mut tr = data[2];
        let mut ti = data[3];
        data[2] = data[0] - tr;
        data[3] = data[1] - ti;
        data[0] += tr;
        data[1] += ti;

        tr = data[6];
        ti = data[7];
        data[6] = data[5] - ti;
        data[7] = tr - data[4];
        data[4] += tr;
        data[5] += ti;

        tr = data[4];
        ti = data[5];
        data[4] = data[0] - tr;
        data[5] = data[1] - ti;
        data[0] += tr;
        data[1] += ti;

        tr = data[6];
        ti = data[7];
        data[6] = data[2] - tr;
        data[7] = data[3] - ti;
        data[2] += tr;
        data[3] += ti;
        return;
    }

    let half = n / 2;
    danielson_lanczos(half, &mut data[..n]);
    danielson_lanczos(half, &mut data[n..2 * n]);

    let wtemp0 = -legacy_sin(n as u32, 1);
    let wpr = (-2.0_f64 * f64::from(wtemp0) * f64::from(wtemp0)) as f32;
    let wpi = -legacy_sin(n as u32, 2);
    let mut wr = 1.0_f32;
    let mut wi = 0.0_f32;

    let mut i = 0usize;
    while i < n {
        let tempr = data[i + n] * wr - data[i + n + 1] * wi;
        let tempi = data[i + n] * wi + data[i + n + 1] * wr;
        data[i + n] = data[i] - tempr;
        data[i + n + 1] = data[i + 1] - tempi;
        data[i] += tempr;
        data[i + 1] += tempi;

        let wtemp = wr;
        wr += wr * wpr - wi * wpi;
        wi += wi * wpr + wtemp * wpi;
        i += 2;
    }
}

fn scramble(data: &mut [f32], nn: usize) {
    let n = nn << 1;
    let mut j = 1usize;
    let mut i = 1usize;
    while i < n {
        if j > i {
            data.swap(j - 1, i - 1);
            data.swap(j, i);
        }
        let mut m = nn;
        while m >= 2 && j > m {
            j -= m;
            m >>= 1;
        }
        j += m;
        i += 2;
    }
}

pub fn legacy_fft(data: &mut [f32; SPECTRUM_DOUBLE_LENGTH * 2]) {
    scramble(data, SPECTRUM_DOUBLE_LENGTH);
    danielson_lanczos(SPECTRUM_DOUBLE_LENGTH, data);
}
