# Similar Videos Accuracy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make czkawka's Similar Videos tool find real duplicates that differ in encoding, duration metadata or trimmed ends, stop grouping unrelated low detail footage, and show a per file match kind in Krokiet.

**Architecture:** The `similario_core` fork gets time anchored window grids (start and end anchored, power of two strides), low detail window exclusion, an overlap aware pair rule with no lone window fallback, an exact duration neighbour sweep, clique grouping with per member kinds, crop detection in Rust on 160x120 frames, and a `diag` CLI subcommand. czkawka_core then depends on the fork by path, maps the new result shape into `VideosEntry.match_kind`, drops its second ffprobe run and adds `exclude_weak_matches`. Krokiet adds a Match column and a hide weak matches checkbox.

**Tech Stack:** Rust 2024 edition (cargo 1.99.1 stable, nightly fmt), ffmpeg/ffprobe as external processes, `image` crate for crop and downscale, `rayon`, `serde`/`bincode`, Slint for Krokiet, Fluent for strings, clap for CLIs.

**Spec:** `docs/superpowers/specs/2026-10-30-similar-videos-accuracy-design.md` (czkawka repo). Read it first; this plan argues from it.

**Repos:** czkawka at `/mnt/c/src/videodedup/czkawka` (branch `similar-videos-accuracy`), similario fork at `/mnt/c/src/videodedup/similario` (branch `similar-videos-accuracy`). Tasks 1 to 9 are in similario, 10 to 14 in czkawka. Commit in the repo the task touches.

## Global Constraints

- All code, comments, commit messages in English. Commit titles start with `[AI] `.
- Plain `-` only; never the em dash or en dash characters in code, comments, docs or commits.
- Format with `cargo +nightly fmt` then `cargo fmt`. No clippy warnings. In similario the workspace lints apply (`clippy::indexing_slicing = "warn"`, `allow_attributes = "warn"`, `clippy.toml` allows indexing and unwrap in tests); use `#[expect(clippy::indexing_slicing, reason = "...")]` where indexing is unavoidable, as the existing code does.
- Functions around 30 to 50 lines, files at or below 500 lines (`compare/mod.rs` is 503 today and gets split).
- `unwrap()` only in tests. Errors via `thiserror` enums, not strings.
- czkawka: `just fix` must pass before a task is done (run it at the end of Tasks 10 to 14; it is slow, so inside a task run `cargo clippy` and `cargo test -p <crate>` for the touched crates). Only `i18n/en/*.ftl` files are edited.
- czkawka Krokiet: new Slint settings properties must be read with `.get_<name>(` and written with `.set_<name>(` from Rust, or `misc/find_unused_settings_properties.py` fails `just fix`.
- No new native (non Rust) dependencies.
- Spec defaults: `window_secs` 6.0, `max_windows_per_anchor` 5, `low_detail_threshold` 8.0, `tolerance` 0.30, `min_matching_windows` 0.6, `subclip_min_match` 0.5, Identical when `score >= 0.97`, `compared >= 2`, single window exception at `tolerance / 2`, `CACHE_VERSION` 2 in similario, `CACHE_VIDEO_VERSION` 130 in czkawka.
- czkawka repo in WSL needs `git config core.autocrlf true` (already set).

## Review Focus

1. A file whose duration is shorter than one window (`duration - 0.5 < window_secs`) must still produce exactly one window and never panic. Test in Task 2.
2. Two files with different strides (one 6 s, one 48 s) must compare on the coarse lattice and match if the content matches. Test in Task 5.
3. A file whose every window is low detail (fully black clip) must match nothing, including another fully black clip. Test in Task 5 (synthetic hashes) and Task 9 (real ffmpeg output).
4. ffprobe reports no stream dimensions (`metadata.width = None`): czkawka must fall back to the old ffprobe path instead of leaving width empty. Test in Task 11.
5. Reference folder mode: the header row gets kind `None` and every member a kind relative to the header, never the string "Reference" twice in a group. Test in Task 11.

---

## Part A: similario_core fork

### Task 1: `diag` subcommand on the unchanged algorithm (before picture)

**Files:**
- Create: `similario_cli/src/diag.rs`
- Modify: `similario_cli/src/main.rs` (enum `Command`, `main` match)

**Interfaces:**
- Produces: `pub fn run_diag(args: &DiagArgs)` and
  `pub struct DiagArgs { pub file_a: PathBuf, pub file_b: PathBuf, pub sig_config: SignatureConfig, pub compare_config: CompareConfig, pub use_cache: bool }`
  in `diag.rs`. Later tasks (8) extend its output; the signature stays.

- [ ] **Step 1: Add the `Diag` variant to `Command` in `similario_cli/src/main.rs`**

Flags: `file_a: PathBuf`, `file_b: PathBuf` (positional, required), and the same `--tolerance`, `--windows`, `--skip`, `--no-cache`, `--no-cropdetect`, `--timeout-min`, `--timeout-max` flags as `Scan`, plus `--window-secs: f64` (default `DEFAULT_WINDOW_SECS`), `--min-matching-windows: f32` (default 0.6), `--subclip-min-match: f32` (default 0.5). Build `DiagArgs` from them and call `diag::run_diag`.

- [ ] **Step 2: Implement `run_diag` in `similario_cli/src/diag.rs`**

Compute both signatures with `VideoSignature::from_path` (use `cache::load`/`cache::save` when `use_cache`). Print, with `println!` (module level `#![expect(clippy::print_stdout, reason = "CLI output")]`):

```
File A: <path>  duration=<s>  windows=<n>
  [i] start=<s> end=<s> hash=<first 16 hex chars>
File B: ...
Index aligned distances (tolerance <t>):
  [i] <distance:.3>  <ok|FAIL>
compared=<n> matched=<n> ratio=<r:.2> mean_score=<s:.3>
find_similar: <kind | no match>
```

Distances via `TemporalHash::normalized_distance`; kind via `find_similar(&[a, b], cfg)` on the two signatures (one group with kind, or empty).

- [ ] **Step 3: Build and run on two generated clips**

```bash
cd /mnt/c/src/videodedup/similario
ffmpeg -y -f lavfi -i testsrc2=size=320x240:rate=25 -t 30 -pix_fmt yuv420p /tmp/diag_a.mp4
ffmpeg -y -i /tmp/diag_a.mp4 -vf scale=160:120 -pix_fmt yuv420p /tmp/diag_b.mp4
cargo run --bin similario -- diag /tmp/diag_a.mp4 /tmp/diag_b.mp4 --no-cache
```
Expected: both file blocks print 5 windows, distances print, last line names a kind (likely `Identical` or `SameContent`).

- [ ] **Step 4: Lint and format**

Run: `cargo clippy --all-targets --workspace && cargo +nightly fmt --all && cargo fmt --all`
Expected: no warnings.

- [ ] **Step 5: Commit**

```bash
git add similario_cli/src/diag.rs similario_cli/src/main.rs
git commit -m "[AI] Add diag subcommand printing per window distances for a file pair"
```

### Task 2: Time anchored window grid

