use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use chrono::{Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};

use crate::config::TimestampSource;
use crate::filename_parser::parse_timestamp_from_filename;

const MAX_JPEG_SCAN_BYTES: usize = 4 * 1024 * 1024;
const MAX_JPEG_SEGMENTS: usize = 256;
const MAX_TIFF_BYTES: usize = 2 * 1024 * 1024;
const MAX_IFD_ENTRIES: usize = 512;
const MAX_IFD_VISITS: usize = 16;
const MAX_IFD_DEPTH: usize = 4;
const MAX_ASCII_TAG_LEN: usize = 64;

const MAX_ISOBMFF_BOXES: usize = 4096;
const MAX_ISOBMFF_DEPTH: usize = 16;
const MAX_EXIF_ITEM_BYTES: usize = 256 * 1024;
const MAX_META_FALLBACK_BYTES: usize = 256 * 1024;
const MAX_IINF_ENTRIES: usize = 1024;
const MAX_ILOC_ITEMS: usize = 1024;
const MAX_ILOC_EXTENTS: usize = 64;

const QUICKTIME_EPOCH_OFFSET_SECS: u64 = 2_082_844_800;
const MIN_VALID_YEAR: i32 = 1990;
const MIN_UNIX_SECS_1990: i64 = 631_152_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

#[derive(Debug, Default)]
struct ExtractedExifTags {
    dt_original: Option<String>,
    dt_digitized: Option<String>,
    dt_modified: Option<String>,
    offset_original: Option<String>,
    offset_digitized: Option<String>,
    offset_modified: Option<String>,
}

fn read_u16(buf: &[u8], offset: usize, endian: Endian) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let bytes = buf.get(offset..end)?;
    let arr = [bytes.first().copied()?, bytes.get(1).copied()?];
    Some(match endian {
        Endian::Little => u16::from_le_bytes(arr),
        Endian::Big => u16::from_be_bytes(arr),
    })
}

fn read_u32(buf: &[u8], offset: usize, endian: Endian) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes = buf.get(offset..end)?;
    let arr = [
        bytes.first().copied()?,
        bytes.get(1).copied()?,
        bytes.get(2).copied()?,
        bytes.get(3).copied()?,
    ];
    Some(match endian {
        Endian::Little => u32::from_le_bytes(arr),
        Endian::Big => u32::from_be_bytes(arr),
    })
}

fn read_u16_be(buf: &[u8], offset: usize) -> Option<u16> {
    read_u16(buf, offset, Endian::Big)
}

fn read_u32_be(buf: &[u8], offset: usize) -> Option<u32> {
    read_u32(buf, offset, Endian::Big)
}

fn read_u64_be(buf: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    let bytes = buf.get(offset..end)?;
    let mut arr = [0u8; 8];
    arr.copy_from_slice(bytes);
    Some(u64::from_be_bytes(arr))
}

fn read_sized_uint_be(buf: &[u8], offset: usize, size: u8) -> Option<u64> {
    match size {
        0 => Some(0),
        4 => read_u32_be(buf, offset).map(|v| v as u64),
        8 => read_u64_be(buf, offset),
        _ => None,
    }
}

fn parse_exif_offset(raw: &str) -> Option<FixedOffset> {
    let s = raw.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("Z") {
        return FixedOffset::east_opt(0);
    }
    let mut chars = s.chars();
    let sign = match chars.next()? {
        '+' => 1i32,
        '-' => -1i32,
        _ => return None,
    };
    let rest: &str = chars.as_str();
    let (h_str, m_str) = if rest.len() == 5 && rest.as_bytes().get(2) == Some(&b':') {
        (rest.get(0..2)?, rest.get(3..5)?)
    } else if rest.len() == 4 {
        (rest.get(0..2)?, rest.get(2..4)?)
    } else if rest.len() == 2 {
        (rest, "00")
    } else {
        return None;
    };
    if !h_str.bytes().all(|b| b.is_ascii_digit()) || !m_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = h_str.parse().ok()?;
    let mins: i32 = m_str.parse().ok()?;
    if !(0..=23).contains(&hours) || !(0..=59).contains(&mins) {
        return None;
    }
    let total_secs = hours
        .checked_mul(3600)?
        .checked_add(mins.checked_mul(60)?)?
        .checked_mul(sign)?;
    FixedOffset::east_opt(total_secs)
}

fn parse_exif_datetime(raw: &str, offset: Option<FixedOffset>) -> Option<i64> {
    let s = raw.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if !s.is_ascii() || s.len() < 19 {
        return None;
    }

    let bytes = s.as_bytes();
    let sep1 = *bytes.get(4)?;
    let sep2 = *bytes.get(7)?;
    let sep_dt = *bytes.get(10)?;
    let sep_t1 = *bytes.get(13)?;
    let sep_t2 = *bytes.get(16)?;

    if !matches!(sep1, b':' | b'-') || !matches!(sep2, b':' | b'-') {
        return None;
    }
    if !matches!(sep_dt, b' ' | b'T') {
        return None;
    }
    if sep_t1 != b':' || sep_t2 != b':' {
        return None;
    }

    // Optional trailing fractional seconds only (e.g. ".123"); reject arbitrary junk.
    if let Some(tail) = s.get(19..) {
        if !tail.is_empty() {
            let frac = tail.strip_prefix('.')?;
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
    }

    let year_str = s.get(0..4)?;
    let month_str = s.get(5..7)?;
    let day_str = s.get(8..10)?;
    let hour_str = s.get(11..13)?;
    let min_str = s.get(14..16)?;
    let sec_str = s.get(17..19)?;

    if !year_str.bytes().all(|b| b.is_ascii_digit())
        || !month_str.bytes().all(|b| b.is_ascii_digit())
        || !day_str.bytes().all(|b| b.is_ascii_digit())
        || !hour_str.bytes().all(|b| b.is_ascii_digit())
        || !min_str.bytes().all(|b| b.is_ascii_digit())
        || !sec_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let year: i32 = year_str.parse().ok()?;
    let month: u32 = month_str.parse().ok()?;
    let day: u32 = day_str.parse().ok()?;
    let hour: u32 = hour_str.parse().ok()?;
    let min: u32 = min_str.parse().ok()?;
    let sec: u32 = sec_str.parse().ok()?;

    let max_year = Local::now().year() + 1;
    if year < MIN_VALID_YEAR || year > max_year {
        return None;
    }

    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    let time = NaiveTime::from_hms_opt(hour, min, sec)?;
    let naive = NaiveDateTime::new(date, time);

    match offset {
        Some(off) => off.from_local_datetime(&naive).single().map(|dt| dt.timestamp()),
        None => Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|dt| dt.timestamp()),
    }
}

