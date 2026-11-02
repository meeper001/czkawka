# Shifted Copies (level 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Find copies of the same video that are shifted in time (intro or outro added, trimmed at both ends, a piece cut from the middle) by taking the offset from audio fingerprints and confirming it with the existing window hashes, as an opt-in option in czkawka's Similar Videos tool.

**Architecture:** The fork (`similario_core`) gets a pure offset acceptance over chromaprint segments (stage 1), a dense decode of a few seconds of the second file to refine the offset to 0.1 s (stage 2), and a confirmation that extracts the second file's windows at the mapped positions and applies the calibrated pair rule (stage 3). Grouping looks computed pair results up before recomputing. czkawka_core loads its audio fingerprint cache in visual mode when the option is on and passes fingerprints beside the signatures; Krokiet and the CLI expose the switches.

**Tech Stack:** Rust 2024, `rusty-chromaprint` 0.3 (`match_fingerprints`), ffmpeg as an external process, `rayon`, Slint (Krokiet), clap (CLI).

**Spec:** `docs/superpowers/specs/2026-10-31-shifted-copies-design.md` (approved 2026-11-02). Sections 5.1 to 5.7 are the fork, 6 is czkawka_core, 7 Krokiet and CLI, 8 validation.

Two repos: the fork at `/mnt/c/src/videodedup/similario` (branch `similar-videos-accuracy`, crate `similario_core` plus `similario_cli`) and czkawka at `/mnt/c/src/videodedup/czkawka` (branch `similar-videos-accuracy`, path dependency on the fork). Tasks 1 to 6 are in the fork, 7 to 9 in czkawka. Commit in the repo the task names.

## Global Constraints

- Commit titles start with `[AI] `; commit with `git -c user.name="Jesper Brinkmann" -c user.email="jesper.brinkmann@posteo.de" commit ...` and end the body with `Co-Authored-By: Claude Opus <noreply@anthropic.com>`.
- English only; plain `-` only, never em or en dashes, in code, comments, docs and commit messages.
- `cargo +nightly fmt` then `cargo fmt`; no clippy warnings (`cargo clippy --all-targets`, in czkawka add `-j 4`); the fork's workspace lints (`indexing_slicing = "warn"`, `map_unwrap_or`) must stay clean.
- `unwrap()` only in tests; functions 30 to 50 lines; files at or below 500 lines (`core.rs` in czkawka is already 706 lines: add nothing to it beyond call sites, new code goes into new files).
- Pure Rust dependencies only; ffmpeg stays an external process.
- Only `i18n/en/*.ftl` files are edited; every new Slint property is read and written from Rust (`misc/find_unused_settings_properties.py`).
- With `find_shifted_copies` off, behaviour and cost are unchanged: no new ffmpeg call, no new cache read, grouping identical.
- Nothing is pushed.

## Review Focus

1. Audio track shorter than the video (audio ends early): coverage is measured against the shorter audio duration, and mapped windows must stay inside the video duration of the second file. Pinned by `windows_beyond_b_duration_are_skipped` (Task 4).
2. The second file starts later than the first (negative offset): a copy with an intro on the first file. Pinned by `negative_offset_sign_convention` (Task 1) and the `a_wrapped` reversed pair in Task 6.
3. Stop pressed during the alignment phase: no further ffmpeg call, the groups found so far are returned. Pinned by `stop_flag_ends_alignment_without_ffmpeg` (Task 5).
4. A fingerprint exists but the second file cannot be decoded at compare time (corrupt or moved): the pair is rejected with a debug log and the scan continues. Pinned by `undecodable_second_file_rejects_pair` (Task 4).
5. Option on, no audio cache, fingerprinting of missing files off: the scan completes with the standard results and one warning naming the files. Pinned by `missing_fingerprints_are_warned_not_fatal` (Task 7).

---

### Task 1: Alignment types, config fields and the pure rules

**Files:**
- Create: `similario_core/src/compare/alignment.rs`
- Modify: `similario_core/src/compare/mod.rs` (`PairMatch`, `CompareConfig`, `mod alignment;`, re-export), `similario_core/src/compare/audio.rs:19`, `similario_core/src/compare/subclip.rs:43`, `similario_core/src/compare/group.rs:126` (new `alignment: None` field in every `PairMatch` literal)
- Modify: `similario_core/src/lib.rs` (export `Alignment`)

**Interfaces:**
- Produces:
  ```rust
  // compare/alignment.rs
  pub struct Alignment { pub offset_ms: i64, pub covered_secs: f32, pub segments: usize }   // derive Debug, Clone, Copy, PartialEq, Serialize, Deserialize
  pub(crate) struct AudioSegment { pub start1_secs: f32, pub start2_secs: f32, pub duration_secs: f32, pub score: f64 }
  pub(crate) const ALIGN_MIN_COVERAGE: f32 = 0.5;
  pub(crate) const ALIGN_MIN_SECS: f32 = 20.0;
  pub(crate) const FULL_OVERLAP: f64 = 0.9;
  pub(crate) fn accept_segments(segments: &[AudioSegment], shorter_audio_secs: f32, cfg: &CompareConfig) -> Option<Alignment>
  pub fn audio_alignment(fp_a: &[u32], fp_b: &[u32], cfg: &CompareConfig) -> Option<Alignment>
  pub(crate) struct Overlap { pub covered_a: f64, pub covered_b: f64, pub overlap_ms: u64 }
  pub(crate) fn overlap(duration_a_ms: u64, duration_b_ms: u64, offset_ms: i64) -> Overlap
  pub(crate) fn kind_for_overlap(duration_a_ms: u64, duration_b_ms: u64, offset_ms: i64, score: f32, cfg: &CompareConfig) -> Option<SimilarityKind>
  ```
  `offset_ms` is the time in B of A's time zero (negative when A starts later than B's start, i.e. A has an intro B lacks).
  `audio_alignment` calls `rusty_chromaprint::match_fingerprints(fp_a, fp_b, &Configuration::preset_test1())`, maps each `Segment` to `AudioSegment` with `start1/start2/duration(&config)` and `score`, computes `shorter_audio_secs = min(len) * config.item_duration_in_seconds()`, and returns `accept_segments(...)`. Returns `None` on an empty fingerprint or matcher error.
  `accept_segments`: keep segments with `score < cfg.audio_max_difference` and `duration_secs >= cfg.audio_min_segment_duration`; `offset_ms = round((start2 - start1) * 1000)` of the longest kept segment; `covered_secs` = sum of kept durations; accept when `covered_secs >= ALIGN_MIN_COVERAGE * shorter_audio_secs` and `covered_secs >= ALIGN_MIN_SECS`.
  `overlap`: A's span maps to `[offset, offset + dur_a]` in B's time; overlap is its intersection with `[0, dur_b]`.
  `kind_for_overlap`: both covered >= `FULL_OVERLAP` -> `Identical` if `score >= 0.97` else `SameContent`; else shorter covered >= `FULL_OVERLAP` -> `SubClip { offset_ms: start of the clip in the source clamped at 0, clip_is }` (clip A: `max(offset, 0)`; clip B: `max(-offset, 0)`); else `overlap_ms >= cfg.subclip_min_fraction * longer_ms` -> `SameContent`; else `None`.
  `CompareConfig` gains `pub find_shifted_copies: bool` (default `false`) and `pub subclip_min_fraction: f64` (default `0.40`, `DEFAULT_SUBCLIP_MIN_FRACTION`).
  `PairMatch` gains `pub alignment: Option<Alignment>` with `#[serde(default)]`.

