use std::collections::HashMap;
#[cfg(test)]
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const APPLE_MAKER_NOTE_HEADER: &[u8] = b"Apple iOS\0";
pub const MAX_MAKER_NOTE_SCAN_SIZE: usize = 64 * 1024 * 1024;
pub const MAX_MAKER_NOTE_IFD_ENTRIES: usize = 256;
pub const MAX_MAKER_NOTE_CANDIDATES: usize = 16;

#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum LivePhotoError {
    #[error("Content identifier is missing")]
    MissingContentIdentifier,
    #[error("Metadata parse error: {0}")]
    ParseError(String),
    #[error("IO error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePhotoMetadata {
    pub content_identifier: String,
    pub has_still_image_time: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePhotoPair {
    pub content_identifier: String,
    pub photo_path: PathBuf,
    pub video_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadWorkItem {
    Single { path: PathBuf, account_email: String },
    LivePhoto { pair: LivePhotoPair, account_email: String },
}

impl UploadWorkItem {
    pub fn primary_path(&self) -> &Path {
        match self {
            Self::Single { path, .. } => path,
            Self::LivePhoto { pair, .. } => &pair.photo_path,
        }
    }

    pub fn all_paths(&self) -> Vec<&Path> {
        match self {
            Self::Single { path, .. } => vec![path.as_path()],
            Self::LivePhoto { pair, .. } => vec![pair.photo_path.as_path(), pair.video_path.as_path()],
        }
    }

    pub fn account_email(&self) -> &str {
        match self {
            Self::Single { account_email, .. } => account_email,
            Self::LivePhoto { account_email, .. } => account_email,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightWarning {
    pub paths: Vec<PathBuf>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct LivePhotoClassificationOptions {
    pub enabled: bool,
    pub skip_incomplete: bool,
    pub ignore_apple_metadata: bool,
    pub default_account: String,
}

impl Default for LivePhotoClassificationOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            skip_incomplete: true,
            ignore_apple_metadata: false,
            default_account: String::new(),
        }
    }
}

pub fn read_photo_content_identifier(path: &Path) -> Result<String, LivePhotoError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| LivePhotoError::Io(e.to_string()))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(LivePhotoError::Io("Not a regular file".to_string()));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path).map_err(|e| LivePhotoError::Io(e.to_string()))?;
    let fd_meta = file.metadata().map_err(|e| LivePhotoError::Io(e.to_string()))?;
    if !fd_meta.is_file() {
        return Err(LivePhotoError::Io("Not a regular file".to_string()));
    }
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_MAKER_NOTE_SCAN_SIZE as u64)
        .read_to_end(&mut buf)
        .map_err(|e| LivePhotoError::Io(e.to_string()))?;

    // Search for Apple MakerNote marker with bounded candidate attempts and forward progress
    let marker = APPLE_MAKER_NOTE_HEADER;
    let mut search_from = 0;
    let mut candidates = 0usize;
    while candidates < MAX_MAKER_NOTE_CANDIDATES {
        let Some(pos) = buf[search_from..]
            .windows(marker.len())
            .position(|w| w == marker)
        else {
            break;
        };
        candidates += 1;
        let abs_pos = search_from + pos;
        let (parsed, consumed) = parse_apple_maker_note_with_consumed(&buf[abs_pos..]);
        if let Ok(id) = parsed {
            return Ok(id);
        }
        let step = consumed.max(marker.len());
        search_from = match abs_pos.checked_add(step) {
            Some(next) if next <= buf.len() => next,
            _ => break,
        };
    }

    Err(LivePhotoError::MissingContentIdentifier)
}

#[cfg(test)]
fn parse_apple_maker_note(data: &[u8]) -> Result<String, LivePhotoError> {
    parse_apple_maker_note_with_consumed(data).0
}