fn extract_ascii_tag_value(
    tiff: &[u8],
    endian: Endian,
    count: u32,
    val_bytes: &[u8],
) -> Option<String> {
    let len = usize::try_from(count).ok()?;
    if len == 0 || len > MAX_ASCII_TAG_LEN {
        return None;
    }
    let raw_slice = if len <= 4 {
        val_bytes.get(..len)?
    } else {
        let off = read_u32(val_bytes, 0, endian)? as usize;
        let end = off.checked_add(len)?;
        tiff.get(off..end)?
    };
    let nul_pos = raw_slice
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_slice.len());
    let trimmed_bytes = raw_slice.get(..nul_pos)?;
    let s = std::str::from_utf8(trimmed_bytes).ok()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn walk_ifd(
    tiff: &[u8],
    endian: Endian,
    ifd_offset: usize,
    visited: &mut HashSet<usize>,
    visits: &mut usize,
    tags: &mut ExtractedExifTags,
    depth: usize,
) {
    if depth > MAX_IFD_DEPTH || *visits >= MAX_IFD_VISITS {
        return;
    }
    if ifd_offset >= tiff.len() || !visited.insert(ifd_offset) {
        return;
    }
    *visits += 1;

    let Some(entry_count_u16) = read_u16(tiff, ifd_offset, endian) else {
        return;
    };
    let entry_count = entry_count_u16 as usize;
    if entry_count > MAX_IFD_ENTRIES {
        return;
    }

    let Some(entries_start) = ifd_offset.checked_add(2) else {
        return;
    };

    for i in 0..entry_count {
        let Some(entry_delta) = i.checked_mul(12) else {
            return;
        };
        let Some(entry_off) = entries_start.checked_add(entry_delta) else {
            return;
        };
        let Some(entry_end) = entry_off.checked_add(12) else {
            return;
        };
        let Some(entry) = tiff.get(entry_off..entry_end) else {
            return;
        };

        let Some(tag) = read_u16(entry, 0, endian) else {
            return;
        };
        let Some(field_type) = read_u16(entry, 2, endian) else {
            return;
        };
        let Some(count) = read_u32(entry, 4, endian) else {
            return;
        };
        let Some(val_bytes) = entry.get(8..12) else {
            return;
        };

        if tag == 0x8769 {
            // Exif SubIFD pointer (LONG or IFD type, count == 1)
            if (field_type == 4 || field_type == 13) && count == 1 {
                if let Some(sub_off) = read_u32(val_bytes, 0, endian) {
                    walk_ifd(
                        tiff,
                        endian,
                        sub_off as usize,
                        visited,
                        visits,
                        tags,
                        depth + 1,
                    );
                }
            }
            continue;
        }

        if field_type == 2
            && matches!(
                tag,
                0x9003 | 0x9004 | 0x0132 | 0x9010 | 0x9011 | 0x9012
            )
        {
            if let Some(val) = extract_ascii_tag_value(tiff, endian, count, val_bytes) {
                match tag {
                    0x9003 if tags.dt_original.is_none() => tags.dt_original = Some(val),
                    0x9004 if tags.dt_digitized.is_none() => tags.dt_digitized = Some(val),
                    0x0132 if tags.dt_modified.is_none() => tags.dt_modified = Some(val),
                    0x9011 if tags.offset_original.is_none() => tags.offset_original = Some(val),
                    0x9012 if tags.offset_digitized.is_none() => tags.offset_digitized = Some(val),
                    0x9010 if tags.offset_modified.is_none() => tags.offset_modified = Some(val),
                    _ => {}
                }
            }
        }
    }
}

/// Extracts capture timestamp (Unix seconds) from a raw TIFF/EXIF payload.
pub fn extract_exif_timestamp_from_tiff(tiff: &[u8]) -> Option<i64> {
    let bounded_len = tiff.len().min(MAX_TIFF_BYTES);
    let tiff = tiff.get(..bounded_len)?;
    if tiff.len() < 8 {
        return None;
    }

    let endian = match tiff.get(0..2) {
        Some(b"II") => Endian::Little,
        Some(b"MM") => Endian::Big,
        _ => return None,
    };

    if read_u16(tiff, 2, endian)? != 0x002A {
        return None;
    }

    let ifd0_offset = read_u32(tiff, 4, endian)? as usize;
    let mut visited = HashSet::new();
    let mut visits = 0usize;
    let mut tags = ExtractedExifTags::default();

    walk_ifd(tiff, endian, ifd0_offset, &mut visited, &mut visits, &mut tags, 0);

    let candidates: [(&Option<String>, [&Option<String>; 3]); 3] = [
        (
            &tags.dt_original,
            [
                &tags.offset_original,
                &tags.offset_digitized,
                &tags.offset_modified,
            ],
        ),
        (
            &tags.dt_digitized,
            [
                &tags.offset_digitized,
                &tags.offset_original,
                &tags.offset_modified,
            ],
        ),
        (
            &tags.dt_modified,
            [
                &tags.offset_modified,
                &tags.offset_original,
                &tags.offset_digitized,
            ],
        ),
    ];

    for (dt_opt, off_opts) in candidates {
        let Some(dt_str) = dt_opt else {
            continue;
        };
        let parsed_offset = off_opts
            .iter()
            .filter_map(|o| o.as_deref())
            .find_map(parse_exif_offset);
        if let Some(ts) = parse_exif_datetime(dt_str, parsed_offset) {
            return Some(ts);
        }
    }

    None
}

/// Extracts capture timestamp (Unix seconds) from JPEG bytes by scanning APP1 `Exif\0\0` segments.
pub fn extract_jpeg_exif_timestamp(data: &[u8]) -> Option<i64> {
    if data.get(0..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }

    let scan_limit = data.len().min(MAX_JPEG_SCAN_BYTES);
    let mut pos = 2usize;
    let mut segments = 0usize;

    while pos < scan_limit && segments < MAX_JPEG_SEGMENTS {
        if data.get(pos) != Some(&0xFF) {
            break;
        }
        while pos < scan_limit && data.get(pos) == Some(&0xFF) {
            pos = pos.checked_add(1)?;
        }
        if pos >= scan_limit {
            break;
        }

        let marker = *data.get(pos)?;
        pos = pos.checked_add(1)?;

        // Standalone markers without length
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD8) {
            segments += 1;
            continue;
        }
        // EOI or SOS (entropy-coded scan data follows SOS)
        if marker == 0xD9 || marker == 0xDA {
            break;
        }

        let len_end = pos.checked_add(2)?;
        let len_bytes = data.get(pos..len_end)?;
        let seg_len = u16::from_be_bytes([*len_bytes.first()?, *len_bytes.get(1)?]) as usize;
        if seg_len < 2 {
            return None;
        }
        let seg_end = pos.checked_add(seg_len)?;
        if seg_end > scan_limit {
            return None;
        }

        let payload = data.get(len_end..seg_end)?;
        if marker == 0xE1 && payload.starts_with(b"Exif\0\0") {
            if let Some(tiff) = payload.get(6..) {
                if let Some(ts) = extract_exif_timestamp_from_tiff(tiff) {
                    return Some(ts);
                }
            }
        }

        pos = seg_end;
        segments += 1;
    }

    None
}

#[derive(Debug, Clone, Copy)]
struct IsoBox {
    box_type: [u8; 4],
    payload_start: u64,
    end: u64,
}

fn read_box_header<R: Read + Seek>(
    reader: &mut R,
    pos: u64,
    container_end: u64,
    allow_eof_zero_size: bool,
) -> Option<IsoBox> {
    if pos.checked_add(8)? > container_end {
        return None;
    }
    reader.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr = [0u8; 8];
    reader.read_exact(&mut hdr).ok()?;

    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
    let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];

    let (header_len, box_end) = if size32 == 0 {
        if !allow_eof_zero_size || box_type == *b"mvhd" {
            return None;
        }
        (8u64, container_end)
    } else if size32 == 1 {
        if pos.checked_add(16)? > container_end {
            return None;
        }
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).ok()?;
        let size64 = u64::from_be_bytes(ext);
        if size64 < 16 {
            return None;
        }
        let end = pos.checked_add(size64)?;
        if end > container_end {
            return None;
        }
        (16u64, end)
    } else if size32 < 8 {
        return None;
    } else {
        let end = pos.checked_add(size32)?;
        if end > container_end {
            return None;
        }
        (8u64, end)
    };

    let payload_start = pos.checked_add(header_len)?;
    if payload_start > box_end {
        return None;
    }
    Some(IsoBox {
        box_type,
        payload_start,
        end: box_end,
    })
}