- [ ] **Step 1: Write the failing tests** in `alignment.rs` (`#[cfg(test)] mod tests`):

```rust
fn seg(start1: f32, start2: f32, dur: f32, score: f64) -> AudioSegment { ... }

#[test] fn offset_comes_from_longest_kept_segment() {
    let segs = [seg(10.0, 13.0, 30.0, 1.0), seg(100.0, 103.0, 300.0, 1.5)];
    let a = accept_segments(&segs, 600.0, &CompareConfig::default()).unwrap();
    assert_eq!(a.offset_ms, 3000); assert_eq!(a.segments, 2); assert!((a.covered_secs - 330.0).abs() < 0.01);
}
#[test] fn negative_offset_sign_convention() {
    // A has a 4 s intro that B lacks: A's zero lies 4 s before B's zero.
    let segs = [seg(4.0, 0.0, 100.0, 1.0)];
    assert_eq!(accept_segments(&segs, 100.0, &CompareConfig::default()).unwrap().offset_ms, -4000);
}
#[test] fn segments_above_score_or_below_duration_are_ignored() {
    let segs = [seg(0.0, 0.0, 100.0, 3.5), seg(0.0, 0.0, 4.0, 1.0)];   // default audio_max_difference 3.0, min segment 5.0
    assert!(accept_segments(&segs, 100.0, &CompareConfig::default()).is_none());
}
#[test] fn coverage_below_half_of_shorter_rejects() {
    assert!(accept_segments(&[seg(0.0, 0.0, 40.0, 1.0)], 100.0, &CompareConfig::default()).is_none());
}
#[test] fn coverage_below_twenty_seconds_rejects() {
    assert!(accept_segments(&[seg(0.0, 0.0, 15.0, 1.0)], 20.0, &CompareConfig::default()).is_none());
}
#[test] fn overlap_of_shifted_equal_files() {
    let o = overlap(100_000, 100_000, 3_000);
    assert_eq!(o.overlap_ms, 97_000); assert!((o.covered_a - 0.97).abs() < 1e-9);
}
#[test] fn kind_full_overlap_is_same_content_or_identical() {
    let cfg = CompareConfig::default();
    assert!(matches!(kind_for_overlap(100_000, 99_000, 3_000, 0.95, &cfg), Some(SimilarityKind::SameContent)));
    assert!(matches!(kind_for_overlap(100_000, 99_000, 3_000, 0.98, &cfg), Some(SimilarityKind::Identical)));
}
#[test] fn kind_contained_clip_is_subclip_with_clamped_offset() {
    let cfg = CompareConfig::default();
    // B is a 40 s piece of A starting at 200 s: A's zero is at -200 s in B.
    assert!(matches!(kind_for_overlap(600_000, 40_000, -200_000, 0.95, &cfg), Some(SimilarityKind::SubClip { offset_ms: 200_000, clip_is: WhichFile::B })));
    // A (20 min) is a clip inside B (42 min), starting 72 s into B.
    assert!(matches!(kind_for_overlap(1_200_000, 2_560_000, 72_000, 0.95, &cfg), Some(SimilarityKind::SubClip { offset_ms: 72_000, clip_is: WhichFile::A })));
    // 72 s of intro and outro on a 41 min film: both covered above 0.9, so SameContent, not SubClip.
    assert!(matches!(kind_for_overlap(2_400_000, 2_560_000, 72_000, 0.95, &cfg), Some(SimilarityKind::SameContent)));
}
#[test] fn kind_partial_overlap_needs_subclip_min_fraction() {
    let cfg = CompareConfig::default();   // subclip_min_fraction 0.40
    assert!(matches!(kind_for_overlap(100_000, 100_000, 50_000, 0.95, &cfg), Some(SimilarityKind::SameContent)));
    assert!(kind_for_overlap(100_000, 100_000, 70_000, 0.95, &cfg).is_none());
}
#[test] fn config_defaults() {
    let cfg = CompareConfig::default();
    assert!(!cfg.find_shifted_copies); assert!((cfg.subclip_min_fraction - 0.40).abs() < 1e-9);
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -q -j 4 -p similario_core --lib alignment`
Expected: compile error, `alignment` module and types missing.

- [ ] **Step 3: Implement** `alignment.rs` with the signatures above, add the two config fields with defaults, the `PairMatch` field with `alignment: None` in the four existing literals, `mod alignment;` plus `pub use alignment::Alignment;` in `compare/mod.rs`, and `Alignment` in the `lib.rs` re-export list.

- [ ] **Step 4: Run the fork unit tests, clippy and fmt**

