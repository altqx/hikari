use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::read::ZlibDecoder;

use crate::port::{
    AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, AttachmentsCallback,
    MatroskaAttachment, MatroskaError, MatroskaFailure, MatroskaPacket, MatroskaPort,
    MatroskaSubtitles, MatroskaTrack, ProgressCallback, SubtitlesCallback, TracksCallback,
};

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const ID_DURATION: u32 = 0x4489;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_TRACK_NUMBER: u32 = 0xD7;
const ID_TRACK_TYPE: u32 = 0x83;
const ID_TRACK_NAME: u32 = 0x536E;
const ID_TRACK_LANGUAGE: u32 = 0x0022_B59C;
const ID_CODEC_ID: u32 = 0x86;
const ID_CODEC_PRIVATE: u32 = 0x63A2;
const ID_CONTENT_ENCODINGS: u32 = 0x6D80;
const ID_CONTENT_ENCODING: u32 = 0x6240;
const ID_CONTENT_ENCODING_SCOPE: u32 = 0x5032;
const ID_CONTENT_ENCODING_TYPE: u32 = 0x5033;
const ID_CONTENT_COMPRESSION: u32 = 0x5034;
const ID_CONTENT_COMP_ALGO: u32 = 0x4254;
const ID_CONTENT_COMP_SETTINGS: u32 = 0x4255;
const ID_ATTACHMENTS: u32 = 0x1941_A469;
const ID_ATTACHED_FILE: u32 = 0x61A7;
const ID_FILE_DESCRIPTION: u32 = 0x467E;
const ID_FILE_NAME: u32 = 0x466E;
const ID_FILE_MIME_TYPE: u32 = 0x4660;
const ID_FILE_DATA: u32 = 0x465C;
const ID_FILE_UID: u32 = 0x46AE;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_CLUSTER_TIMESTAMP: u32 = 0xE7;
const ID_SIMPLE_BLOCK: u32 = 0xA3;
const ID_BLOCK_GROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;
const ID_BLOCK_DURATION: u32 = 0x9B;

const MAX_PACKET_DECOMPRESSED_BYTES: usize = 16 << 20;

fn cannot_open(path: &Path) -> MatroskaError {
    MatroskaError::new(
        MatroskaFailure::CannotOpen,
        format!("Can't open '{}'", path.display()),
    )
}

fn read_vint_id(data: &[u8], pos: usize) -> Option<(u32, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || pos + len > data.len() {
        return None;
    }
    let mut id = 0u32;
    for &b in &data[pos..pos + len] {
        id = (id << 8) | u32::from(b);
    }
    Some((id, pos + len))
}

fn read_vint_size(data: &[u8], pos: usize) -> Option<(Option<usize>, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || pos + len > data.len() {
        return None;
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(first & mask);
    let mut all_ones = (first & mask) == mask;
    for &b in &data[pos + 1..pos + len] {
        val = (val << 8) | u64::from(b);
        if b != 0xFF {
            all_ones = false;
        }
    }
    if all_ones {
        Some((None, pos + len))
    } else {
        let size = usize::try_from(val).ok()?;
        Some((Some(size), pos + len))
    }
}

fn read_vint_uint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || pos + len > data.len() {
        return None;
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(first & mask);
    for &b in &data[pos + 1..pos + len] {
        val = (val << 8) | u64::from(b);
    }
    Some((val, pos + len))
}

fn read_uint(bytes: &[u8]) -> u64 {
    let mut v = 0u64;
    for &b in bytes.iter().take(8) {
        v = (v << 8) | u64::from(b);
    }
    v
}

fn read_float(bytes: &[u8]) -> Option<f64> {
    match bytes.len() {
        4 => Some(f64::from(f32::from_be_bytes(bytes.try_into().ok()?))),
        8 => Some(f64::from_be_bytes(bytes.try_into().ok()?)),
        _ => None,
    }
}

fn elem_bounds(data: &[u8], pos: usize, limit: usize) -> Option<(u32, usize, usize)> {
    if pos >= limit {
        return None;
    }
    let (id, after_id) = read_vint_id(data, pos)?;
    if after_id > limit {
        return None;
    }
    let (size, payload_start) = read_vint_size(data, after_id)?;
    if payload_start > limit {
        return None;
    }
    let payload_end = match size {
        Some(len) => payload_start.checked_add(len)?.min(limit),
        None => limit,
    };
    Some((id, payload_start, payload_end))
}

#[derive(Clone, Debug)]
enum Compression {
    Zlib,
    HeaderStripping(Vec<u8>),
}

#[derive(Clone, Debug)]
struct ContentEncoding {
    scope: u64,
    compression: Compression,
}

#[derive(Clone, Debug)]
struct ParsedTrack {
    stream_index: i32,
    track_number: u64,
    track_type: u64,
    name: Vec<u8>,
    language: Vec<u8>,
    codec: Vec<u8>,
    codec_private: Vec<u8>,
    encodings: Vec<ContentEncoding>,
}

struct ParsedAttachmentSlice<'a> {
    stream_index: i32,
    uid: Option<u64>,
    has_filename: bool,
    filename: Vec<u8>,
    mimetype: Vec<u8>,
    description: Option<String>,
    data: &'a [u8],
}

