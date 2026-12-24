use std::ops::RangeInclusive;

const AROUND_US: i64 = 2_000_000;
const MARGIN_US: i64 = 1_000_000;

/// The times a script [`around`] a moment can be drawn at.
pub(crate) fn drawable_around(time_us: i64) -> RangeInclusive<i64> {
    time_us - AROUND_US..=time_us + AROUND_US
}

/// The ASS `script` without the events that aren't on screen in [`drawable_around`] `time_us`.
pub(crate) fn around(script: &[u8], time_us: i64) -> Vec<u8> {
    let kept = drawable_around(time_us);
    let (from, to) = (kept.start() - MARGIN_US, kept.end() + MARGIN_US);
    let is_near =
        |line: &&[u8]| event_times(line).is_none_or(|(start, end)| start <= to && end >= from);
    let lines = script.split_inclusive(|&byte| byte == b'\n');
    lines.filter(is_near).flatten().copied().collect()
}

fn event_times(line: &[u8]) -> Option<(i64, i64)> {
    let event = line.strip_prefix(b"Dialogue:")?;
    let mut fields = event.splitn(4, |&byte| byte == b',').skip(1);
    Some((time_us(fields.next()?)?, time_us(fields.next()?)?))
}

fn time_us(field: &[u8]) -> Option<i64> {
    let field = std::str::from_utf8(field).ok()?.trim();
    let mut parts = field.splitn(3, ':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    let (seconds, hundredths) = seconds.split_once('.')?;
    let number = |digits: &str| digits.parse::<u32>().ok().map(i64::from);
    let whole = (number(hours)? * 60 + number(minutes)?) * 60 + number(seconds)?;
    Some(whole * 1_000_000 + number(hundredths)? * 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_has_every_event_on_screen_around_its_time_and_all_that_it_cant_read() {
        let always = "[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,soon,later,Sign,,0,0,0,,no times\n\
            Dialogue: 0,0:00:00.00,1:30:00.00,Sign,,0,0,0,,all the time, with 0:00:01.00\n";
        let near = "Dialogue: 0,0:59:00.00,0:59:58.00,Sign,,0,0,0,,ends in reach\n\
            Dialogue: 0,1:00:02.00,1:00:09.00,Sign,,0,0,0,,begins in reach\n";
        let far = "Dialogue: 0,0:59:00.00,0:59:50.00,Sign,,0,0,0,,over\n\
            Dialogue: 0,1:00:10.00,1:00:12.00,Sign,,0,0,0,,to come\n";
        let script = [always, far, near, far, "[Fonts]\nfontname: a.ttf\n"].concat();
        let kept = [always, near, "[Fonts]\nfontname: a.ttf\n"].concat();
        let excerpt = around(script.as_bytes(), 3_600_000_000);
        assert_eq!(String::from_utf8(excerpt).unwrap(), kept);
    }
}