fn parse_apple_maker_note_with_consumed(data: &[u8]) -> (Result<String, LivePhotoError>, usize) {
    let min_step = APPLE_MAKER_NOTE_HEADER.len();
    if data.len() < 16 || &data[..APPLE_MAKER_NOTE_HEADER.len()] != APPLE_MAKER_NOTE_HEADER {
        return (
            Err(LivePhotoError::ParseError("invalid header".to_string())),
            min_step,
        );
    }

    let is_big_endian = match &data[12..14] {
        b"MM" => true,
        b"II" => false,
        _ => {
            return (
                Err(LivePhotoError::ParseError("invalid byte order".to_string())),
                min_step,
            )
        }
    };

    let read_u16 = |slice: &[u8]| -> u16 {
        if is_big_endian {
            u16::from_be_bytes([slice[0], slice[1]])
        } else {
            u16::from_le_bytes([slice[0], slice[1]])
        }
    };

    let read_u32 = |slice: &[u8]| -> u32 {
        if is_big_endian {
            u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
        } else {
            u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
        }
    };

    // Real Apple iOS MakerNote layout:
    //   0..10  "Apple iOS\0"
    //   10..12 version (e.g. 0x0001)
    //   12..14 endianness ("MM" or "II")
    //   14..16 IFD entry count (or 0x002A if a standard TIFF header follows)
    //   16..   IFD entries (12 bytes each), with value offsets relative to base 0.
    // Some producers/fixtures embed a full TIFF header starting at offset 12
    // (14..16 == 0x002A, 16..20 == IFD offset relative to 12).
    let (offset_base, mut curr_offset, num_entries) = if read_u16(&data[14..16]) == 0x002A {
        if data.len() < 20 {
            return (
                Err(LivePhotoError::ParseError("data too short".to_string())),
                16,
            );
        }
        let ifd_offset = read_u32(&data[16..20]) as usize;
        let tiff_base = 12usize;
        let ifd_pos = match tiff_base.checked_add(ifd_offset) {
            Some(o) => o,
            None => {
                return (
                    Err(LivePhotoError::ParseError("ifd offset overflow".to_string())),
                    20,
                )
            }
        };
        if data.len() < ifd_pos.saturating_add(2) {
            return (
                Err(LivePhotoError::ParseError("ifd out of bounds".to_string())),
                20,
            );
        }
        let entries = read_u16(&data[ifd_pos..ifd_pos + 2]) as usize;
        (tiff_base, ifd_pos + 2, entries)
    } else {
        let entries = read_u16(&data[14..16]) as usize;
        (0usize, 16usize, entries)
    };

    if num_entries > MAX_MAKER_NOTE_IFD_ENTRIES {
        return (
            Err(LivePhotoError::ParseError(format!(
                "too many MakerNote IFD entries: {}",
                num_entries
            ))),
            curr_offset.min(data.len()).max(min_step),
        );
    }

    for _ in 0..num_entries {
        if data.len() < curr_offset.saturating_add(12) {
            break;
        }
        let tag = read_u16(&data[curr_offset..curr_offset + 2]);
        let count = read_u32(&data[curr_offset + 4..curr_offset + 8]) as usize;
        let value_or_offset = &data[curr_offset + 8..curr_offset + 12];

        // Tag 0x0011 (17) is Content Identifier
        if tag == 0x0011 {
            let val_bytes = if count <= 4 {
                &value_or_offset[..count]
            } else {
                let offset = match offset_base.checked_add(read_u32(value_or_offset) as usize) {
                    Some(o) => o,
                    None => {
                        return (
                            Err(LivePhotoError::ParseError("offset overflow".to_string())),
                            curr_offset.saturating_add(12).min(data.len()),
                        )
                    }
                };
                if offset <= data.len() && count <= data.len().saturating_sub(offset) {
                    &data[offset..offset + count]
                } else {
                    return (
                        Err(LivePhotoError::ParseError(
                            "content identifier out of bounds".to_string(),
                        )),
                        curr_offset.saturating_add(12).min(data.len()),
                    );
                }
            };
            let trimmed = match std::str::from_utf8(val_bytes) {
                Ok(s) => s.trim_matches('\0').trim(),
                Err(e) => {
                    return (
                        Err(LivePhotoError::ParseError(e.to_string())),
                        curr_offset.saturating_add(12).min(data.len()),
                    )
                }
            };
            if !trimmed.is_empty() {
                return (
                    Ok(trimmed.to_string()),
                    curr_offset.saturating_add(12).min(data.len()),
                );
            }
        }
        curr_offset += 12;
    }

    (
        Err(LivePhotoError::MissingContentIdentifier),
        curr_offset.min(data.len()).max(min_step),
    )
}