fn map_codec_id(codec_id: &[u8]) -> Vec<u8> {
    match codec_id {
        b"S_TEXT/ASS" | b"S_TEXT/SSA" => b"ass".to_vec(),
        b"S_TEXT/UTF8" => b"srt".to_vec(),
        b"S_TEXT/WEBVTT" => b"webvtt".to_vec(),
        b"S_HDMV/PGS" => b"hdmv_pgs_subtitle".to_vec(),
        other => other.to_ascii_lowercase(),
    }
}

fn decode_payload(
    raw: &[u8],
    encodings: &[ContentEncoding],
    scope_mask: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, MatroskaError> {
    let mut current = raw.to_vec();
    for enc in encodings.iter().rev() {
        if (enc.scope & scope_mask) == 0 {
            continue;
        }
        match &enc.compression {
            Compression::HeaderStripping(prefix) => {
                if prefix.len() + current.len() > max_bytes {
                    return Err(MatroskaError::new(
                        MatroskaFailure::LimitExceeded,
                        "Matroska payload exceeds decompression limit",
                    ));
                }
                let mut next = Vec::with_capacity(prefix.len() + current.len());
                next.extend_from_slice(prefix);
                next.extend_from_slice(&current);
                current = next;
            }
            Compression::Zlib => {
                let decoder = ZlibDecoder::new(current.as_slice());
                let mut limited = decoder.take((max_bytes as u64).saturating_add(1));
                let mut out = Vec::new();
                limited.read_to_end(&mut out).map_err(|e| {
                    MatroskaError::new(MatroskaFailure::Failed, format!("zlib decode failed: {e}"))
                })?;
                if out.len() > max_bytes {
                    return Err(MatroskaError::new(
                        MatroskaFailure::LimitExceeded,
                        "Matroska compressed payload exceeds decompression limit",
                    ));
                }
                current = out;
            }
        }
    }
    Ok(current)
}

fn parse_content_encodings(data: &[u8], start: usize, end: usize) -> Vec<ContentEncoding> {
    let mut out = Vec::new();
    let mut pos = start;
    while let Some((id, p_start, p_end)) = elem_bounds(data, pos, end) {
        if id == ID_CONTENT_ENCODING {
            let mut scope = 1u64;
            let mut enc_type = 0u64;
            let mut compression = None;
            let mut sub = p_start;
            while let Some((sid, sp_start, sp_end)) = elem_bounds(data, sub, p_end) {
                match sid {
                    ID_CONTENT_ENCODING_SCOPE => scope = read_uint(&data[sp_start..sp_end]),
                    ID_CONTENT_ENCODING_TYPE => enc_type = read_uint(&data[sp_start..sp_end]),
                    ID_CONTENT_COMPRESSION => {
                        let mut algo = 0u64;
                        let mut settings = Vec::new();
                        let mut cpos = sp_start;
                        while let Some((cid, cp_start, cp_end)) = elem_bounds(data, cpos, sp_end) {
                            match cid {
                                ID_CONTENT_COMP_ALGO => algo = read_uint(&data[cp_start..cp_end]),
                                ID_CONTENT_COMP_SETTINGS => {
                                    settings = data[cp_start..cp_end].to_vec()
                                }
                                _ => {}
                            }
                            cpos = cp_end;
                        }
                        compression = match algo {
                            0 => Some(Compression::Zlib),
                            3 => Some(Compression::HeaderStripping(settings)),
                            _ => None,
                        };
                    }
                    _ => {}
                }
                sub = sp_end;
            }
            if enc_type == 0
                && let Some(comp) = compression
            {
                out.push(ContentEncoding {
                    scope,
                    compression: comp,
                });
            }
        }
        pos = p_end;
    }
    out
}

struct ParsedHeader<'a> {
    segment_start: usize,
    segment_end: usize,
    timestamp_scale: u64,
    duration_ms: Option<i64>,
    has_video: bool,
    tracks: Vec<ParsedTrack>,
    attachments: Vec<ParsedAttachmentSlice<'a>>,
}

