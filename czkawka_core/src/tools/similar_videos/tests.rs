use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Once};

use similario_core::visual::{Anchor, HashBits, TemporalHash};
use similario_core::{CompareConfig, SignatureConfig, VideoMetadata as SigMetadata, VideoSignature};
use tempfile::TempDir;

use crate::common::config_cache_path::{get_config_cache_path, set_config_cache_path_test};
use crate::common::consts::VIDEO_RESOLUTION_LIMIT;
use crate::common::ffmpeg_utils::check_if_ffprobe_ffmpeg_exists;
use crate::common::tool_data::CommonData;
use crate::common::traits::{PrintResults, Search};
use crate::tools::similar_videos::match_kinds::{assign_reference_kinds, drop_weak_members, drop_weak_reference_members, has_no_informative_window};
use crate::tools::similar_videos::properties::fill_video_properties;
use crate::tools::similar_videos::{
    DEFAULT_AUDIO_LENGTH_RATIO, DEFAULT_AUDIO_MAXIMUM_DIFFERENCE, DEFAULT_AUDIO_MIN_DURATION_SECONDS, DEFAULT_AUDIO_SIMILARITY_PERCENT, DEFAULT_CROP_DETECT,
    DEFAULT_DURATION_TOLERANCE_PCT, DEFAULT_EXCLUDE_WEAK_MATCHES, DEFAULT_FIND_SHIFTED_COPIES, DEFAULT_FINGERPRINT_MISSING_AUDIO, DEFAULT_MIN_MATCHING_WINDOWS,
    DEFAULT_SUBCLIP_MIN_FRACTION, DEFAULT_SUBCLIP_MIN_MATCH, DEFAULT_VIDEO_TOLERANCE, DEFAULT_WINDOW_COUNT, SimilarVideos, SimilarVideosParameters, VideoMatchKind, VideosEntry,
};

static INIT: Once = Once::new();

fn setup_cache_path() {
    INIT.call_once(|| {
        let temp_cache = TempDir::new().expect("Failed to create temp cache dir");
        let temp_config = TempDir::new().expect("Failed to create temp config dir");
        let cache_path = temp_cache.path().to_path_buf();
        let config_path = temp_config.path().to_path_buf();
        set_config_cache_path_test(cache_path, config_path);
        std::mem::forget(temp_cache);
        std::mem::forget(temp_config);
    });
}

fn make_params_visual() -> SimilarVideosParameters {
    SimilarVideosParameters::new(
        DEFAULT_VIDEO_TOLERANCE,
        false,
        false,
        15,
        10,
        DEFAULT_CROP_DETECT,
        DEFAULT_WINDOW_COUNT,
        DEFAULT_DURATION_TOLERANCE_PCT,
        DEFAULT_MIN_MATCHING_WINDOWS,
        DEFAULT_SUBCLIP_MIN_MATCH,
        false,
        0,
        false,
        2,
        false,
        DEFAULT_AUDIO_SIMILARITY_PERCENT,
        DEFAULT_AUDIO_MAXIMUM_DIFFERENCE,
        DEFAULT_AUDIO_LENGTH_RATIO,
        DEFAULT_AUDIO_MIN_DURATION_SECONDS,
        DEFAULT_EXCLUDE_WEAK_MATCHES,
        DEFAULT_FIND_SHIFTED_COPIES,
        DEFAULT_FINGERPRINT_MISSING_AUDIO,
        DEFAULT_SUBCLIP_MIN_FRACTION,
    )
}