fn scan_quicktime_buffer(buf: &[u8]) -> (String, bool) {
    let id_key = b"com.apple.quicktime.content.identifier";
    let still_key = b"com.apple.quicktime.still-image-time";

    let has_still = buf.windows(still_key.len()).any(|w| w == still_key);
    let mut content_id = String::new();

    if let Some(pos) = buf.windows(id_key.len()).position(|w| w == id_key) {
        let search_start = pos + id_key.len();
        let search_end = std::cmp::min(search_start + 4096, buf.len());
        if search_start < search_end {
            let slice = &buf[search_start..search_end];
            for window in slice.windows(36) {
                if let Ok(s) = std::str::from_utf8(window) {
                    if s.chars().all(|c| c.is_ascii_hexdigit() || c == '-') && s.contains('-') {
                        content_id = s.to_string();
                        break;
                    }
                }
            }
        }
    }

    (content_id, has_still)
}

pub fn read_video_live_photo_metadata(path: &Path) -> Result<LivePhotoMetadata, LivePhotoError> {
    const WINDOW_BYTES: u64 = 2 * 1024 * 1024;
    let meta = std::fs::symlink_metadata(path).map_err(|e| LivePhotoError::Io(e.to_string()))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(LivePhotoError::Io("Not a regular file".to_string()));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path).map_err(|e| LivePhotoError::Io(e.to_string()))?;
    let fd_meta = file.metadata().map_err(|e| LivePhotoError::Io(e.to_string()))?;
    if !fd_meta.is_file() {
        return Err(LivePhotoError::Io("Not a regular file".to_string()));
    }
    let mut buf = Vec::new();
    // Read up to 2MB at the start (faststart moov), and scan the trailing 2MB when moov sits at EOF
    file.by_ref()
        .take(WINDOW_BYTES)
        .read_to_end(&mut buf)
        .map_err(|e| LivePhotoError::Io(e.to_string()))?;

    let (mut content_id, mut has_still) = scan_quicktime_buffer(&buf);

    if (content_id.is_empty() || !has_still) && fd_meta.len() > WINDOW_BYTES {
        let tail_start = fd_meta.len().saturating_sub(WINDOW_BYTES);
        if file.seek(SeekFrom::Start(tail_start)).is_ok() {
            let mut tail_buf = Vec::new();
            file.take(WINDOW_BYTES)
                .read_to_end(&mut tail_buf)
                .map_err(|e| LivePhotoError::Io(e.to_string()))?;
            let (tail_id, tail_still) = scan_quicktime_buffer(&tail_buf);
            if content_id.is_empty() && !tail_id.is_empty() {
                content_id = tail_id;
            }
            if tail_still {
                has_still = true;
            }
        }
    }

    if content_id.is_empty() && !has_still {
        return Err(LivePhotoError::MissingContentIdentifier);
    }

    Ok(LivePhotoMetadata {
        content_identifier: content_id,
        has_still_image_time: has_still,
    })
}

fn candidate_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "heic" | "heif" | "jpg" | "jpeg" => Some("photo"),
        "mov" => Some("video"),
        _ => None,
    }
}

fn filename_match_key(path: &Path) -> String {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    dir.join(stem).to_string_lossy().to_string()
}