fn parse_header<'a>(data: &'a [u8], path: &Path) -> Result<ParsedHeader<'a>, MatroskaError> {
    let Some((first_id, ebml_start, ebml_end)) = elem_bounds(data, 0, data.len()) else {
        return Err(cannot_open(path));
    };
    if first_id != ID_EBML || ebml_start > ebml_end {
        return Err(cannot_open(path));
    }

    let mut pos = ebml_end;
    let mut segment = None;
    while let Some((id, p_start, p_end)) = elem_bounds(data, pos, data.len()) {
        if id == ID_SEGMENT {
            segment = Some((p_start, p_end));
            break;
        }
        pos = p_end;
    }
    let Some((segment_start, segment_end)) = segment else {
        return Err(cannot_open(path));
    };

    let mut timestamp_scale = 1_000_000u64;
    let mut raw_duration = None;
    let mut tracks = Vec::new();
    let mut raw_attachments = Vec::new();

    let mut seg_pos = segment_start;
    while let Some((id, p_start, p_end)) = elem_bounds(data, seg_pos, segment_end) {
        match id {
            ID_INFO => {
                let mut ipos = p_start;
                while let Some((iid, ip_start, ip_end)) = elem_bounds(data, ipos, p_end) {
                    match iid {
                        ID_TIMESTAMP_SCALE => {
                            let s = read_uint(&data[ip_start..ip_end]);
                            if s > 0 {
                                timestamp_scale = s;
                            }
                        }
                        ID_DURATION => raw_duration = read_float(&data[ip_start..ip_end]),
                        _ => {}
                    }
                    ipos = ip_end;
                }
            }
            ID_TRACKS => {
                let mut tpos = p_start;
                while let Some((tid, tp_start, tp_end)) = elem_bounds(data, tpos, p_end) {
                    if tid == ID_TRACK_ENTRY {
                        let mut track_number = 0u64;
                        let mut track_type = 0u64;
                        let mut name = Vec::new();
                        let mut language: Option<Vec<u8>> = None;
                        let mut codec_id = Vec::new();
                        let mut codec_private = Vec::new();
                        let mut encodings = Vec::new();

                        let mut epos = tp_start;
                        while let Some((eid, ep_start, ep_end)) = elem_bounds(data, epos, tp_end) {
                            match eid {
                                ID_TRACK_NUMBER => {
                                    track_number = read_uint(&data[ep_start..ep_end])
                                }
                                ID_TRACK_TYPE => track_type = read_uint(&data[ep_start..ep_end]),
                                ID_TRACK_NAME => name = data[ep_start..ep_end].to_vec(),
                                ID_TRACK_LANGUAGE => {
                                    language = Some(data[ep_start..ep_end].to_vec())
                                }
                                ID_CODEC_ID => codec_id = data[ep_start..ep_end].to_vec(),
                                ID_CODEC_PRIVATE => codec_private = data[ep_start..ep_end].to_vec(),
                                ID_CONTENT_ENCODINGS => {
                                    encodings = parse_content_encodings(data, ep_start, ep_end)
                                }
                                _ => {}
                            }
                            epos = ep_end;
                        }
                        let lang = language.unwrap_or_else(|| b"eng".to_vec());
                        let decoded_priv = if encodings.is_empty() {
                            codec_private
                        } else {
                            decode_payload(
                                &codec_private,
                                &encodings,
                                2,
                                MAX_PACKET_DECOMPRESSED_BYTES,
                            )?
                        };
                        let stream_index = tracks.len() as i32;
                        tracks.push(ParsedTrack {
                            stream_index,
                            track_number,
                            track_type,
                            name,
                            language: lang,
                            codec: map_codec_id(&codec_id),
                            codec_private: decoded_priv,
                            encodings,
                        });
                    }
                    tpos = tp_end;
                }
            }
            ID_ATTACHMENTS => {
                let mut apos = p_start;
                while let Some((aid, ap_start, ap_end)) = elem_bounds(data, apos, p_end) {
                    if aid == ID_ATTACHED_FILE {
                        let mut uid = None;
                        let mut has_filename = false;
                        let mut filename = Vec::new();
                        let mut mimetype = Vec::new();
                        let mut description = None;
                        let mut payload: &'a [u8] = &[];

                        let mut fpos = ap_start;
                        while let Some((fid, fp_start, fp_end)) = elem_bounds(data, fpos, ap_end) {
                            match fid {
                                ID_FILE_UID => uid = Some(read_uint(&data[fp_start..fp_end])),
                                ID_FILE_NAME => {
                                    has_filename = true;
                                    filename = data[fp_start..fp_end].to_vec();
                                }
                                ID_FILE_MIME_TYPE => mimetype = data[fp_start..fp_end].to_vec(),
                                ID_FILE_DESCRIPTION => {
                                    description = std::str::from_utf8(&data[fp_start..fp_end])
                                        .ok()
                                        .map(str::to_owned);
                                }
                                ID_FILE_DATA => payload = &data[fp_start..fp_end],
                                _ => {}
                            }
                            fpos = fp_end;
                        }
                        raw_attachments.push((
                            uid,
                            has_filename,
                            filename,
                            mimetype,
                            description,
                            payload,
                        ));
                    }
                    apos = ap_end;
                }
            }
            _ => {}
        }
        seg_pos = p_end;
    }

    let base_idx = tracks.len() as i32;
    let attachments = raw_attachments
        .into_iter()
        .enumerate()
        .map(
            |(i, (uid, has_filename, filename, mimetype, description, payload))| {
                ParsedAttachmentSlice {
                    stream_index: base_idx + i as i32,
                    uid,
                    has_filename,
                    filename,
                    mimetype,
                    description,
                    data: payload,
                }
            },
        )
        .collect();

    let duration_ms = raw_duration.map(|d| ((d * timestamp_scale as f64) / 1_000_000.0) as i64);
    let has_video = tracks.iter().any(|t| t.track_type == 1);

    Ok(ParsedHeader {
        segment_start,
        segment_end,
        timestamp_scale,
        duration_ms,
        has_video,
        tracks,
        attachments,
    })
}