**Files:**
- Create: `similario_core/src/visual/grid.rs`
- Modify: `similario_core/src/visual/mod.rs` (`SignatureConfig`, constants, `TemporalHash`, `VideoSignature`, remove `compute_window_positions` and its two tests)
- Modify: `similario_core/src/cache/mod.rs` (`cache_key`, `CACHE_VERSION`, test `cache_key_changes_with_config`)
- Modify: `similario_cli/src/main.rs`, `similario_cli/src/diag.rs`, `similario_gui/src/callbacks.rs`, `similario_gui/src/main.rs`, `similario_gui/src/settings.rs`, `similario_core/tests/integration_duplicates.rs` (rename `window_count` to `max_windows_per_anchor` where `SignatureConfig` is built)

**Interfaces:**
- Produces in `visual/mod.rs`:
  ```rust
  pub const DEFAULT_MAX_WINDOWS_PER_ANCHOR: usize = 5;
  pub const DEFAULT_LOW_DETAIL_THRESHOLD: f32 = 8.0;
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  pub enum Anchor { Start, End }
  pub struct TemporalHash { pub start_ms: u64, pub end_ms: u64, pub anchor: Anchor, pub index: u32, pub low_detail: bool, pub detail_score: f32, pub bits: HashBits }
  pub struct VideoSignature { pub path: PathBuf, pub duration_ms: u64, pub aspect_ratio: f32, pub stride_ms: u64, pub window_ms: u64, pub visual_hashes: Vec<TemporalHash>, pub audio_fingerprint: Option<Vec<u32>>, pub metadata: Option<VideoMetadata> }
  pub struct SignatureConfig { pub skip_secs: f64, pub max_windows_per_anchor: usize, pub window_secs: f64, pub cropdetect: bool, pub low_detail_threshold: f32, pub audio_fingerprint: bool, pub ffmpeg_timeout: FfmpegTimeout }
  ```
  `VideoSignature` gets `pub fn lattice_position_ms(&self, hash: &TemporalHash) -> u64` returning `u64::from(hash.index) * self.stride_ms` (the hash alone does not know its stride).
- Produces in `visual/grid.rs` (crate private):
  ```rust
  pub(crate) struct WindowSlot { pub anchor: Anchor, pub index: u32, pub start_secs: f64, pub end_secs: f64 }
  pub(crate) struct WindowGrid { pub stride_secs: f64, pub window_secs: f64, pub slots: Vec<WindowSlot> }
  pub(crate) fn compute_window_grid(duration_secs: f64, config: &SignatureConfig) -> WindowGrid
  pub(crate) fn select_stride(usable_start: f64, usable_end: f64, window_secs: f64, max_windows: usize) -> f64
  ```

- [ ] **Step 1: Write failing grid tests in `grid.rs` (`#[cfg(test)] mod tests`)**

```rust
fn cfg(skip: f64, max: usize, win: f64) -> SignatureConfig { SignatureConfig { skip_secs: skip, max_windows_per_anchor: max, window_secs: win, ..SignatureConfig::default() } }

#[test] fn stride_is_base_times_power_of_two() {
    // 600 s, skip 15, window 6, max 5: start windows at k*S with k*S >= 15 and k*S + 6 <= 599.5
    let g = compute_window_grid(600.0, &cfg(15.0, 5, 6.0));
    let ratio = g.stride_secs / 6.0;
    assert!(ratio.log2().fract().abs() < 1e-9, "stride {} is not 6 * 2^m", g.stride_secs);
    assert!(g.slots.iter().filter(|s| s.anchor == Anchor::Start).count() <= 5);
    assert!(g.slots.iter().filter(|s| s.anchor == Anchor::End).count() <= 5);
}
#[test] fn start_windows_sit_on_lattice() {
    let g = compute_window_grid(600.0, &cfg(15.0, 5, 6.0));
    for s in g.slots.iter().filter(|s| s.anchor == Anchor::Start) {
        assert!((s.start_secs - f64::from(s.index) * g.stride_secs).abs() < 1e-9);
        assert!(s.start_secs >= 15.0 && s.end_secs <= 599.5);
    }
}
#[test] fn end_windows_measured_from_end() {
    let g = compute_window_grid(600.0, &cfg(15.0, 5, 6.0));
    for s in g.slots.iter().filter(|s| s.anchor == Anchor::End) {
        let expected = 600.0 - 0.5 - 6.0 - f64::from(s.index) * g.stride_secs;
        assert!((s.start_secs - expected).abs() < 1e-9);
        assert!(s.start_secs >= 15.0);
    }
}
#[test] fn same_duration_same_grid() {
    let a = compute_window_grid(3600.0, &cfg(15.0, 5, 6.0));
    let b = compute_window_grid(3636.0, &cfg(15.0, 5, 6.0)); // 1 % longer
    assert_eq!(a.stride_secs, b.stride_secs);
    let pos = |g: &WindowGrid| g.slots.iter().filter(|s| s.anchor == Anchor::Start).map(|s| s.index).collect::<Vec<_>>();
    assert_eq!(pos(&a), pos(&b));
}
#[test] fn short_clip_skip_is_capped_at_15_percent() {
    let g = compute_window_grid(20.0, &cfg(15.0, 5, 6.0)); // usable_start = 3.0
    assert!(g.slots.iter().all(|s| s.start_secs >= 3.0 - 1e-9));
    assert!(!g.slots.is_empty());
}
#[test] fn clip_shorter_than_window_gets_single_window() {
    let g = compute_window_grid(4.0, &cfg(15.0, 5, 6.0));
    assert_eq!(g.slots.len(), 1);
    assert_eq!(g.slots[0].anchor, Anchor::Start);
    assert_eq!(g.slots[0].index, 0);
    assert!((g.slots[0].start_secs - 0.0).abs() < 1e-9 && (g.slots[0].end_secs - 4.0).abs() < 1e-9);
}
#[test] fn zero_duration_does_not_panic() {
    let g = compute_window_grid(0.0, &cfg(15.0, 5, 6.0));
    assert_eq!(g.slots.len(), 1);
    assert!(g.slots[0].end_secs > g.slots[0].start_secs);
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p similario_core grid`
Expected: compile error (module missing).

- [ ] **Step 3: Implement `grid.rs` and the type changes in `visual/mod.rs`**

`compute_window_grid`: `usable_start = skip.min(0.15 * duration)`, `usable_end = duration - 0.5`. If `usable_end < window_secs` return one slot `Start/0` over `[0, duration.max(0.5)]` with `stride_secs = window_secs`. Else `S = select_stride(...)`: start at `B = window_secs`, double while the count of `k` with `k*S >= usable_start` and `k*S + window_secs <= usable_end` exceeds `max_windows`. Start slots from `k0 = ceil(usable_start / S)`. End slots: `start = usable_end - window_secs - k*S` for `k = 0..max_windows` while `start >= usable_start`. Slots ordered start anchored first (ascending index) then end anchored (ascending index). Add `low_detail`, `detail_score`, `anchor`, `index` to `TemporalHash`; `stride_ms`, `window_ms` to `VideoSignature` (`#[serde(default)]` is not needed; the cache version bump invalidates old entries). Update `from_path` to use the grid for positions only (extraction changes come in Task 3), filling `anchor`, `index` from the slot and `low_detail: false`, `detail_score: 0.0` for now. Fix every `SignatureConfig { window_count: .. }` construction in the workspace (list in Files). In `cache_key` hash `max_windows_per_anchor` and `low_detail_threshold.to_le_bytes()` instead of `window_count`; set `CACHE_VERSION = 2`; update the test to vary `max_windows_per_anchor`.

