use hikari_ffms2::yuv_simd::{RawVideoFrame, video_frame_to_bgra, video_frame_to_ycbcr};
use hikari_helper_framing::{Decoder, Header, encode, kind};
use hikari_perf::bench::{BenchSpec, BenchUnit, BenchmarkResult, run_with_setup, write_report};
use hikari_perf::host;
use hikari_video::frame::{ColorRange, ColorSpace, IndexedFrame, PixelFormat, YcbcrPlanes};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as u32
    }
}

fn p010_frame(width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    let mut rng = Lcg::new(1682);
    let mut y = vec![0u8; width * height * 2];
    for chunk in y.as_chunks_mut::<2>().0 {
        let sample = ((rng.next_u32() & 0x3ff) << 6) as u16;
        chunk.copy_from_slice(&sample.to_le_bytes());
    }
    let mut uv = vec![0u8; width * (height / 2) * 2];
    for chunk in uv.as_chunks_mut::<2>().0 {
        let sample = ((rng.next_u32() & 0x3ff) << 6) as u16;
        chunk.copy_from_slice(&sample.to_le_bytes());
    }
    (y, uv)
}

fn bgra_payload(width: usize, height: usize) -> (Header, Vec<u8>) {
    let mut payload = vec![0u8; width * height * 4];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = i.wrapping_mul(31) as u8;
    }
    let header = Header {
        kind: kind::TERMINAL,
        code: 0,
        session: 1,
        run: 2,
        request: 3,
    };
    (header, payload)
}

fn resident_mib() -> f64 {
    #[cfg(target_os = "linux")]
    {
        use std::io::Read;
        let mut buf = [0u8; 128];
        if let Ok(mut file) = std::fs::File::open("/proc/self/statm")
            && let Ok(n) = file.read(&mut buf)
            && let Ok(statm) = std::str::from_utf8(&buf[..n])
            && let Some(pages) = statm
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u64>().ok())
        {
            return (pages as f64 * 4096.0) / 1_048_576.0;
        }
    }
    0.0
}

#[cfg(feature = "vcpkg")]
fn bench_media_fixture(fixture: &std::path::Path, results: &mut Vec<BenchmarkResult>) {
    use hikari_ffms2::Ffms2VideoDecoder;
    use hikari_video::frame::{FramePool, VideoDecoder};
    use hikari_video::playback::VideoSession;
    use std::cell::RefCell;
    use std::time::Instant;

    let dec = RefCell::new(Ffms2VideoDecoder::open(fixture, 0).expect("open fixture"));
    let frames = dec.borrow().metadata().frame_count.max(1);
    let next_frame = RefCell::new(0i64);
    let pool = RefCell::new(FramePool::new(4));
    let spec_step = BenchSpec::standard("backends.media.frame_1080p_step", BenchUnit::Us);
    results.push(
        run_with_setup(
            &spec_step,
            || {},
            |()| {
                let mut f_idx = next_frame.borrow_mut();
                let mut p = pool.borrow_mut();
                let f = dec
                    .borrow_mut()
                    .decode_frame(*f_idx, &mut p)
                    .expect("decode");
                black_box(f.pixel_bytes());
                p.recycle_frame(f);
                *f_idx = (*f_idx + 1) % frames;
            },
        )
        .expect("bench frame_1080p_step"),
    );

    let dec2 = Ffms2VideoDecoder::open(fixture, 0).expect("open fixture for seek");
    let now = Instant::now();
    let mut session = VideoSession::new(now);
    if let Some(renderer) = hikari_libass::try_new_renderer() {
        session.set_renderer(renderer);
    }
    let _ = session.set_subtitles(
        b"[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Sans,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:05:00.00,Default,,0,0,0,,{\\blur2}Seek benchmark line\n".to_vec(),
    );
    session.open_decoder(Box::new(dec2), now).expect("open");
    let count = session.frame_count().max(1) as u64;
    let session = RefCell::new(session);
    let rng = RefCell::new(Lcg::new(1682));
    let spec_seek = BenchSpec::standard("application.video.paused_seek_1080p", BenchUnit::Us);
    results.push(
        run_with_setup(
            &spec_seek,
            || {},
            |()| {
                let target = (u64::from(rng.borrow_mut().next_u32()) % count) as i64;
                let mut s = session.borrow_mut();
                let p = s.seek_frame(target, now).expect("seek");
                black_box(p.frame.index);
            },
        )
        .expect("bench paused_seek_1080p"),
    );
}

