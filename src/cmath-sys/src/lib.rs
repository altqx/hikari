//! Maths functions that return the correctly rounded value, so results have the same bits
//! on every system and processor. The standard library's own functions differ between systems.

// SAFETY: pure functions of hikari-cmath.h, defined for every f64.
unsafe extern "C" {
    #[link_name = "hk_sin"]
    pub safe fn sin(x: f64) -> f64;
    #[link_name = "hk_cos"]
    pub safe fn cos(x: f64) -> f64;
    #[link_name = "hk_tan"]
    pub safe fn tan(x: f64) -> f64;
    #[link_name = "hk_asin"]
    pub safe fn asin(x: f64) -> f64;
    #[link_name = "hk_acos"]
    pub safe fn acos(x: f64) -> f64;
    #[link_name = "hk_atan"]
    pub safe fn atan(x: f64) -> f64;
    #[link_name = "hk_sinh"]
    pub safe fn sinh(x: f64) -> f64;
    #[link_name = "hk_cosh"]
    pub safe fn cosh(x: f64) -> f64;
    #[link_name = "hk_tanh"]
    pub safe fn tanh(x: f64) -> f64;
    #[link_name = "hk_exp"]
    pub safe fn exp(x: f64) -> f64;
    #[link_name = "hk_log"]
    pub safe fn log(x: f64) -> f64;
    #[link_name = "hk_log2"]
    pub safe fn log2(x: f64) -> f64;
    #[link_name = "hk_log10"]
    pub safe fn log10(x: f64) -> f64;
    #[link_name = "hk_cbrt"]
    pub safe fn cbrt(x: f64) -> f64;
    #[link_name = "hk_atan2"]
    pub safe fn atan2(y: f64, x: f64) -> f64;
    #[link_name = "hk_pow"]
    pub safe fn pow(x: f64, y: f64) -> f64;
    #[link_name = "hk_hypot"]
    pub safe fn hypot(x: f64, y: f64) -> f64;
}

/// The maths methods of `f64` and `f32`, calculated by this library.
/// An `f32` is calculated as `f64` and rounded once.
pub trait ExactMaths: Copy {
    fn exact_sin(self) -> Self;
    fn exact_cos(self) -> Self;
    fn exact_tan(self) -> Self;
    fn exact_asin(self) -> Self;
    fn exact_acos(self) -> Self;
    fn exact_atan(self) -> Self;
    fn exact_exp(self) -> Self;
    fn exact_ln(self) -> Self;
    fn exact_log10(self) -> Self;
    fn exact_cbrt(self) -> Self;
    fn exact_sin_cos(self) -> (Self, Self);
    fn exact_atan2(self, x: Self) -> Self;
    fn exact_powf(self, exponent: Self) -> Self;
    fn exact_hypot(self, other: Self) -> Self;
}

macro_rules! exact_maths {
    ($float:ty: $($method:ident = $function:ident),+; $($pair:ident = $two:ident),+) => {
        impl ExactMaths for $float {
            $(fn $method(self) -> Self {
                $function(self.into()) as $float
            })+
            $(fn $pair(self, other: Self) -> Self {
                $two(self.into(), other.into()) as $float
            })+
            fn exact_sin_cos(self) -> (Self, Self) {
                (self.exact_sin(), self.exact_cos())
            }
        }
    };
    ($($float:ty),+) => {$(
        exact_maths!($float:
            exact_sin = sin, exact_cos = cos, exact_tan = tan,
            exact_asin = asin, exact_acos = acos, exact_atan = atan,
            exact_exp = exp, exact_ln = log, exact_log10 = log10, exact_cbrt = cbrt;
            exact_atan2 = atan2, exact_powf = pow, exact_hypot = hypot
        );
    )+};
}

exact_maths!(f64, f32);

#[cfg(test)]
mod tests {
    use super::*;

    const VALUES: u64 = 1_000_000;

    // SAFETY: the same functions as processors without fused multiply-add run them.
    #[cfg(target_arch = "x86_64")]
    unsafe extern "C" {
        safe fn hk_sin_base(x: f64) -> f64;
        safe fn hk_cos_base(x: f64) -> f64;
        safe fn hk_tan_base(x: f64) -> f64;
        safe fn hk_asin_base(x: f64) -> f64;
        safe fn hk_acos_base(x: f64) -> f64;
        safe fn hk_atan_base(x: f64) -> f64;
        safe fn hk_sinh_base(x: f64) -> f64;
        safe fn hk_cosh_base(x: f64) -> f64;
        safe fn hk_tanh_base(x: f64) -> f64;
        safe fn hk_exp_base(x: f64) -> f64;
        safe fn hk_log_base(x: f64) -> f64;
        safe fn hk_log2_base(x: f64) -> f64;
        safe fn hk_log10_base(x: f64) -> f64;
        safe fn hk_cbrt_base(x: f64) -> f64;
        safe fn hk_atan2_base(y: f64, x: f64) -> f64;
        safe fn hk_pow_base(x: f64, y: f64) -> f64;
        safe fn hk_hypot_base(x: f64, y: f64) -> f64;
    }