- [ ] **Step 4: Run the whole workspace tests**

Run: `cargo test --workspace`
Expected: PASS (the two removed `compute_window_positions` tests are gone; `integration_duplicates` is skipped by its own assert when videos are absent, which is acceptable, see Task 9 for the replacement).

- [ ] **Step 5: Lint, format, commit**

```bash
cargo clippy --all-targets --workspace && cargo +nightly fmt --all && cargo fmt --all
git add -A similario_core similario_cli similario_gui
git commit -m "[AI] Anchor video windows to start and end lattices with power of two strides"
```

### Task 3: Extraction at 160x120, crop in Rust, detail score

**Files:**
- Modify: `similario_core/src/visual/extract.rs` (extract at 160x120, remove `detect_crop`, return per window frames)
- Modify: `similario_core/src/visual/cropdetect.rs` (add `apply_crop`)
- Create: `similario_core/src/visual/detail.rs`
- Modify: `similario_core/src/visual/mod.rs` (`from_path` pipeline, `mod detail;`)

**Interfaces:**
- Produces:
  ```rust
  // extract.rs
  pub(crate) const EXTRACT_W: u32 = 160; pub(crate) const EXTRACT_H: u32 = 120;
  pub(crate) fn extract_windows(path: &Path, slots: &[WindowSlot], frames_per_window: usize, timeout: FfmpegTimeout, stop_flag: &Arc<AtomicBool>) -> Result<Vec<Vec<GrayImage>>, FrameExtractError>
  // every inner Vec has exactly frames_per_window 160x120 frames, padded with black frames
  // cropdetect.rs
  pub(crate) fn apply_crop(frame: &GrayImage, crop: &Crop) -> GrayImage
  // detail.rs
  pub(crate) fn detail_score(frames: &[GrayImage]) -> f32   // population std dev of all pixel values
  // mod.rs
  pub(crate) fn downscale_to_hash_size(frame: &GrayImage) -> GrayImage   // 16x16, FilterType::Triangle
  ```

- [ ] **Step 1: Write failing tests**

In `detail.rs`:
```rust
#[test] fn constant_frames_have_zero_detail() { assert_eq!(detail_score(&[GrayImage::from_pixel(16, 16, Luma([77]))]), 0.0); }
#[test] fn checkerboard_has_high_detail() {
    let mut f = GrayImage::new(16, 16);
    for (x, y, p) in f.enumerate_pixels_mut() { *p = Luma([if (x + y) % 2 == 0 { 0 } else { 255 }]); }
    assert!(detail_score(&[f]) > 100.0);
}
#[test] fn black_with_one_bright_pixel_is_low_detail() {
    let mut f = GrayImage::new(16, 16); f.put_pixel(0, 0, Luma([255]));
    assert!(detail_score(&[f]) < 8.0);
}
```
In `cropdetect.rs` tests:
```rust
#[test] fn apply_crop_removes_bars() {
    let frame = GrayImage::new(160, 120);
    let out = apply_crop(&frame, &Crop { left: 10, right: 10, top: 20, bottom: 20 });
    assert_eq!(out.dimensions(), (140, 80));
}
#[test] fn apply_crop_ignores_degenerate_crop() {
    let frame = GrayImage::new(160, 120);
    let out = apply_crop(&frame, &Crop { left: 80, right: 80, top: 0, bottom: 0 });
    assert_eq!(out.dimensions(), (160, 120));
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p similario_core detail apply_crop`
Expected: compile errors.

- [ ] **Step 3: Implement**

`extract_windows`: for each slot run `run_ffmpeg_seeked` with filter `fps=..,scale=160:120:flags=bilinear,format=gray`, chunk by `160*120`, pad with `GrayImage::new(160,120)`. Delete `detect_crop`, `PRESCAN_*`, `extract_frames_multi_window`; keep `replace_black_frames` but make it operate on `&mut [GrayImage]` of one window (call per window). `apply_crop`: `image::imageops::crop_imm(frame, left, top, w - left - right, h - top - bottom).to_image()`, returning a clone of the input when the remaining size would be zero. `detail_score`: two pass or sum/sumsq in f64 over all pixels of all frames. New `from_path` pipeline in `mod.rs`, split into helpers of under 50 lines each: metadata -> grid -> `extract_windows` -> if `config.cropdetect` compute `detect_letterbox_multi` over all frames of all windows and `apply_crop` each frame -> downscale each to 16x16 -> `replace_black_frames` per window -> `detail_score` per window -> `low_detail = score < config.low_detail_threshold` -> `compute_hash_from_frames`. Signature `stride_ms = (grid.stride_secs * 1000.0).round() as u64`, `window_ms` likewise.

- [ ] **Step 4: Run tests and a real extraction**

Run: `cargo test -p similario_core`
Expected: PASS.
Run: `cargo run --bin similario -- diag /tmp/diag_a.mp4 /tmp/diag_b.mp4 --no-cache`
Expected: both files list windows (count may differ from before), all distances small (< 0.1).

- [ ] **Step 5: Lint, format, commit**

```bash
cargo clippy --all-targets --workspace && cargo +nightly fmt --all && cargo fmt --all
git add -A similario_core
git commit -m "[AI] Extract windows at 160x120, crop in Rust and score window detail"
```

### Task 4: Compare module split and alignment evaluation

**Files:**
- Create: `similario_core/src/compare/align.rs`
- Modify: `similario_core/src/compare/mod.rs` (types only after this task; move audio compare to `compare/audio.rs`)
- Create: `similario_core/src/compare/audio.rs` (move `compare_pair_audio`, `compare_audio` unchanged)

**Interfaces:**
- Produces in `compare/mod.rs`:
  ```rust
  #[derive(Debug, Clone, Serialize, Deserialize)]
  pub struct PairMatch { pub kind: SimilarityKind, pub score: f32, pub matched: usize, pub compared: usize }
  pub struct SimilarMember { pub path: PathBuf, pub kind: SimilarityKind, pub score: f32 }
  pub struct SimilarGroup { pub representative: PathBuf, pub members: Vec<SimilarMember> }
  // SimilarityKind, WhichFile, CompareConfig unchanged; SimilarityResult removed
  ```
- Produces in `compare/align.rs`:
  ```rust
  pub(crate) struct AlignmentStats { pub distances: Vec<f32> }  // one per compared pair, low detail excluded
  impl AlignmentStats { pub fn compared(&self) -> usize; pub fn matched(&self, tolerance: f32) -> usize; pub fn score(&self) -> f32 /* mean of 1 - d, 0.0 if empty */ }
  pub(crate) fn aligned_distances(a: &VideoSignature, b: &VideoSignature, anchor: Anchor, shift_ms: i64) -> AlignmentStats
  // pairs a's windows of `anchor` at lattice position p (a.lattice_position_ms) + shift_ms with b's windows of `anchor` at position p; windows with low_detail on either side are skipped
  pub(crate) fn decide_aligned(stats: &AlignmentStats, cfg: &CompareConfig, single_window_file: bool) -> Option<(SimilarityKind, f32)>
  ```