Run: `cargo +nightly fmt -p similario_core; cargo fmt -p similario_core; cargo test -q -j 4 -p similario_core --lib; cargo clippy -q -j 4 -p similario_core -p similario_cli --all-targets`
Expected: all tests pass (87 existing plus the new ones), no warnings.

- [ ] **Step 5: Commit** `[AI] Add alignment types, overlap kinds and shifted copy config fields`

---

### Task 2: Grouping looks pair results up before recomputing

**Files:**
- Modify: `similario_core/src/compare/group.rs` (`cluster_into_groups`, `try_join`)

**Interfaces:**
- Consumes: `cluster_into_groups(sigs, pairs: Vec<(usize, usize, PairMatch)>, cfg)` (existing).
- Produces: unchanged signature. Inside, a `HashMap<(usize, usize), PairMatch>` keyed by `(min, max)` is built from `pairs` before sorting; `try_join(sigs, cfg, group, candidate, computed: &HashMap<..>)` looks `(min(rep, cand), max(rep, cand))` up first and falls back to `compare_signatures` only when absent. The stored kind of a member found by lookup is the stored pair's kind.

- [ ] **Step 1: Write the failing tests** in `group.rs` tests:

```rust
#[test] fn computed_pair_result_is_trusted_over_recomputation() {
    // a and c are 600 bits apart (no standard match), but the pair list says they match: c joins through the stored result.
    let sigs = vec![uniform("/a.mp4", 0), uniform("/b.mp4", 0), uniform("/c.mp4", 600)];
    let pairs = vec![pair(0, 1, 1.0), pair(0, 2, 0.8)];
    let groups = cluster_into_groups(&sigs, pairs, &CompareConfig::default());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members.len(), 2, "{groups:?}");
}
#[test] fn missing_pair_falls_back_to_recomputation() {
    // (a, c) is not in the pair list but a and c are identical: the fallback joins c.
    let sigs = vec![uniform("/a.mp4", 0), uniform("/b.mp4", 0), uniform("/c.mp4", 0)];
    let pairs = vec![pair(0, 1, 1.0), pair(1, 2, 0.9)];
    let groups = cluster_into_groups(&sigs, pairs, &CompareConfig::default());
    assert_eq!(groups[0].members.len(), 2, "{groups:?}");
}
```
Rename the existing `member_must_match_representative` test to `uncomputed_pair_that_does_not_match_is_rejected` and change its pair list to `vec![pair(0, 1, 0.9)]` only, asserting c is not a member (it keeps testing the fallback rejection).

- [ ] **Step 2: Run to verify the first test fails**

Run: `cargo test -q -j 4 -p similario_core --lib group`
Expected: `computed_pair_result_is_trusted_over_recomputation` fails with members len 1.

- [ ] **Step 3: Implement** the lookup map and the fallback in `try_join`.

- [ ] **Step 4: Run tests, clippy, fmt** as in Task 1 step 4. Expected: pass, no warnings.

- [ ] **Step 5: Commit** `[AI] Let grouping trust computed pair results before recomputing`

---

### Task 3: Dense frame extraction and frame hashing helpers

**Files:**
- Create: `similario_core/src/visual/dense.rs`
- Modify: `similario_core/src/visual/extract.rs:90` (`run_ffmpeg_seeked` becomes `pub(crate)`), `similario_core/src/visual/mod.rs` (`mod dense;`, `hash_window` uses the new `hash_frames`)

**Interfaces:**
- Consumes: `extract::run_ffmpeg_seeked(path, seek_secs, duration, vf_filter, max_frames, timeout, stop_flag) -> Result<Vec<u8>, FrameExtractError>`, `extract::frames_from_raw` (make `pub(crate)`), `cropdetect::{Crop, apply_crop, detect_letterbox_multi}`, `downscale_to_hash_size`, `extract::replace_black_frames`, `detail::detail_score`, `dct::compute_hash_from_frames`, `EXTRACT_W/EXTRACT_H`, `FRAMES_PER_WINDOW`.
- Produces (all `pub(crate)` in `visual/dense.rs`, re-exported as `pub(crate) use dense::{...}` from `visual/mod.rs`):
  ```rust
  pub(crate) const DENSE_FPS: f64 = 10.0;
  pub(crate) struct DenseFrames { pub start_secs: f64, pub fps: f64, pub frames: Vec<GrayImage> }
  pub(crate) fn extract_dense(path: &Path, start_secs: f64, duration_secs: f64, timeout: FfmpegTimeout, stop_flag: &Arc<AtomicBool>) -> Result<DenseFrames, FrameExtractError>
  // ffmpeg filter "fps=10,scale=160:120:flags=bilinear,format=gray", max_frames = ceil(duration * fps) + 1, start clamped at 0.
  pub(crate) fn pick_window_frames(dense: &DenseFrames, window_start_secs: f64, window_secs: f64, count: usize) -> Option<Vec<GrayImage>>
  // frame k at window_start + k * window_secs / count, nearest decoded frame; None when any pick falls outside the decoded range.
  pub(crate) struct FrameHash { pub bits: HashBits, pub detail_score: f32 }
  pub(crate) fn hash_frames(frames: &[GrayImage], crop: &Crop) -> FrameHash
  // crop, downscale to 16x16, replace_black_frames, detail_score, dct hash: exactly what hash_window does.
  ```
  `hash_window` in `visual/mod.rs` is rewritten to call `hash_frames` and fill the `TemporalHash` from the result, so both paths share one pipeline.

- [ ] **Step 1: Write the failing tests** in `dense.rs`:

```rust
#[test] fn pick_window_frames_takes_nearest_decoded_frame() {
    // 80 frames at 10 fps from 5.0 s (5.0 to 12.9 s); window at 6.0 s of 6 s with 16 frames picks 6.0 + k * 0.375 s.
    let dense = DenseFrames { start_secs: 5.0, fps: 10.0, frames: (0..80).map(|i| GrayImage::from_pixel(2, 2, image::Luma([i as u8]))).collect() };
    let picked = pick_window_frames(&dense, 6.0, 6.0, 16).unwrap();
    assert_eq!(picked.len(), 16);
    assert_eq!(picked[0].get_pixel(0, 0).0[0], 10);    // 6.0 s -> index 10
    assert_eq!(picked[1].get_pixel(0, 0).0[0], 14);    // 6.375 s -> index 13.75 -> 14
    assert_eq!(picked[15].get_pixel(0, 0).0[0], 66);   // 11.625 s -> index 66.25 -> 66
}
#[test] fn pick_window_frames_outside_decoded_range_is_none() {
    let dense = DenseFrames { start_secs: 5.0, fps: 10.0, frames: (0..40).map(|i| GrayImage::from_pixel(2, 2, image::Luma([i as u8]))).collect() };
    assert!(pick_window_frames(&dense, 6.0, 6.0, 16).is_none());   // 6.0 + 5.625 = 11.625 s > 8.9 s decoded
    assert!(pick_window_frames(&dense, 5.0, 3.0, 16).is_some());
}
#[test] fn hash_frames_matches_hash_window_pipeline() {
    // 16 distinct 160x120 frames; hash_frames and hash_window on the same input give the same bits and detail score.
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -q -j 4 -p similario_core --lib dense`
Expected: compile error, module missing.

- [ ] **Step 3: Implement** `dense.rs`, make `run_ffmpeg_seeked` and `frames_from_raw` `pub(crate)`, rewrite `hash_window` over `hash_frames`.

- [ ] **Step 4: Run tests, clippy, fmt, and the synthetic suite** (hash_window changed)

Run: `cargo +nightly fmt -p similario_core; cargo fmt -p similario_core; cargo test -q -j 4 -p similario_core --lib; cargo clippy -q -j 4 -p similario_core -p similario_cli --all-targets; cargo test -q -j 4 -p similario_core --test synthetic_videos`
Expected: all pass (synthetic takes about 80 s), no warnings.

- [ ] **Step 5: Commit** `[AI] Add dense frame extraction and share the frame hashing pipeline`

---

### Task 4: Fine alignment and confirmation

**Files:**
- Create: `similario_core/src/compare/refine.rs`
- Modify: `similario_core/src/compare/mod.rs` (`mod refine;`, `compare_signatures_aligned`), `similario_core/src/lib.rs` (export)

**Interfaces:**
- Consumes: Task 1 (`Alignment`, `overlap`, `kind_for_overlap`), Task 3 (`extract_dense`, `pick_window_frames`, `hash_frames`, `DENSE_FPS`), `align::{AlignmentStats, decide_aligned}`, `cropdetect::detect_letterbox_multi`, `TemporalHash::normalized_distance`, `SignatureConfig { window_secs, cropdetect, low_detail_threshold, ffmpeg_timeout }`.
- Produces:
  ```rust
  // compare/refine.rs
  pub(crate) const FINE_MARGIN_SECS: f64 = 2.0;
  pub(crate) const FINE_STEP_SECS: f64 = 0.1;
  pub(crate) const MAX_PROBE_DECODES: usize = 4;
  pub(crate) const DRIFT_MAX_SECS: f64 = 0.5;
  pub(crate) enum Rejection { NoWindowOverlap, NoFinePosition, Drift { first_secs: f64, second_secs: f64 }, Decode(String), Stopped, Rule }
  pub(crate) struct Refined { pub offset_ms: i64, pub crop: Crop, pub probes: Vec<(u64, f64, f32)> }  // (a window start_ms, fine position in B secs, distance) for diag
  pub(crate) fn probe_windows<'a>(a: &'a VideoSignature, duration_b_ms: u64, offset_ms: i64, window_secs: f64) -> Vec<&'a TemporalHash>
  // informative windows of A whose mapped span [offset + start - margin, offset + end + margin] lies inside [0, duration_b]: start anchored first (ascending start), then end anchored; the caller takes the first and the last of the start anchored ones, falling back to end anchored.
  pub(crate) fn refine_offset(a: &VideoSignature, b: &VideoSignature, b_path: &Path, alignment: &Alignment, cfg: &CompareConfig, sig_cfg: &SignatureConfig, stop_flag: &Arc<AtomicBool>) -> Result<Refined, Rejection>
  pub(crate) fn confirm(a: &VideoSignature, b: &VideoSignature, b_path: &Path, refined: &Refined, cfg: &CompareConfig, sig_cfg: &SignatureConfig, stop_flag: &Arc<AtomicBool>) -> Result<(PairMatch, AlignmentStats), Rejection>
  pub(crate) fn fine_position(dense: &DenseFrames, target: &TemporalHash, crop: &Crop, window_secs: f64) -> Option<(f64, f32)>
  // slides candidate starts over the decoded range in FINE_STEP_SECS steps, hashes 16 picked frames per candidate, returns (best start secs, best distance).

  // compare/mod.rs
  pub fn compare_signatures_aligned(a: &VideoSignature, b: &VideoSignature, fp_a: Option<&[u32]>, fp_b: Option<&[u32]>, cfg: &CompareConfig, sig_cfg: &SignatureConfig, stop_flag: &Arc<AtomicBool>) -> Option<PairMatch>
  // standard compare_signatures first; if None and cfg.find_shifted_copies and both fingerprints: audio_alignment -> refine_offset -> confirm; Err -> log::debug and None.
  ```
  `refine_offset`: for the first chosen window, `extract_dense(b_path, mapped - margin, window_secs + 2 * margin, ...)`; the crop is `detect_letterbox_multi` over the decoded frames when `sig_cfg.cropdetect`, else `Crop::default()`; `fine_position` gives `p1`; same for the second window with the same crop (`p2`); windows whose best distance exceeds `cfg.tolerance` are skipped and the next probe window is tried, at most `MAX_PROBE_DECODES` decodes; `offset = p1 - t1`; `|(p2 - t2) - (p1 - t1)| > DRIFT_MAX_SECS` -> `Drift`.
  `confirm`: every informative window of A (both anchors) whose mapped span lies inside B is extracted with `extract_dense(b_path, offset + start, window_secs, ...)` (no margin) and hashed with the crop; distances go into `AlignmentStats`; `decide_aligned(&stats, cfg, false)` gives `(kind_by_rule, score)` or `Rule`; the final kind is `kind_for_overlap(a.duration_ms, b.duration_ms, offset_ms, score, cfg)` or `Rule`; the `PairMatch` carries `matched`, `compared` and `alignment: Some(Alignment { offset_ms: refined, ..original })`.
  The spec omits the stop flag on `compare_signatures_aligned`; it is added here because stages 2 and 3 run ffmpeg (ruling, recorded in the ledger).

