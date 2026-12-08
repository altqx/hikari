use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::Serialize;

use crate::host::Host;
use crate::stats::Distribution;

#[derive(Debug, Clone, Serialize)]
pub struct SpanResult {
    pub from: String,
    pub to: String,
    pub ms: Distribution,
}

/// One "fresh" entry of the report, the shape `tools/perf/summarize-observations.py` reads.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FreshResult {
    pub name: String,
    /// "fresh": one process per sample; "in-process": samples inside one running app.
    pub process: String,
    pub failures: usize,
    pub spans: Vec<SpanResult>,
    pub memory_event: String,
    #[serde(rename = "residentMiB")]
    pub resident_mib: Distribution,
    #[serde(rename = "peakResidentMiB")]
    pub peak_resident_mib: Distribution,
    #[serde(rename = "privateMiB")]
    pub private_mib: Distribution,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub observations: BTreeMap<String, f64>,
}

#[derive(Serialize)]
struct HostEntry<'a> {
    cpu: &'a str,
    #[serde(rename = "logicalCores")]
    logical_cores: usize,
    os: &'a str,
    compiler: &'a str,
    fingerprint: String,
}

#[derive(Serialize)]
struct Report<'a> {
    host: HostEntry<'a>,
    calibrated: bool,
    note: &'static str,
    benchmarks: [(); 0],
    fresh: &'a [FreshResult],
}

pub fn to_json(host: &Host, calibrated: bool, fresh: &[FreshResult]) -> String {
    let report = Report {
        host: HostEntry {
            cpu: &host.cpu,
            logical_cores: host.logical_cores,
            os: &host.os,
            compiler: &host.compiler,
            fingerprint: host.fingerprint(),
        },
        calibrated,
        note: if calibrated {
            "reference host"
        } else {
            "uncalibrated host: observations only, not budget passes"
        },
        benchmarks: [],
        fresh,
    };
    serde_json::to_string_pretty(&report).unwrap_or_default()
}

pub fn write(path: &Path, host: &Host, calibrated: bool, fresh: &[FreshResult]) -> io::Result<()> {
    std::fs::write(path, to_json(host, calibrated, fresh) + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::distribution_of;

    #[test]
    fn the_report_has_the_keys_the_summarizer_reads() {
        let host = Host {
            cpu: "CPU \"x\"".into(),
            logical_cores: 12,
            os: "Linux 7".into(),
            compiler: "rustc 1.100.1".into(),
        };
        let fresh = FreshResult {
            name: "app.startup.warm".into(),
            process: "fresh".into(),
            failures: 1,
            spans: vec![SpanResult {
                from: "spawn".into(),
                to: "first_frame".into(),
                ms: distribution_of(vec![2.0, 1.0]),
            }],
            memory_event: "first_frame".into(),
            resident_mib: Distribution::default(),
            peak_resident_mib: Distribution::default(),
            private_mib: Distribution::default(),
            observations: BTreeMap::from([("cycles".to_owned(), 3.0)]),
        };
        let json: serde_json::Value =
            serde_json::from_str(&to_json(&host, false, &[fresh])).expect("valid JSON");
        assert_eq!(
            json["host"]["fingerprint"],
            "CPU \"x\"|12|Linux 7|rustc 1.100.1"
        );
        assert_eq!(json["host"]["logicalCores"], 12);
        assert_eq!(json["calibrated"], false);
        assert_eq!(json["benchmarks"].as_array().map(Vec::len), Some(0));
        let entry = &json["fresh"][0];
        assert_eq!(entry["process"], "fresh");
        assert_eq!(entry["memoryEvent"], "first_frame");
        assert_eq!(entry["spans"][0]["ms"]["p95"], 2.0);
        assert_eq!(entry["peakResidentMiB"]["samples"], 0);
        assert_eq!(entry["observations"]["cycles"], 3.0);
    }

    #[test]
    fn an_empty_observation_map_writes_no_key_like_the_cpp_report() {
        let fresh = FreshResult {
            name: "app.startup.warm".into(),
            process: "fresh".into(),
            failures: 0,
            spans: vec![],
            memory_event: String::new(),
            resident_mib: Distribution::default(),
            peak_resident_mib: Distribution::default(),
            private_mib: Distribution::default(),
            observations: BTreeMap::new(),
        };
        let json: serde_json::Value =
            serde_json::from_str(&to_json(&Host::default(), false, &[fresh])).expect("valid JSON");
        assert!(json["fresh"][0].get("observations").is_none());
    }
}