fn make_params_audio() -> SimilarVideosParameters {
    SimilarVideosParameters::new(
        DEFAULT_VIDEO_TOLERANCE,
        false,
        false,
        15,
        10,
        DEFAULT_CROP_DETECT,
        DEFAULT_WINDOW_COUNT,
        DEFAULT_DURATION_TOLERANCE_PCT,
        DEFAULT_MIN_MATCHING_WINDOWS,
        DEFAULT_SUBCLIP_MIN_MATCH,
        false,
        0,
        false,
        2,
        true,
        DEFAULT_AUDIO_SIMILARITY_PERCENT,
        DEFAULT_AUDIO_MAXIMUM_DIFFERENCE,
        DEFAULT_AUDIO_LENGTH_RATIO,
        DEFAULT_AUDIO_MIN_DURATION_SECONDS,
        DEFAULT_EXCLUDE_WEAK_MATCHES,
        DEFAULT_FIND_SHIFTED_COPIES,
        DEFAULT_FINGERPRINT_MISSING_AUDIO,
        DEFAULT_SUBCLIP_MIN_FRACTION,
    )
}

fn get_audio_resources_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test_resources").join("audio")
}

// Tests are quite limited here, due to the needing of external ffmpeg libraries and video files.
// Just tested is that searching in an empty directory works as expected - no found similar videos

#[test]
fn test_similar_videos_empty_directory() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path();

    let mut finder = SimilarVideos::new(make_params_visual());
    finder.set_included_paths(vec![path.to_path_buf()]);
    finder.set_recursive_search(true);
    finder.set_use_cache(false);

    let stop_flag = Arc::new(AtomicBool::new(false));
    finder.search(&stop_flag, None);

    let info = finder.get_information();
    assert_eq!(info.number_of_duplicates, 0, "Should find no duplicates in empty directory");
    assert_eq!(info.number_of_groups, 0, "Should find no groups in empty directory");
}

#[test]
fn test_similar_videos_audio_mode_empty_directory() {
    setup_cache_path();

    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path();

    let mut finder = SimilarVideos::new(make_params_audio());
    finder.set_included_paths(vec![path.to_path_buf()]);
    finder.set_recursive_search(true);
    finder.set_use_cache(false);

    let stop_flag = Arc::new(AtomicBool::new(false));
    finder.search(&stop_flag, None);

    let info = finder.get_information();
    assert_eq!(info.number_of_duplicates, 0, "Should find no duplicates in empty directory (audio mode)");
    assert_eq!(info.number_of_groups, 0, "Should find no groups in empty directory (audio mode)");
}

// Audio mode only processes VIDEO_FILES_EXTENSIONS, so MP3 audio test resources are invisible to it.
// This test verifies that scanning a directory containing only audio files (MP3) yields no results.
#[test]
fn test_similar_videos_audio_mode_ignores_non_video_files() {
    setup_cache_path();

    let test_path = get_audio_resources_path();
    assert!(test_path.exists(), "Test resources not found at \"{}\"", test_path.to_string_lossy());

    let mut finder = SimilarVideos::new(make_params_audio());
    finder.set_included_paths(vec![test_path]);
    finder.set_recursive_search(true);
    finder.set_use_cache(false);

    let stop_flag = Arc::new(AtomicBool::new(false));
    finder.search(&stop_flag, None);

    let info = finder.get_information();
    assert_eq!(info.number_of_duplicates, 0, "Should find no video duplicates when only audio (MP3) files are present");
    assert_eq!(info.number_of_groups, 0, "Should find no groups when only audio (MP3) files are present");
}

#[cfg(target_family = "unix")]
#[test]
fn test_similar_videos_hide_hard_links() {
    use std::fs;

    use tempfile::TempDir;

    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path();

    let vid1_path = path.join("video1.mp4");
    let vid2_path = path.join("video2.mp4");
    fs::write(&vid1_path, b"dummy content").unwrap();

    #[cfg(target_family = "unix")]
    fs::hard_link(&vid1_path, &vid2_path).unwrap();
    #[cfg(target_family = "windows")]
    {
        if fs::hard_link(&vid1_path, &vid2_path).is_err() {
            return;
        }
    }

    {
        let mut finder = SimilarVideos::new(make_params_visual());
        finder.set_hide_hard_links(true);
        finder.set_included_paths(vec![path.to_path_buf()]);
        finder.set_recursive_search(true);
        finder.set_use_cache(false);

        let stop_flag = Arc::new(AtomicBool::new(false));
        finder.check_for_similar_videos(&stop_flag, None);

        assert_eq!(finder.videos_to_check.len(), 1);
    }

    {
        let mut finder = SimilarVideos::new(make_params_visual());
        finder.set_hide_hard_links(false);
        finder.set_included_paths(vec![path.to_path_buf()]);
        finder.set_recursive_search(true);
        finder.set_use_cache(false);

        let stop_flag = Arc::new(AtomicBool::new(false));
        finder.check_for_similar_videos(&stop_flag, None);

        assert_eq!(finder.videos_to_check.len(), 2);
    }
}