fn ticks_to_ms(ticks: i128, scale_ns: u64) -> i64 {
    ((ticks * i128::from(scale_ns)) / 1_000_000) as i64
}

fn parse_block_header(block: &[u8]) -> Option<(u64, i16, &[u8])> {
    let (track_num, after_track) = read_vint_uint(block, 0)?;
    if after_track + 3 > block.len() {
        return None;
    }
    let rel_ts = i16::from_be_bytes([block[after_track], block[after_track + 1]]);
    let payload = &block[after_track + 3..];
    Some((track_num, rel_ts, payload))
}

/// Lists subtitle tracks from an in-memory Matroska byte slice.
pub fn parse_tracks_bytes(bytes: &[u8]) -> Result<Vec<MatroskaTrack>, MatroskaError> {
    let header = parse_header(bytes, Path::new("<memory>"))?;
    Ok(header
        .tracks
        .into_iter()
        .filter(|t| t.track_type == 0x11)
        .map(|t| MatroskaTrack {
            track: t.stream_index,
            name: t.name,
            language: t.language,
            codec: t.codec,
        })
        .collect())
}

/// Reads all attachments from an in-memory Matroska byte slice under `limits`.
pub fn parse_attachments_bytes(
    bytes: &[u8],
    limits: AttachmentReadLimits,
) -> Result<Vec<MatroskaAttachment>, MatroskaError> {
    let header = parse_header(bytes, Path::new("<memory>"))?;
    if header.attachments.len() > limits.max_attachments {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "attachment count exceeds limit",
        ));
    }
    let mut total = 0usize;
    let mut out = Vec::with_capacity(header.attachments.len());
    for att in header.attachments {
        if att.data.len() > limits.max_attachment_bytes {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "attachment exceeds per-file byte limit",
            ));
        }
        total = total.saturating_add(att.data.len());
        if total > limits.max_total_bytes {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "attachments exceed total byte limit",
            ));
        }
        out.push(MatroskaAttachment {
            track: att.stream_index,
            uid: att.uid,
            has_filename: att.has_filename,
            filename: att.filename,
            mimetype: att.mimetype,
            description: att.description,
            data: Arc::from(att.data),
        });
    }
    Ok(out)
}

