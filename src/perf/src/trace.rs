use std::collections::BTreeMap;
use std::path::Path;

/// One line of a `HIKARISUB_PERF_TRACE` file: `<event> <steady-clock ns>[ key=value ...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEvent {
    pub name: String,
    pub ns: i64,
    pub values: BTreeMap<String, i64>,
}

/// Lines without a name and a whole-number time are skipped, as is a value that is not a whole number.
pub fn parse(text: &str) -> Vec<TraceEvent> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?.to_owned();
            let ns = fields.next()?.parse().ok()?;
            let values = fields
                .filter_map(|field| {
                    let (key, value) = field.split_once('=')?;
                    Some((key.to_owned(), value.parse().ok()?))
                })
                .collect();
            Some(TraceEvent { name, ns, values })
        })
        .collect()
}

/// A missing or unreadable file reads as an empty trace.
pub fn read(path: &Path) -> Vec<TraceEvent> {
    std::fs::read_to_string(path)
        .map(|text| parse(&text))
        .unwrap_or_default()
}

pub fn first<'a>(trace: &'a [TraceEvent], name: &str) -> Option<&'a TraceEvent> {
    trace.iter().find(|event| event.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: PerfTrace.ReadsEventsTimesAndValues
    #[test]
    fn reads_events_times_and_values() {
        let trace = parse(
            "spawn 100\nfirst_frame 2500\nmemory.first_frame 2600 rss=4096 peak=8192 private=1024\ntorn\nfirst_frame 9000\n",
        );
        assert_eq!(trace.len(), 4);
        assert_eq!(first(&trace, "first_frame").map(|e| e.ns), Some(2500));
        let memory = first(&trace, "memory.first_frame").expect("memory line");
        assert_eq!(memory.values["rss"], 4096);
        assert_eq!(memory.values["peak"], 8192);
        assert_eq!(memory.values["private"], 1024);
        assert!(first(&trace, "torn").is_none());
    }
}
