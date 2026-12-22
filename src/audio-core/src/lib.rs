#![forbid(unsafe_code)]

pub mod audio_box;
pub mod audio_files;
pub mod audio_karaoke;
pub mod audio_settings;
pub mod box_player;
pub mod display_audio;
pub mod furigana;
pub mod helper_client;
pub mod kana;
pub mod kanji_timer;
pub mod kanji_timer_controller;
pub mod karaoke_check_controller;
pub mod karaoke_split;
pub mod karaoke_tap;
pub mod line_audition;
pub mod lyrics_insert;
pub mod output_routing;
pub mod pcm;
pub mod playback;
pub mod port;
pub mod scene;
pub mod spectrum;
pub mod tap_calibration_controller;
pub mod timebase;
pub mod timing;
pub mod view;
pub mod vocal_onsets;

pub use audio_box::{
    AudioBox, AudioBoxState, AudioCacheSettings, AudioTrackChoice, LogLevel, audio_cache_name,
    index_file, index_name, legacy_accepted_streams, legacy_audio_track_choice, legacy_index_name,
};
pub use audio_files::{
    SaveAudioError, can_save_selected_audio, delete_old_audio_cache, open_blank_audio,
    save_selected_audio_wav, selected_lines_span_ms, wav_bytes_16bit_mono,
    write_file_atomically_checked,
};
pub use audio_karaoke::{
    AudioKaraoke, AudioKaraokeMarks, KaraokeLine, KaraokeMeasure, karaoke_grapheme_prefix,
    karaoke_keep_syllables, karaoke_keep_syllables_utf8, karaoke_label_measure, karaoke_letter_end,
    karaoke_overlay, karaoke_shapes, karaoke_syllables_played, legacy_atoi, legacy_karaoke_zoom,
    legacy_text_extent,
};
pub use audio_settings::{
    AudioLiveSettings, DEFAULT_PLAY_AROUND_ACTION, MAX_AUDIO_PANEL_CONTROLS, TimingKeysEverywhere,
    normalize_panel_controls, normalize_play_around_action, spectrum_curve_from_setting,
    touches_audio_setting,
};
pub use box_player::{
    AHEAD_SECONDS, AudioBoxPlayer, AudioPlayerFailure, CHUNK_FRAMES, Pumping, STRETCH_OVERLAP_MS,
    STRETCH_SEEK_WINDOW_MS, STRETCH_SEQUENCE_MS, SharedOutput, WANTED_LATENCY_MS,
};
pub use display_audio::{
    AudioPeakBuckets, AudioPeaksState, AudioPeaksTooLong, AudioStore, DisplayAudio,
    SharedAudioCache, SharedAudioPeaks, WaveformColumns, WaveformPeaks, audio_peaks,
    cached_audio_store, disk_audio_store, legacy_waveform, ram_audio_store,
};
pub use furigana::{
    FuriganaRun, FuriganaSyllable, ReadingAnalyzer, ReadingWord, hiragana, is_kanji,
    keep_typed_readings, morae, parse_syllable, run_syllables, split_reading, suggest_readings,
    syllable_text,
};
pub use helper_client::HelperAudioClient;
pub use kana::{KanaReading, is_kana, kana_readings, romaji_to_hiragana, to_hiragana};
pub use kanji_timer::{
    KANJI_SKIP_KEY, KanjiGroup, KanjiReading, KanjiSuggestion, KanjiSyllable, KanjiText,
    KanjiTextReading, KanjiTextUnit, KanjiTimer, KanjiTimerLine, KanjiTimerPair, KanjiTimerStatus,
    KanjiTimerView, KanjiTyped, OwnedReadingAnalyzer, apply_kanji_timer, has_karaoke_tags,
    kanji_output, kanji_readings, kanji_row_text, kanji_syllables, kanji_text, kanji_timer_lines,
    suggest_group, suggest_groups,
};
pub use kanji_timer_controller::{
    DictionaryFactory, KanjiDetailFurigana, KanjiGroupFurigana, KanjiGroupKind, KanjiPairRow,
    KanjiPairWindow, KanjiResultToken, KanjiSelectionDetail, KanjiTimerController,
    KanjiTimerProblem, KanjiWindowGroup, KanjiWindowSyllable, SETTING_KANJI_TIMER_FURIGANA,
    SETTING_KANJI_TIMER_MULTI, SETTING_KANJI_TIMER_SUGGEST, SHOWN_GROUPS,
};
pub use karaoke_check_controller::{
    KaraokeCheckReport, KaraokeCheckRow, check_session_karaoke, show_karaoke_line,
};
pub use karaoke_split::{
    Hyphenation, KARAOKE_AUTO_SPLIT_MOST, KaraokeCharClass, KaraokeSplitRules, ascii_punct,
    ascii_space, ascii_symbol, karaoke_auto_split, karaoke_continues_grapheme, karaoke_weight,
};
pub use karaoke_tap::{
    CALIBRATION_BEATS, CALIBRATION_INTERVAL_MS, CALIBRATION_MIN_COUNTED, CALIBRATION_PRACTICE,
    GAP_MERGE_MS, KaraokeTap, KaraokeTapMode, LatencyCalibration, MIN_SYLLABLE_MS, PREROLL_MS,
    REWIND_MS, TapEvent, TapResult, TapSpan, TapSyllable, TapSyllableState, TapTimed,
    calibrate_latency, tap_song_ms,
};
pub use line_audition::{
    AuditionError, AuditionOutcome, AuditionReport, LineAudition, PcmStreamPort,
};
pub use lyrics_insert::add_lyrics_lines;
pub use output_routing::{
    AudioOutputController, HOST_API_DIRECTSOUND, HOST_API_WASAPI, SETTING_OUTPUT_DEVICE,
    SETTING_OUTPUT_DEVICE_NAME, SETTING_OUTPUT_HOST_API, default_host_api, host_api_for_setting,
};
pub use pcm::{
    AudioPcmSource, apply_legacy_volume, audio_scale_from_slider, playback_volume_from_slider,
};
pub use playback::{
    AudioPlayback, AudioPlayerPort, FollowedCursor, PlayMode, PlayRange, PlayRequest, Redraw,
    STOP_AFTER_END_SAMPLES, follow_cursor, legacy_play_range, legacy_play_request,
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
pub use tap_calibration_controller::{
    CALIBRATION_BEEP_RATE, CALIBRATION_FIRST_BEEP_MS, SETTING_TAP_LATENCY,
    TapCalibrationController, calibration_beats_ms, calibration_beeps,
};
pub use timebase::{AudioVideoFrame, LegacyTimebase, audio_video_frame};
pub use timing::{
    AudioAdjacent, AudioCommitOutcome, AudioCommitRequest, AudioFieldTime, AudioKaraokeMouse,
    AudioMouse, AudioMouseButton, AudioMouseResult, AudioMouseType, AudioSnapContext, AudioTiming,
    AudioTimingOptions, AudioTimingSelection, KaraokeMousePort, KeepSyllablesFn, MicroDvdTime,
    commit_audio_times, committed_audio_time, field_precision_time, legacy_add_lead,
    legacy_boundary_snap, legacy_field_time, legacy_key_from_position_or_none, legacy_zero_it,
    micro_dvd_field_time, micro_dvd_frame_time,
};
pub use view::{
    AudioLineSpan, AudioView, Scrollbar, legacy_inactive_lines, legacy_key_from_position,
    legacy_line_selection, line_selection_with_duration,
};
pub use vocal_onsets::{
    ONSET_HOP_MS, ONSET_MAX_MS, ONSET_MIN_GAP_MS, ONSET_SNAP_WINDOW_MS, OnsetService,
    detect_vocal_onsets, snap_to_onset,
};