- [ ] **Step 1: Write failing tests in `align.rs`**

Helpers in a shared `#[cfg(test)] pub(crate) mod test_util` inside `compare/mod.rs`, used by Tasks 4 to 6:
`pub(crate) fn hash(anchor: Anchor, index: u32, bits_set: bool, low_detail: bool) -> TemporalHash` (all 1000 bits set when `bits_set`),
`pub(crate) fn hash_with_set_bits(anchor: Anchor, index: u32, set_count: usize) -> TemporalHash` (first `set_count` bits set, for graded distances),
`pub(crate) fn sig(stride_ms: u64, hashes: Vec<TemporalHash>) -> VideoSignature` (duration 60 s, path `/x.mp4`),
`pub(crate) fn sig_dur(duration_ms: u64) -> VideoSignature` (five identical start anchored all zero windows, stride 6000).

```rust
#[test] fn aligned_pairs_by_lattice_position_across_strides() {
    // a: stride 6000, start indices 0..8 ; b: stride 24000, start indices 0..2 -> positions 0, 24000, 48000 pair with a's 0, 4, 8
    let a = sig(6000, (0..=8).map(|i| hash(Anchor::Start, i, false, false)).collect());
    let b = sig(24000, (0..=2).map(|i| hash(Anchor::Start, i, false, false)).collect());
    assert_eq!(aligned_distances(&a, &b, Anchor::Start, 0).compared(), 3);
}
#[test] fn low_detail_windows_are_not_compared() {
    let a = sig(6000, vec![hash(Anchor::Start, 0, false, true), hash(Anchor::Start, 1, false, false)]);
    let b = sig(6000, vec![hash(Anchor::Start, 0, false, false), hash(Anchor::Start, 1, false, false)]);
    assert_eq!(aligned_distances(&a, &b, Anchor::Start, 0).compared(), 1);
}
#[test] fn end_anchor_pairs_only_end_windows() {
    let a = sig(6000, vec![hash(Anchor::Start, 0, false, false), hash(Anchor::End, 0, false, false)]);
    let b = sig(6000, vec![hash(Anchor::End, 0, false, false)]);
    assert_eq!(aligned_distances(&a, &b, Anchor::End, 0).compared(), 1);
    assert_eq!(aligned_distances(&a, &b, Anchor::Start, 0).compared(), 0);
}
#[test] fn shift_moves_a_onto_b() {
    let a = sig(6000, vec![hash(Anchor::Start, 0, false, false)]);
    let b = sig(6000, vec![hash(Anchor::Start, 3, false, false)]);
    assert_eq!(aligned_distances(&a, &b, Anchor::Start, 18000).compared(), 1);
}
#[test] fn one_compared_window_is_rejected() {
    let stats = AlignmentStats { distances: vec![0.0] };
    assert!(decide_aligned(&stats, &CompareConfig::default(), false).is_none());
}
#[test] fn single_window_file_needs_half_tolerance() {
    let cfg = CompareConfig::default(); // tolerance 0.30
    assert!(decide_aligned(&AlignmentStats { distances: vec![0.10] }, &cfg, true).is_some());
    assert!(decide_aligned(&AlignmentStats { distances: vec![0.20] }, &cfg, true).is_none());
}
#[test] fn identical_same_content_and_similar_thresholds() {
    let cfg = CompareConfig::default(); // min_matching_windows 0.6
    let ident = AlignmentStats { distances: vec![0.0, 0.01, 0.02, 0.0, 0.01] };
    assert!(matches!(decide_aligned(&ident, &cfg, false), Some((SimilarityKind::Identical, _))));
    let same = AlignmentStats { distances: vec![0.1, 0.2, 0.25, 0.5, 0.6] }; // 3 of 5 = 0.6
    assert!(matches!(decide_aligned(&same, &cfg, false), Some((SimilarityKind::SameContent, _))));
    let similar = AlignmentStats { distances: vec![0.1, 0.2, 0.5, 0.5, 0.6] }; // 2 of 5 = 0.4 >= 0.3
    assert!(matches!(decide_aligned(&similar, &cfg, false), Some((SimilarityKind::Similar, _))));
    let none = AlignmentStats { distances: vec![0.1, 0.5, 0.5, 0.5, 0.6, 0.6, 0.6] }; // 1 of 7
    assert!(decide_aligned(&none, &cfg, false).is_none());
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p similario_core align`
Expected: compile errors.

- [ ] **Step 3: Implement `align.rs`, move audio code to `audio.rs`, replace the result types in `mod.rs`**

