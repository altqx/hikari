/// One step of a running fetch, pull, push, clone or checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitProgress {
    /// Git's own English name for the step, such as `Receiving objects`.
    pub phase: String,
    pub percent: u8,
}

const LONGEST_PARTIAL_LINE: usize = 4096;

/// Finds progress lines in Git's stderr, which arrives in pieces and rewrites a line with `\r`.
#[derive(Default)]
pub(crate) struct ProgressReader {
    partial: Vec<u8>,
}

impl ProgressReader {
    pub(crate) fn read(&mut self, bytes: &[u8], on_progress: &dyn Fn(GitProgress)) {
        for &byte in bytes {
            if byte == b'\r' || byte == b'\n' {
                if let Some(progress) = parse_line(&String::from_utf8_lossy(&self.partial)) {
                    on_progress(progress);
                }
                self.partial.clear();
            } else if self.partial.len() < LONGEST_PARTIAL_LINE {
                self.partial.push(byte);
            }
        }
    }
}

fn parse_line(line: &str) -> Option<GitProgress> {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (phase, rest) = line.split_once(':')?;
    let (percent, _) = rest.trim_start().split_once('%')?;
    let percent: u8 = percent.parse().ok()?;
    (percent <= 100).then(|| GitProgress {
        phase: phase.trim().to_owned(),
        percent,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn progress_lines_are_found_across_pieces_and_other_text_is_not() {
        let seen = RefCell::new(Vec::new());
        let mut reader = ProgressReader::default();
        for piece in [
            "Cloning into 'x'...\nremote: Counting obj",
            "ects:  40% (2/5)\rremote: Counting objects: 100% (5/5), done.\n",
            "Receiving objects:   7% (1/14), 1.20 MiB | 2.00 MiB/s\rwarning: disk 90% full\n",
        ] {
            reader.read(piece.as_bytes(), &|p| {
                seen.borrow_mut().push((p.phase, p.percent));
            });
        }
        assert_eq!(
            seen.into_inner(),
            [
                ("Counting objects".to_owned(), 40),
                ("Counting objects".to_owned(), 100),
                ("Receiving objects".to_owned(), 7),
            ]
        );
    }
}
