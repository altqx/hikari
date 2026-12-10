#![forbid(unsafe_code)]

pub const LEVEL0_BLOCK: usize = 256;
pub const LEVEL1_FACTOR: usize = 16;
pub const LEVEL2_FACTOR: usize = 16;
pub const LEVEL1_BLOCK: usize = LEVEL0_BLOCK * LEVEL1_FACTOR;
pub const LEVEL2_BLOCK: usize = LEVEL1_BLOCK * LEVEL2_FACTOR;

pub const FORMAT_VERSION: u32 = 1;
pub const HEADER_LEN: usize = 64;
const MAGIC: &[u8; 8] = b"HKPEAK\0\0";
const MAX_L0_BLOCKS: usize = 64_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeakHeader {
    pub version: u32,
    pub path_hash: u64,
    pub track: i32,
    pub delay_frames: i64,
    pub sample_rate: i32,
    pub channels: i32,
    pub sample_count: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeakRange {
    pub lo: i16,
    pub hi: i16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeakPyramid {
    samples: i64,
    l0_lo: Vec<i16>,
    l0_hi: Vec<i16>,
    l1_lo: Vec<i16>,
    l1_hi: Vec<i16>,
    l2_lo: Vec<i16>,
    l2_hi: Vec<i16>,
}

pub fn path_hash(path: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in path.as_bytes() {
        let normalized = if byte == b'\\' { b'/' } else { byte };
        hash ^= u64::from(normalized);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn fnv1a_32(prefix: &[u8], payload: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in prefix.iter().chain(payload.iter()) {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn scan_mono(samples: &[i16], lo: &mut i16, hi: &mut i16) {
    let mut mn = *lo;
    let mut mx = *hi;
    for &s in samples {
        if s < mn {
            mn = s;
        }
        if s > mx {
            mx = s;
        }
    }
    *lo = mn;
    *hi = mx;
}

fn scan_stereo(interleaved: &[i16], lo: &mut i16, hi: &mut i16) {
    let mut mn = *lo;
    let mut mx = *hi;
    for &[left, right] in interleaved.as_chunks::<2>().0 {
        let s = ((i32::from(left) + i32::from(right)) / 2) as i16;
        if s < mn {
            mn = s;
        }
        if s > mx {
            mx = s;
        }
    }
    *lo = mn;
    *hi = mx;
}

fn scan_multi(interleaved: &[i16], channels: usize, lo: &mut i16, hi: &mut i16) {
    let mut mn = *lo;
    let mut mx = *hi;
    let ch = channels as i64;
    for frame in interleaved.chunks_exact(channels) {
        let mut sum: i64 = 0;
        for &v in frame {
            sum += i64::from(v);
        }
        let s = (sum / ch) as i16;
        if s < mn {
            mn = s;
        }
        if s > mx {
            mx = s;
        }
    }
    *lo = mn;
    *hi = mx;
}

fn first_interleaved(interleaved: &[i16], channels: usize) -> i16 {
    if channels == 2 {
        return ((i32::from(interleaved[0]) + i32::from(interleaved[1])) / 2) as i16;
    }
    let mut sum: i64 = 0;
    for &v in &interleaved[..channels] {
        sum += i64::from(v);
    }
    (sum / (channels as i64)) as i16
}

fn expected_l0_blocks(samples: i64) -> Option<usize> {
    if samples < 0 {
        return None;
    }
    if samples == 0 {
        return Some(0);
    }
    let blocks = (samples as u64).div_ceil(LEVEL0_BLOCK as u64);
    let blocks = usize::try_from(blocks).ok()?;
    (blocks <= MAX_L0_BLOCKS).then_some(blocks)
}

impl PeakPyramid {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn samples(&self) -> i64 {
        self.samples
    }

    pub fn level0_len(&self) -> usize {
        self.l0_lo.len()
    }

    pub fn level1_len(&self) -> usize {
        self.l1_lo.len()
    }

    pub fn level2_len(&self) -> usize {
        self.l2_lo.len()
    }

    pub fn clear(&mut self) {
        self.samples = 0;
        self.l0_lo.clear();
        self.l0_hi.clear();
        self.l1_lo.clear();
        self.l1_hi.clear();
        self.l2_lo.clear();
        self.l2_hi.clear();
    }

    pub fn append_mono(&mut self, mut samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        let added = i64::try_from(samples.len()).unwrap_or(i64::MAX);
        if self.samples.checked_add(added).is_none() {
            return;
        }
        let Some(final_l0) = expected_l0_blocks(self.samples + added) else {
            return;
        };
        self.reserve_for(final_l0);

        let rem = (self.samples as usize) % LEVEL0_BLOCK;
        if rem > 0 {
            let take = samples.len().min(LEVEL0_BLOCK - rem);
            let idx = self.l0_lo.len() - 1;
            let mut lo = self.l0_lo[idx];
            let mut hi = self.l0_hi[idx];
            scan_mono(&samples[..take], &mut lo, &mut hi);
            self.l0_lo[idx] = lo;
            self.l0_hi[idx] = hi;
            self.propagate_upper(idx, lo, hi);
            samples = &samples[take..];
            self.samples += take as i64;
        }

        for chunk in samples.chunks(LEVEL0_BLOCK) {
            let mut lo = chunk[0];
            let mut hi = chunk[0];
            scan_mono(&chunk[1..], &mut lo, &mut hi);
            self.push_l0(lo, hi);
            self.samples += chunk.len() as i64;
        }
    }

    pub fn append_interleaved(&mut self, interleaved: &[i16], channels: i32) {
        if channels <= 0 || interleaved.is_empty() {
            return;
        }
        let ch = channels as usize;
        if ch == 1 {
            self.append_mono(interleaved);
            return;
        }
        let frames = interleaved.len() / ch;
        if frames == 0 {
            return;
        }
        let added = i64::try_from(frames).unwrap_or(i64::MAX);
        if self.samples.checked_add(added).is_none() {
            return;
        }
        let Some(final_l0) = expected_l0_blocks(self.samples + added) else {
            return;
        };
        self.reserve_for(final_l0);

        let mut slice = &interleaved[..frames * ch];
        let rem = (self.samples as usize) % LEVEL0_BLOCK;
        if rem > 0 {
            let take = frames.min(LEVEL0_BLOCK - rem);
            let idx = self.l0_lo.len() - 1;
            let mut lo = self.l0_lo[idx];
            let mut hi = self.l0_hi[idx];
            let part = &slice[..take * ch];
            if ch == 2 {
                scan_stereo(part, &mut lo, &mut hi);
            } else {
                scan_multi(part, ch, &mut lo, &mut hi);
            }
            self.l0_lo[idx] = lo;
            self.l0_hi[idx] = hi;
            self.propagate_upper(idx, lo, hi);
            slice = &slice[take * ch..];
            self.samples += take as i64;
        }

        let block_elems = LEVEL0_BLOCK * ch;
        for chunk in slice.chunks(block_elems) {
            let block_frames = chunk.len() / ch;
            let mut lo = first_interleaved(chunk, ch);
            let mut hi = lo;
            let rest = &chunk[ch..];
            if ch == 2 {
                scan_stereo(rest, &mut lo, &mut hi);
            } else {
                scan_multi(rest, ch, &mut lo, &mut hi);
            }
            self.push_l0(lo, hi);
            self.samples += block_frames as i64;
        }
    }

    pub fn range(&self, mut first: i64, count: i64) -> Option<PeakRange> {
        if first < 0 {
            first = 0;
        }
        if first >= self.samples || count <= 0 || self.l0_lo.is_empty() {
            return None;
        }
        let last_sample = first.saturating_add(count - 1).min(self.samples - 1);
        let begin = (first / LEVEL0_BLOCK as i64) as usize;
        let end = (((last_sample / LEVEL0_BLOCK as i64) as usize) + 1).min(self.l0_lo.len());
        if begin >= end {
            return None;
        }

        let mut lo = i16::MAX;
        let mut hi = i16::MIN;
        let mut cur = begin;

        let l1_aligned_begin = cur.div_ceil(LEVEL1_FACTOR) * LEVEL1_FACTOR;
        let head0_end = l1_aligned_begin.min(end);
        self.fold_l0(cur, head0_end, &mut lo, &mut hi);
        cur = head0_end;

        if cur < end {
            let l1_end_blocks = end / LEVEL1_FACTOR;
            let mut cur_l1 = cur / LEVEL1_FACTOR;
            if cur_l1 < l1_end_blocks {
                let l2_aligned_l1 = cur_l1.div_ceil(LEVEL2_FACTOR) * LEVEL2_FACTOR;
                let head1_end = l2_aligned_l1.min(l1_end_blocks);
                self.fold_l1(cur_l1, head1_end, &mut lo, &mut hi);
                cur_l1 = head1_end;

                let l2_end_blocks = l1_end_blocks / LEVEL2_FACTOR;
                let cur_l2 = cur_l1 / LEVEL2_FACTOR;
                if cur_l2 < l2_end_blocks {
                    self.fold_l2(cur_l2, l2_end_blocks, &mut lo, &mut hi);
                    cur_l1 = l2_end_blocks * LEVEL2_FACTOR;
                }

                self.fold_l1(cur_l1, l1_end_blocks, &mut lo, &mut hi);
                cur = l1_end_blocks * LEVEL1_FACTOR;
            }
            self.fold_l0(cur, end, &mut lo, &mut hi);
        }

        Some(PeakRange { lo, hi })
    }

    pub fn encode(&self, header: &PeakHeader) -> Option<Vec<u8>> {
        let l0_len = u32::try_from(self.l0_lo.len()).ok()?;
        let payload_len = self.l0_lo.len().checked_mul(4)?;
        let total_len = HEADER_LEN.checked_add(payload_len)?;
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&header.channels.to_le_bytes());
        out.extend_from_slice(&header.path_hash.to_le_bytes());
        out.extend_from_slice(&header.track.to_le_bytes());
        out.extend_from_slice(&header.sample_rate.to_le_bytes());
        out.extend_from_slice(&header.delay_frames.to_le_bytes());
        out.extend_from_slice(&header.sample_count.to_le_bytes());
        out.extend_from_slice(&self.samples.to_le_bytes());
        out.extend_from_slice(&l0_len.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        for (&lo, &hi) in self.l0_lo.iter().zip(self.l0_hi.iter()) {
            out.extend_from_slice(&lo.to_le_bytes());
            out.extend_from_slice(&hi.to_le_bytes());
        }
        let checksum = fnv1a_32(&out[..60], &out[HEADER_LEN..]);
        out[60..64].copy_from_slice(&checksum.to_le_bytes());
        Some(out)
    }

    pub fn decode(bytes: &[u8], expected: &PeakHeader) -> Option<Self> {
        if bytes.len() < HEADER_LEN || &bytes[0..8] != MAGIC {
            return None;
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
        if version != FORMAT_VERSION {
            return None;
        }
        if expected.version != 0 && expected.version != FORMAT_VERSION {
            return None;
        }
        let channels = i32::from_le_bytes(bytes[12..16].try_into().ok()?);
        let path_hash = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
        let track = i32::from_le_bytes(bytes[24..28].try_into().ok()?);
        let sample_rate = i32::from_le_bytes(bytes[28..32].try_into().ok()?);
        let delay_frames = i64::from_le_bytes(bytes[32..40].try_into().ok()?);
        let sample_count = i64::from_le_bytes(bytes[40..48].try_into().ok()?);
        let samples = i64::from_le_bytes(bytes[48..56].try_into().ok()?);
        let l0_len = u32::from_le_bytes(bytes[56..60].try_into().ok()?) as usize;
        let stored_checksum = u32::from_le_bytes(bytes[60..64].try_into().ok()?);

        if channels <= 0
            || sample_rate <= 0
            || sample_count < 0
            || samples != sample_count
            || channels != expected.channels
            || path_hash != expected.path_hash
            || track != expected.track
            || sample_rate != expected.sample_rate
            || delay_frames != expected.delay_frames
            || sample_count != expected.sample_count
        {
            return None;
        }

        let expected_l0 = expected_l0_blocks(samples)?;
        if l0_len != expected_l0 {
            return None;
        }
        let payload_len = l0_len.checked_mul(4)?;
        let expected_bytes = HEADER_LEN.checked_add(payload_len)?;
        if bytes.len() != expected_bytes {
            return None;
        }
        if fnv1a_32(&bytes[..60], &bytes[HEADER_LEN..]) != stored_checksum {
            return None;
        }

        let mut pyramid = Self::new();
        pyramid.samples = samples;
        pyramid.reserve_for(l0_len);
        for &[b0, b1, b2, b3] in bytes[HEADER_LEN..].as_chunks::<4>().0 {
            let lo = i16::from_le_bytes([b0, b1]);
            let hi = i16::from_le_bytes([b2, b3]);
            if lo > hi {
                return None;
            }
            pyramid.push_l0(lo, hi);
        }
        Some(pyramid)
    }

    fn reserve_for(&mut self, l0_blocks: usize) {
        self.l0_lo
            .reserve(l0_blocks.saturating_sub(self.l0_lo.len()));
        self.l0_hi
            .reserve(l0_blocks.saturating_sub(self.l0_hi.len()));
        let l1_blocks = l0_blocks.div_ceil(LEVEL1_FACTOR);
        self.l1_lo
            .reserve(l1_blocks.saturating_sub(self.l1_lo.len()));
        self.l1_hi
            .reserve(l1_blocks.saturating_sub(self.l1_hi.len()));
        let l2_blocks = l1_blocks.div_ceil(LEVEL2_FACTOR);
        self.l2_lo
            .reserve(l2_blocks.saturating_sub(self.l2_lo.len()));
        self.l2_hi
            .reserve(l2_blocks.saturating_sub(self.l2_hi.len()));
    }

    fn push_l0(&mut self, lo: i16, hi: i16) {
        let idx = self.l0_lo.len();
        self.l0_lo.push(lo);
        self.l0_hi.push(hi);
        self.propagate_upper(idx, lo, hi);
    }

    fn propagate_upper(&mut self, l0_idx: usize, lo: i16, hi: i16) {
        let l1_idx = l0_idx / LEVEL1_FACTOR;
        if l1_idx == self.l1_lo.len() {
            self.l1_lo.push(lo);
            self.l1_hi.push(hi);
        } else {
            if lo < self.l1_lo[l1_idx] {
                self.l1_lo[l1_idx] = lo;
            }
            if hi > self.l1_hi[l1_idx] {
                self.l1_hi[l1_idx] = hi;
            }
        }
        let l2_idx = l1_idx / LEVEL2_FACTOR;
        if l2_idx == self.l2_lo.len() {
            self.l2_lo.push(lo);
            self.l2_hi.push(hi);
        } else {
            if lo < self.l2_lo[l2_idx] {
                self.l2_lo[l2_idx] = lo;
            }
            if hi > self.l2_hi[l2_idx] {
                self.l2_hi[l2_idx] = hi;
            }
        }
    }

    fn fold_l0(&self, begin: usize, end: usize, lo: &mut i16, hi: &mut i16) {
        for i in begin..end {
            if self.l0_lo[i] < *lo {
                *lo = self.l0_lo[i];
            }
            if self.l0_hi[i] > *hi {
                *hi = self.l0_hi[i];
            }
        }
    }

    fn fold_l1(&self, begin: usize, end: usize, lo: &mut i16, hi: &mut i16) {
        for i in begin..end {
            if self.l1_lo[i] < *lo {
                *lo = self.l1_lo[i];
            }
            if self.l1_hi[i] > *hi {
                *hi = self.l1_hi[i];
            }
        }
    }

    fn fold_l2(&self, begin: usize, end: usize, lo: &mut i16, hi: &mut i16) {
        for i in begin..end {
            if self.l2_lo[i] < *lo {
                *lo = self.l2_lo[i];
            }
            if self.l2_hi[i] > *hi {
                *hi = self.l2_hi[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brute_l0_range(p: &PeakPyramid, first: i64, count: i64) -> Option<PeakRange> {
        let first = first.max(0);
        if first >= p.samples || count <= 0 || p.l0_lo.is_empty() {
            return None;
        }
        let last = first.saturating_add(count - 1).min(p.samples - 1);
        let b = (first / LEVEL0_BLOCK as i64) as usize;
        let e = (((last / LEVEL0_BLOCK as i64) as usize) + 1).min(p.l0_lo.len());
        let lo = *p.l0_lo[b..e].iter().min()?;
        let hi = *p.l0_hi[b..e].iter().max()?;
        Some(PeakRange { lo, hi })
    }

    #[test]
    fn pyramid_range_matches_l0_across_all_three_levels() {
        let total = LEVEL2_BLOCK * 3 + LEVEL1_BLOCK * 5 + 777;
        let mut samples = Vec::with_capacity(total);
        let mut state: u64 = 0x1234_5678_9abc_def0;
        for _ in 0..total {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            samples.push((state >> 48) as i16);
        }

        let mut p = PeakPyramid::new();
        let chunks = [1usize, 7, 255, 256, 257, 4095, 4096, 65537, 100000];
        let mut pos = 0;
        let mut ci = 0;
        while pos < samples.len() {
            let n = chunks[ci % chunks.len()].min(samples.len() - pos);
            p.append_mono(&samples[pos..pos + n]);
            pos += n;
            ci += 1;
        }
        assert_eq!(p.samples(), total as i64);
        assert!(p.level2_len() >= 4);

        let queries = [
            (-50, 100),
            (0, 1),
            (0, total as i64),
            (0, i64::MAX),
            (255, 2),
            (4095, 3),
            (65535, 3),
            (256 * 15, 256 * 30),
            (256 * 255, 256 * 520),
            (LEVEL2_BLOCK as i64 - 10, (LEVEL2_BLOCK * 2 + 1234) as i64),
            ((total - 10) as i64, 500),
            (total as i64, 10),
            (100, 0),
            (100, -5),
        ];
        for (first, count) in queries {
            assert_eq!(
                p.range(first, count),
                brute_l0_range(&p, first, count),
                "mismatch for ({first}, {count})"
            );
        }
    }

    #[test]
    fn stereo_and_multi_channel_downmix_match_truncating_division() {
        let stereo: [i16; 10] = [
            -1,
            0,
            i16::MIN,
            i16::MIN,
            i16::MAX,
            i16::MAX,
            -3,
            2,
            100,
            -50,
        ];
        let mut p = PeakPyramid::new();
        p.append_interleaved(&stereo[..4], 2);
        p.append_interleaved(&stereo[4..], 2);
        assert_eq!(p.samples(), 5);
        assert_eq!(
            p.range(0, 5),
            Some(PeakRange {
                lo: i16::MIN,
                hi: i16::MAX
            })
        );

        let mut single = PeakPyramid::new();
        single.append_interleaved(&[-1, 0], 2);
        assert_eq!(single.range(0, 1), Some(PeakRange { lo: 0, hi: 0 }));

        let mut ignored = PeakPyramid::new();
        ignored.append_interleaved(&[100, 200], 0);
        ignored.append_interleaved(&[100, 200], -2);
        assert_eq!(ignored.samples(), 0);
    }

    #[test]
    fn encode_decode_roundtrip_and_rejection() {
        let mut p = PeakPyramid::new();
        let data: Vec<i16> = (0..10_000)
            .map(|i| ((i * 97) % 65535 - 32768) as i16)
            .collect();
        p.append_mono(&data);
        let header = PeakHeader {
            version: FORMAT_VERSION,
            path_hash: path_hash("/media/show/ep01.mkv"),
            track: 1,
            delay_frames: -4800,
            sample_rate: 48_000,
            channels: 2,
            sample_count: data.len() as i64,
        };
        let bytes = p.encode(&header).expect("encode succeeds");
        let decoded = PeakPyramid::decode(&bytes, &header).expect("decode succeeds");
        assert_eq!(decoded, p);

        let mut wrong_track = header;
        wrong_track.track = 2;
        assert!(PeakPyramid::decode(&bytes, &wrong_track).is_none());

        let mut flipped = bytes.clone();
        flipped[HEADER_LEN + 1] ^= 0x01;
        assert!(PeakPyramid::decode(&flipped, &header).is_none());

        assert!(PeakPyramid::decode(&bytes[..bytes.len() - 1], &header).is_none());

        let mut inverted = bytes.clone();
        inverted[HEADER_LEN..HEADER_LEN + 2].copy_from_slice(&100i16.to_le_bytes());
        inverted[HEADER_LEN + 2..HEADER_LEN + 4].copy_from_slice(&(-100i16).to_le_bytes());
        let sum = fnv1a_32(&inverted[..60], &inverted[HEADER_LEN..]);
        inverted[60..64].copy_from_slice(&sum.to_le_bytes());
        assert!(PeakPyramid::decode(&inverted, &header).is_none());
    }

    #[test]
    fn path_hash_normalizes_separators() {
        assert_eq!(
            path_hash("C:\\Videos\\Episode\\ep01.mkv"),
            path_hash("C:/Videos/Episode/ep01.mkv")
        );
    }
}