`aligned_distances`: build a `HashMap<u64, &TemporalHash>` of b's non low detail windows with the given anchor keyed by lattice position; for each of a's non low detail windows with that anchor compute `pos as i64 + shift_ms`, skip negatives, look up, push `normalized_distance`. `decide_aligned` follows spec 5.3 exactly: `compared == 0` -> None; `compared == 1` -> only if `single_window_file && distances[0] <= tolerance / 2.0`; else `ratio = matched / compared`; `ratio >= min_matching_windows` -> Identical if `score >= 0.97` else SameContent; `ratio >= min_matching_windows / 2.0 && matched >= 2` -> Similar; else None. Leave `find_similar`, `compare_pair_visual`, buckets and clustering in `mod.rs` for now even though they do not compile against the new types; Task 5 replaces them. To keep the crate compiling in this commit, temporarily make `find_similar` return `Vec<SimilarGroup>` built from the new types with the old logic adapted (kind of first pair as every member's kind). The GUI and CLI adapt to the new group shape in Task 7, so this commit may leave `similario_gui`/`similario_cli` broken; run only `cargo test -p similario_core` here.

- [ ] **Step 4: Run core tests**

Run: `cargo test -p similario_core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt --all && cargo fmt --all
git add -A similario_core
git commit -m "[AI] Add lattice alignment evaluation and per member result types"
```

### Task 5: Pair comparison, sub clip search, neighbour sweep

**Files:**
- Create: `similario_core/src/compare/subclip.rs`
- Create: `similario_core/src/compare/candidates.rs`
- Modify: `similario_core/src/compare/mod.rs` (`compare_signatures`, remove `compare_pair_visual`, `sliding_window_match`, `build_duration_buckets`, `hamming_norm`, the old tests)

**Interfaces:**
- Produces in `compare/mod.rs`:
  ```rust
  pub fn compare_signatures(a: &VideoSignature, b: &VideoSignature, cfg: &CompareConfig) -> Option<PairMatch>
  ```
  Order: audio path if `cfg.use_audio` (unchanged behaviour, `matched = compared = 0`), else Start alignment, End alignment, then `subclip::subclip_match`.
- Produces in `compare/subclip.rs`:
  ```rust
  pub(crate) fn subclip_match(a: &VideoSignature, b: &VideoSignature, cfg: &CompareConfig) -> Option<PairMatch>
  ```
  Shorter file is the clip (`WhichFile` as today). Skip if `clip.duration_ms < 0.10 * source.duration_ms`. Coarse stride `S = max(stride_a, stride_b)`. For `shift` in `0, S, 2S, ...` up to `source.duration_ms`, evaluate `aligned_distances(clip, source, Anchor::Start, shift)`; require `compared >= 2` and `matched / compared >= subclip_min_match`; keep the best score; kind `SubClip { offset_ms: shift, clip_is }`.
- Produces in `compare/candidates.rs`:
  ```rust
  pub(crate) fn compare_candidates(sigs: &[VideoSignature], cfg: &CompareConfig) -> Vec<(usize, usize, PairMatch)>
  ```
  Sort indices by `duration_ms`; `par_iter` over sorted positions `i`; inner loop `j > i` while `duration_j as f64 <= duration_i as f64 * (1.0 + cfg.duration_tolerance_pct / 100.0)`; `(ia, ib)` are original indices with `ia` the shorter.

- [ ] **Step 1: Write failing tests**

In `candidates.rs` tests (reuse the `sig` helper pattern; durations only matter):
```rust
#[test] fn every_pair_within_tolerance_compared_once() {
    // durations 100, 110, 121, 140 with 20 %: pairs (100,110) (100,121)? 121 > 120 no; (110,121) yes; (110,140)? 140 > 132 no; (121,140) yes
    let sigs = vec![sig_dur(100_000), sig_dur(110_000), sig_dur(121_000), sig_dur(140_000)];
    let cfg = CompareConfig { duration_tolerance_pct: 20.0, ..CompareConfig::default() };
    let pairs = compare_candidates(&sigs, &cfg);  // all hashes identical so every candidate matches
    let mut keys: Vec<(usize, usize)> = pairs.iter().map(|(a, b, _)| (*a, *b)).collect(); keys.sort();
    assert_eq!(keys, vec![(0, 1), (1, 2), (2, 3)]);
}
#[test] fn greedy_bucket_split_is_gone() {
    // 100, 115, 130: old buckets anchored on 100 split 130 off although 115 and 130 are within 20 %
    let sigs = vec![sig_dur(100_000), sig_dur(115_000), sig_dur(130_000)];
    let cfg = CompareConfig { duration_tolerance_pct: 20.0, ..CompareConfig::default() };
    assert!(compare_candidates(&sigs, &cfg).iter().any(|(a, b, _)| (*a, *b) == (1, 2)));
}
```
In `mod.rs` tests:
```rust
#[test] fn start_drift_is_harmless_when_end_matches() {
    // a and b share end anchored windows but have no start anchored overlap
    // start windows: a all zero, b all one (distance 1.0); end windows: both 500 bits set (distance 0)
    let a = sig(6000, vec![hash(Anchor::Start, 0, false, false), hash(Anchor::Start, 1, false, false), hash_with_set_bits(Anchor::End, 0, 500), hash_with_set_bits(Anchor::End, 1, 500)]);
    let b = sig(6000, vec![hash(Anchor::Start, 0, true, false), hash(Anchor::Start, 1, true, false), hash_with_set_bits(Anchor::End, 0, 500), hash_with_set_bits(Anchor::End, 1, 500)]);
    assert!(matches!(compare_signatures(&a, &b, &CompareConfig::default()), Some(PairMatch { kind: SimilarityKind::Identical, .. })));
}
#[test] fn all_low_detail_files_never_match() {
    let a = sig(6000, (0..5).map(|i| hash(Anchor::Start, i, false, true)).collect());
    let b = sig(6000, (0..5).map(|i| hash(Anchor::Start, i, false, true)).collect());
    assert!(compare_signatures(&a, &b, &CompareConfig::default()).is_none());
}
#[test] fn single_matching_window_is_not_enough() {
    // 5 windows, only index 2 matches
    assert!(compare_signatures(&a, &b, &CompareConfig::default()).is_none());
}
#[test] fn different_strides_match_on_coarse_lattice() {
    let a = sig(6000, (0..=8).map(|i| hash(Anchor::Start, i, false, false)).collect());
    let b = sig(24000, (0..=2).map(|i| hash(Anchor::Start, i, false, false)).collect());
    assert!(compare_signatures(&a, &b, &CompareConfig::default()).is_some());
}
```
In `subclip.rs` tests:
```rust
#[test] fn clip_at_lattice_offset_is_found() {
    // source: start indices 0..10 at 6000, content pattern per index; clip: indices 0..3 equal to source 4..7
    let m = subclip_match(&clip, &source, &CompareConfig::default()).unwrap();
    assert!(matches!(m.kind, SimilarityKind::SubClip { offset_ms: 24000, clip_is: WhichFile::A }));
}
#[test] fn clip_below_ten_percent_is_ignored() { /* clip duration 5 s, source 100 s -> None */ }
```
Where the test bodies above are elided, build signatures with the `test_util` helpers; graded distances come from `hash_with_set_bits` (distance between `set_count` x and y is `|x - y| / 1000`).

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p similario_core compare`
Expected: compile errors.

- [ ] **Step 3: Implement `compare_signatures`, `subclip_match`, `compare_candidates`; delete the replaced functions and old tests (`identical_hashes_found`, `different_duration_not_grouped`, `duration_buckets_groups_by_tolerance` are rewritten in Task 6; keep `hamming_distance_*` tests in `visual/mod.rs` or `align.rs`)**

- [ ] **Step 4: Run core tests**

Run: `cargo test -p similario_core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt --all && cargo fmt --all
git add -A similario_core
git commit -m "[AI] Compare pairs by anchored alignment and sweep duration neighbours exactly"
```

### Task 6: Clique grouping with per member kinds

**Files:**
- Create: `similario_core/src/compare/group.rs`
- Modify: `similario_core/src/compare/mod.rs` (`find_similar` body, remove `cluster_into_groups`)
- Modify: `similario_core/src/lib.rs` (re export `Anchor`, `PairMatch`, `SimilarMember`, `compare_signatures`)

**Interfaces:**
- Produces:
  ```rust
  pub(crate) fn cluster_into_groups(sigs: &[VideoSignature], pairs: Vec<(usize, usize, PairMatch)>, cfg: &CompareConfig) -> Vec<SimilarGroup>
  pub fn find_similar(sigs: &[VideoSignature], cfg: &CompareConfig) -> Vec<SimilarGroup>  // = cluster_into_groups(sigs, compare_candidates(sigs, cfg), cfg)
  ```

- [ ] **Step 1: Write failing tests in `group.rs`**

```rust
#[test] fn pair_forms_group_with_first_as_representative() {
    let sigs = vec![same("a"), same("b")];
    let groups = find_similar(&sigs, &CompareConfig::default());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].representative, PathBuf::from("a"));
    assert_eq!(groups[0].members.len(), 1);
    assert!(matches!(groups[0].members[0].kind, SimilarityKind::Identical));
}
#[test] fn daisy_chain_is_rejected() {
    // a~b (close), b~c (close), a!~c (far): c must not join a's group through b
    let groups = find_similar(&[a, b, c], &cfg);
    assert!(groups.iter().all(|g| g.members.len() + 1 <= 2));
}
#[test] fn member_kind_is_relative_to_representative() {
    // a identical to b; c matches a as SameContent and b as SameContent -> c.kind == SameContent, b.kind == Identical
}
#[test] fn pairs_are_processed_best_score_first() {
    // feed pairs in worst-first order to cluster_into_groups and assert the representative is from the best scoring pair
}
#[test] fn different_duration_not_grouped() { /* 60 s vs 3600 s with identical hashes -> empty */ }
```
Build the daisy chain with hashes: `a` all zero bits, `b` with 250 bits set (distance 0.25 to a), `c` with 500 bits set (distance 0.25 to b, 0.5 to a).

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p similario_core group`
Expected: compile errors.

