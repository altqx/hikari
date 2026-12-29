/// Three 0..=255 channels used by the legacy RGB/HSL/HSV conversions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Channels {
    pub a: u8,
    pub b: u8,
    pub c: u8,
}

impl Channels {
    pub const fn new(a: u8, b: u8, c: u8) -> Self {
        Self { a, b, c }
    }
}

const fn clip_colour_value(value: i32) -> u8 {
    if value < 0 {
        0
    } else if value > 255 {
        255
    } else {
        value as u8
    }
}

fn byte(value: i32) -> u8 {
    value as u8
}

/// Converts legacy 0..=255 HSL to RGB.
pub fn hsl_to_rgb(h_in: i32, s_in: i32, l_in: i32) -> Channels {
    if s_in == 0 {
        let l = byte(l_in);
        return Channels::new(l, l, l);
    }

    if l_in == 128 && s_in == 255 {
        match h_in {
            0 | 255 => return Channels::new(255, 0, 0),
            43 => return Channels::new(255, 255, 0),
            85 => return Channels::new(0, 255, 0),
            128 => return Channels::new(0, 255, 255),
            171 => return Channels::new(0, 0, 255),
            213 => return Channels::new(255, 0, 255),
            _ => {}
        }
    }

    let h = h_in as f32 / 255.0_f32;
    let s = s_in as f32 / 255.0_f32;
    let l = l_in as f32 / 255.0_f32;

    let temp2 = if (l as f64) < 0.5 {
        (l as f64 * (1.0 + s as f64)) as f32
    } else {
        l + s - l * s
    };
    let temp1 = 2.0_f32 * l - temp2;

    let mut temp3 = [h + 1.0_f32 / 3.0_f32, h, h - 1.0_f32 / 3.0_f32];
    if temp3[0] > 1.0_f32 {
        temp3[0] -= 1.0_f32;
    }
    if temp3[2] < 0.0_f32 {
        temp3[2] += 1.0_f32;
    }

    let channel = |t: f32| {
        if 6.0_f32 * t < 1.0_f32 {
            temp1 + (temp2 - temp1) * 6.0_f32 * t
        } else if 2.0_f32 * t < 1.0_f32 {
            temp2
        } else if 3.0_f32 * t < 2.0_f32 {
            temp1 + (temp2 - temp1) * ((2.0_f32 / 3.0_f32) - t) * 6.0_f32
        } else {
            temp1
        }
    };

    let r = channel(temp3[0]);
    let g = channel(temp3[1]);
    let b = channel(temp3[2]);
    Channels::new(
        clip_colour_value((r * 255.0_f32) as i32),
        clip_colour_value((g * 255.0_f32) as i32),
        clip_colour_value((b * 255.0_f32) as i32),
    )
}

/// Converts legacy 0..=255 HSV to RGB.
pub fn hsv_to_rgb(h_in: i32, s_in: i32, v_in: i32) -> Channels {
    if s_in == 255 {
        let v = byte(v_in);
        match h_in {
            0 | 255 => return Channels::new(v, 0, 0),
            43 => return Channels::new(v, v, 0),
            85 => return Channels::new(0, v, 0),
            128 => return Channels::new(0, v, v),
            171 => return Channels::new(0, 0, v),
            213 => return Channels::new(v, 0, v),
            _ => {}
        }
    }

    if s_in == 0 {
        let v = byte(v_in);
        return Channels::new(v, v, v);
    }

    let h = (h_in as u32).wrapping_mul(360);
    let s = clip_colour_value(s_in) as u32 * 256;
    let v = clip_colour_value(v_in) as u32 * 256;

    let hi = h / 60 / 256;
    let f = h / 60 - hi * 256;
    let p = v * (65535 - s) / 65536;
    let q = v * (65535 - (f * s) / 256) / 65536;
    let t = v * (65535 - ((255_u32.wrapping_sub(f)).wrapping_mul(s)) / 256) / 65536;

    let (r, g, b) = match hi {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };

    Channels::new(
        clip_colour_value((r / 256) as i32),
        clip_colour_value((g / 256) as i32),
        clip_colour_value((b / 256) as i32),
    )
}