fn validate_unix_timestamp(unix_i64: i64) -> Option<i64> {
    if unix_i64 < MIN_UNIX_SECS_1990 {
        return None;
    }
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(unix_i64, 0)?;
    let max_year = Local::now().year() + 1;
    if dt.year() < MIN_VALID_YEAR || dt.year() > max_year {
        return None;
    }
    Some(unix_i64)
}

fn parse_mvhd_box<R: Read + Seek>(reader: &mut R, b: &IsoBox) -> Option<i64> {
    let payload_len = b.end.checked_sub(b.payload_start)?;
    if payload_len < 8 {
        return None;
    }
    reader.seek(SeekFrom::Start(b.payload_start)).ok()?;
    let to_read = payload_len.min(16) as usize;
    let mut buf = [0u8; 16];
    reader.read_exact(buf.get_mut(..to_read)?).ok()?;

    let version = *buf.first()?;
    let qt_secs: u64 = match version {
        0 => {
            if to_read < 8 {
                return None;
            }
            u32::from_be_bytes([
                *buf.get(4)?,
                *buf.get(5)?,
                *buf.get(6)?,
                *buf.get(7)?,
            ]) as u64
        }
        1 => {
            if to_read < 12 {
                return None;
            }
            u64::from_be_bytes([
                *buf.get(4)?,
                *buf.get(5)?,
                *buf.get(6)?,
                *buf.get(7)?,
                *buf.get(8)?,
                *buf.get(9)?,
                *buf.get(10)?,
                *buf.get(11)?,
            ])
        }
        _ => return None,
    };

    if qt_secs == 0 {
        return None;
    }
    let unix_u64 = qt_secs.checked_sub(QUICKTIME_EPOCH_OFFSET_SECS)?;
    let unix_i64 = i64::try_from(unix_u64).ok()?;
    validate_unix_timestamp(unix_i64)
}

fn walk_moov_for_mvhd<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    box_count: &mut usize,
    depth: usize,
) -> Option<i64> {
    if depth > MAX_ISOBMFF_DEPTH {
        return None;
    }
    let mut pos = start;
    while pos < end {
        *box_count += 1;
        if *box_count > MAX_ISOBMFF_BOXES {
            return None;
        }
        let b = read_box_header(reader, pos, end, false)?;
        if b.box_type == *b"mvhd" {
            if let Some(ts) = parse_mvhd_box(reader, &b) {
                return Some(ts);
            }
        }
        pos = b.end;
    }
    None
}

/// Streaming MP4/QuickTime `mvhd` creation timestamp extractor (seconds since Unix epoch).
/// Seeks past `mdat` and other large boxes without reading video payloads into memory.
pub fn extract_mp4_creation_timestamp<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
) -> Option<i64> {
    let mut pos = 0u64;
    let mut box_count = 0usize;

    while pos < file_len {
        box_count += 1;
        if box_count > MAX_ISOBMFF_BOXES {
            return None;
        }
        let b = read_box_header(reader, pos, file_len, true)?;
        if b.box_type == *b"moov" {
            if let Some(ts) = walk_moov_for_mvhd(reader, b.payload_start, b.end, &mut box_count, 1) {
                return Some(ts);
            }
        }
        pos = b.end;
    }
    None
}