#[test]
fn test_similar_videos_reference_mode_deletes_only_non_reference() {
    use std::fs;
    use std::path::Path;

    use crate::common::tool_data::DeleteMethod;
    use crate::common::traits::DeletingItems;
    use crate::tools::similar_videos::VideosEntry;

    let temp_dir = TempDir::new().unwrap();
    let reference = temp_dir.path().join("reference.mp4");
    let duplicate = temp_dir.path().join("duplicate.mp4");
    fs::write(&reference, "ref").unwrap();
    fs::write(&duplicate, "dup").unwrap();

    let mk = |path: &Path| VideosEntry {
        path: path.to_path_buf(),
        size: 3,
        modified_date: 0,
        signature: None,
        error: String::new(),
        fps: None,
        codec: None,
        bitrate: None,
        width: None,
        height: None,
        duration: None,
        thumbnail_path: None,
        match_kind: None,
    };

    let mut finder = SimilarVideos::new(make_params_visual());
    finder.set_delete_method(DeleteMethod::Delete);
    finder.set_move_to_trash(false);
    finder.set_use_reference_folders(true);
    finder.similar_referenced_vectors = vec![(mk(&reference), vec![mk(&duplicate)])];

    let stop_flag = Arc::new(AtomicBool::new(false));
    let _ = finder.delete_files(&stop_flag, None);

    assert!(reference.exists(), "Reference video must be kept");
    assert!(!duplicate.exists(), "Non-reference duplicate must be deleted (#1643)");
}

fn entry(path: &str, kind: Option<VideoMatchKind>) -> VideosEntry {
    VideosEntry {
        path: PathBuf::from(path),
        size: 1,
        modified_date: 0,
        signature: None,
        error: String::new(),
        fps: None,
        codec: None,
        bitrate: None,
        width: None,
        height: None,
        duration: None,
        thumbnail_path: None,
        match_kind: kind,
    }
}

#[test]
fn drop_weak_members_removes_similar_and_collapses_groups() {
    let groups = vec![
        vec![entry("r1", None), entry("m1", Some(VideoMatchKind::Identical)), entry("m2", Some(VideoMatchKind::Similar))],
        vec![entry("r2", None), entry("m3", Some(VideoMatchKind::Similar))],
    ];
    let out = drop_weak_members(groups);
    assert_eq!(out.len(), 1);
    let paths: Vec<String> = out[0].iter().map(|e| e.path.to_string_lossy().to_string()).collect();
    assert_eq!(paths, vec!["r1", "m1"]);
}

