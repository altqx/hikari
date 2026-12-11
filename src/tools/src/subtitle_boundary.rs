#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineFrames {
    pub first: i64,
    pub last: i64,
}

/// Next subtitle boundary in the active line past `shown`, or `None` to advance to the next line.
pub fn next_boundary_in_line(line: LineFrames, shown: i64) -> Option<i64> {
    if line.first > shown {
        Some(line.first)
    } else if line.last > shown {
        Some(line.last)
    } else {
        None
    }
}

/// Previous subtitle boundary in the active line before `shown`, or `None` to step to the previous line.
pub fn previous_boundary_in_line(line: LineFrames, shown: i64) -> Option<i64> {
    if line.last < shown {
        Some(line.last)
    } else if line.first < shown {
        Some(line.first)
    } else {
        None
    }
}
