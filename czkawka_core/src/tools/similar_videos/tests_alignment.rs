use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tempfile::TempDir;

use crate::common::config_cache_path::get_config_cache_path;
use crate::common::ffmpeg_utils::check_if_ffprobe_ffmpeg_exists;
use crate::common::tool_data::CommonData;
use crate::common::traits::Search;
use crate::tools::similar_videos::tests::setup_cache_path;
use crate::tools::similar_videos::{
    DEFAULT_AUDIO_LENGTH_RATIO, DEFAULT_AUDIO_MAXIMUM_DIFFERENCE, DEFAULT_AUDIO_MIN_DURATION_SECONDS, DEFAULT_AUDIO_SIMILARITY_PERCENT, DEFAULT_CROP_DETECT,
    DEFAULT_DURATION_TOLERANCE_PCT, DEFAULT_EXCLUDE_WEAK_MATCHES, DEFAULT_MIN_MATCHING_WINDOWS, DEFAULT_SUBCLIP_MIN_FRACTION, DEFAULT_SUBCLIP_MIN_MATCH, DEFAULT_VIDEO_TOLERANCE,
    DEFAULT_WINDOW_COUNT, SimilarVideos, SimilarVideosParameters,
};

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