pub fn classify_upload_work(
    paths: &[PathBuf],
    options: &LivePhotoClassificationOptions,
) -> (Vec<UploadWorkItem>, Vec<PreflightWarning>) {
    if !options.enabled {
        let items = paths
            .iter()
            .map(|p| UploadWorkItem::Single {
                path: p.clone(),
                account_email: options.default_account.clone(),
            })
            .collect();
        return (items, Vec::new());
    }

    #[derive(Default)]
    struct Candidates {
        photos: Vec<(usize, PathBuf)>,
        videos: Vec<(usize, PathBuf)>,
    }

    let mut candidates_map: HashMap<String, Candidates> = HashMap::new();
    let mut warnings = Vec::new();

    for (index, path) in paths.iter().enumerate() {
        match candidate_type(path) {
            Some("photo") => {
                let id = if options.ignore_apple_metadata {
                    filename_match_key(path)
                } else {
                    match read_photo_content_identifier(path) {
                        Ok(id) => id.to_lowercase(),
                        Err(LivePhotoError::MissingContentIdentifier) => continue,
                        Err(e) => {
                            warnings.push(PreflightWarning {
                                paths: vec![path.clone()],
                                code: "metadata-read-failed".to_string(),
                                message: format!("could not read Live Photo metadata: {}", e),
                            });
                            continue;
                        }
                    }
                };
                candidates_map.entry(id).or_default().photos.push((index, path.clone()));
            }
            Some("video") => {
                if options.ignore_apple_metadata {
                    let id = filename_match_key(path);
                    candidates_map.entry(id).or_default().videos.push((index, path.clone()));
                } else {
                    match read_video_live_photo_metadata(path) {
                        Ok(meta) => {
                            if !meta.has_still_image_time {
                                warnings.push(PreflightWarning {
                                    paths: vec![path.clone()],
                                    code: "missing-still-image-time".to_string(),
                                    message: "video has a Live Photo identifier but no still-image-time marker".to_string(),
                                });
                                continue;
                            }
                            let id = meta.content_identifier.to_lowercase();
                            if !id.is_empty() {
                                candidates_map.entry(id).or_default().videos.push((index, path.clone()));
                            }
                        }
                        Err(LivePhotoError::MissingContentIdentifier) => continue,
                        Err(e) => {
                            warnings.push(PreflightWarning {
                                paths: vec![path.clone()],
                                code: "metadata-read-failed".to_string(),
                                message: format!("could not read video Live Photo metadata: {}", e),
                            });
                            continue;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut pairs_by_index: HashMap<usize, LivePhotoPair> = HashMap::new();
    let mut consumed: HashMap<usize, bool> = HashMap::new();

    for (identifier, candidates) in &candidates_map {
        if candidates.photos.len() == 1 && candidates.videos.len() == 1 {
            let (p_idx, p_path) = &candidates.photos[0];
            let (v_idx, v_path) = &candidates.videos[0];
            let pair_index = std::cmp::min(*p_idx, *v_idx);

            pairs_by_index.insert(
                pair_index,
                LivePhotoPair {
                    content_identifier: if options.ignore_apple_metadata { String::new() } else { identifier.clone() },
                    photo_path: p_path.clone(),
                    video_path: v_path.clone(),
                },
            );
            consumed.insert(*p_idx, true);
            consumed.insert(*v_idx, true);
            continue;
        }

        if candidates.photos.len() > 1 || candidates.videos.len() > 1 {
            let mut paths = Vec::new();
            for (_, p) in &candidates.photos {
                paths.push(p.clone());
            }
            for (_, v) in &candidates.videos {
                paths.push(v.clone());
            }
            warnings.push(PreflightWarning {
                paths,
                code: "ambiguous-identifier".to_string(),
                message: "multiple photo or video candidates share one Live Photo identifier".to_string(),
            });
            continue;
        }

        if options.skip_incomplete {
            let mut orphan_paths = Vec::new();
            for (idx, p) in &candidates.photos {
                consumed.insert(*idx, true);
                orphan_paths.push(p.clone());
            }
            for (idx, v) in &candidates.videos {
                consumed.insert(*idx, true);
                orphan_paths.push(v.clone());
            }
            warnings.push(PreflightWarning {
                paths: orphan_paths,
                code: "incomplete-live-photo-skipped".to_string(),
                message: "Skipped an incomplete Live Photo because its matching file is not in this queue.".to_string(),
            });
        }
    }

    let mut work = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        if let Some(pair) = pairs_by_index.remove(&index) {
            work.push(UploadWorkItem::LivePhoto {
                pair,
                account_email: options.default_account.clone(),
            });
            continue;
        }
        if consumed.get(&index).copied().unwrap_or(false) {
            continue;
        }
        work.push(UploadWorkItem::Single {
            path: path.clone(),
            account_email: options.default_account.clone(),
        });
    }

    (work, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_by_filename_stem() {
        let paths = vec![
            PathBuf::from("/photos/IMG_0001.HEIC"),
            PathBuf::from("/photos/IMG_0001.MOV"),
            PathBuf::from("/photos/IMG_0002.JPG"),
        ];
        let options = LivePhotoClassificationOptions {
            enabled: true,
            skip_incomplete: false,
            ignore_apple_metadata: true,
            default_account: "test@example.com".to_string(),
        };

        let (work, _warnings) = classify_upload_work(&paths, &options);
        assert_eq!(work.len(), 2);
        match &work[0] {
            UploadWorkItem::LivePhoto { pair, account_email } => {
                assert_eq!(pair.photo_path, paths[0]);
                assert_eq!(pair.video_path, paths[1]);
                assert_eq!(account_email, "test@example.com");
            }
            _ => panic!("expected LivePhoto pair"),
        }
        match &work[1] {
            UploadWorkItem::Single { path, account_email } => {
                assert_eq!(path, &paths[2]);
                assert_eq!(account_email, "test@example.com");
            }
            _ => panic!("expected Single media"),
        }
    }

    #[test]
    fn test_classify_by_filename_stem_skip_incomplete() {
        let paths = vec![
            PathBuf::from("/photos/IMG_0001.HEIC"),
            PathBuf::from("/photos/IMG_0001.MOV"),
            PathBuf::from("/photos/IMG_0002.JPG"),
        ];
        let options = LivePhotoClassificationOptions {
            enabled: true,
            skip_incomplete: true,
            ignore_apple_metadata: true,
            default_account: "test@example.com".to_string(),
        };

        let (work, warnings) = classify_upload_work(&paths, &options);
        assert_eq!(work.len(), 1);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "incomplete-live-photo-skipped");
    }

    #[test]
    fn test_parse_apple_maker_note_malformed_no_panic() {
        // Buffer shorter than header
        assert!(parse_apple_maker_note(b"Apple iOS").is_err());

        // Header with invalid endianness
        let mut data = vec![0u8; 32];
        data[..10].copy_from_slice(b"Apple iOS\0");
        data[12..14].copy_from_slice(b"XX");
        assert!(parse_apple_maker_note(&data).is_err());

        // Out of bounds IFD offset
        data[12..14].copy_from_slice(b"MM");
        data[16..20].copy_from_slice(&u32::to_be_bytes(0xffff_ff00));
        assert!(parse_apple_maker_note(&data).is_err());
    }

    #[test]
    fn test_read_video_live_photo_metadata_trailing_moov() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let mov = dir.path().join("IMG_9999.MOV");
        let mut f = File::create(&mov).unwrap();
        // > 2 MB leading mdat padding before QuickTime moov keys
        let padding = vec![0u8; 2 * 1024 * 1024 + 4096];
        f.write_all(&padding).unwrap();
        f.write_all(b"com.apple.quicktime.content.identifier\0\0=12345678-1234-1234-1234-1234567890AB").unwrap();
        f.write_all(b"com.apple.quicktime.still-image-time").unwrap();
        f.flush().unwrap();

        let meta = read_video_live_photo_metadata(&mov).unwrap();
        assert_eq!(meta.content_identifier, "12345678-1234-1234-1234-1234567890AB");
        assert!(meta.has_still_image_time);
    }

    #[test]
    fn test_read_photo_content_identifier_adversarial_makernote_bounded_time() {
        use std::io::Write;
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let jpg = dir.path().join("dos.jpg");
        let mut f = File::create(&jpg).unwrap();
        // Repeat crafted "Apple iOS\0" headers claiming 65535 IFD entries
        let mut header = [0u8; 16];
        header[..10].copy_from_slice(APPLE_MAKER_NOTE_HEADER);
        header[10..12].copy_from_slice(&[0x00, 0x01]);
        header[12..14].copy_from_slice(b"MM");
        header[14..16].copy_from_slice(&u16::to_be_bytes(0xFFFF));

        let mut chunk = Vec::with_capacity(16 * 4096);
        for _ in 0..4096 {
            chunk.extend_from_slice(&header);
        }
        // ~4 MB of repeated crafted headers (~262k candidate headers)
        for _ in 0..64 {
            f.write_all(&chunk).unwrap();
        }
        f.flush().unwrap();

        let started = Instant::now();
        let res = read_photo_content_identifier(&jpg);
        let elapsed = started.elapsed();
        assert!(matches!(res, Err(LivePhotoError::MissingContentIdentifier)));
        assert!(
            elapsed < std::time::Duration::from_millis(50),
            "adversarial MakerNote scan took {:?} (expected < 50ms)",
            elapsed
        );
    }
}