/// Extracts subtitle packets for `track` from an in-memory Matroska byte slice.
pub fn parse_subtitles_bytes(bytes: &[u8], track: i32) -> Result<MatroskaSubtitles, MatroskaError> {
    let header = parse_header(bytes, Path::new("<memory>"))?;
    let Some(target) = header.tracks.iter().find(|t| t.stream_index == track) else {
        return Err(MatroskaError::new(
            MatroskaFailure::NotFound,
            format!("subtitle track {track} not found"),
        ));
    };
    let mut packets = Vec::new();
    let mut seg_pos = header.segment_start;
    while let Some((id, c_start, c_end)) = elem_bounds(bytes, seg_pos, header.segment_end) {
        if id == ID_CLUSTER {
            let mut cluster_ts = 0u64;
            let mut pos = c_start;
            while let Some((cid, p_start, p_end)) = elem_bounds(bytes, pos, c_end) {
                match cid {
                    ID_CLUSTER_TIMESTAMP => cluster_ts = read_uint(&bytes[p_start..p_end]),
                    ID_SIMPLE_BLOCK => {
                        if let Some((tnum, rel_ts, payload)) =
                            parse_block_header(&bytes[p_start..p_end])
                            && tnum == target.track_number
                        {
                            let start_ms = ticks_to_ms(
                                i128::from(cluster_ts) + i128::from(rel_ts),
                                header.timestamp_scale,
                            );
                            let decoded = decode_payload(
                                payload,
                                &target.encodings,
                                1,
                                MAX_PACKET_DECOMPRESSED_BYTES,
                            )?;
                            packets.push(MatroskaPacket {
                                start: start_ms,
                                duration: 0,
                                line: decoded,
                            });
                        }
                    }
                    ID_BLOCK_GROUP => {
                        let mut block_data: Option<(u64, i16, &[u8])> = None;
                        let mut duration_ticks = 0u64;
                        let mut gpos = p_start;
                        while let Some((gid, gp_start, gp_end)) = elem_bounds(bytes, gpos, p_end) {
                            match gid {
                                ID_BLOCK => {
                                    block_data = parse_block_header(&bytes[gp_start..gp_end]);
                                }
                                ID_BLOCK_DURATION => {
                                    duration_ticks = read_uint(&bytes[gp_start..gp_end]);
                                }
                                _ => {}
                            }
                            gpos = gp_end;
                        }
                        if let Some((tnum, rel_ts, payload)) = block_data
                            && tnum == target.track_number
                        {
                            let start_ms = ticks_to_ms(
                                i128::from(cluster_ts) + i128::from(rel_ts),
                                header.timestamp_scale,
                            );
                            let duration_ms =
                                ticks_to_ms(i128::from(duration_ticks), header.timestamp_scale);
                            let decoded = decode_payload(
                                payload,
                                &target.encodings,
                                1,
                                MAX_PACKET_DECOMPRESSED_BYTES,
                            )?;
                            packets.push(MatroskaPacket {
                                start: start_ms,
                                duration: duration_ms,
                                line: decoded,
                            });
                        }
                    }
                    _ => {}
                }
                pos = p_end;
            }
        }
        seg_pos = c_end;
    }
    Ok(MatroskaSubtitles {
        codec_private: target.codec_private.clone(),
        packets,
    })
}

/// Pure-Rust, bounded EBML attachment reader implementing [`AttachmentReader`].
#[derive(Debug, Default, Clone, Copy)]
pub struct EbmlAttachmentReader;

