use crate::frame::IndexedFrame;
use crate::overlay::OverlayFrame;

pub fn video_volume_key_step(volume: i32, up: bool) -> Option<i32> {
    let pos = volume + if up { 2 } else { -2 };
    let ok = if up { pos < 1 } else { pos > -91 };
    ok.then_some(pos)
}

pub fn video_volume_wheel_step(volume: i32, steps: i32) -> Option<i32> {
    let mut pos = volume + steps * 3;
    if pos + 3 > 0 {
        pos = 0;
    }
    if pos - 3 < -86 {
        pos = -86;
    }
    (-86..=0).contains(&pos).then_some(pos)
}

pub fn video_volume_gain(volume: i32) -> f64 {
    let db = -f64::from(volume * volume) / 100.0;
    10.0_f64.powf(db / 20.0)
}

pub fn aspect_slider_value(aspect_ratio: f32) -> i32 {
    (aspect_ratio * 700_000.0) as i32
}

pub fn aspect_from_slider(value: i32) -> f32 {
    value as f32 / 700_000.0
}

pub fn aspect_label_number(aspect_ratio: f32) -> String {
    format!("{:5.3}", 1.0_f32 / aspect_ratio)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnapshotImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

pub fn snapshot_image(frame: &IndexedFrame, overlay: Option<&OverlayFrame>) -> SnapshotImage {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut rgb = Vec::with_capacity(w * h * 3);
    let blend = overlay
        .filter(|o| !o.empty && o.width == frame.width as i32 && o.height == frame.height as i32);
    for y in 0..h {
        let src = &frame.bgra[y * frame.stride..];
        let over = blend.map(|o| &o.pixels.as_slice()[y * o.stride..]);
        for x in 0..w {
            let mut b = i32::from(src[x * 4]);
            let mut g = i32::from(src[x * 4 + 1]);
            let mut r = i32::from(src[x * 4 + 2]);
            if let Some(ov) = over {
                let q = &ov[x * 4..x * 4 + 4];
                let inv = 255 - i32::from(q[3]);
                b = i32::from(q[0]) + (b * inv + 127) / 255;
                g = i32::from(q[1]) + (g * inv + 127) / 255;
                r = i32::from(q[2]) + (r * inv + 127) / 255;
            }
            rgb.push(r.min(255) as u8);
            rgb.push(g.min(255) as u8);
            rgb.push(b.min(255) as u8);
        }
    }
    SnapshotImage {
        width: frame.width,
        height: frame.height,
        rgb,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubtitlesImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn subtitles_image(overlay: &OverlayFrame) -> SubtitlesImage {
    let w = overlay.width.max(0) as usize;
    let h = overlay.height.max(0) as usize;
    let mut rgba = vec![0u8; w * h * 4];
    if overlay.empty {
        return SubtitlesImage {
            width: w as u32,
            height: h as u32,
            rgba,
        };
    }
    let src_all = overlay.pixels.as_slice();
    for y in 0..h {
        let src = &src_all[y * overlay.stride..];
        let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let q = &src[x * 4..x * 4 + 4];
            let alpha = i32::from(q[3]);
            if alpha == 0 {
                continue;
            }
            let straight = |c: u8| ((i32::from(c) * 255 + alpha / 2) / alpha).min(255) as u8;
            dst[x * 4] = straight(q[2]);
            dst[x * 4 + 1] = straight(q[1]);
            dst[x * 4 + 2] = straight(q[0]);
            dst[x * 4 + 3] = q[3];
        }
    }
    SubtitlesImage {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

fn file_name(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or(path, |i| &path[i + 1..])
}

fn without_extension(path: &str) -> &str {
    match file_name(path).rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => &path[..path.len() - extension.len() - 1],
        _ => path,
    }
}

fn snapshot_number_of(name: &str, stem: &str) -> i32 {
    if name.len() <= stem.len() + 1
        || !name.starts_with(stem)
        || name.as_bytes()[stem.len()] != b'_'
    {
        return 0;
    }
    let rest = &name[stem.len() + 1..];
    let end = rest
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    if end == 0 || end >= rest.len() || rest.as_bytes()[end] != b'_' {
        return 0;
    }
    rest[..end].parse::<i32>().unwrap_or(0)
}

pub fn next_snapshot_number(video_path: &str, paths: &[String]) -> i32 {
    let stem = without_extension(file_name(video_path));
    let mut nums: Vec<i32> = paths
        .iter()
        .filter_map(|p| {
            let n = snapshot_number_of(file_name(p), stem);
            (n > 0).then_some(n)
        })
        .collect();
    nums.sort_unstable();
    let mut num = 1;
    for n in nums {
        if num == n {
            num += 1;
        } else if num < n {
            break;
        }
    }
    num
}

pub fn snapshot_path(video_path: &str, number: i32, ms: i32) -> String {
    let sec = ms / 1000;
    let min = ms / 60_000;
    let hours = ms / 3_600_000;
    let base = without_extension(video_path);
    format!(
        "{base}_{number}_{hours:02};{:02};{:02},{:03}.png",
        min % 60,
        sec % 60,
        ms % 1000
    )
}

pub fn next_snapshot_path(
    video_path: &str,
    paths: &[String],
    ms: i32,
    exists: impl Fn(&str) -> bool,
) -> String {
    let mut number = next_snapshot_number(video_path, paths);
    loop {
        let candidate = snapshot_path(video_path, number, ms);
        if !exists(&candidate) {
            return candidate;
        }
        number += 1;
    }
}