- [ ] **Step 3: Implement `group.rs`**

Sort `pairs` by `score` descending (`partial_cmp`, equal on NaN). `group_id: Vec<Option<usize>>`, `groups: Vec<(usize /*rep*/, Vec<(usize, PairMatch)>)>`. For `(ia, ib, m)`: both unassigned -> new group rep `ia`, member `(ib, m)`. One assigned (say `ia` in group g) -> candidate `ib` joins only if `compare_signatures(&sigs[rep], &sigs[ib], cfg)` is `Some(rep_match)` and `compare_signatures` is `Some` against every existing member; store `(ib, rep_match)`. Both assigned -> skip. Convert to `SimilarGroup`; every group has at least one member by construction.

- [ ] **Step 4: Run core tests**

Run: `cargo test -p similario_core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt --all && cargo fmt --all
git add -A similario_core
git commit -m "[AI] Group videos by clique rule with per member match kinds"
```

### Task 7: Adapt similario CLI and GUI to the new API

**Files:**
- Modify: `similario_cli/src/main.rs` (`print_text`, `print_json`, `--low-detail-threshold` flag on `Scan` and `Diag`)
- Modify: `similario_gui/src/rows.rs` (`groups_to_plain_rows`)
- Modify: `similario_cli/src/diag.rs` (full output per spec 5.9)

**Interfaces:**
- Consumes: `SimilarGroup { representative, members }`, `compare_signatures`, `aligned_distances` is crate private so diag recomputes distances with `TemporalHash::normalized_distance` and `VideoSignature::lattice_position_ms`.

- [ ] **Step 1: Update `print_text`**

Header per group `--- Group N ---`, first line `  [REFERENCE] <path>`, then `  [<KIND> <score:.3>] <path>` per member with the same kind strings as today.

- [ ] **Step 2: Update `groups_to_plain_rows` in the GUI**

Group row kind: weakest member kind (order Identical > SameContent > SubClip > Similar). File rows: representative first with score 1.0, then members with their scores. Keep the existing `GroupKind` mapping.

- [ ] **Step 3: Extend `run_diag` output**

Per file: `duration`, `stride`, then each window `[anchor index] start=.. end=.. detail=<score:.1> <LOW|ok>`. Then three sections: `Start anchored`, `End anchored`, `Sub clip (best shift <ms>)`, each listing `position_ms  distance  ok|FAIL` for every compared pair and the summary `compared matched ratio score -> <decision>` where decision reproduces spec 5.3 rules via a local copy of the rule or, preferably, by exposing `align::decide_aligned` and `align::aligned_distances` as `pub` behind a `#[doc(hidden)] pub mod diag` in `similario_core::compare`. Final line: `compare_signatures: <kind> score=<s>` or `no match`.

- [ ] **Step 4: Build, test, run**

Run: `cargo test --workspace && cargo clippy --all-targets --workspace`
Expected: PASS, no warnings (`integration_duplicates` is replaced in Task 9; if it fails to compile, fix the group field uses minimally now).
Run: `cargo run --bin similario -- diag /tmp/diag_a.mp4 /tmp/diag_b.mp4 --no-cache`
Expected: start anchored section shows all distances `ok`, final line `Identical` or `SameContent`.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt --all && cargo fmt --all
git add -A similario_cli similario_gui similario_core
git commit -m "[AI] Adapt CLI, GUI and diag to anchored windows and per member kinds"
```

### Task 8: Version bump and docs for the fork

**Files:**
- Modify: `similario_core/Cargo.toml` (version 0.3.0), `similario_cli/Cargo.toml`, `similario_gui/Cargo.toml` (version and `similario_core` dependency version if pinned), `Cargo.lock`
- Modify: `Changelog.md` (new `0.3.0` section listing: anchored windows, low detail exclusion, no lone window match, exact duration sweep, clique grouping with per member kinds, crop in Rust, diag subcommand, API changes)
- Modify: `README.md` (CLI usage: `diag`, renamed `--windows` meaning, sub clip limitation note)

- [ ] **Step 1: Apply the edits, run `cargo build --workspace`**

Expected: builds.

- [ ] **Step 2: Commit**

```bash
git add -A
git commit -m "[AI] Bump similario to 0.3.0 and document the anchored window algorithm"
```

### Task 9: Synthetic ffmpeg integration tests

**Files:**
- Create: `similario_core/tests/synthetic_videos.rs`
- Delete: `similario_core/tests/integration_duplicates.rs` and `tests/prepare_test_videos.sh`; remove `prepare-test-videos` and `test-duplicates` from `justfile`; add `test-synthetic: cargo test -p similario_core --test synthetic_videos -- --nocapture`

**Interfaces:**
- Consumes: `SignatureConfig`, `VideoSignature::from_path`, `find_similar`, `compare_signatures`.

- [ ] **Step 1: Write the test file**

Helpers: `fn ffmpeg_available() -> bool` (`Command::new("ffmpeg").arg("-version")`); every test starts with `if !ffmpeg_available() { eprintln!("skipping: ffmpeg not found"); return; }`. `fn gen(dir, name, args: &[&str]) -> PathBuf` runs ffmpeg with `-y -hide_banner -loglevel error`. Fixtures in a `tempfile::tempdir()`:
- `src_a.mp4`: `-f lavfi -i testsrc2=size=640x360:rate=25 -t 90 -pix_fmt yuv420p`
- `src_b.mp4`: `-f lavfi -i mandelbrot=size=640x360:rate=25 -t 90 -pix_fmt yuv420p`
- `a_small.mp4`: `-i src_a.mp4 -vf scale=320:180 -crf 32`
- `a_intro.mp4`: 4 s black (`color=black:size=640x360:rate=25 -t 4`) concatenated before `src_a.mp4` (use the `concat` demuxer with a list file)
- `a_trim.mp4`: `-i src_a.mp4 -t 85`
- `a_letterbox.mp4`: `-i src_a.mp4 -vf pad=640:480:0:60:black`
- `black.mp4`: `color=black:size=640x360:rate=25 -t 90`
- `black2.mp4`: same with `-t 88`

Signature config: `SignatureConfig { skip_secs: 5.0, max_windows_per_anchor: 5, window_secs: 6.0, ..Default::default() }`.

```rust
#[test] fn variants_of_one_source_group_together() {
    // find_similar over all fixtures: exactly one group contains src_a, a_small, a_intro, a_trim, a_letterbox (as representative or members)
}
#[test] fn different_sources_never_group() { // src_a and src_b never in one group }
#[test] fn black_clips_match_nothing() { // black.mp4 and black2.mp4 appear in no group; compare_signatures(black, black2) is None }
#[test] fn intro_variant_matches_via_end_anchor() {
    // compare_signatures(src_a, a_intro) is Some and kind is Identical or SameContent
}
#[test] fn every_black_window_is_low_detail() { // all hashes of black.mp4 have low_detail == true }
```

- [ ] **Step 2: Run**

Run: `cargo test -p similario_core --test synthetic_videos -- --nocapture`
Expected: PASS. If `variants_of_one_source_group_together` fails only for `a_small`, lower `-crf` to 28 in the fixture; if `a_intro` fails, print the diag for the pair and check end anchored distances before touching thresholds. Record any threshold change in the spec's section 8 as a calibration note.

- [ ] **Step 3: Commit**

```bash
cargo +nightly fmt --all && cargo fmt --all
git add -A
git commit -m "[AI] Replace downloaded test videos with synthetic ffmpeg fixtures"
```

---

## Part B: czkawka_core

### Task 10: Depend on the fork, map the new API, new parameter

**Files:**
- Modify: `czkawka_core/Cargo.toml:62` (`similario_core = { path = "../../similario/similario_core" }`), `Cargo.lock` (regenerated by cargo)
- Modify: `czkawka_core/AGENTS.md` (Key Dependencies row: fork, path during development, git revision after push)
- Modify: `czkawka_core/src/tools/similar_videos/mod.rs` (`VideoMatchKind`, `VideosEntry.match_kind`, `SimilarVideosParameters.exclude_weak_matches`, `DEFAULT_VID_HASH_DURATION = 6`, `DEFAULT_EXCLUDE_WEAK_MATCHES = false`)
- Modify: `czkawka_core/src/tools/similar_videos/core.rs` (`signature_config`, `match_groups_of_videos`, cache file name, `read_video_properties`)
- Modify: `czkawka_core/src/common/cache.rs:31` (`CACHE_VIDEO_VERSION = 130`)
- Modify: `czkawka_core/src/tools/similar_videos/tests.rs` (constructor calls), `czkawka_cli/src/main.rs:379`, `czkawka_cli/src/commands.rs` (`SimilarVideosArgs`), `czkawka_gui/src/connect_things/connect_button_search.rs:649`, `cedinia/src/scanners.rs:603`, `krokiet/src/connect_scan/similar_videos.rs:23` (pass `false` for now; Krokiet wiring comes in Task 13)

**Interfaces:**
- Produces in `mod.rs`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
  pub enum VideoMatchKind { Identical, SameContent, SubClip, Similar }
  impl From<&SimilarityKind> for VideoMatchKind
  pub struct VideosEntry { /* existing */ #[serde(default)] pub match_kind: Option<VideoMatchKind>, /* ... */ }
  pub const DEFAULT_EXCLUDE_WEAK_MATCHES: bool = false;
  pub const DEFAULT_VID_HASH_DURATION: u32 = 6;
  // SimilarVideosParameters::new(..., audio_min_duration_seconds: u32, exclude_weak_matches: bool) -> new last parameter
  ```