impl AttachmentReader for EbmlAttachmentReader {
    fn list(&self, path: &Path) -> Result<Vec<AttachmentMeta>, MatroskaError> {
        let bytes = fs::read(path).map_err(|_| cannot_open(path))?;
        let header = parse_header(&bytes, path)?;
        Ok(header
            .attachments
            .into_iter()
            .map(|a| AttachmentMeta {
                track: a.stream_index,
                uid: a.uid,
                has_filename: a.has_filename,
                filename: a.filename,
                mimetype: a.mimetype,
                size: a.data.len() as u64,
                description: a.description,
            })
            .collect())
    }

    fn read_attachment(
        &self,
        path: &Path,
        uid: u64,
        limits: AttachmentReadLimits,
    ) -> Result<AttachmentBlob, MatroskaError> {
        let bytes = fs::read(path).map_err(|_| cannot_open(path))?;
        let header = parse_header(&bytes, path)?;
        let Some(att) = header.attachments.into_iter().find(|a| a.uid == Some(uid)) else {
            return Err(MatroskaError::new(
                MatroskaFailure::NotFound,
                format!("attachment UID {uid} not found"),
            ));
        };
        if att.data.len() > limits.max_attachment_bytes || att.data.len() > limits.max_total_bytes {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "attachment exceeds configured read limit",
            ));
        }
        let meta = AttachmentMeta {
            track: att.stream_index,
            uid: att.uid,
            has_filename: att.has_filename,
            filename: att.filename,
            mimetype: att.mimetype,
            size: att.data.len() as u64,
            description: att.description,
        };
        Ok(AttachmentBlob {
            meta,
            data: Arc::from(att.data),
        })
    }
}

/// Synchronous, pure-Rust EBML [`MatroskaPort`] for direct Matroska subtitle and attachment demuxing.
#[derive(Debug, Default)]
pub struct EbmlMatroskaPort {
    cancelled: Arc<AtomicBool>,
}

impl EbmlMatroskaPort {
    pub fn new() -> Self {
        Self::default()
    }
}

impl MatroskaPort for EbmlMatroskaPort {
    fn subtitle_tracks(&self, path: &str, done: TracksCallback) {
        self.cancelled.store(false, Ordering::SeqCst);
        let p = Path::new(path);
        let result = (|| {
            let bytes = fs::read(p).map_err(|_| cannot_open(p))?;
            let header = parse_header(&bytes, p)?;
            Ok(header
                .tracks
                .into_iter()
                .filter(|t| t.track_type == 0x11)
                .map(|t| MatroskaTrack {
                    track: t.stream_index,
                    name: t.name,
                    language: t.language,
                    codec: t.codec,
                })
                .collect())
        })();
        done(result);
    }