fn write_results_text(params: SimilarVideosParameters) -> String {
    let mut finder = SimilarVideos::new(params);
    finder.similar_vectors = vec![vec![entry("r1", None), entry("m1", Some(VideoMatchKind::SubClip))]];
    let mut out = Vec::new();
    finder.write_results(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn write_results_prints_match_kind_only_in_visual_mode() {
    let visual = write_results_text(make_params_visual());
    assert!(visual.contains("duration, match kind)"), "{visual}");
    assert!(visual.lines().any(|l| l.starts_with("\"r1\"") && l.ends_with(" - Reference")), "{visual}");
    assert!(visual.lines().any(|l| l.starts_with("\"m1\"") && l.ends_with(" - SubClip")), "{visual}");

    let audio = write_results_text(make_params_audio());
    assert!(!audio.contains("match kind"), "{audio}");
    assert!(!audio.contains("Reference") && !audio.contains("SubClip"), "{audio}");
}

fn signature(path: &str, far: bool, metadata: Option<SigMetadata>) -> VideoSignature {
    let mut bits = HashBits::ZERO;
    if far {
        for i in 0..600 {
            bits.set(i, true);
        }
    }
    let visual_hashes = (0..5u32)
        .map(|index| TemporalHash {
            start_ms: u64::from(index) * 6000,
            end_ms: u64::from(index + 1) * 6000,
            anchor: Anchor::Start,
            index,
            low_detail: false,
            detail_score: 50.0,
            bits,
        })
        .collect();
    VideoSignature {
        path: PathBuf::from(path),
        duration_ms: 30_000,
        aspect_ratio: 16.0 / 9.0,
        stride_ms: 6000,
        window_ms: 6000,
        visual_hashes,
        audio_fingerprint: None,
        metadata,
    }
}

fn sig_metadata(width: Option<u32>, height: Option<u32>) -> SigMetadata {
    SigMetadata {
        duration_secs: 12.5,
        fps: Some(25.0),
        codec: Some("h264".to_string()),
        bitrate_bps: Some(1_000_000),
        width,
        height,
    }
}

fn entry_with_signature(path: &str, far: bool, metadata: Option<SigMetadata>) -> VideosEntry {
    let mut e = entry(path, None);
    e.signature = Some(signature(path, far, metadata));
    e
}

const MISSING_VIDEO: &str = "/nonexistent/czkawka_test/missing_video.mp4";

#[test]
fn fill_video_properties_uses_signature_metadata_without_ffprobe() {
    let out = fill_video_properties(entry_with_signature(MISSING_VIDEO, false, Some(sig_metadata(Some(1280), Some(720)))));
    assert!(out.error.is_empty(), "{}", out.error);
    assert_eq!(out.width, Some(1280));
    assert_eq!(out.height, Some(720));
    assert_eq!(out.fps, Some(25.0));
    assert_eq!(out.codec.as_deref(), Some("h264"));
    assert_eq!(out.bitrate, Some(1_000_000));
    assert_eq!(out.duration, Some(12.5));
}

#[test]
fn fill_video_properties_flags_oversized_video() {
    // The limit in the message shows the error came from the signature metadata, not a failed ffprobe
    let limit = VIDEO_RESOLUTION_LIMIT.to_string();
    let out = fill_video_properties(entry_with_signature(MISSING_VIDEO, false, Some(sig_metadata(Some(VIDEO_RESOLUTION_LIMIT + 1), Some(720)))));
    assert!(out.error.contains(&limit), "{}", out.error);
    assert_eq!(out.width, None);
    let out = fill_video_properties(entry_with_signature(MISSING_VIDEO, false, Some(sig_metadata(Some(1280), Some(VIDEO_RESOLUTION_LIMIT + 1)))));
    assert!(out.error.contains(&limit), "{}", out.error);
}

#[test]
fn fill_video_properties_falls_back_when_dimensions_missing() {
    // ffprobe fails on the missing file, so a non empty error proves the fallback ran
    let out = fill_video_properties(entry_with_signature(MISSING_VIDEO, false, Some(sig_metadata(None, Some(720)))));
    assert!(!out.error.is_empty());
    let out = fill_video_properties(entry_with_signature(MISSING_VIDEO, false, None));
    assert!(!out.error.is_empty());
}

#[test]
fn reference_kinds_relative_to_header() {
    let mut groups = vec![(
        entry_with_signature("header", false, None),
        vec![entry_with_signature("same", false, None), entry_with_signature("far", true, None), entry("no_sig", None)],
    )];
    groups[0].0.match_kind = Some(VideoMatchKind::SubClip);
    assign_reference_kinds(
        &mut groups,
        &CompareConfig::default(),
        &SignatureConfig::default(),
        &HashMap::new(),
        &Arc::new(AtomicBool::new(false)),
    );
    assert_eq!(groups[0].0.match_kind, None);
    assert_eq!(groups[0].1[0].match_kind, Some(VideoMatchKind::Identical));
    assert_eq!(groups[0].1[1].match_kind, Some(VideoMatchKind::Similar));
    assert_eq!(groups[0].1[2].match_kind, Some(VideoMatchKind::Similar));
}

#[test]
fn drop_weak_reference_members_removes_similar_and_empty_pairs() {
    let groups = vec![
        (
            entry("r1", None),
            vec![entry("m1", Some(VideoMatchKind::Identical)), entry("m2", Some(VideoMatchKind::Similar))],
        ),
        (entry("r2", None), vec![entry("m3", Some(VideoMatchKind::Similar))]),
    ];
    let out = drop_weak_reference_members(groups);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0.path, PathBuf::from("r1"));
    let paths: Vec<String> = out[0].1.iter().map(|e| e.path.to_string_lossy().to_string()).collect();
    assert_eq!(paths, vec!["m1"]);
}

#[test]
fn write_results_labels_reference_header_and_recomputed_kinds() {
    let mut groups = vec![(entry_with_signature("ref", false, None), vec![entry_with_signature("same", false, None)])];
    assign_reference_kinds(
        &mut groups,
        &CompareConfig::default(),
        &SignatureConfig::default(),
        &HashMap::new(),
        &Arc::new(AtomicBool::new(false)),
    );
    let mut finder = SimilarVideos::new(make_params_visual());
    finder.similar_referenced_vectors = groups;
    let mut out = Vec::new();
    finder.write_results(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.lines().any(|l| l.starts_with("\"ref\"") && l.ends_with(" - Reference")), "{text}");
    assert!(text.lines().any(|l| l.starts_with("\"same\"") && l.ends_with(" - Identical")), "{text}");
}

fn entry_with_low_detail_windows(path: &str, informative_index: Option<u32>) -> VideosEntry {
    let mut e = entry_with_signature(path, false, None);
    if let Some(sig) = e.signature.as_mut() {
        for h in &mut sig.visual_hashes {
            h.low_detail = Some(h.index) != informative_index;
            h.detail_score = if h.low_detail { 1.0 } else { 50.0 };
        }
    }
    e
}

#[test]
fn has_no_informative_window_detects_fully_low_detail_signature() {
    let dark = entry_with_low_detail_windows("dark.mp4", None);
    let dark_sig = dark.signature.as_ref().unwrap();
    assert_eq!(dark_sig.visual_hashes.len(), 5);
    assert!(has_no_informative_window(dark_sig));

    let one_informative = entry_with_low_detail_windows("partly_dark.mp4", Some(2));
    assert!(!has_no_informative_window(one_informative.signature.as_ref().unwrap()));

    let mut no_windows = signature("audio_only.mp4", false, None);
    no_windows.visual_hashes.clear();
    assert!(!has_no_informative_window(&no_windows));
}

fn make_params_shifted(find_shifted_copies: bool, fingerprint_missing_audio: bool, subclip_min_fraction: f64) -> SimilarVideosParameters {
    SimilarVideosParameters::new(
        DEFAULT_VIDEO_TOLERANCE,
        false,
        false,
        0,
        2,
        DEFAULT_CROP_DETECT,
        DEFAULT_WINDOW_COUNT,
        DEFAULT_DURATION_TOLERANCE_PCT,
        DEFAULT_MIN_MATCHING_WINDOWS,
        DEFAULT_SUBCLIP_MIN_MATCH,
        false,
        0,
        false,
        2,
        false,
        DEFAULT_AUDIO_SIMILARITY_PERCENT,
        DEFAULT_AUDIO_MAXIMUM_DIFFERENCE,
        DEFAULT_AUDIO_LENGTH_RATIO,
        DEFAULT_AUDIO_MIN_DURATION_SECONDS,
        DEFAULT_EXCLUDE_WEAK_MATCHES,
        find_shifted_copies,
        fingerprint_missing_audio,
        subclip_min_fraction,
    )
}

#[test]
fn parameters_accept_shifted_copy_fields() {
    let params = make_params_shifted(true, false, 0.4);
    assert!(params.find_shifted_copies);
    assert!(!params.fingerprint_missing_audio);
    assert_eq!(params.subclip_min_fraction, 0.4);
}

#[test]
#[should_panic]
fn parameters_reject_subclip_min_fraction_below_range() {
    make_params_shifted(true, false, 0.05);
}

// The skip has to be visible in the test output, so stderr is the intended channel here
#[expect(clippy::print_stderr)]
fn skip_without_ffmpeg(test_name: &str) -> bool {
    let available = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success()) && check_if_ffprobe_ffmpeg_exists();
    if !available {
        eprintln!("Skipping {test_name}: ffmpeg not available");
    }
    !available
}