- [ ] **Step 1: Write the failing tests** in `refine.rs` (pure parts; the ffmpeg path is covered in Task 6):

```rust
#[test] fn probe_windows_keep_only_mapped_spans_inside_b() {
    // A from test_util::sig: start windows index 1..=5 at 6, 12, 18, 24, 30 s, each 6 s; B lasts 60 s; margin 2 s.
    let a = sig("/a.mp4", 90_000, 6_000, (1..=5).map(|i| hash(Anchor::Start, i)).collect());
    let starts = |offset_ms: i64| probe_windows(&a, 60_000, offset_ms, 6.0).iter().map(|h| h.start_ms).collect::<Vec<_>>();
    assert_eq!(starts(40_000), vec![6_000, 12_000]);                       // start + 40 + 6 + 2 <= 60
    assert_eq!(starts(-10_000), vec![12_000, 18_000, 24_000, 30_000]);     // start - 10 - 2 >= 0
}
#[test] fn windows_beyond_b_duration_are_skipped() {
    let a = sig("/a.mp4", 90_000, 6_000, (1..=5).map(|i| hash(Anchor::Start, i)).collect());
    assert!(probe_windows(&a, 60_000, 50_000, 6.0).is_empty());   // 6 + 50 + 6 + 2 > 60
}
#[test] fn fine_position_finds_the_shifted_window() {
    // Dense frames: 100 synthetic 160x120 frames at 10 fps with a moving bright square; target hash = hash_frames of the 16 frames picked at 3.0 s; fine_position must return start within 0.05 of 3.0 and distance < 0.05.
}
#[test] fn drift_between_probes_rejects() {
    // Call the pure helper that derives the offset from two probes: (t1 = 6.0, p1 = 9.0), (t2 = 60.0, p2 = 63.7) -> Err(Rejection::Drift)
    // Expose it as pub(crate) fn offset_from_probes(t1: f64, p1: f64, t2: f64, p2: f64) -> Result<i64, Rejection>
}
#[test] fn undecodable_second_file_rejects_pair() {
    // refine_offset with b_path pointing at a non existent file returns Err(Rejection::Decode(_)); needs ffmpeg in PATH, skip with a message otherwise (same guard as the synthetic tests).
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -q -j 4 -p similario_core --lib refine`
Expected: compile error, module missing.

- [ ] **Step 3: Implement** `refine.rs` and `compare_signatures_aligned`; export `compare_signatures_aligned` from `lib.rs`.

- [ ] **Step 4: Run tests, clippy, fmt**

Run: `cargo +nightly fmt -p similario_core; cargo fmt -p similario_core; cargo test -q -j 4 -p similario_core --lib; cargo clippy -q -j 4 -p similario_core -p similario_cli --all-targets`
Expected: pass, no warnings. `refine.rs` stays under 500 lines; if it does not, move `fine_position` and `offset_from_probes` to `compare/refine_probe.rs`.

- [ ] **Step 5: Commit** `[AI] Refine the audio offset with a dense decode and confirm pairs with window hashes`

---

### Task 5: Candidate pairs with alignment, the grouping entry point, CLI flags and diag

**Files:**
- Modify: `similario_core/src/compare/candidates.rs` (`compare_candidates_with_alignment`), `similario_core/src/compare/mod.rs` (`find_similar_with_alignment`), `similario_core/src/lib.rs` (exports)
- Modify: `similario_cli/src/main.rs` (flags `--find-shifted-copies`, `--subclip-min-fraction` on `scan` and `diag`; scan computes fingerprints with `audio_fingerprint: true` when the flag is set and passes `sig.audio_fingerprint.as_deref()`), `similario_cli/src/diag.rs` (new section), create `similario_cli/src/diag_alignment.rs` if `diag.rs` would pass 500 lines
- Modify: `README.md` (flags), `Changelog.md` (Core and Cli entries under 0.3.0)

**Interfaces:**
- Consumes: Tasks 1 to 4.
- Produces:
  ```rust
  // compare/candidates.rs
  pub(crate) fn compare_candidates_with_alignment(sigs: &[VideoSignature], fingerprints: &[Option<&[u32]>], cfg: &CompareConfig, sig_cfg: &SignatureConfig, stop_flag: &Arc<AtomicBool>, progress: &(dyn Fn(usize, usize) + Sync)) -> Vec<(usize, usize, PairMatch)>
  // order sorted by duration; for ia and each later ib with duration_b <= duration_a / cfg.subclip_min_fraction: standard compare_signatures when duration_b <= duration_a * (1 + tol); if that gave None and both fingerprints are Some: audio_alignment -> refine_offset -> confirm (via compare_signatures_aligned's inner helper); stop flag checked before every alignment attempt (skip the rest when set); progress(done, total) after every pair with an AtomicUsize counter, total = number of candidate pairs.

  // compare/mod.rs
  pub fn find_similar_with_alignment(sigs, fingerprints, cfg, sig_cfg, stop_flag, progress) -> Vec<SimilarGroup>   // signature exactly as spec 5.5
  ```
  When `cfg.find_shifted_copies` is false, `find_similar_with_alignment` calls `find_similar` and returns (no fingerprint use).
  diag output (after the existing sections, only with the flag): `Audio alignment:` fingerprint item counts and durations; up to ten kept segments as `A <start>s  B <start>s  dur <d>s  score <s>`; `covered <x>s of <y>s (<pct>%)`; then `offset <+-x.xxx>s` or `rejected: audio coverage too low`; `Fine alignment:` each probe as `A window <start>s -> B <pos>s distance <d>`, then `offset <x.xxx>s` or the rejection name; `Confirmation:` per window distances like the existing alignment printout, then `compare_signatures_aligned: <kind> score=<s> offset=<x.xxx>s` or `no match`.

