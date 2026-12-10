/// A frame box-averaged down for FrameBatch: one luma byte per pixel, or BGRA, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shrunk {
    pub width: i32,
    pub height: i32,
    pub bytes: Vec<u8>,
}

/// Box-averages a top-down BGRA picture until its longer edge is at most `max_edge`; a smaller picture keeps its size.
/// Luma is BT.601's weights on each box's averages. These are `video.frames`' bytes, as `core::shrinkFrame` makes them.
pub fn shrink_frame(
    bgra: &[u8],
    width: i32,
    height: i32,
    stride: usize,
    max_edge: i32,
    luma: bool,
) -> Shrunk {
    let edge = width.max(height);
    let scaled = |side: i32| {
        if edge <= max_edge {
            side
        } else {
            ((i64::from(side) * i64::from(max_edge) + i64::from(edge / 2)) / i64::from(edge)).max(1)
                as i32
        }
    };
    let (w, h) = (scaled(width), scaled(height));
    let channels = if luma { 1 } else { 4 };
    let mut bytes = vec![0; w as usize * h as usize * channels];
    let span = |at: i32, out: i32, of: i32| {
        let start = (i64::from(at) * i64::from(of) / i64::from(out)) as usize;
        let end = (i64::from(at + 1) * i64::from(of) / i64::from(out)) as usize;
        (start, end.max(start + 1))
    };
    for y in 0..h {
        let (y0, y1) = span(y, h, height);
        for x in 0..w {
            let (x0, x1) = span(x, w, width);
            let mut sum = [0i64; 4];
            for row in bgra[y0 * stride..].chunks(stride).take(y1 - y0) {
                for pixel in row[x0 * 4..x1 * 4].as_chunks::<4>().0 {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += i64::from(*value);
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as i64;
            let at = y as usize * w as usize + x as usize;
            if luma {
                let [b, g, r, _] = sum;
                bytes[at] = (((77 * r + 150 * g + 29 * b) / count + 128) >> 8) as u8;
            } else {
                for (c, total) in sum.iter().enumerate() {
                    bytes[at * 4 + c] = ((total + count / 2) / count) as u8;
                }
            }
        }
    }
    Shrunk {
        width: w,
        height: h,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: i32, height: i32, stride: usize) -> Vec<u8> {
        let mut out = vec![0xEE; stride * height as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let p = &mut out[y * stride + x * 4..][..4];
                p.copy_from_slice(&[(x * 7) as u8, (y * 11) as u8, (x * y) as u8, 255]);
            }
        }
        out
    }

    #[test]
    fn a_picture_within_the_edge_keeps_its_size_and_pixels() {
        let pixels = gradient(3, 2, 16);
        let shrunk = shrink_frame(&pixels, 3, 2, 16, 8, false);
        assert_eq!((shrunk.width, shrunk.height), (3, 2));
        assert_eq!(&shrunk.bytes[4..8], &pixels[4..8]);
        assert_eq!(&shrunk.bytes[12..16], &pixels[16..20]);
    }

    #[test]
    fn the_longer_edge_shrinks_to_the_limit_with_rounding_and_at_least_one_pixel() {
        let pixels = gradient(100, 3, 400);
        let shrunk = shrink_frame(&pixels, 100, 3, 400, 10, true);
        assert_eq!((shrunk.width, shrunk.height), (10, 1));
        assert_eq!(shrunk.bytes.len(), 10);
    }

    #[test]
    fn luma_is_bt601_on_the_box_average() {
        let pixels = [10, 20, 30, 255, 30, 40, 50, 255];
        let shrunk = shrink_frame(&pixels, 2, 1, 8, 1, true);
        assert_eq!((shrunk.width, shrunk.height), (1, 1));
        let (b, g, r) = (40i64, 60, 80);
        assert_eq!(
            i64::from(shrunk.bytes[0]),
            ((77 * r + 150 * g + 29 * b) / 2 + 128) >> 8
        );
    }

    #[test]
    fn bgra_averages_round_half_up() {
        let pixels = [1, 2, 3, 4, 2, 3, 4, 5];
        let shrunk = shrink_frame(&pixels, 2, 1, 8, 1, false);
        assert_eq!(shrunk.bytes, vec![2, 3, 4, 5]);
    }
}