// Two silent 12 s test pattern clips that differ only in encoding quality
fn render_silent_clips(dir: &Path) {
    for (name, quality) in [("a.mp4", "2"), ("b.mp4", "8")] {
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x120:rate=25",
                "-t",
                "12",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "mpeg4",
                "-q:v",
                quality,
            ])
            .arg(dir.join(name))
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg failed to render {name}");
    }
}

fn run_visual_scan(dir: &Path, params: SimilarVideosParameters, use_cache: bool) -> SimilarVideos {
    let mut finder = SimilarVideos::new(params);
    finder.set_included_paths(vec![dir.to_path_buf()]);
    finder.set_recursive_search(true);
    finder.set_use_cache(use_cache);
    let stop_flag = Arc::new(AtomicBool::new(false));
    finder.search(&stop_flag, None);
    assert!(finder.get_text_messages().critical.is_none(), "{:?}", finder.get_text_messages().critical);
    assert!(!finder.get_stopped_search(), "search did not complete with WorkContinueStatus::Continue");
    finder
}

fn group_paths(finder: &SimilarVideos) -> Vec<Vec<PathBuf>> {
    let mut groups: Vec<Vec<PathBuf>> = finder.get_similar_videos().iter().map(|g| g.iter().map(|e| e.path.clone()).collect()).collect();
    for group in &mut groups {
        group.sort();
    }
    groups.sort();
    groups
}