- Produces in `core.rs`:
  ```rust
  pub(crate) fn drop_weak_members(groups: Vec<Vec<VideosEntry>>) -> Vec<Vec<VideosEntry>>  // removes entries with match_kind == Some(Similar), then groups with len < 2
  ```
- CLI: `--exclude-weak-matches` bool flag with help `Drop group members that only match as 'similar' (weak evidence)`.

- [ ] **Step 1: Write failing tests in `tests.rs`**

```rust
fn entry(path: &str, kind: Option<VideoMatchKind>) -> VideosEntry { /* path, size 1, modified 0, signature None, kind */ }
#[test] fn drop_weak_members_removes_similar_and_collapses_groups() {
    let groups = vec![
        vec![entry("r1", None), entry("m1", Some(VideoMatchKind::Identical)), entry("m2", Some(VideoMatchKind::Similar))],
        vec![entry("r2", None), entry("m3", Some(VideoMatchKind::Similar))],
    ];
    let out = drop_weak_members(groups);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].iter().map(|e| e.path.to_string_lossy().to_string()).collect::<Vec<_>>(), vec!["r1", "m1"]);
}
```
Also add `exclude_weak_matches` (`false`) as the last argument in `make_params_visual` and `make_params_audio`.

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p czkawka_core similar_videos`
Expected: compile errors.

- [ ] **Step 3: Implement**

`signature_config`: `max_windows_per_anchor: self.params.window_count as usize`, `low_detail_threshold: DEFAULT_LOW_DETAIL_THRESHOLD`. Cache file name: `..__wpa_{window_count}.bin` instead of `__wc_`. `match_groups_of_videos`: for each `SimilarGroup`, look up representative (`match_kind = None`) then members (`match_kind = Some(VideoMatchKind::from(&m.kind))`), apply the same size and same resolution exclusion as today, keep representative first (remove the modification date sort), push if `len > 1`. Then, when not using reference folders and `params.exclude_weak_matches`, `self.similar_vectors = drop_weak_members(...)`. The reference mode path is Task 11. Update `PrintResults::write_results` in `traits.rs` to append the kind (`Reference`, `Identical`, `SameContent`, `SubClip`, `Similar`) as the last field. Add the parameter and constant, update all call sites, the CLI flag and `AGENTS.md`.

- [ ] **Step 4: Build everything and test**

Run: `cargo build --workspace && cargo test -p czkawka_core similar_videos`
Expected: builds (Krokiet, cedinia, GTK may need their system libraries; if `cargo build --workspace` fails for missing GTK/Android deps, build `-p czkawka_core -p czkawka_cli -p krokiet` instead and note it), tests PASS.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt && cargo fmt
git add -A
git commit -m "[AI] Use similario fork with anchored windows and expose match kinds"
```

### Task 11: Metadata from the signature, reference mode kinds

**Files:**
- Modify: `czkawka_core/src/tools/similar_videos/core.rs` (`read_video_properties` -> `fill_video_properties`, `remove_from_reference_folders`)
- Modify: `czkawka_core/src/tools/similar_videos/tests.rs`