    fn subtitles(
        &self,
        path: &str,
        track: i32,
        mut progress: ProgressCallback,
        done: SubtitlesCallback,
    ) {
        self.cancelled.store(false, Ordering::SeqCst);
        let p = Path::new(path);
        let result = (|| {
            let bytes = fs::read(p).map_err(|_| cannot_open(p))?;
            let header = parse_header(&bytes, p)?;
            let Some(target) = header.tracks.iter().find(|t| t.stream_index == track) else {
                return Err(MatroskaError::new(
                    MatroskaFailure::NotFound,
                    format!("subtitle track {track} not found"),
                ));
            };
            let total = if header.has_video {
                i64::MIN
            } else {
                header.duration_ms.unwrap_or(i64::MIN)
            };
            let mut packets = Vec::new();
            let mut seg_pos = header.segment_start;
            while let Some((id, c_start, c_end)) = elem_bounds(&bytes, seg_pos, header.segment_end)
            {
                if self.cancelled.load(Ordering::SeqCst) {
                    return Err(MatroskaError::new(MatroskaFailure::Cancelled, ""));
                }
                if id == ID_CLUSTER {
                    let mut cluster_ts = 0u64;
                    let mut pos = c_start;
                    while let Some((cid, p_start, p_end)) = elem_bounds(&bytes, pos, c_end) {
                        if self.cancelled.load(Ordering::SeqCst) {
                            return Err(MatroskaError::new(MatroskaFailure::Cancelled, ""));
                        }
                        match cid {
                            ID_CLUSTER_TIMESTAMP => {
                                cluster_ts = read_uint(&bytes[p_start..p_end]);
                            }
                            ID_SIMPLE_BLOCK => {
                                if let Some((tnum, rel_ts, payload)) =
                                    parse_block_header(&bytes[p_start..p_end])
                                    && tnum == target.track_number
                                {
                                    let start_ms = ticks_to_ms(
                                        i128::from(cluster_ts) + i128::from(rel_ts),
                                        header.timestamp_scale,
                                    );
                                    let decoded = decode_payload(
                                        payload,
                                        &target.encodings,
                                        1,
                                        MAX_PACKET_DECOMPRESSED_BYTES,
                                    )?;
                                    progress(start_ms, total);
                                    if self.cancelled.load(Ordering::SeqCst) {
                                        return Err(MatroskaError::new(
                                            MatroskaFailure::Cancelled,
                                            "",
                                        ));
                                    }
                                    packets.push(MatroskaPacket {
                                        start: start_ms,
                                        duration: 0,
                                        line: decoded,
                                    });
                                }
                            }
                            ID_BLOCK_GROUP => {
                                let mut block_data: Option<(u64, i16, &[u8])> = None;
                                let mut duration_ticks = 0u64;
                                let mut gpos = p_start;
                                while let Some((gid, gp_start, gp_end)) =
                                    elem_bounds(&bytes, gpos, p_end)
                                {
                                    match gid {
                                        ID_BLOCK => {
                                            block_data =
                                                parse_block_header(&bytes[gp_start..gp_end]);
                                        }
                                        ID_BLOCK_DURATION => {
                                            duration_ticks = read_uint(&bytes[gp_start..gp_end]);
                                        }
                                        _ => {}
                                    }
                                    gpos = gp_end;
                                }
                                if let Some((tnum, rel_ts, payload)) = block_data
                                    && tnum == target.track_number
                                {
                                    let start_ms = ticks_to_ms(
                                        i128::from(cluster_ts) + i128::from(rel_ts),
                                        header.timestamp_scale,
                                    );
                                    let duration_ms = ticks_to_ms(
                                        i128::from(duration_ticks),
                                        header.timestamp_scale,
                                    );
                                    let decoded = decode_payload(
                                        payload,
                                        &target.encodings,
                                        1,
                                        MAX_PACKET_DECOMPRESSED_BYTES,
                                    )?;
                                    progress(start_ms, total);
                                    if self.cancelled.load(Ordering::SeqCst) {
                                        return Err(MatroskaError::new(
                                            MatroskaFailure::Cancelled,
                                            "",
                                        ));
                                    }
                                    packets.push(MatroskaPacket {
                                        start: start_ms,
                                        duration: duration_ms,
                                        line: decoded,
                                    });
                                }
                            }
                            _ => {}
                        }
                        pos = p_end;
                    }
                }
                seg_pos = c_end;
            }
            Ok(MatroskaSubtitles {
                codec_private: target.codec_private.clone(),
                packets,
            })
        })();
        done(result);
    }

    fn attachments(&self, path: &str, limits: AttachmentReadLimits, done: AttachmentsCallback) {
        self.cancelled.store(false, Ordering::SeqCst);
        let p = Path::new(path);
        let result = (|| {
            let bytes = fs::read(p).map_err(|_| cannot_open(p))?;
            let header = parse_header(&bytes, p)?;
            if header.attachments.len() > limits.max_attachments {
                return Err(MatroskaError::new(
                    MatroskaFailure::LimitExceeded,
                    "attachment count exceeds limit",
                ));
            }
            let mut total = 0usize;
            let mut out = Vec::with_capacity(header.attachments.len());
            for att in header.attachments {
                if att.data.len() > limits.max_attachment_bytes {
                    return Err(MatroskaError::new(
                        MatroskaFailure::LimitExceeded,
                        "attachment exceeds per-file byte limit",
                    ));
                }
                total = total.saturating_add(att.data.len());
                if total > limits.max_total_bytes {
                    return Err(MatroskaError::new(
                        MatroskaFailure::LimitExceeded,
                        "attachments exceed total byte limit",
                    ));
                }
                out.push(MatroskaAttachment {
                    track: att.stream_index,
                    uid: att.uid,
                    has_filename: att.has_filename,
                    filename: att.filename,
                    mimetype: att.mimetype,
                    description: att.description,
                    data: Arc::from(att.data),
                });
            }
            Ok(out)
        })();
        done(result);
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}