    type Unary = extern "C" fn(f64) -> f64;
    type Binary = extern "C" fn(f64, f64) -> f64;

    #[cfg(target_arch = "x86_64")]
    macro_rules! variants {
        ($name:ident, $base:ident) => {
            [$name, $base]
        };
    }
    #[cfg(not(target_arch = "x86_64"))]
    macro_rules! variants {
        ($name:ident, $base:ident) => {
            [$name, $name]
        };
    }

    const UNARY: [(&str, [Unary; 2], u64); 14] = [
        ("sin", variants!(sin, hk_sin_base), 0xAF35_7718_43EC_B847),
        ("cos", variants!(cos, hk_cos_base), 0x1B7E_FBD1_440E_DAD4),
        ("tan", variants!(tan, hk_tan_base), 0x5D1D_852A_BB7C_8E94),
        ("asin", variants!(asin, hk_asin_base), 0x4475_99ED_8F5A_1CC8),
        ("acos", variants!(acos, hk_acos_base), 0x6386_B2E0_9A04_2B70),
        ("atan", variants!(atan, hk_atan_base), 0xFC1C_F8BF_6059_5DD7),
        ("sinh", variants!(sinh, hk_sinh_base), 0xEFF5_7EE0_50D9_113B),
        ("cosh", variants!(cosh, hk_cosh_base), 0x202A_CCB1_995B_1772),
        ("tanh", variants!(tanh, hk_tanh_base), 0x1398_5F2F_AA46_8C96),
        ("exp", variants!(exp, hk_exp_base), 0x35A6_D990_57AE_8BB5),
        ("log", variants!(log, hk_log_base), 0x5B59_5BA1_9CFC_33A5),
        ("log2", variants!(log2, hk_log2_base), 0xA561_8C0D_72F4_2CEE),
        (
            "log10",
            variants!(log10, hk_log10_base),
            0xC480_6D1E_8934_76B3,
        ),
        ("cbrt", variants!(cbrt, hk_cbrt_base), 0x97DD_6118_4F53_25A0),
    ];
    const BINARY: [(&str, [Binary; 2], u64); 3] = [
        (
            "atan2",
            variants!(atan2, hk_atan2_base),
            0xEF59_8BD8_A206_6EA7,
        ),
        ("pow", variants!(pow, hk_pow_base), 0x55CD_9EB5_B1C5_C345),
        (
            "hypot",
            variants!(hypot, hk_hypot_base),
            0x7E6B_C998_7FAA_2CA5,
        ),
    ];

    struct Inputs(u64);

    impl Inputs {
        fn value(&mut self, kind: u64) -> f64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let bits = mix(self.0);
            let fraction = (bits >> 11) as f64 / (1u64 << 53) as f64;
            match kind % 4 {
                0 => (bits >> 44) as f64 / 1000.0 - 500.0,
                1 => fraction * std::f64::consts::TAU,
                2 => fraction * 2.0 - 1.0,
                _ => f64::from_bits(bits),
            }
        }
    }

    fn mix(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn fingerprint(function: impl Fn(f64, f64) -> f64) -> u64 {
        let mut inputs = Inputs(859);
        (0..VALUES).fold(0, |hash, i| {
            let result = function(inputs.value(i), inputs.value(i / 4));
            let bits = if result.is_nan() {
                u64::MAX
            } else {
                result.to_bits()
            };
            mix(hash ^ bits).wrapping_add(i)
        })
    }

    #[test]
    fn results_have_the_same_bits_on_every_system_and_processor() {
        let unary = UNARY.map(|(name, variants, expected)| {
            let run = move || variants.map(|f| fingerprint(|x, _| f(x)));
            (name, std::thread::spawn(run), expected)
        });
        let binary = BINARY.map(|(name, variants, expected)| {
            let run = move || variants.map(|f| fingerprint(|x, y| f(x, y)));
            (name, std::thread::spawn(run), expected)
        });
        let wrong: Vec<_> = unary
            .into_iter()
            .chain(binary)
            .filter_map(|(name, run, expected)| {
                let found = run.join().expect("fingerprint");
                (found != [expected; 2]).then(|| format!("{name}: {found:#018x?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