fn read_box_payload_bounded<R: Read + Seek>(
    reader: &mut R,
    b: &IsoBox,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let len_u64 = b.end.checked_sub(b.payload_start)?;
    let len = usize::try_from(len_u64).ok()?;
    if len > max_bytes {
        return None;
    }
    reader.seek(SeekFrom::Start(b.payload_start)).ok()?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn parse_iinf_exif_item_ids(payload: &[u8]) -> Vec<u32> {
    let mut ids = Vec::new();
    let Some(&version) = payload.first() else {
        return ids;
    };
    if payload.len() < 6 {
        return ids;
    }

    let (entry_count, mut pos) = if version == 0 {
        let Some(cnt) = read_u16_be(payload, 4) else {
            return ids;
        };
        (cnt as usize, 6usize)
    } else {
        let Some(cnt) = read_u32_be(payload, 4) else {
            return ids;
        };
        (cnt as usize, 8usize)
    };

    let bounded_entries = entry_count.min(MAX_IINF_ENTRIES);
    for _ in 0..bounded_entries {
        if pos >= payload.len() {
            break;
        }
        let Some(size32) = read_u32_be(payload, pos) else {
            break;
        };
        let Some(box_type) = payload.get(pos + 4..pos + 8) else {
            break;
        };
        let size = size32 as usize;
        if size < 8 {
            break;
        }
        let Some(box_end) = pos.checked_add(size) else {
            break;
        };
        if box_end > payload.len() {
            break;
        }

        if box_type == b"infe" {
            let infe = match payload.get(pos + 8..box_end) {
                Some(s) => s,
                None => break,
            };
            if let Some(&infe_ver) = infe.first() {
                if infe_ver == 2 && infe.len() >= 12 {
                    if let Some(item_id) = read_u16_be(infe, 4) {
                        if infe.get(8..12) == Some(b"Exif") {
                            ids.push(item_id as u32);
                        }
                    }
                } else if infe_ver >= 3 && infe.len() >= 14 {
                    if let Some(item_id) = read_u32_be(infe, 4) {
                        if infe.get(10..14) == Some(b"Exif") {
                            ids.push(item_id);
                        }
                    }
                } else if infe_ver <= 1 && infe.len() >= 13 {
                    // Legacy infe v0/v1: item_id (2) + protection_index (2) + null-terminated item_name
                    if let Some(item_id) = read_u16_be(infe, 4) {
                        if let Some(rest) = infe.get(8..) {
                            let name_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                            if rest.get(..name_end) == Some(b"Exif") {
                                ids.push(item_id as u32);
                            }
                        }
                    }
                }
            }
        }
        pos = box_end;
    }

    ids
}

#[derive(Debug, Clone)]
struct IlocItem {
    construction_method: u8,
    extents: Vec<(u64, u64)>,
}

fn parse_iloc_box(payload: &[u8]) -> HashMap<u32, IlocItem> {
    let mut map = HashMap::new();
    if payload.len() < 8 {
        return map;
    }
    let version = match payload.first() {
        Some(&v) if v <= 2 => v,
        _ => return map,
    };

    let b4 = match payload.get(4) {
        Some(&v) => v,
        None => return map,
    };
    let b5 = match payload.get(5) {
        Some(&v) => v,
        None => return map,
    };

    let offset_size = b4 >> 4;
    let length_size = b4 & 0x0F;
    let base_offset_size = b5 >> 4;
    let index_size = if version == 1 || version == 2 {
        b5 & 0x0F
    } else {
        0
    };

    let valid_sizes = |s: u8| matches!(s, 0 | 4 | 8);
    if !valid_sizes(offset_size)
        || !valid_sizes(length_size)
        || !valid_sizes(base_offset_size)
        || !valid_sizes(index_size)
    {
        return map;
    }

    let (item_count, mut pos) = if version < 2 {
        let Some(cnt) = read_u16_be(payload, 6) else {
            return map;
        };
        (cnt as usize, 8usize)
    } else {
        if payload.len() < 10 {
            return map;
        }
        let Some(cnt) = read_u32_be(payload, 6) else {
            return map;
        };
        (cnt as usize, 10usize)
    };

    let bounded_items = item_count.min(MAX_ILOC_ITEMS);
    for _ in 0..bounded_items {
        let item_id = if version < 2 {
            let Some(id) = read_u16_be(payload, pos) else {
                break;
            };
            pos = match pos.checked_add(2) {
                Some(p) => p,
                None => break,
            };
            id as u32
        } else {
            let Some(id) = read_u32_be(payload, pos) else {
                break;
            };
            pos = match pos.checked_add(4) {
                Some(p) => p,
                None => break,
            };
            id
        };

        let construction_method = if version == 1 || version == 2 {
            let Some(cm) = read_u16_be(payload, pos) else {
                break;
            };
            pos = match pos.checked_add(2) {
                Some(p) => p,
                None => break,
            };
            (cm & 0x000F) as u8
        } else {
            0u8
        };

        // data_reference_index (2 bytes)
        if read_u16_be(payload, pos).is_none() {
            break;
        }
        pos = match pos.checked_add(2) {
            Some(p) => p,
            None => break,
        };

        let Some(base_offset) = read_sized_uint_be(payload, pos, base_offset_size) else {
            break;
        };
        pos = match pos.checked_add(base_offset_size as usize) {
            Some(p) => p,
            None => break,
        };

        let Some(extent_count) = read_u16_be(payload, pos) else {
            break;
        };
        pos = match pos.checked_add(2) {
            Some(p) => p,
            None => break,
        };

        if extent_count as usize > MAX_ILOC_EXTENTS {
            break;
        }

        let mut extents = Vec::with_capacity(extent_count as usize);
        let mut parse_ok = true;
        for _ in 0..extent_count {
            if (version == 1 || version == 2) && index_size > 0 {
                if read_sized_uint_be(payload, pos, index_size).is_none() {
                    parse_ok = false;
                    break;
                }
                pos = match pos.checked_add(index_size as usize) {
                    Some(p) => p,
                    None => {
                        parse_ok = false;
                        break;
                    }
                };
            }

            let Some(ext_off) = read_sized_uint_be(payload, pos, offset_size) else {
                parse_ok = false;
                break;
            };
            pos = match pos.checked_add(offset_size as usize) {
                Some(p) => p,
                None => {
                    parse_ok = false;
                    break;
                }
            };

            let Some(ext_len) = read_sized_uint_be(payload, pos, length_size) else {
                parse_ok = false;
                break;
            };
            pos = match pos.checked_add(length_size as usize) {
                Some(p) => p,
                None => {
                    parse_ok = false;
                    break;
                }
            };

            let Some(abs_off) = base_offset.checked_add(ext_off) else {
                parse_ok = false;
                break;
            };
            extents.push((abs_off, ext_len));
        }

        if !parse_ok {
            break;
        }
        map.insert(
            item_id,
            IlocItem {
                construction_method,
                extents,
            },
        );
    }

    map
}

fn parse_heif_exif_item_payload(payload: &[u8]) -> Option<i64> {
    if payload.starts_with(b"Exif\0\0") {
        if let Some(ts) = extract_exif_timestamp_from_tiff(payload.get(6..)?) {
            return Some(ts);
        }
    }
    if payload.starts_with(b"II\x2a\x00") || payload.starts_with(b"MM\x00\x2a") {
        if let Some(ts) = extract_exif_timestamp_from_tiff(payload) {
            return Some(ts);
        }
    }

    let off_bytes = payload.get(0..4)?;
    let tiff_offset = u32::from_be_bytes([
        *off_bytes.first()?,
        *off_bytes.get(1)?,
        *off_bytes.get(2)?,
        *off_bytes.get(3)?,
    ]) as usize;
    let start = 4usize.checked_add(tiff_offset)?;
    let rest = payload.get(start..)?;
    if rest.starts_with(b"Exif\0\0") {
        extract_exif_timestamp_from_tiff(rest.get(6..)?)
    } else {
        extract_exif_timestamp_from_tiff(rest)
    }
}

fn read_iloc_item_bytes<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    item: &IlocItem,
    idat_range: Option<(u64, u64)>,
) -> Option<Vec<u8>> {
    let mut total_len = 0usize;
    for &(_, len) in &item.extents {
        let len_usize = usize::try_from(len).ok()?;
        total_len = total_len.checked_add(len_usize)?;
        if total_len > MAX_EXIF_ITEM_BYTES {
            return None;
        }
    }
    if total_len == 0 {
        return None;
    }

    let mut out = Vec::with_capacity(total_len);
    for &(offset, len) in &item.extents {
        let len_usize = usize::try_from(len).ok()?;
        let (abs_start, bound_end) = match item.construction_method {
            0 => (offset, file_len),
            1 => {
                let (idat_start, idat_end) = idat_range?;
                (idat_start.checked_add(offset)?, idat_end)
            }
            _ => return None,
        };
        let abs_end = abs_start.checked_add(len)?;
        if abs_end > bound_end {
            return None;
        }
        reader.seek(SeekFrom::Start(abs_start)).ok()?;
        let prev_len = out.len();
        out.resize(prev_len + len_usize, 0);
        reader.read_exact(out.get_mut(prev_len..)?).ok()?;
    }

    Some(out)
}

fn parse_heic_meta_box<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    meta_box: &IsoBox,
    box_count: &mut usize,
    depth: usize,
) -> Option<i64> {
    const MAX_EXIF_ITEMS_PER_META: usize = 32;
    if depth > MAX_ISOBMFF_DEPTH {
        return None;
    }
    // `meta` is a FullBox: 4 bytes version + flags before child boxes.
    let children_start = meta_box.payload_start.checked_add(4)?;
    if children_start > meta_box.end {
        return None;
    }

    let mut exif_item_ids: Vec<u32> = Vec::new();
    let mut seen_exif_ids: HashSet<u32> = HashSet::new();
    let mut iloc_map: HashMap<u32, IlocItem> = HashMap::new();
    let mut idat_range: Option<(u64, u64)> = None;

    let mut pos = children_start;
    while pos < meta_box.end {
        *box_count += 1;
        if *box_count > MAX_ISOBMFF_BOXES {
            break;
        }
        let Some(child) = read_box_header(reader, pos, meta_box.end, false) else {
            break;
        };
        if child.box_type == *b"iinf" {
            if let Some(payload) = read_box_payload_bounded(reader, &child, MAX_EXIF_ITEM_BYTES) {
                for id in parse_iinf_exif_item_ids(&payload) {
                    if exif_item_ids.len() >= MAX_EXIF_ITEMS_PER_META {
                        break;
                    }
                    if seen_exif_ids.insert(id) {
                        exif_item_ids.push(id);
                    }
                }
            }
        } else if child.box_type == *b"iloc" {
            if let Some(payload) = read_box_payload_bounded(reader, &child, MAX_EXIF_ITEM_BYTES) {
                iloc_map = parse_iloc_box(&payload);
            }
        } else if child.box_type == *b"idat" {
            idat_range = Some((child.payload_start, child.end));
        }
        pos = child.end;
    }

    for item_id in exif_item_ids {
        if let Some(iloc_item) = iloc_map.get(&item_id) {
            if let Some(bytes) = read_iloc_item_bytes(reader, file_len, iloc_item, idat_range) {
                if let Some(ts) = parse_heif_exif_item_payload(&bytes) {
                    return Some(ts);
                }
            }
        }
    }

    // Bounded fallback: scan up to MAX_META_FALLBACK_BYTES inside `meta` for `Exif\0\0` + TIFF header.
    let avail = meta_box.end.saturating_sub(children_start);
    let to_read = avail.min(MAX_META_FALLBACK_BYTES as u64) as usize;
    if to_read >= 14 && reader.seek(SeekFrom::Start(children_start)).is_ok() {
        let mut buf = vec![0u8; to_read];
        if reader.read_exact(&mut buf).is_ok() {
            for (idx, win) in buf.windows(6).enumerate() {
                if win == b"Exif\0\0" {
                    if let Some(tiff) = buf.get(idx + 6..) {
                        if let Some(ts) = extract_exif_timestamp_from_tiff(tiff) {
                            return Some(ts);
                        }
                    }
                }
            }
        }
    }

    None
}