- [ ] **Step 1: Write the failing tests** in `candidates.rs`:

```rust
#[test] fn option_off_yields_exactly_the_standard_pairs() {
    // sigs within tolerance; fingerprints all None; find_shifted_copies false: result equals compare_candidates(sigs, cfg).
}
#[test] fn pairs_outside_duration_tolerance_are_considered_only_with_fingerprints() {
    // 100 s and 200 s files (outside 20 % tolerance, inside 40 % fraction), fingerprints None: no pair, no panic.
}
#[test] fn stop_flag_ends_alignment_without_ffmpeg() {
    // Two 100 s files with unrelated window hashes but identical 3000 item fingerprints
    // ((0..3000u32).map(|i| i.wrapping_mul(2_654_435_761))), so audio alignment would accept; paths do not exist.
    // With the stop flag set before the call: result empty and elapsed < 1 s (ffmpeg on a missing path would be logged and slower).
}
#[test] fn progress_is_reported_per_pair() {
    // three files within tolerance: progress closure collects (done, total) and ends with (3, 3).
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -q -j 4 -p similario_core --lib candidates`
Expected: compile error, function missing.

- [ ] **Step 3: Implement** the candidate function, `find_similar_with_alignment`, the CLI flags and the diag section.

- [ ] **Step 4: Run tests, clippy, fmt; smoke the CLI**