/// Converts RGB to legacy 0..=255 HSL.
pub fn rgb_to_hsl(r_in: i32, g_in: i32, b_in: i32) -> Channels {
    let r = r_in as f32 / 255.0_f32;
    let g = g_in as f32 / 255.0_f32;
    let b = b_in as f32 / 255.0_f32;

    let maxrgb = r.max(g.max(b));
    let minrgb = r.min(g.min(b));
    let l = (minrgb + maxrgb) / 2.0_f32;

    let (mut h, s) = if minrgb == maxrgb {
        (0.0_f32, 0.0_f32)
    } else {
        let s = if (l as f64) < 0.5 {
            (maxrgb - minrgb) / (maxrgb + minrgb)
        } else {
            (maxrgb - minrgb) / (2.0_f32 - maxrgb - minrgb)
        };
        let h = if r == maxrgb {
            (g - b) / (maxrgb - minrgb)
        } else if g == maxrgb {
            (b - r) / (maxrgb - minrgb) + 2.0_f32
        } else {
            (r - g) / (maxrgb - minrgb) + 4.0_f32
        };
        (h, s)
    };

    if h < 0.0_f32 {
        h += 6.0_f32;
    }
    if h >= 6.0_f32 {
        h -= 6.0_f32;
    }

    Channels::new(
        clip_colour_value((h * 256.0_f32 / 6.0_f32) as i32),
        clip_colour_value((s * 255.0_f32) as i32),
        clip_colour_value((l * 255.0_f32) as i32),
    )
}

/// Converts RGB to legacy 0..=255 HSV.
pub fn rgb_to_hsv(r_in: i32, g_in: i32, b_in: i32) -> Channels {
    let r = r_in as f32 / 255.0_f32;
    let g = g_in as f32 / 255.0_f32;
    let b = b_in as f32 / 255.0_f32;

    let maxrgb = r.max(g.max(b));
    let minrgb = r.min(g.min(b));
    let v = maxrgb;
    let s = if maxrgb < 0.001_f32 {
        1.0_f32
    } else {
        (maxrgb - minrgb) / maxrgb
    };

    let mut h = if minrgb == maxrgb {
        0.0_f32
    } else if maxrgb == r {
        (g - b) / (maxrgb - minrgb)
    } else if maxrgb == g {
        (b - r) / (maxrgb - minrgb) + 2.0_f32
    } else {
        (r - g) / (maxrgb - minrgb) + 4.0_f32
    };

    if h < 0.0_f32 {
        h += 6.0_f32;
    }
    if h >= 6.0_f32 {
        h -= 6.0_f32;
    }

    Channels::new(
        clip_colour_value((h * 256.0_f32 / 6.0_f32) as i32),
        clip_colour_value((s * 255.0_f32) as i32),
        clip_colour_value((v * 255.0_f32) as i32),
    )
}

/// Converts legacy 0..=255 HSV to HSL.
pub fn hsv_to_hsl(h_in: i32, s_in: i32, v_in: i32) -> Channels {
    let p = v_in * (255 - s_in);
    let o_h = byte(h_in);
    let o_l = clip_colour_value((p + v_in * 255) / 255 / 2);
    let o_l_i = o_l as i32;
    let o_s = if o_l_i == 0 {
        byte(s_in)
    } else if o_l_i <= 128 {
        clip_colour_value((v_in * 255 - p) / (2 * o_l_i))
    } else {
        clip_colour_value((v_in * 255 - p) / (511 - 2 * o_l_i))
    };
    Channels::new(o_h, o_s, o_l)
}

/// Converts legacy 0..=255 HSL to HSV.
pub fn hsl_to_hsv(h_in: i32, s_in: i32, l_in: i32) -> Channels {
    let o_h = byte(h_in);
    if s_in == 0 {
        return Channels::new(o_h, 0, byte(l_in));
    }
    if l_in < 128 {
        Channels::new(
            o_h,
            byte(2 * 255 * s_in / (255 + s_in)),
            byte(l_in * (255 + s_in) / 255),
        )
    } else {
        let denom = l_in * 255 + s_in * 255 - l_in * s_in;
        Channels::new(
            o_h,
            byte(2 * 255 * s_in * (255 - l_in) / denom),
            byte(denom / 255),
        )
    }
}