fn strip_isolates(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\u{2066}'..='\u{2069}')).collect()
}

#[test]
fn missing_fingerprints_are_warned_not_fatal() {
    if skip_without_ffmpeg("missing_fingerprints_are_warned_not_fatal") {
        return;
    }
    setup_cache_path();
    let temp_dir = TempDir::new().unwrap();
    render_silent_clips(temp_dir.path());

    let shifted = run_visual_scan(temp_dir.path(), make_params_shifted(true, false, DEFAULT_SUBCLIP_MIN_FRACTION), true);
    let warnings: Vec<String> = shifted.get_text_messages().warnings.iter().map(|w| strip_isolates(w)).collect();
    assert!(warnings.iter().any(|w| w.contains("Shifted copy search skipped for 2 videos")), "{warnings:?}");

    let standard = run_visual_scan(temp_dir.path(), make_params_shifted(false, false, DEFAULT_SUBCLIP_MIN_FRACTION), false);
    assert_eq!(group_paths(&shifted), group_paths(&standard));
    assert_eq!(group_paths(&standard).len(), 1);
}

#[test]
fn option_off_does_not_touch_audio_cache() {
    if skip_without_ffmpeg("option_off_does_not_touch_audio_cache") {
        return;
    }
    setup_cache_path();
    let temp_dir = TempDir::new().unwrap();
    render_silent_clips(temp_dir.path());

    run_visual_scan(temp_dir.path(), make_params_shifted(false, false, DEFAULT_SUBCLIP_MIN_FRACTION), true);

    let cache_folder = get_config_cache_path().unwrap().cache_folder;
    let audio_caches: Vec<String> = std::fs::read_dir(&cache_folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with("cache_similar_videos_audio"))
        .collect();
    assert!(audio_caches.is_empty(), "{audio_caches:?}");
}