**Interfaces:**
- Produces:
  ```rust
  pub(crate) fn fill_video_properties(file_entry: VideosEntry) -> VideosEntry
  // copies fps, codec, bitrate_bps, width, height, duration_secs from file_entry.signature.metadata;
  // errors like today when width or height > VIDEO_RESOLUTION_LIMIT; falls back to VideoMetadata::from_path when metadata is None or width/height are None
  pub(crate) fn assign_reference_kinds(groups: &mut [(VideosEntry, Vec<VideosEntry>)], cfg: &CompareConfig)
  // header.match_kind = None; each member.match_kind = compare_signatures(member, header).map(kind).unwrap_or(Similar); entries without signature keep Similar
  ```

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn fill_video_properties_uses_signature_metadata_without_ffprobe() {
    // entry with signature whose metadata has width 1280, height 720, fps 25, codec "h264", bitrate 1_000_000, duration 12.5 and a path that does not exist on disk
    let out = fill_video_properties(entry);
    assert_eq!(out.width, Some(1280)); assert_eq!(out.duration, Some(12.5)); assert!(out.error.is_empty());
}
#[test] fn fill_video_properties_flags_oversized_video() {
    // metadata width VIDEO_RESOLUTION_LIMIT + 1 -> error not empty
}
#[test] fn fill_video_properties_falls_back_when_dimensions_missing() {
    // metadata with width None and a nonexistent path -> error not empty (ffprobe path failed), proving the fallback ran
}
#[test] fn reference_kinds_relative_to_header() {
    // header sig X, member1 sig X (Identical), member2 sig far from X -> Similar
    assert_eq!(groups[0].0.match_kind, None);
    assert_eq!(groups[0].1[0].match_kind, Some(VideoMatchKind::Identical));
    assert_eq!(groups[0].1[1].match_kind, Some(VideoMatchKind::Similar));
}
```
Build `VideoSignature` values in tests directly (fields are public) with `stride_ms: 6000`, `window_ms: 6000`, five `TemporalHash` start anchored windows.

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p czkawka_core similar_videos`
Expected: compile errors.

- [ ] **Step 3: Implement; call `assign_reference_kinds` from `remove_from_reference_folders` after `filter_reference_folders`, then apply `drop_weak_members` semantics to the member vectors when `exclude_weak_matches` (drop members with `Similar`, drop pairs with empty members)**

- [ ] **Step 4: Test**

Run: `cargo test -p czkawka_core similar_videos`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
cargo +nightly fmt && cargo fmt
git add -A czkawka_core
git commit -m "[AI] Reuse similario metadata and compute match kinds against reference files"
```

---

## Part C: Krokiet

### Task 12: Match column

**Files:**
- Modify: `krokiet/src/common.rs:158-170` (`StrDataSimilarVideos::MatchKind` as first variant, sort mapping at `:395-405` adds `MatchKind` to the `StrIdx` arm)
- Modify: `krokiet/src/connect_scan/similar_videos.rs` (`prepare_data_model_similar_videos` first string, group sort keeps representative first)
- Modify: `krokiet/ui/globals/settings.slint:306-307` (insert `"Match"` and `90px` at index 1)
- Modify: `krokiet/src/settings/mod.rs:634` (insert `90.0` at index 1 and rename the key `"similar_videos"` to `"similar_videos_v2"` in that call and at `:811`)
- Modify: `krokiet/src/connect_translation.rs:518` (insert `&match_kind` after `&selection`; `let match_kind = flk!("column_match");`)
- Modify: `krokiet/i18n/en/krokiet.ftl` (`column_match = Match`, `match_kind_reference = Reference`, `match_kind_identical = Identical`, `match_kind_same_content = Same content`, `match_kind_subclip = Sub clip`, `match_kind_similar = Similar`)

**Interfaces:**
- Produces: `pub(crate) fn match_kind_label(kind: Option<VideoMatchKind>) -> String` in `connect_scan/similar_videos.rs` using the `flk!` keys above.

- [ ] **Step 1: Apply the edits**

In `scan_similar_videos`, the per group sort becomes: if `vec_fe` is a non reference group (header `None`), sort `vec_fe[1..]` by size descending, else sort all. `MAX_STR_DATA_SIMILAR_VIDEOS` follows the enum automatically.

- [ ] **Step 2: Build and run the Krokiet checks**

Run: `cargo build -p krokiet && uv run python misc/find_unused_fluent_translations.py 2>&1 | tail -5` (or `bash misc/run_checks.sh`)
Expected: builds; no new unused translation keys reported.

- [ ] **Step 3: Commit**

```bash
cargo +nightly fmt && cargo fmt
git add -A krokiet
git commit -m "[AI] Show match kind column in Krokiet similar videos results"
```

### Task 13: Hide weak matches setting and label updates

**Files:**
- Modify: `krokiet/ui/globals/settings.slint` (`in-out property <bool> similar_videos_exclude_weak_matches: false;`, `similar_videos_vid_hash_duration: 6`)
- Modify: `krokiet/ui/globals/translations.slint` (`subsettings_videos_exclude_weak_matches_text`, update default texts of `subsettings_videos_window_count_text` and `subsettings_videos_subclip_min_match_text`)
- Modify: `krokiet/ui/screens/tool_settings.slint:314-322` (new `CheckBoxWrapper` after ignore same resolution)
- Modify: `krokiet/src/settings/model.rs` (`#[serde(default)] pub similar_videos_exclude_weak_matches: bool`)
- Modify: `krokiet/src/settings/mod.rs` (set at load near `:485`, get near `:710`, struct field near `:896`)
- Modify: `krokiet/src/connect_translation.rs` (`set_subsettings_videos_exclude_weak_matches_text`, presets `:604-635` set `vid_hash_duration(6.0)`)
- Modify: `krokiet/src/connect_scan/similar_videos.rs:23` (pass `sd.custom_settings.similar_videos_exclude_weak_matches`)
- Modify: `krokiet/i18n/en/krokiet.ftl` (`subsettings_videos_exclude_weak_matches = Hide weak matches (Similar only)`, `subsettings_videos_window_count = Windows per anchor (start and end)`, `subsettings_videos_subclip_min_match = Subclip min match (clips aligned to the window grid only)`)

- [ ] **Step 1: Apply the edits**

- [ ] **Step 2: Build and run the dead code checks**

Run: `cargo build -p krokiet && bash misc/run_checks.sh`
Expected: builds; checks report nothing for the new property and keys.

- [ ] **Step 3: Commit**

```bash
cargo +nightly fmt && cargo fmt
git add -A krokiet
git commit -m "[AI] Add hide weak matches setting to Krokiet similar videos"
```

### Task 14: Full quality gate and end to end run

**Files:** none new.

- [ ] **Step 1: Run `just fix` in czkawka and resolve everything it reports**

Run: `cd /mnt/c/src/videodedup/czkawka && just fix`
Expected: no stderr output, exit 0. Commit any fixes as `[AI] Apply formatting and lint fixes`.

- [ ] **Step 2: Run `just fix` in the similario fork**

Run: `cd /mnt/c/src/videodedup/similario && just fix && cargo test --workspace`
Expected: clean, tests PASS.

- [ ] **Step 3: End to end CLI scan on the synthetic fixtures**

Generate the Task 9 fixtures into `/tmp/vids` with ffmpeg (same commands), then:
```bash
cd /mnt/c/src/videodedup/czkawka
cargo run -p czkawka_cli -- video -d /tmp/vids --window-count 5 --scan-duration 6 --exclude-weak-matches
```
Expected: one group listing `src_a` and its four variants with kinds, `black*.mp4` and `src_b` absent.
Then run again without `--exclude-weak-matches` and confirm the same or a superset.

- [ ] **Step 4: Report**

Summarize for the user: commits on both branches, what to push (fork first), that `czkawka_core/Cargo.toml` still points at the path and must switch to the git revision after the fork is pushed (spec 6.1), and that calibration on real footage is the next step (spec section 8).
