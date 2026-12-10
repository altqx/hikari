#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;

const PACKET_SIZE: usize = 188;
const PMT_PID: u16 = 0x1000;
const TELETEXT_PID: u16 = 0x0100;
const NULL_PID: u16 = 0x1FFF;
const PTS_TICKS: [u64; 3] = [111_111, 222_222, 8_100_045];

fn mpeg2_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            if crc & 0x8000_0000 != 0 {
                crc = (crc << 1) ^ 0x04C1_1DB7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn ts_section_packet(pid: u16, section: &[u8]) -> [u8; PACKET_SIZE] {
    let mut pkt = [0xFFu8; PACKET_SIZE];
    pkt[0] = 0x47;
    pkt[1] = 0x40 | ((pid >> 8) as u8 & 0x1F);
    pkt[2] = pid as u8;
    pkt[3] = 0x10;
    pkt[4] = 0x00;
    let crc = mpeg2_crc32(section).to_be_bytes();
    let end = 5 + section.len();
    pkt[5..end].copy_from_slice(section);
    pkt[end..end + 4].copy_from_slice(&crc);
    pkt
}

fn pat_packet() -> [u8; PACKET_SIZE] {
    let section = [
        0x00,
        0xB0,
        0x0D,
        0x00,
        0x01,
        0xC1,
        0x00,
        0x00,
        0x00,
        0x01,
        0xE0 | ((PMT_PID >> 8) as u8 & 0x1F),
        PMT_PID as u8,
    ];
    ts_section_packet(0x0000, &section)
}

fn pmt_packet() -> [u8; PACKET_SIZE] {
    // Stream type 0x06 + Teletext descriptor 0x56 (ISO 639 "und", type=1 initial, magazine=1, page=0).
    let section = [
        0x02,
        0xB0,
        0x19,
        0x00,
        0x01,
        0xC1,
        0x00,
        0x00,
        0xE0 | ((TELETEXT_PID >> 8) as u8 & 0x1F),
        TELETEXT_PID as u8,
        0xF0,
        0x00,
        0x06,
        0xE0 | ((TELETEXT_PID >> 8) as u8 & 0x1F),
        TELETEXT_PID as u8,
        0xF0,
        0x07,
        0x56,
        0x05,
        b'u',
        b'n',
        b'd',
        0x09,
        0x00,
    ];
    ts_section_packet(PMT_PID, &section)
}

fn encode_pts(pts: u64) -> [u8; 5] {
    [
        0x21 | (((pts >> 30) & 0x07) as u8) << 1,
        ((pts >> 22) & 0xFF) as u8,
        0x01 | (((pts >> 15) & 0x7F) as u8) << 1,
        ((pts >> 7) & 0xFF) as u8,
        0x01 | ((pts & 0x7F) as u8) << 1,
    ]
}

fn encode_pcr(pcr_base: u64) -> [u8; 6] {
    [
        ((pcr_base >> 25) & 0xFF) as u8,
        ((pcr_base >> 17) & 0xFF) as u8,
        ((pcr_base >> 9) & 0xFF) as u8,
        ((pcr_base >> 1) & 0xFF) as u8,
        (((pcr_base & 1) as u8) << 7) | 0x7E,
        0x00,
    ]
}

fn teletext_pes_packet(pts: u64, continuity: u8) -> [u8; PACKET_SIZE] {
    let mut payload = [0xFFu8; 46];
    payload[0] = 0x10;

    // ETSI EN 300 472 requires a 45-byte PES header (PES_header_data_length = 0x24) for DVB teletext.
    const HEADER_DATA_LEN: usize = 0x24;
    let mut pes = Vec::with_capacity(9 + HEADER_DATA_LEN + payload.len());
    pes.extend_from_slice(&[0x00, 0x00, 0x01, 0xBD]);
    let pes_len = (3 + HEADER_DATA_LEN + payload.len()) as u16;
    pes.extend_from_slice(&pes_len.to_be_bytes());
    pes.extend_from_slice(&[0x84, 0x80, HEADER_DATA_LEN as u8]);
    pes.extend_from_slice(&encode_pts(pts));
    pes.resize(9 + HEADER_DATA_LEN, 0xFF);
    pes.extend_from_slice(&payload);

    let mut pkt = [0xFFu8; PACKET_SIZE];
    pkt[0] = 0x47;
    pkt[1] = 0x40 | ((TELETEXT_PID >> 8) as u8 & 0x1F);
    pkt[2] = TELETEXT_PID as u8;
    pkt[3] = 0x30 | (continuity & 0x0F);
    let pad = PACKET_SIZE - 4 - pes.len();
    pkt[4] = (pad - 1) as u8;
    // Adaptation PCR flag (0x10) so libavformat trusts PES PTS without waiting for a separate PCR PID.
    pkt[5] = 0x10;
    pkt[6..12].copy_from_slice(&encode_pcr(pts));
    pkt[4 + pad..].copy_from_slice(&pes);
    pkt
}

fn null_packet() -> [u8; PACKET_SIZE] {
    let mut pkt = [0xFFu8; PACKET_SIZE];
    pkt[0] = 0x47;
    pkt[1] = ((NULL_PID >> 8) as u8) & 0x1F;
    pkt[2] = NULL_PID as u8;
    pkt[3] = 0x10;
    pkt
}

pub fn write_subs_ts(out: &Path) {
    let mut bytes = Vec::with_capacity(PACKET_SIZE * 12);
    bytes.extend_from_slice(&pat_packet());
    bytes.extend_from_slice(&pmt_packet());
    for (i, &pts) in PTS_TICKS.iter().enumerate() {
        bytes.extend_from_slice(&teletext_pes_packet(pts, i as u8));
    }
    for _ in 0..7 {
        bytes.extend_from_slice(&null_packet());
    }
    fs::write(out, bytes).unwrap_or_else(|e| panic!("cannot write {}: {e}", out.display()));
}
