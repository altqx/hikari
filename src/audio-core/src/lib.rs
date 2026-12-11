#![forbid(unsafe_code)]

pub mod audio_box;
pub mod box_player;
pub mod display_audio;
pub mod helper_client;
pub mod pcm;
pub mod playback;
pub mod port;
pub mod scene;
pub mod spectrum;
pub mod timebase;
pub mod timing;
pub mod view;
pub mod vocal_onsets;

pub use audio_box::{
    AudioBox, AudioBoxState, AudioCacheSettings, AudioTrackChoice, LogLevel, audio_cache_name,
    index_file, index_name, legacy_accepted_streams, legacy_audio_track_choice, legacy_index_name,
};
pub use box_player::{
    AHEAD_SECONDS, AudioBoxPlayer, AudioPlayerFailure, CHUNK_FRAMES, Pumping, STRETCH_OVERLAP_MS,
    STRETCH_SEEK_WINDOW_MS, STRETCH_SEQUENCE_MS, SharedOutput, WANTED_LATENCY_MS,
};
pub use display_audio::{
    AudioPeakBuckets, AudioPeaksTooLong, AudioStore, DisplayAudio, SharedAudioCache,
    WaveformColumns, WaveformPeaks, audio_peaks, cached_audio_store, disk_audio_store,
    legacy_waveform, ram_audio_store,
};
pub use helper_client::HelperAudioClient;
pub use pcm::{
    AudioPcmSource, apply_legacy_volume, audio_scale_from_slider, playback_volume_from_slider,
};
pub use playback::{
    AudioPlayback, AudioPlayerPort, FollowedCursor, PlayMode, PlayRange, PlayRequest, Redraw,
    follow_cursor, legacy_play_range, legacy_play_request,
};
pub use port::{
    AudioBlock, AudioFailure, AudioInfo, AudioStage, AudioTrack, BlockRead, DisplayAudioOpened,
    DisplayAudioPort, IndexRequest, MediaProbe, PcmChunk, PcmStream, SampleFormat, SourceError,
    SourceTimeline,
};
pub use scene::{
    AudioDisplayOptions, AudioImage, AudioMarks, AudioShape, AudioShapeAlign, AudioShapeFont,
    AudioShapeKind, KARAOKE_ROW_HEIGHT, KaraokeOverlayFn, audio_cursor, audio_progress_scene,
    audio_scene, legacy_ass_time, legacy_dashes,
};
pub use spectrum::{
    AudioSpectrum, FrequencyPeaks, SPECTRUM_BACKGROUND_DEFAULT, SPECTRUM_DOUBLE_LENGTH,
    SPECTRUM_ECHO_DEFAULT, SPECTRUM_INNER_DEFAULT, SPECTRUM_LINE_LENGTH, SpectrumCurve,
    SpectrumLine, SpectrumTileEngine, legacy_fft, legacy_frequency_peaks, legacy_spectrum_line,
    legacy_spectrum_line_into, legacy_spectrum_palette,
};
pub use timebase::{AudioVideoFrame, LegacyTimebase, audio_video_frame};
pub use timing::{
    AudioAdjacent, AudioCommitOutcome, AudioCommitRequest, AudioKaraokeMouse, AudioMouse,
    AudioMouseButton, AudioMouseResult, AudioMouseType, AudioSnapContext, AudioTiming,
    AudioTimingOptions, AudioTimingSelection, KaraokeMousePort, KeepSyllablesFn, MicroDvdTime,
    commit_audio_times, committed_audio_time, field_precision_time, legacy_add_lead,
    legacy_boundary_snap, legacy_field_time, legacy_key_from_position_or_none, legacy_zero_it,
    micro_dvd_field_time, micro_dvd_frame_time,
};
pub use view::{
    AudioLineSpan, AudioView, Scrollbar, legacy_inactive_lines, legacy_key_from_position,
    legacy_line_selection,
};
pub use vocal_onsets::{
    ONSET_HOP_MS, ONSET_MAX_MS, ONSET_MIN_GAP_MS, ONSET_SNAP_WINDOW_MS, OnsetService,
    detect_vocal_onsets, snap_to_onset,
};
