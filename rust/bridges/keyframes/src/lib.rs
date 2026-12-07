use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust::keyframes")]
mod ffi {
    extern "Rust" {
        /// hikari::application::parseKeyframes: the keyframes a keyframe file lists, empty for an unknown format.
        fn parse_keyframes(text: &[u8]) -> Result<Vec<i32>>;
    }
}

fn parse_keyframes(text: &[u8]) -> Result<Vec<i32>, Panicked> {
    guard(|| hikari_keyframes::parse(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_returns_what_the_parser_reads() {
        let text = b"# keyframe format v1\nfps 0\n12\n";
        assert_eq!(parse_keyframes(text), Ok(vec![0, 12]));
    }
}
