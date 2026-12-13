use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use hikari_document::DocumentSession;

use crate::audio_box::AudioBox;
use crate::display_audio::DisplayAudio;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum SaveAudioError {
    NoAudioOrSelection,
    StillLoading,
    TooLarge,
    InvalidTarget,
    Io(io::Error),
}

impl From<io::Error> for SaveAudioError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

fn path_with_part_suffix(path: &Path) -> PathBuf {
    let mut raw = OsString::from(path.as_os_str());
    raw.push(".part");
    PathBuf::from(raw)
}

fn normalize_for_compare(folder: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        folder.join(path)
    }
}

pub fn delete_old_audio_cache(folder: &Path, in_use: Option<&Path>, limit: i32) -> usize {
    if limit < 1 || folder.as_os_str().is_empty() {
        return 0;
    }
    let limit = limit as usize;
    let Ok(read_dir) = fs::read_dir(folder) else {
        return 0;
    };
    let used = in_use
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| normalize_for_compare(folder, p));
    let used_part = used.as_deref().map(path_with_part_suffix);

    let mut total_files = 0usize;
    let mut removable: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        total_files += 1;
        let path = entry.path();
        if used.as_deref() == Some(path.as_path()) || used_part.as_deref() == Some(path.as_path()) {
            continue;
        }
        let accessed = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.accessed().or_else(|_| meta.modified()).ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        removable.push((accessed, path));
    }

    if total_files <= limit {
        return 0;
    }
    let surplus = total_files - limit;
    removable.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut removed = 0usize;
    for (_, path) in removable {
        if removed >= surplus {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn open_blank_audio(audio_box: &AudioBox) {
    audio_box.open(AudioBox::DUMMY_NAME);
}

pub fn selected_lines_span_ms(session: &DocumentSession) -> Option<(i32, i32)> {
    let selected = &session.selection().selected;
    if selected.is_empty() {
        return None;
    }
    let mut start: Option<i64> = None;
    let mut end: Option<i64> = None;
    for line in session.document().lines() {
        if !selected.contains(&line.id) {
            continue;
        }
        let s = line.start.value.microseconds() / 1000;
        let e = line.end.value.microseconds() / 1000;
        start = Some(start.map_or(s, |cur| cur.min(s)));
        end = Some(end.map_or(e, |cur| cur.max(e)));
    }
    let (start_ms, end_ms) = (start?, end?);
    if end_ms <= start_ms {
        return None;
    }
    let start_i32 = i32::try_from(start_ms).ok()?;
    let end_i32 = i32::try_from(end_ms).ok()?;
    Some((start_i32, end_i32))
}

pub fn can_save_selected_audio(session: &DocumentSession, audio: Option<&DisplayAudio>) -> bool {
    audio.is_some() && selected_lines_span_ms(session).is_some()
}

pub fn wav_bytes_16bit_mono(sample_rate: i32, samples: &[i16]) -> Result<Vec<u8>, SaveAudioError> {
    if sample_rate <= 0 {
        return Err(SaveAudioError::NoAudioOrSelection);
    }
    let rate = u32::try_from(sample_rate).map_err(|_| SaveAudioError::TooLarge)?;
    let data_bytes = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(SaveAudioError::TooLarge)?;
    let riff_size = data_bytes.checked_add(36).ok_or(SaveAudioError::TooLarge)?;
    let byte_rate = rate.checked_mul(2).ok_or(SaveAudioError::TooLarge)?;
    let total_size = usize::try_from(data_bytes)
        .ok()
        .and_then(|n| n.checked_add(44))
        .ok_or(SaveAudioError::TooLarge)?;

    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(out)
}

fn check_target_not_symlink_or_dir(path: &Path) -> Result<bool, SaveAudioError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() {
                Err(SaveAudioError::InvalidTarget)
            } else {
                Ok(true)
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(SaveAudioError::Io(err)),
    }
}

pub fn write_file_atomically_checked(path: &Path, bytes: &[u8]) -> Result<(), SaveAudioError> {
    if path.as_os_str().is_empty() {
        return Err(SaveAudioError::InvalidTarget);
    }
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let file_name = path.file_name().ok_or(SaveAudioError::InvalidTarget)?;
    check_target_not_symlink_or_dir(path)?;

    let pid = std::process::id();
    let (tmp_path, mut tmp_file) = loop {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut candidate_name = OsString::from(".");
        candidate_name.push(file_name);
        candidate_name.push(format!(".{pid}.{seq}.tmp"));
        let candidate = parent.join(candidate_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(SaveAudioError::Io(err)),
        }
    };

    let write_result = tmp_file.write_all(bytes).and_then(|()| tmp_file.sync_all());
    drop(tmp_file);
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(SaveAudioError::Io(err));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        #[cfg(windows)]
        {
            if check_target_not_symlink_or_dir(path)?
                && fs::remove_file(path).is_ok()
                && fs::rename(&tmp_path, path).is_ok()
            {
                return Ok(());
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(SaveAudioError::Io(err));
    }
    Ok(())
}

pub fn save_selected_audio_wav(
    session: &DocumentSession,
    audio: Option<&DisplayAudio>,
    path: &Path,
) -> Result<(), SaveAudioError> {
    let Some((start_ms, end_ms)) = selected_lines_span_ms(session) else {
        return Err(SaveAudioError::NoAudioOrSelection);
    };
    let Some(audio) = audio else {
        return Err(SaveAudioError::NoAudioOrSelection);
    };
    let rate = audio.sample_rate();
    if rate <= 0 {
        return Err(SaveAudioError::NoAudioOrSelection);
    }
    if !audio.finished() {
        return Err(SaveAudioError::StillLoading);
    }
    let rate_i64 = i64::from(rate);
    let first = i64::from(start_ms)
        .checked_mul(rate_i64)
        .map(|n| n / 1000)
        .ok_or(SaveAudioError::TooLarge)?;
    let count = i64::from(end_ms - start_ms)
        .checked_mul(rate_i64)
        .map(|n| n / 1000)
        .ok_or(SaveAudioError::TooLarge)?;
    if count <= 0 {
        return Err(SaveAudioError::NoAudioOrSelection);
    }
    let count_usize = usize::try_from(count).map_err(|_| SaveAudioError::TooLarge)?;
    let mut samples = vec![0i16; count_usize];
    audio.read(first, &mut samples);
    let wav = wav_bytes_16bit_mono(rate, &samples)?;
    write_file_atomically_checked(path, &wav)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_ass::load_ass;
    use hikari_document::{DocumentSession, Selection, SubtitleDocument};

    use super::*;
    use crate::display_audio::ram_audio_store;

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hikari-audio-files-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn wav_export_atomic_symlink_guard_and_cache_trim_invariants() {
        let dir = temp_dir("invariants");
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.10,0:00:00.20,Default,,0,0,0,,line\n";
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(ass.as_bytes()).document),
            false,
        );
        let first = session.document().lines().next().expect("line").id;
        session.set_selection(Selection {
            active: Some(first),
            anchor: Some(first),
            extent: Some(first),
            selected: BTreeSet::from([first]),
        });

        let audio = DisplayAudio::new(1000, 400, Some(ram_audio_store(1)));
        let pcm: Vec<i16> = (0..400).map(|i| (i * 17) as i16).collect();
        audio.append_frames(&pcm, 400, 1);
        assert!(matches!(
            save_selected_audio_wav(&session, Some(&audio), &dir.join("loading.wav")),
            Err(SaveAudioError::StillLoading)
        ));
        audio.finish();

        let out_wav = dir.join("clip.wav");
        assert!(save_selected_audio_wav(&session, Some(&audio), &out_wav).is_ok());
        let bytes = fs::read(&out_wav).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(bytes.len(), 44 + 100 * 2);
        let first_sample = i16::from_le_bytes([bytes[44], bytes[45]]);
        assert_eq!(first_sample, (100 * 17) as i16);

        #[cfg(unix)]
        {
            let link_path = dir.join("link.wav");
            std::os::unix::fs::symlink(&out_wav, &link_path).expect("symlink");
            assert!(matches!(
                write_file_atomically_checked(&link_path, &bytes),
                Err(SaveAudioError::InvalidTarget)
            ));
        }

        let active = dir.join("active.w64");
        let active_part = dir.join("active.w64.part");
        let stale = dir.join("stale.w64");
        fs::write(&active, vec![1u8; 64]).expect("write active");
        fs::write(&active_part, vec![2u8; 64]).expect("write part");
        fs::write(&stale, vec![3u8; 64]).expect("write stale");
        delete_old_audio_cache(&dir, Some(&active), 1);
        assert!(active.exists());
        assert!(active_part.exists());
        assert!(!stale.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