Run: `cargo +nightly fmt; cargo fmt; cargo test -q -j 4 -p similario_core --lib; cargo clippy -q -j 4 -p similario_core -p similario_cli --all-targets; cargo build -q --release -p similario_cli -j 4; ./target/release/similario_cli diag /mnt/c/src/videodedup/temp/calib/base_audio.mp4 /mnt/c/src/videodedup/temp/calib/v_trim_both3_audio.mp4 --find-shifted-copies | tail -20`
Expected: tests pass, no warnings; diag ends with `compare_signatures_aligned: SameContent` (or Identical) and an offset of about -3.0 s (file B starts 3 s into A, so A's zero is at -3 s in B).

- [ ] **Step 5: Commit** `[AI] Add the alignment compare path, CLI flags and diag output for shifted copies`

---

### Task 6: Synthetic end to end tests with audio

**Files:**
- Modify: `similario_core/tests/synthetic_videos.rs` (new fixtures and tests; split the fixture builder into `tests/synthetic_fixtures.rs` as a `mod` if the file passes 500 lines)
- Modify: `justfile` (`test-synthetic` unchanged, verify it still runs)

**Interfaces:**
- Consumes: `find_similar_with_alignment`, `compare_signatures_aligned`, `similario_core::audio::compute_fingerprint`, `SignatureConfig { audio_fingerprint: true, .. }` (signatures then carry `audio_fingerprint`).

- [ ] **Step 1: Add fixtures** to `generate`: `src_c` = `testsrc2=size=SIZE:rate=25` video with a non periodic tone sequence as audio, `-f lavfi -i "aevalsrc=sin(2*PI*t*(200+6*mod(floor(t)*floor(t)*floor(t)*7+floor(t)*13,127))):s=44100"` (one note per second, period 127 s, so no two offsets sound alike inside 120 s; a plain sine or a short loop would let the matcher pick any offset), 120 s, `-c:a aac -pix_fmt yuv420p`; `c_both_trimmed` = `-ss 3 -t 115 -i src_c` re-encoded (`-c:v libx264 -c:a aac`); `c_wrapped` = concat of 10 s black with silence (`color=black` plus `anullsrc`, encoded to the same codecs), `src_c`, 10 s black with silence (140 s in all, so src_c covers less than 90 % of it and the pair is a SubClip); `c_middle` = `-ss 40 -t 40 -i src_c`. Add `src_b_audio` = mandelbrot video with `anoisesrc=color=pink:seed=7` audio, 120 s. Fixtures list and `variants_of_c()` accessor. Set `KEEP_FIXTURES=1` to keep the temp dir for `diag` runs.

- [ ] **Step 2: Write the failing tests**

```rust
fn aligned_cfg() -> CompareConfig { CompareConfig { find_shifted_copies: true, ..CompareConfig::default() } }
fn sig_config_with_audio() -> SignatureConfig { SignatureConfig { audio_fingerprint: true, ..sig_config() } }

#[test] fn shifted_variants_match_source_with_alignment() {
    // for each of c_both_trimmed, c_wrapped, c_middle: compare_signatures_aligned(src_c, variant, fp, fp, &aligned_cfg(), &sig_config_with_audio(), &stop)
    // expected: c_both_trimmed -> SameContent or Identical, alignment offset within 300 of -3000
    //           c_wrapped      -> SubClip { clip_is: WhichFile::A, offset_ms within 300 of 10000 }, alignment offset within 300 of +10000
    //           c_middle       -> SubClip { clip_is: WhichFile::B, offset_ms within 300 of 40000 }, alignment offset within 300 of -40000
    // (c_middle has only three A windows mapping inside it: two start anchored and one end anchored, all three must match)
}
#[test] fn reversed_pair_has_mirrored_offset() {
    // compare_signatures_aligned(c_wrapped, src_c, ...): alignment offset within 300 of -10000 and kind SubClip { clip_is: WhichFile::B, offset_ms within 300 of 10000 }
}
#[test] fn unrelated_audio_never_aligns() {
    // src_b_audio against each variant of c: None
}
#[test] fn shifted_variants_group_with_source() {
    // find_similar_with_alignment over all c fixtures plus src_b_audio: one group containing src_c and its three variants, src_b_audio in none.
}
#[test] fn option_off_keeps_shifted_variants_apart() {
    // find_similar over the same signatures: c_both_trimmed and c_middle are not in src_c's group (c_wrapped may be absent too).
}
```

- [ ] **Step 3: Run to verify they fail**

Run: `cargo test -q -j 4 -p similario_core --test synthetic_videos shifted`
Expected: assertions fail (option works only after Tasks 1 to 5 are correct; a failure here is a finding about those tasks, debug with `similario_cli diag --find-shifted-copies` on the fixture files, which the test keeps under `std::env::temp_dir()` when `KEEP_FIXTURES=1`).

- [ ] **Step 4: Make them pass**, fixing the earlier modules where needed (ledger each fix).

Run: `cargo test -q -j 4 -p similario_core --test synthetic_videos`
Expected: all pass, including the six existing tests.

- [ ] **Step 5: Run the whole fork suite and clippy, then commit** `[AI] Prove shifted copies on synthetic clips with audio`

---

### Task 7: czkawka_core parameters, fingerprint loading and the aligned compare

**Files:**
- Modify: `czkawka_core/src/tools/similar_videos/mod.rs` (constants, three parameters, `new`)
- Create: `czkawka_core/src/tools/similar_videos/alignment.rs`
- Modify: `czkawka_core/src/tools/similar_videos/core.rs` (`compare_config`, `match_groups_of_videos` call site only), `czkawka_core/src/tools/similar_videos/match_kinds.rs` (`assign_reference_kinds`), `czkawka_core/src/common/progress_data.rs` (`SimilarVideosStage::ComparingShiftedCopies` and its two match arms), `czkawka_core/i18n/en/czkawka_core.ftl`, `czkawka_core/src/tools/similar_videos/tests.rs`
- Modify (call sites of `SimilarVideosParameters::new`, pass defaults): `czkawka_cli/src/main.rs`, `krokiet/src/connect_scan/similar_videos.rs`, `czkawka_gui/src/connect_things/connect_button_search.rs`, `cedinia/src/scanners.rs`

**Interfaces:**
- Consumes: `find_similar_with_alignment`, `compare_signatures_aligned`, `calculate_audio_fingerprints` (existing, `core.rs:399`), `get_similar_videos_audio_cache_file`, `load_and_split_cache_generalized_by_path`, `save_and_connect_cache_generalized_by_path`, `VideoAudioEntry`, `FileEntry::into_video_audio_entry`.
- Produces:
  ```rust
  // mod.rs
  pub const DEFAULT_FIND_SHIFTED_COPIES: bool = false;
  pub const DEFAULT_FINGERPRINT_MISSING_AUDIO: bool = false;
  pub const ALLOWED_SUBCLIP_MIN_FRACTION: RangeInclusive<f64> = 0.1..=1.0;
  pub const DEFAULT_SUBCLIP_MIN_FRACTION: f64 = 0.4;
  // SimilarVideosParameters: find_shifted_copies: bool, fingerprint_missing_audio: bool, subclip_min_fraction: f64, appended in this order to `new` (after exclude_weak_matches), asserted against the range.

  // alignment.rs (impl SimilarVideos)
  pub(crate) fn load_fingerprints_for_alignment(&mut self, stop_flag: &Arc<AtomicBool>, progress_sender: Option<&Sender<ProgressData>>) -> WorkContinueStatus
  // fills self.audio_to_check from self.videos_to_check (path, size, modified_date), loads the audio cache; with fingerprint_missing_audio computes the missing ones through the existing fingerprint code path (refactor calculate_audio_fingerprints into load + compute halves so both modes share them, leaving audio mode behaviour unchanged); files still without a fingerprint are pushed as one warning `core_video_no_audio_for_alignment` listing their paths (joined by ", ") and are kept in the standard path.
  pub(crate) fn fingerprints_for(&self, signatures: &[VideoSignature]) -> Vec<Option<&[u32]>>   // by path string lookup in audio_to_check
  pub(crate) fn find_groups(&self, signatures: &[VideoSignature], stop_flag: &Arc<AtomicBool>, progress_sender: Option<&Sender<ProgressData>>) -> Vec<SimilarGroup>
  // option off: find_similar; option on: progress handler for ToolStage::SimilarVideos(VisualHash, ComparingShiftedCopies) with the pair total updated from the first progress callback, then find_similar_with_alignment.
  ```
  `compare_config` sets `find_shifted_copies` and `subclip_min_fraction` from the parameters. `sort_videos` calls `load_fingerprints_for_alignment` before `match_groups_of_videos` when the option is on and not in audio mode; `match_groups_of_videos` takes the groups from `find_groups` and the stop flag and progress sender as parameters. `assign_reference_kinds(groups, cfg, sig_cfg, fingerprints: &HashMap<String, Vec<u32>>, stop_flag)` uses `compare_signatures_aligned` when `cfg.find_shifted_copies`.
  ftl: `core_video_no_audio_for_alignment = Shifted copy search skipped for { $count } videos without an audio fingerprint (enable "Fingerprint files missing from the audio cache" or run an audio mode scan first): { $paths }`.

- [ ] **Step 1: Write the failing tests** in `tests.rs`:

```rust
#[test] fn parameters_accept_shifted_copy_fields() { /* new(... , true, false, 0.4) builds; 0.05 panics via #[should_panic] twin test */ }
#[test] fn missing_fingerprints_are_warned_not_fatal() {
    // two tiny silent videos rendered with ffmpeg (as other tests in this file do, guard on ffmpeg), params find_shifted_copies true, fingerprint_missing_audio false, `setup_cache_path()` for an empty cache dir: search completes with WorkContinueStatus::Continue, warnings contain "Shifted copy search skipped for 2 videos", results equal the option off results.
}
#[test] fn option_off_does_not_touch_audio_cache() {
    // same setup with the option off and use_cache true: no file whose name starts with "cache_similar_videos_audio" exists under get_config_cache_path().unwrap().cache_folder afterwards.
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -q -j 4 -p czkawka_core similar_videos`
Expected: compile errors on `new` arity and missing items.

- [ ] **Step 3: Implement** the items above; update the four `SimilarVideosParameters::new` call sites with `DEFAULT_FIND_SHIFTED_COPIES, DEFAULT_FINGERPRINT_MISSING_AUDIO, DEFAULT_SUBCLIP_MIN_FRACTION` (Krokiet gets real values in Task 9).

- [ ] **Step 4: Run tests, clippy, fmt**

Run: `cargo +nightly fmt -p czkawka_core -p czkawka_cli -p krokiet; cargo fmt -p czkawka_core -p czkawka_cli -p krokiet; cargo test -q -j 4 -p czkawka_core; cargo clippy -q -j 4 -p czkawka_core -p czkawka_cli -p krokiet --all-targets; cargo check -q -j 4 -p krokiet`
Expected: 255 plus new tests pass, 6 ignored, no warnings. (`czkawka_gui` and `cedinia` cannot build in the sandbox; edit their call sites by hand and keep the diff minimal.)

- [ ] **Step 5: Commit** `[AI] Add the shifted copies option to czkawka_core with audio cache reuse`

---

### Task 8: CLI flags, other frontends and documentation

**Files:**
- Modify: `czkawka_cli/src/commands.rs` (after `exclude_weak_matches`: `--find-shifted-copies` bool, `--fingerprint-missing-audio` bool, `--subclip-min-fraction` f64 with `default_value_t = DEFAULT_SUBCLIP_MIN_FRACTION` and a `parse_subclip_min_fraction` value parser over `ALLOWED_SUBCLIP_MIN_FRACTION`), `czkawka_cli/src/main.rs` (pass them), `instructions/Instruction_CLI.md` (video flags table), `instructions/Instruction_Krokiet.md` (settings list, one sentence each for the two checkboxes and the slider)

**Interfaces:**
- Consumes: Task 7 parameters.

- [ ] **Step 1: Add the flags and the docs.** Help text for the first flag: `Find copies shifted in time and sub clips by aligning audio fingerprints, then verifying visually (needs audio fingerprints; reuses the audio mode cache)`; second: `Fingerprint videos missing from the audio cache (reads whole files, slow)`; third: `Shortest sub clip to look for as a fraction of the longer file (0.1-1.0)`.

- [ ] **Step 2: Verify**

Run: `cargo build -q -j 4 --release --bin czkawka_cli && ./target/release/czkawka_cli video --help | grep -A1 "shifted\|fingerprint-missing\|subclip-min-fraction"; cargo clippy -q -j 4 -p czkawka_cli --all-targets`
Expected: the three flags appear with their help, no warnings.

- [ ] **Step 3: End to end on the calibration clips**

Run: `./target/release/czkawka_cli video -d /mnt/c/src/videodedup/temp/calib --find-shifted-copies --fingerprint-missing-audio --duration-tolerance-pct 20 -f /mnt/c/src/videodedup/temp/cz_shifted.txt > /dev/null 2>&1; grep -c "SubClip\|SameContent\|Identical" /mnt/c/src/videodedup/temp/cz_shifted.txt`
Expected: `base_audio.mp4`, `v_trim_both3_audio.mp4` and `v_middle.mp4` (which has no audio: it stays out) - at least `v_trim_both3_audio.mp4` is listed with base_audio.mp4 as SameContent or Identical; the silent calibration variants keep their previous grouping.

- [ ] **Step 4: Commit** `[AI] Expose the shifted copies option in the CLI and document it`

---

### Task 9: Krokiet checkboxes and slider

**Files:**
- Modify: `krokiet/ui/globals/settings.slint` (`similar_videos_find_shifted_copies: false`, `similar_videos_fingerprint_missing_audio: false`, `similar_videos_subclip_min_fraction: 0.4` with `_min: 0.1` and `_max: 1.0`), `krokiet/ui/globals/translations.slint` (three `_text` properties), `krokiet/ui/screens/tool_settings.slint` (visual block after the "Hide weak matches" checkbox: checkbox, then `if Settings.similar_videos_find_shifted_copies:` block with the second checkbox and a `SliderWrapper` whose `end_text` is `"(" + Math.round(Settings.similar_videos_subclip_min_fraction * 100) + "%)"` and `max_end_text: "(100%)"`), `krokiet/i18n/en/krokiet.ftl` (keys `subsettings_videos_find_shifted_copies`, `subsettings_videos_fingerprint_missing_audio`, `subsettings_videos_subclip_min_fraction` with the spec's copy), `krokiet/src/connect_translation.rs` (three `set_..._text(flk!(..))` calls next to `subsettings_videos_exclude_weak_matches_text`), `krokiet/src/settings/model.rs` (`SettingsCustom` fields with `#[serde(default)]` for the bools and `#[serde(default = "default_similar_videos_subclip_min_fraction")]` for the slider), `krokiet/src/settings/mod.rs` (load into Slint, read back, following `similar_videos_exclude_weak_matches` and `similar_videos_subclip_min_match` at lines 491, 511, 724, 729, 912, 917), `krokiet/src/connect_scan/similar_videos.rs` (pass the three values instead of the defaults from Task 7)

**Interfaces:**
- Consumes: Task 7 parameters and constants.

- [ ] **Step 1: Add the properties, copy, load and save, and the scan plumbing.**

- [ ] **Step 2: Verify the build, the lints and the unused property check**

Run: `cargo +nightly fmt -p krokiet; cargo fmt -p krokiet; cargo check -q -j 4 -p krokiet; cargo clippy -q -j 4 -p krokiet --all-targets; python3 misc/find_unused_settings_properties.py 2>&1 | tail -3; python3 misc/find_unused_slint_translations.py 2>&1 | tail -3; python3 misc/find_unused_fluent_translations.py 2>&1 | tail -3`
Expected: compiles, no warnings, the three scripts report nothing new (run them before the change once to know their baseline output).

- [ ] **Step 3: Commit** `[AI] Add the shifted copies switches to the Krokiet video settings`

---

### Task 10: Timing record

**Files:**
- Modify: `docs/superpowers/specs/2026-10-31-shifted-copies-design.md` (new section 8.1 "Measurements")

- [ ] **Step 1: Measure** the compare phase on the calibration folder with the option on and off using the CLI from Task 8 (`time ./target/release/czkawka_cli video -d /mnt/c/src/videodedup/temp/calib ...` twice, second run with warm caches), and `cargo test -q -j 4 -p similario_core --test synthetic_videos` wall time.

- [ ] **Step 2: Write section 8.1** with the numbers and the note that the user's calibration on the real shifted pairs is still open, then commit `[AI] Record shifted copies timings in the design`.