/// Streaming HEIC / HEIF / AVIF EXIF timestamp extractor (seconds since Unix epoch).
pub fn extract_heic_exif_timestamp<R: Read + Seek>(reader: &mut R, file_len: u64) -> Option<i64> {
    let mut pos = 0u64;
    let mut box_count = 0usize;

    while pos < file_len {
        box_count += 1;
        if box_count > MAX_ISOBMFF_BOXES {
            return None;
        }
        let b = read_box_header(reader, pos, file_len, true)?;
        if b.box_type == *b"meta" {
            if let Some(ts) = parse_heic_meta_box(reader, file_len, &b, &mut box_count, 1) {
                return Some(ts);
            }
        }
        pos = b.end;
    }
    None
}

fn open_regular_file_read_only(path: &Path) -> Option<(File, u64)> {
    let symlink_meta = fs::symlink_metadata(path).ok()?;
    if !symlink_meta.is_file() || symlink_meta.file_type().is_symlink() {
        return None;
    }

    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    Some((file, meta.len()))
}

fn read_prefix_bounded(file: &mut File, max_bytes: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Extracts capture timestamp (Unix seconds) from a local photo/video file.
/// Rejects symlinks and non-regular files.
pub fn extract_capture_timestamp(path: &Path) -> Option<i64> {
    let (mut file, file_len) = open_regular_file_read_only(path)?;
    if file_len < 8 {
        return None;
    }

    let mut magic = [0u8; 16];
    let magic_len = file.read(&mut magic).ok()?;
    let head = magic.get(..magic_len)?;

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. JPEG (magic SOI or extension)
    if head.starts_with(&[0xFF, 0xD8]) || matches!(ext.as_str(), "jpg" | "jpeg") {
        let data = read_prefix_bounded(&mut file, MAX_JPEG_SCAN_BYTES)?;
        return extract_jpeg_exif_timestamp(&data);
    }

    // 2. TIFF / RAW (magic II/MM or extension)
    if head.starts_with(b"II\x2a\x00")
        || head.starts_with(b"MM\x00\x2a")
        || matches!(
            ext.as_str(),
            "tif" | "tiff" | "dng" | "nef" | "cr2" | "arw" | "orf" | "raf" | "rw2" | "pef" | "sr2"
        )
    {
        let data = read_prefix_bounded(&mut file, MAX_TIFF_BYTES)?;
        if let Some(ts) = extract_exif_timestamp_from_tiff(&data) {
            return Some(ts);
        }
    }

    // 3. ISO-BMFF (HEIC/HEIF/AVIF vs MP4/MOV/M4V/3GP)
    let is_ftyp = head.get(4..8) == Some(b"ftyp");
    let major_brand = head.get(8..12);
    let is_heif_brand = matches!(
        major_brand,
        Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis")
    );
    let is_heif_ext = matches!(ext.as_str(), "heic" | "heif" | "avif");
    let is_video_ext = matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp" | "3g2");

    if is_heif_brand || is_heif_ext {
        if let Some(ts) = extract_heic_exif_timestamp(&mut file, file_len) {
            return Some(ts);
        }
        return extract_mp4_creation_timestamp(&mut file, file_len);
    }

    if is_video_ext || is_ftyp {
        if let Some(ts) = extract_mp4_creation_timestamp(&mut file, file_len) {
            return Some(ts);
        }
        return extract_heic_exif_timestamp(&mut file, file_len);
    }

    None
}

/// Resolves capture timestamp according to the configured `TimestampSource` priority.
pub fn resolve_capture_timestamp(path: &Path, mtime_secs: i64, source: TimestampSource) -> i64 {
    match source {
        TimestampSource::AutoMetadata => extract_capture_timestamp(path)
            .or_else(|| parse_timestamp_from_filename(path))
            .unwrap_or(mtime_secs),
        TimestampSource::FilenameOnly => {
            parse_timestamp_from_filename(path).unwrap_or(mtime_secs)
        }
        TimestampSource::FileMtime => mtime_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tempfile::tempdir;

    fn build_tiff_le_with_datetime_original(dt: &str) -> Vec<u8> {
        let mut tiff = Vec::new();
        // TIFF header: II + 0x002A + IFD0 offset (8)
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&0x002Au16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());

        // IFD0 at offset 8: 1 entry (0x8769 Exif SubIFD pointer)
        // Size: 2 + 12 + 4 = 18 -> ends at 26
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x8769u16.to_le_bytes());
        tiff.extend_from_slice(&4u16.to_le_bytes()); // LONG
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&26u32.to_le_bytes()); // SubIFD at 26
        tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD

        // SubIFD at offset 26: 1 entry (0x9003 DateTimeOriginal)
        // Size: 2 + 12 + 4 = 18 -> ends at 44
        let mut str_bytes = dt.as_bytes().to_vec();
        str_bytes.push(0);
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x9003u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes()); // ASCII
        tiff.extend_from_slice(&(str_bytes.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&44u32.to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());

        tiff.extend_from_slice(&str_bytes);
        tiff
    }

    fn build_tiff_be_create_date_with_offset(dt: &str, offset_str: &str) -> Vec<u8> {
        let mut tiff = Vec::new();
        // TIFF header: MM + 0x002A + IFD0 offset (8)
        tiff.extend_from_slice(b"MM");
        tiff.extend_from_slice(&0x002Au16.to_be_bytes());
        tiff.extend_from_slice(&8u32.to_be_bytes());

        // IFD0 at 8: 1 entry (0x8769 -> SubIFD at 26)
        tiff.extend_from_slice(&1u16.to_be_bytes());
        tiff.extend_from_slice(&0x8769u16.to_be_bytes());
        tiff.extend_from_slice(&4u16.to_be_bytes());
        tiff.extend_from_slice(&1u32.to_be_bytes());
        tiff.extend_from_slice(&26u32.to_be_bytes());
        tiff.extend_from_slice(&0u32.to_be_bytes());

        // SubIFD at 26: 2 entries (0x9004 CreateDate, 0x9012 OffsetTimeDigitized)
        // Size: 2 + 24 + 4 = 30 -> ends at 56
        let mut dt_bytes = dt.as_bytes().to_vec();
        dt_bytes.push(0);
        let mut off_bytes = offset_str.as_bytes().to_vec();
        off_bytes.push(0);

        let dt_off = 56u32;
        let off_off = dt_off + dt_bytes.len() as u32;

        tiff.extend_from_slice(&2u16.to_be_bytes());
        // Entry 1: 0x9004
        tiff.extend_from_slice(&0x9004u16.to_be_bytes());
        tiff.extend_from_slice(&2u16.to_be_bytes());
        tiff.extend_from_slice(&(dt_bytes.len() as u32).to_be_bytes());
        tiff.extend_from_slice(&dt_off.to_be_bytes());
        // Entry 2: 0x9012
        tiff.extend_from_slice(&0x9012u16.to_be_bytes());
        tiff.extend_from_slice(&2u16.to_be_bytes());
        tiff.extend_from_slice(&(off_bytes.len() as u32).to_be_bytes());
        tiff.extend_from_slice(&off_off.to_be_bytes());
        tiff.extend_from_slice(&0u32.to_be_bytes());

        tiff.extend_from_slice(&dt_bytes);
        tiff.extend_from_slice(&off_bytes);
        tiff
    }

    fn wrap_jpeg_app1(tiff: &[u8]) -> Vec<u8> {
        let mut jpg = Vec::new();
        jpg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        // APP0 dummy segment first to test multi-segment scanning
        jpg.extend_from_slice(&[0xFF, 0xE0]);
        jpg.extend_from_slice(&6u16.to_be_bytes());
        jpg.extend_from_slice(b"JFIF");
        // APP1 Exif
        let payload_len = 6 + tiff.len();
        let seg_len = (2 + payload_len) as u16;
        jpg.extend_from_slice(&[0xFF, 0xE1]);
        jpg.extend_from_slice(&seg_len.to_be_bytes());
        jpg.extend_from_slice(b"Exif\0\0");
        jpg.extend_from_slice(tiff);
        jpg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]); // SOS
        jpg.extend_from_slice(&[0xFF, 0xD9]); // EOI
        jpg
    }

    fn iso_box(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(box_type);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn test_jpeg_le_exif_datetime_original() {
        let tiff = build_tiff_le_with_datetime_original("2024:07:15 14:30:45");
        let jpg = wrap_jpeg_app1(&tiff);
        let ts = extract_jpeg_exif_timestamp(&jpg).unwrap();

        let expected = Local
            .from_local_datetime(&NaiveDateTime::new(
                NaiveDate::from_ymd_opt(2024, 7, 15).unwrap(),
                NaiveTime::from_hms_opt(14, 30, 45).unwrap(),
            ))
            .earliest()
            .unwrap()
            .timestamp();
        assert_eq!(ts, expected);
    }

    #[test]
    fn test_jpeg_be_create_date_with_offset() {
        let tiff = build_tiff_be_create_date_with_offset("2025:01:02 09:00:00", "+09:00");
        let jpg = wrap_jpeg_app1(&tiff);
        let ts = extract_jpeg_exif_timestamp(&jpg).unwrap();

        // 2025-01-02 09:00:00 +09:00 == 2025-01-02 00:00:00 UTC
        let expected = chrono::DateTime::parse_from_rfc3339("2025-01-02T00:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(ts, expected);
    }

    #[test]
    fn test_heic_iinf_iloc_exif_extraction() {
        let tiff = build_tiff_be_create_date_with_offset("2024:11:20 12:34:56", "+00:00");
        let mut exif_item = Vec::new();
        exif_item.extend_from_slice(&6u32.to_be_bytes()); // exif_tiff_header_offset = 6
        exif_item.extend_from_slice(b"Exif\0\0");
        exif_item.extend_from_slice(&tiff);

        let ftyp = iso_box(b"ftyp", b"heic\0\0\0\0heicmif1");

        // Build infe v2: version(1)=2, flags(3)=0, item_id(2)=42, protection(2)=0, type="Exif", name="Exif\0"
        let mut infe_payload = Vec::new();
        infe_payload.extend_from_slice(&[2, 0, 0, 0]);
        infe_payload.extend_from_slice(&42u16.to_be_bytes());
        infe_payload.extend_from_slice(&0u16.to_be_bytes());
        infe_payload.extend_from_slice(b"Exif");
        infe_payload.extend_from_slice(b"Exif\0");
        let infe_box = iso_box(b"infe", &infe_payload);

        // iinf v0: version(1)=0, flags(3)=0, count(2)=1, infe_box
        let mut iinf_payload = Vec::new();
        iinf_payload.extend_from_slice(&[0, 0, 0, 0]);
        iinf_payload.extend_from_slice(&1u16.to_be_bytes());
        iinf_payload.extend_from_slice(&infe_box);
        let iinf_box = iso_box(b"iinf", &iinf_payload);

        // Placeholder iloc to compute exact file offset of mdat payload
        let build_iloc = |exif_offset: u32, exif_len: u32| -> Vec<u8> {
            let mut iloc_payload = Vec::new();
            iloc_payload.extend_from_slice(&[0, 0, 0, 0]); // v0
            iloc_payload.push(0x44); // offset_size=4, length_size=4
            iloc_payload.push(0x00); // base_offset_size=0, index_size=0
            iloc_payload.extend_from_slice(&1u16.to_be_bytes()); // item_count = 1
            iloc_payload.extend_from_slice(&42u16.to_be_bytes()); // item_id = 42
            iloc_payload.extend_from_slice(&0u16.to_be_bytes()); // data_ref_index = 0
            iloc_payload.extend_from_slice(&1u16.to_be_bytes()); // extent_count = 1
            iloc_payload.extend_from_slice(&exif_offset.to_be_bytes());
            iloc_payload.extend_from_slice(&exif_len.to_be_bytes());
            iso_box(b"iloc", &iloc_payload)
        };

        let iloc_dummy = build_iloc(0, exif_item.len() as u32);
        let mut meta_payload_dummy = vec![0, 0, 0, 0];
        meta_payload_dummy.extend_from_slice(&iinf_box);
        meta_payload_dummy.extend_from_slice(&iloc_dummy);
        let meta_dummy = iso_box(b"meta", &meta_payload_dummy);

        let exif_file_offset = (ftyp.len() + meta_dummy.len() + 8) as u32; // +8 for mdat box header
        let iloc_real = build_iloc(exif_file_offset, exif_item.len() as u32);
        let mut meta_payload = vec![0, 0, 0, 0];
        meta_payload.extend_from_slice(&iinf_box);
        meta_payload.extend_from_slice(&iloc_real);
        let meta_box = iso_box(b"meta", &meta_payload);
        let mdat_box = iso_box(b"mdat", &exif_item);

        let mut heic = Vec::new();
        heic.extend_from_slice(&ftyp);
        heic.extend_from_slice(&meta_box);
        heic.extend_from_slice(&mdat_box);

        let len = heic.len() as u64;
        let mut cursor = Cursor::new(heic);
        let ts = extract_heic_exif_timestamp(&mut cursor, len).unwrap();
        let expected = chrono::DateTime::parse_from_rfc3339("2024-11-20T12:34:56Z")
            .unwrap()
            .timestamp();
        assert_eq!(ts, expected);
    }

    #[test]
    fn test_mp4_mvhd_v0_and_v1_after_mdat_and_rejections() {
        let unix_2024 = chrono::DateTime::parse_from_rfc3339("2024-05-01T10:20:30Z")
            .unwrap()
            .timestamp();
        let qt_2024 = (unix_2024 as u64) + QUICKTIME_EPOCH_OFFSET_SECS;

        // v0 (32-bit) placed after mdat
        let ftyp = iso_box(b"ftyp", b"isom\0\0\0\x01isom");
        let mdat = iso_box(b"mdat", &[0u8; 256]);
        let mut mvhd_v0 = Vec::new();
        mvhd_v0.extend_from_slice(&[0, 0, 0, 0]); // version 0
        mvhd_v0.extend_from_slice(&(qt_2024 as u32).to_be_bytes());
        mvhd_v0.extend_from_slice(&(qt_2024 as u32).to_be_bytes());
        mvhd_v0.extend_from_slice(&1000u32.to_be_bytes());
        mvhd_v0.extend_from_slice(&5000u32.to_be_bytes());
        let moov_v0 = iso_box(b"moov", &iso_box(b"mvhd", &mvhd_v0));

        let mut mp4_v0 = Vec::new();
        mp4_v0.extend_from_slice(&ftyp);
        mp4_v0.extend_from_slice(&mdat);
        mp4_v0.extend_from_slice(&moov_v0);

        let len0 = mp4_v0.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(mp4_v0), len0),
            Some(unix_2024)
        );

        // v1 (64-bit)
        let mut mvhd_v1 = Vec::new();
        mvhd_v1.extend_from_slice(&[1, 0, 0, 0]); // version 1
        mvhd_v1.extend_from_slice(&qt_2024.to_be_bytes());
        mvhd_v1.extend_from_slice(&qt_2024.to_be_bytes());
        mvhd_v1.extend_from_slice(&1000u32.to_be_bytes());
        mvhd_v1.extend_from_slice(&5000u64.to_be_bytes());
        let moov_v1 = iso_box(b"moov", &iso_box(b"mvhd", &mvhd_v1));

        let mut mp4_v1 = Vec::new();
        mp4_v1.extend_from_slice(&ftyp);
        mp4_v1.extend_from_slice(&moov_v1);
        let len1 = mp4_v1.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(mp4_v1), len1),
            Some(unix_2024)
        );

        // Reject zero creation_time
        let mut mvhd_zero = Vec::new();
        mvhd_zero.extend_from_slice(&[0, 0, 0, 0]);
        mvhd_zero.extend_from_slice(&0u32.to_be_bytes());
        let mp4_zero = iso_box(b"moov", &iso_box(b"mvhd", &mvhd_zero));
        let len_z = mp4_zero.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(mp4_zero), len_z),
            None
        );

        // Reject pre-1990 timestamp (e.g. 1980-01-01)
        let unix_1980 = chrono::DateTime::parse_from_rfc3339("1980-01-01T00:00:00Z")
            .unwrap()
            .timestamp();
        let qt_1980 = (unix_1980 as u64) + QUICKTIME_EPOCH_OFFSET_SECS;
        let mut mvhd_1980 = Vec::new();
        mvhd_1980.extend_from_slice(&[0, 0, 0, 0]);
        mvhd_1980.extend_from_slice(&(qt_1980 as u32).to_be_bytes());
        let mp4_1980 = iso_box(b"moov", &iso_box(b"mvhd", &mvhd_1980));
        let len_1980 = mp4_1980.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(mp4_1980), len_1980),
            None
        );
    }

    #[test]
    fn test_malformed_and_adversarial_inputs_never_panic() {
        // 1. Truncated JPEG
        assert_eq!(extract_jpeg_exif_timestamp(&[0xFF, 0xD8, 0xFF, 0xE1, 0x00]), None);
        assert_eq!(extract_jpeg_exif_timestamp(&[0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x01]), None);

        // 2. Bogus IFD offset 0xFFFFFFFF
        let mut bogus_tiff = Vec::new();
        bogus_tiff.extend_from_slice(b"II");
        bogus_tiff.extend_from_slice(&0x002Au16.to_le_bytes());
        bogus_tiff.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert_eq!(extract_exif_timestamp_from_tiff(&bogus_tiff), None);

        // 3. Cyclic IFD pointing to itself (IFD0 at 8 has 0x8769 pointing back to 8)
        let mut cyclic_tiff = Vec::new();
        cyclic_tiff.extend_from_slice(b"II");
        cyclic_tiff.extend_from_slice(&0x002Au16.to_le_bytes());
        cyclic_tiff.extend_from_slice(&8u32.to_le_bytes());
        cyclic_tiff.extend_from_slice(&1u16.to_le_bytes());
        cyclic_tiff.extend_from_slice(&0x8769u16.to_le_bytes());
        cyclic_tiff.extend_from_slice(&4u16.to_le_bytes());
        cyclic_tiff.extend_from_slice(&1u32.to_le_bytes());
        cyclic_tiff.extend_from_slice(&8u32.to_le_bytes());
        cyclic_tiff.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(extract_exif_timestamp_from_tiff(&cyclic_tiff), None);

        // 4. mvhd with box_size = 0 (even with trailing valid-looking bytes)
        let mut mvhd_size_zero = Vec::new();
        mvhd_size_zero.extend_from_slice(&0u32.to_be_bytes());
        mvhd_size_zero.extend_from_slice(b"mvhd");
        mvhd_size_zero.extend_from_slice(&[0, 0, 0, 0]);
        mvhd_size_zero.extend_from_slice(&3_800_000_000u32.to_be_bytes());
        let moov_size_zero = iso_box(b"moov", &mvhd_size_zero);
        let len_sz0 = moov_size_zero.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(moov_size_zero), len_sz0),
            None
        );

        // 5. mvhd with box_size = 4 (underflow test)
        let mut mvhd_size_four = Vec::new();
        mvhd_size_four.extend_from_slice(&4u32.to_be_bytes());
        mvhd_size_four.extend_from_slice(b"mvhd");
        let moov_size_four = iso_box(b"moov", &mvhd_size_four);
        let len_sz4 = moov_size_four.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(moov_size_four), len_sz4),
            None
        );

        // 6. box_size = 1 with u64::MAX extended size (overflow test)
        let mut mvhd_ext_max = Vec::new();
        mvhd_ext_max.extend_from_slice(&1u32.to_be_bytes());
        mvhd_ext_max.extend_from_slice(b"mvhd");
        mvhd_ext_max.extend_from_slice(&u64::MAX.to_be_bytes());
        let moov_ext_max = iso_box(b"moov", &mvhd_ext_max);
        let len_max = moov_ext_max.len() as u64;
        assert_eq!(
            extract_mp4_creation_timestamp(&mut Cursor::new(moov_ext_max), len_max),
            None
        );

        // 7. Zero EXIF date rejected
        let zero_date_tiff = build_tiff_le_with_datetime_original("0000:00:00 00:00:00");
        assert_eq!(extract_exif_timestamp_from_tiff(&zero_date_tiff), None);
    }

    #[test]
    fn test_resolve_capture_timestamp_fallback_order() {
        let dir = tempdir().unwrap();
        // File has both EXIF (2023-05-05 08:00:00 +00:00) AND date in filename (2024-06-06) AND mtime fallback
        let jpg_path = dir.path().join("PXL_20240606_120000.jpg");
        let tiff = build_tiff_be_create_date_with_offset("2023:05:05 08:00:00", "+00:00");
        fs::write(&jpg_path, wrap_jpeg_app1(&tiff)).unwrap();

        let exif_ts = chrono::DateTime::parse_from_rfc3339("2023-05-05T08:00:00Z")
            .unwrap()
            .timestamp();
        let fn_ts = parse_timestamp_from_filename(&jpg_path).unwrap();
        let mtime_ts = 1_700_000_000i64;

        // AutoMetadata prefers EXIF over filename over mtime
        assert_eq!(
            resolve_capture_timestamp(&jpg_path, mtime_ts, TimestampSource::AutoMetadata),
            exif_ts
        );

        // FilenameOnly skips EXIF and uses filename
        assert_eq!(
            resolve_capture_timestamp(&jpg_path, mtime_ts, TimestampSource::FilenameOnly),
            fn_ts
        );

        // FileMtime skips both EXIF and filename
        assert_eq!(
            resolve_capture_timestamp(&jpg_path, mtime_ts, TimestampSource::FileMtime),
            mtime_ts
        );

        // AutoMetadata falls back to filename when file has no EXIF metadata
        let no_exif_path = dir.path().join("20240709_182027.jpg");
        fs::write(&no_exif_path, b"not a valid jpeg").unwrap();
        let no_exif_fn_ts = parse_timestamp_from_filename(&no_exif_path).unwrap();
        assert_eq!(
            resolve_capture_timestamp(&no_exif_path, mtime_ts, TimestampSource::AutoMetadata),
            no_exif_fn_ts
        );

        // AutoMetadata falls back to mtime when neither EXIF nor filename has a date
        let plain_path = dir.path().join("IMG_0001.jpg");
        fs::write(&plain_path, b"not a valid jpeg").unwrap();
        assert_eq!(
            resolve_capture_timestamp(&plain_path, mtime_ts, TimestampSource::AutoMetadata),
            mtime_ts
        );
    }

    #[test]
    fn test_heic_duplicate_and_excessive_iinf_exif_items_bounded() {
        let tiff = build_tiff_be_create_date_with_offset("2024:11:20 12:34:56", "+00:00");
        let mut valid_exif_item = Vec::new();
        valid_exif_item.extend_from_slice(&6u32.to_be_bytes());
        valid_exif_item.extend_from_slice(b"Exif\0\0");
        valid_exif_item.extend_from_slice(&tiff);

        let ftyp = iso_box(b"ftyp", b"heic\0\0\0\0heicmif1");

        let make_infe = |id: u16| {
            let mut p = Vec::new();
            p.extend_from_slice(&[2, 0, 0, 0]);
            p.extend_from_slice(&id.to_be_bytes());
            p.extend_from_slice(&0u16.to_be_bytes());
            p.extend_from_slice(b"Exif");
            p.extend_from_slice(b"Exif\0");
            iso_box(b"infe", &p)
        };

        // Case 1: 60 duplicate entries for invalid item 1, followed by valid item 2.
        // Deduplication ensures item 1 only consumes 1 slot (not 60), so item 2 is reached!
        let mut iinf_dup = vec![0u8, 0, 0, 0];
        iinf_dup.extend_from_slice(&61u16.to_be_bytes());
        for _ in 0..60 {
            iinf_dup.extend_from_slice(&make_infe(1));
        }
        iinf_dup.extend_from_slice(&make_infe(2));
        let iinf_dup_box = iso_box(b"iinf", &iinf_dup);

        let build_iloc_for = |item_id: u16, off: u32, len: u32| {
            let mut p = Vec::new();
            p.extend_from_slice(&[0, 0, 0, 0]);
            p.push(0x44);
            p.push(0x00);
            p.extend_from_slice(&1u16.to_be_bytes());
            p.extend_from_slice(&item_id.to_be_bytes());
            p.extend_from_slice(&0u16.to_be_bytes());
            p.extend_from_slice(&1u16.to_be_bytes());
            p.extend_from_slice(&off.to_be_bytes());
            p.extend_from_slice(&len.to_be_bytes());
            iso_box(b"iloc", &p)
        };

        let iloc_dummy = build_iloc_for(2, 0, valid_exif_item.len() as u32);
        let mut meta_dummy_p = vec![0, 0, 0, 0];
        meta_dummy_p.extend_from_slice(&iinf_dup_box);
        meta_dummy_p.extend_from_slice(&iloc_dummy);
        let meta_dummy = iso_box(b"meta", &meta_dummy_p);

        let exif_off = (ftyp.len() + meta_dummy.len() + 8) as u32;
        let iloc_real = build_iloc_for(2, exif_off, valid_exif_item.len() as u32);
        let mut meta_p = vec![0, 0, 0, 0];
        meta_p.extend_from_slice(&iinf_dup_box);
        meta_p.extend_from_slice(&iloc_real);
        let meta_box = iso_box(b"meta", &meta_p);
        let mdat_box = iso_box(b"mdat", &valid_exif_item);

        let mut heic_dup = Vec::new();
        heic_dup.extend_from_slice(&ftyp);
        heic_dup.extend_from_slice(&meta_box);
        heic_dup.extend_from_slice(&mdat_box);
        let len_dup = heic_dup.len() as u64;
        let expected = chrono::DateTime::parse_from_rfc3339("2024-11-20T12:34:56Z")
            .unwrap()
            .timestamp();
        assert_eq!(
            extract_heic_exif_timestamp(&mut Cursor::new(heic_dup), len_dup),
            Some(expected)
        );

        // Case 2: 33 distinct Exif item IDs (1..=33), valid EXIF only at ID 33 (past cap of 32)
        // Put mdat far enough or verify with iloc pointing past MAX_META_FALLBACK_BYTES?
        // Actually fallback only scans inside `meta`, whereas `mdat` is outside `meta`, so fallback won't see `mdat`.
        let mut iinf_excess = vec![0u8, 0, 0, 0];
        iinf_excess.extend_from_slice(&33u16.to_be_bytes());
        for id in 1u16..=33u16 {
            iinf_excess.extend_from_slice(&make_infe(id));
        }
        let iinf_ex_box = iso_box(b"iinf", &iinf_excess);
        let iloc_ex_dummy = build_iloc_for(33, 0, valid_exif_item.len() as u32);
        let mut meta_ex_dummy_p = vec![0, 0, 0, 0];
        meta_ex_dummy_p.extend_from_slice(&iinf_ex_box);
        meta_ex_dummy_p.extend_from_slice(&iloc_ex_dummy);
        let meta_ex_dummy = iso_box(b"meta", &meta_ex_dummy_p);

        let ex_off = (ftyp.len() + meta_ex_dummy.len() + 8) as u32;
        let iloc_ex_real = build_iloc_for(33, ex_off, valid_exif_item.len() as u32);
        let mut meta_ex_p = vec![0, 0, 0, 0];
        meta_ex_p.extend_from_slice(&iinf_ex_box);
        meta_ex_p.extend_from_slice(&iloc_ex_real);
        let meta_ex_box = iso_box(b"meta", &meta_ex_p);

        let mut heic_ex = Vec::new();
        heic_ex.extend_from_slice(&ftyp);
        heic_ex.extend_from_slice(&meta_ex_box);
        heic_ex.extend_from_slice(&mdat_box);
        let len_ex = heic_ex.len() as u64;
        assert_eq!(
            extract_heic_exif_timestamp(&mut Cursor::new(heic_ex), len_ex),
            None
        );
    }
}