fn main() {
    let mut report_path: Option<PathBuf> = None;
    let mut fixture_path: Option<PathBuf> = None;
    let mut filter: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--report" {
            report_path = args.next().map(PathBuf::from);
        } else if arg == "--fixture" {
            fixture_path = args.next().map(PathBuf::from);
        } else if arg == "--filter" {
            filter = args.next();
        }
    }
    let want = |name: &str| filter.as_deref().is_none_or(|f| name.contains(f));

    let mut results = Vec::new();
    let (y4k, uv4k) = p010_frame(3840, 2160);
    let raw_4k = RawVideoFrame {
        format: PixelFormat::P010,
        width: 3840,
        height: 2160,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        planes: [&y4k, &uv4k, &[]],
        strides: [3840 * 2, 3840 * 2, 0],
    };

    if want("backends.video.p010_4k_to_planes") {
        let planes = std::cell::RefCell::new(YcbcrPlanes::default());
        let spec_planes = BenchSpec::standard("backends.video.p010_4k_to_planes", BenchUnit::Us);
        results.push(
            run_with_setup(
                &spec_planes,
                || {},
                |()| {
                    let mut p = planes.borrow_mut();
                    assert!(video_frame_to_ycbcr(&raw_4k, &mut p));
                    black_box(p.y[0]);
                },
            )
            .expect("bench p010_4k_to_planes"),
        );
    }

    if want("backends.video.p010_4k_to_bgra") {
        let bgra = std::cell::RefCell::new(IndexedFrame::default());
        let spec_bgra = BenchSpec::standard("backends.video.p010_4k_to_bgra", BenchUnit::Us);
        results.push(
            run_with_setup(
                &spec_bgra,
                || {},
                |()| {
                    let mut b = bgra.borrow_mut();
                    assert!(video_frame_to_bgra(&raw_4k, None, &mut b));
                    black_box(b.bgra[0]);
                },
            )
            .expect("bench p010_4k_to_bgra"),
        );
    }

    if want("backends.helper_framing.frame_1080p_bgra") {
        let (hdr1080, payload1080) = bgra_payload(1920, 1080);
        const READ_CHUNK: usize = 65_536;
        let wire_buf = std::cell::RefCell::new(Vec::new());
        let dec = std::cell::RefCell::new(Decoder::new());
        let spec_framing =
            BenchSpec::standard("backends.helper_framing.frame_1080p_bgra", BenchUnit::Us);
        results.push(
            run_with_setup(
                &spec_framing,
                || {},
                |()| {
                    let mut wire = wire_buf.borrow_mut();
                    hikari_helper_framing::encode_into(&hdr1080, &payload1080, &mut wire)
                        .expect("encode");
                    let mut dec = dec.borrow_mut();
                    dec.reset();
                    let mut taken = 0usize;
                    for chunk in wire.chunks(READ_CHUNK) {
                        dec.feed(chunk);
                        while let Some(f) = dec.take_frame() {
                            taken += dec.payload(&f).len();
                        }
                    }
                    assert_eq!(taken, payload1080.len());
                    black_box(taken);
                },
            )
            .expect("bench frame_1080p_bgra"),
        );
    }

    if want("backends.helper_framing.batch_500_mid_frame") {
        const FRAMES: usize = 500;
        let (hdr128, payload128) = bgra_payload(128, 128);
        let one = encode(&hdr128, &payload128).expect("encode");
        let one_len = one.len();
        let mut stream = Vec::with_capacity(one_len * FRAMES);
        for _ in 0..FRAMES {
            stream.extend_from_slice(&one);
        }
        drop(one);
        drop(payload128);
        let before = resident_mib();
        let mut peak = 0.0f64;
        {
            let mut dec = Decoder::new();
            let mut taken = 0usize;
            let mut done = 0usize;
            let mut step = one_len / 2;
            while done < stream.len() {
                let end = (done + step).min(stream.len());
                dec.feed(&stream[done..end]);
                while dec.take_frame().is_some() {
                    taken += 1;
                }
                peak = peak.max(resident_mib() - before);
                done = end;
                step = one_len;
            }
            assert_eq!(taken, FRAMES);
        }
        let mut observations = BTreeMap::new();
        observations.insert("streamMiB".to_owned(), stream.len() as f64 / 1_048_576.0);
        observations.insert("peakResidentMiBOverStart".to_owned(), peak);
        results.push(BenchmarkResult {
            name: "backends.helper_framing.batch_500_mid_frame".to_owned(),
            unit: BenchUnit::MiB,
            p50: peak,
            p95: peak,
            max: peak,
            p95_spread_percent: 0.0,
            runs: Vec::new(),
            observations,
        });
    }

    #[cfg(feature = "vcpkg")]
    if let Some(ref fixture) = fixture_path
        && (want("backends.media.frame_1080p_step") || want("application.video.paused_seek_1080p"))
    {
        bench_media_fixture(fixture, &mut results);
    }
    #[cfg(not(feature = "vcpkg"))]
    let _ = fixture_path;

    for r in &results {
        if !r.runs.is_empty() {
            println!(
                "{}: p50 = {:.2} us, p95 = {:.2} us (spread {:.1}%)",
                r.name, r.p50, r.p95, r.p95_spread_percent
            );
        } else {
            println!("{}: observations = {:?}", r.name, r.observations);
        }
    }

    if let Some(path) = report_path {
        let h = host::current();
        write_report(&path, &h, true, results).expect("write report");
    }
}
