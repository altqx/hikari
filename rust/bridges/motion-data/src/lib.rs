use hikari_bridge_guard::{Panicked, guard};
use hikari_motion_data::Track;

#[cxx::bridge(namespace = "hikari::rust::motion_data")]
mod ffi {
    #[derive(Debug, Default, PartialEq)]
    struct MotionTrack {
        x: Vec<f64>,
        y: Vec<f64>,
        scale_x: Vec<f64>,
        scale_y: Vec<f64>,
        rotation: Vec<f64>,
        fps: f64,
        width: i32,
        height: i32,
    }

    extern "Rust" {
        /// hikari::application::parseMotionData: true and the track in `out`, or false and `out` untouched.
        fn parse_motion_data(text: &[u8], out: &mut MotionTrack) -> Result<bool>;
        /// hikari::application::writeMotionData.
        fn write_motion_data(track: &MotionTrack) -> Result<Vec<u8>>;
    }
}

fn parse_motion_data(text: &[u8], out: &mut ffi::MotionTrack) -> Result<bool, Panicked> {
    let Some(track) = guard(|| hikari_motion_data::parse(text))? else {
        return Ok(false);
    };
    *out = ffi::MotionTrack {
        x: track.x,
        y: track.y,
        scale_x: track.scale_x,
        scale_y: track.scale_y,
        rotation: track.rotation,
        fps: track.fps,
        width: track.width,
        height: track.height,
    };
    Ok(true)
}

fn write_motion_data(track: &ffi::MotionTrack) -> Result<Vec<u8>, Panicked> {
    guard(|| {
        hikari_motion_data::write(&Track {
            x: track.x.clone(),
            y: track.y.clone(),
            scale_x: track.scale_x.clone(),
            scale_y: track.scale_y.clone(),
            rotation: track.rotation.clone(),
            fps: track.fps,
            width: track.width,
            height: track.height,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_FRAME: &[u8] = b"Adobe After Effects 6.0 Keyframe Data\n\tUnits Per Second\t25\n\tSource Width\t640\n\tSource Height\t480\nPosition\n\t0\t1\t2\t0\nScale\n\t0\t100\t100\t0\nRotation\n\t0\t3\n";

    #[test]
    fn a_track_crosses_the_seam_both_ways() {
        let mut track = ffi::MotionTrack::default();
        assert_eq!(parse_motion_data(ONE_FRAME, &mut track), Ok(true));
        assert_eq!(
            (track.x.as_slice(), track.width, track.fps),
            (&[1.0][..], 640, 25.0)
        );
        let written = write_motion_data(&track).expect("no panic");
        let mut again = ffi::MotionTrack::default();
        assert_eq!(parse_motion_data(&written, &mut again), Ok(true));
        assert_eq!(again, track);
    }

    #[test]
    fn bytes_that_are_not_utf8_leave_the_track_untouched() {
        let mut track = ffi::MotionTrack {
            width: 7,
            ..ffi::MotionTrack::default()
        };
        assert_eq!(parse_motion_data(b"\xff\xfe\x00", &mut track), Ok(false));
        let mut broken = ONE_FRAME.to_vec();
        broken.extend_from_slice(b"\t1\t\xff\n");
        assert_eq!(parse_motion_data(&broken, &mut track), Ok(false));
        assert_eq!(track.width, 7);
    }
}
