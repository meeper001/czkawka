# Shifted Copies - Design (level 1: audio aligned, visually verified)

Status: approved by the user on 2026-11-02 (draft v3 after two builder checks).
Builds on `2026-10-30-similar-videos-accuracy-design.md` (window grid, pair rule, star grouping,
calibration record in its section 8.1). Section 12 records the deferred level 2.

## 1. Intent

The visual mode of czkawka's Similar Videos tool compares 6 s window hashes at identical lattice
positions. After calibration it finds re-encodes, resolution changes, letterbox and logo variants
and copies trimmed at one end. It still misses copies whose content is moved in time, measured
with `similario_cli diag` on the user's real files:

- a copy with an intro and an outro added, so neither the start nor the end anchor aligns;
- a copy shifted by a few seconds at both ends;
- a piece cut from the middle of a longer file.

The 3D DCT window hash cannot absorb this: a one second shift already gives a distance of 0.35
where unrelated content sits at 0.5. This design adds an opt-in alignment step that takes the
time offset between two files from their audio fingerprints, which czkawka already computes for
its audio mode and which tolerate offsets by construction, and then confirms the pair with the
normal window hashes extracted at the mapped positions. The verdict stays visual.

Copies playing at a different speed are out of scope for this level; see section 12.

## 2. Goals, non-goals, anti-goals

Goals:

- With the option on, a pair of the same content shifted by any offset, including a sub clip
  that starts anywhere in the source, is found and reported with the existing kinds (Identical,
  SameContent, SubClip), provided both files have an audio track that matches.
- A sub clip is found when the shorter file is at least the configured fraction of the longer
  one (default 40 %).
- With the option off, scanning is byte for byte today's behaviour and cost, apart from the
  grouping fix described in 5.5.
- Audio fingerprints already in czkawka's audio cache are reused; a library that has been
  scanned in audio mode pays nothing extra for fingerprinting.
- A missed pair can be explained from `diag` output alone (segments, offset, consistency, window
  distances).
- No existing cache entry is invalidated by this change, for users who never turn it on.

Non-goals:

- Speed changes (fingerprints change with speed; level 2 in section 12).
- Copies whose audio differs (silent, replaced or dubbed) and whose timing also differs.
- Mirrored copies.
- Compilations: a file assembled from several pieces matches at most through its longest piece.
- Changing the window hash or the audio fingerprint.

Anti-goals (failure even if it works):

- False groups between unrelated films. An audio offset alone never produces a match; the
  window hashes decide with the calibrated rule.
- Any extra scan cost with the option off.
- A compare phase that stalls Krokiet: the alignment path runs on the thread pool, honours the
  stop flag and reports progress.

## 3. Current behaviour that this builds on

- `similario_core::visual`: `VideoSignature { path, duration_ms, aspect_ratio, stride_ms,
  window_ms, visual_hashes: Vec<TemporalHash>, audio_fingerprint: Option<Vec<u32>>, metadata }`;
  `SignatureConfig { skip_secs, max_windows_per_anchor, window_secs, cropdetect,
  low_detail_threshold, audio_fingerprint, ffmpeg_timeout }`; `extract_windows(path, slots,
  frames_per_window, timeout, stop_flag)` runs one ffmpeg process per window; `hash_window`
  crops, downscales to 16x16, repairs black frames and hashes; `detect_crop` works on window
  frames; the crop is not stored.
- `similario_core::audio::compute_fingerprint(path, stop) -> Result<Option<Vec<u32>>, String>`
  (symphonia decode, `rusty_chromaprint::Configuration::preset_test1()`).
- `rusty_chromaprint::match_fingerprints(a, b, &config) -> Vec<Segment { offset1, offset2,
  items_count, score }>` with `start1/start2/duration(&config)` in seconds and
  `config.item_duration_in_seconds()` (about 0.12 s). Lower score is more similar, 0 to 32.
- `similario_core::compare`: `compare_signatures(a, b, cfg) -> Option<PairMatch { kind, score,
  matched, compared }>` tries both anchors (`aligned_distances`, `decide_aligned`: ratio >=
  `min_matching_windows`, matched >= min(3, compared)), then `subclip_match` at whole stride
  shifts. `compare_candidates` sweeps pairs by duration (`duration_tolerance_pct`, default 20);
  `cluster_into_groups` applies the star rule around the hub file and re-checks joins with
  `compare_signatures`. `CompareConfig { tolerance (0.15), duration_tolerance_pct,
  min_matching_windows (0.6), subclip_min_match (0.5), use_audio, audio_* }`.
  `SimilarityKind::SubClip { offset_ms, clip_is }` exists.
- Caches are bincode, so a new field in a cached struct breaks old entries; `serde(default)`
  does not help. Fork `CACHE_VERSION` 3; czkawka `CACHE_VIDEO_VERSION` 140 for
  `VideosEntry` (holds the signature) and the separate audio cache
  `cache_similar_videos_audio_{CACHE_VERSION}.bin` holding `VideoAudioEntry { path, size,
  modified_date, fingerprint, audio_duration_seconds }` (version 100), loaded and saved with the
  generalized cache helpers in `core.rs` (`calculate_audio_fingerprints`).
- czkawka_core `SimilarVideosParameters`, `match_kinds.rs`, reference mode via public
  `compare_signatures`, Krokiet visual settings block, CLI flags in `czkawka_cli/src/commands.rs`.

## 4. Design overview

1. **Fingerprints** (hashing time, opt-in): in visual mode with "Find shifted copies" on,
   czkawka loads its audio cache. Files missing from it are fingerprinted with the existing
   audio pass only when the second switch "Fingerprint files missing from the audio cache" is
   on (off by default, the user's choice: fingerprinting reads whole files); otherwise they
   take part in the standard path only and are listed in a warning. The cache is saved back.
   The fork's own CLI uses `SignatureConfig.audio_fingerprint` as today.
2. **Offset from audio** (compare time, CPU only): for a candidate pair that the standard rules
   rejected, `match_fingerprints` gives matching segments; their offsets are checked for
   consistency and reduced to one offset. Most unrelated pairs stop here.
3. **Fine alignment and confirmation** (compare time, ffmpeg): a short dense decode of the
   second file pins the offset to 0.1 s, then windows of the second file are extracted at the
   mapped positions of the first file's windows and the standard pair rule decides.

czkawka_core gets two parameters and the audio cache plumbing in visual mode, Krokiet a checkbox
and a slider, the CLI two flags. Nothing in the caches changes shape.

## 5. similario_core changes

### 5.1 Offset from audio (stage 1)

New module `compare/alignment.rs`.

```rust
pub struct Alignment {
    pub offset_ms: i64,       // time in B of A's time zero (negative when A starts later)
    pub covered_secs: f32,    // total duration of the agreeing audio segments
    pub segments: usize,      // number of agreeing segments
}

pub fn audio_alignment(fp_a: &[u32], fp_b: &[u32], cfg: &CompareConfig) -> Option<Alignment>
```

1. `match_fingerprints(fp_a, fp_b, &Configuration::preset_test1())`; keep segments with
   `score < cfg.audio_max_difference` (existing field, default 3.0) and
   `duration >= cfg.audio_min_segment_duration` (existing field, default 5.0 s).
2. The matcher aligns both fingerprints at the single best peak of its offset histogram and
   cuts that alignment into segments, so every segment carries the same `start2 - start1`.
   That value is the offset; there is nothing to cluster. A compilation matches through its
   longest piece, a speed change produces short segments and is caught by the drift check in
   5.3.
3. Accept when the kept segments cover at least `ALIGN_MIN_COVERAGE = 0.5` of the shorter
   file's audio duration (item count times item duration) and at least `ALIGN_MIN_SECS = 20`
   seconds; `diag` reports `audio coverage too low` otherwise.
4. Files without a fingerprint return `None`.

Cost per pair is one `match_fingerprints` call. Measured (spike in
`/mnt/c/src/videodedup/temp/audio_spike`): 2.6 ms for two one hour fingerprints (29.6k and
27.2k items), 0.6 ms for two ten minute ones; the 3 s shifted pair returns one segment covering
100 % at offset -2.97 s, the pair with 5 minutes cut one segment covering 100 % at -299.99 s,
an unrelated pair returns no segment. Fingerprinting itself (symphonia decode plus chromaprint,
one thread per file) costs about 100 s per hour of audio, and symphonia cannot decode some
containers (wmv with WMA audio): such files get no fingerprint, a warning, and the standard
path only. czkawka's fingerprint pass uses the same decoder and preset, so cached fingerprints
and `diag`'s are compatible. For the user's 3000 file library most
pairs are within the 40 % duration bound, so a few million calls: minutes to tens of minutes on
all cores, on every scan with the option on. The plan measures this first on two 50 minute
fingerprints. If a full library compare would exceed 15 minutes on 8 cores, the plan adds a
pre-filter: an inverted index over fingerprint items (item >> 4 as key, built once per scan from
every 8th item of each file); a pair is only matched when it shares at least
`PREFILTER_MIN_SHARED = 20` keys. The pre-filter is a builder task only if the measurement
demands it. No ffmpeg is involved at this stage.

### 5.2 Candidate pairs

With `cfg.find_shifted_copies` true, `compare_candidates` also yields pairs where
`shorter.duration_ms >= cfg.subclip_min_fraction * longer.duration_ms` (new field, default 0.40,
range 0.10 to 1.0) and both files have a fingerprint. The standard `duration_tolerance_pct` sweep
stays. For each candidate pair the standard `compare_signatures` runs first; the alignment path
runs only when it returns `None`, so no pair is looked at twice and nothing changes for pairs
the standard rules already decide.

### 5.3 Fine alignment (stage 2)

Input: the `Alignment`, both signatures, both paths, the `SignatureConfig` used for hashing
(needed for `window_secs`, `cropdetect`, `low_detail_threshold`, timeouts).

Two of A's informative windows are chosen: the first and the last start anchored window whose
mapped position `offset + start` lies inside B with a margin of 2 s on both sides; if fewer than
two qualify, end anchored windows are used; if still fewer than two, the pair is rejected
(`no window overlap`).

For each chosen window, B is decoded once from `mapped - 2 s` to `mapped + window_secs + 2 s`
at 10 fps and 160x120 gray (one ffmpeg call, `-ss` before `-i`, the window timeout rules). The
crop of B is detected on these frames with the existing `detect_crop` (the stored signature has
no crop; two dense segments give more frames than the window pass used). For every candidate
start `c` in the range at 0.1 s steps, 16 frames are picked at `c + k * window_secs / 16`
(nearest decoded frame), passed through crop, downscale, black frame repair and hash exactly as
`hash_window`, and compared with A's window hash. The `c` with the smallest distance is the
fine position; a smallest distance above `cfg.tolerance` drops that window and the next
candidate window of A is tried, at most four decodes per pair.

The two fine positions `p1, p2` for A times `t1, t2` give `offset = p1 - t1`; if
`(p2 - t2)` differs from it by more than 0.5 s the pair is rejected (`drift`, which is what a
speed change looks like at this level).

### 5.4 Confirmation (stage 3)

All of A's informative windows (both anchors) whose mapped span lies inside B are extracted from
B at `offset + start` through the same pipeline as 5.3, one ffmpeg call per window, with B's
crop from 5.3. Distances go to `decide_aligned` with `single_window_file = false`: ratio >=
`min_matching_windows`, matched >= min(3, compared).

Kind, from the overlap of the two files' time spans at the refined offset (`covered(x)` =
overlap / duration of x):

- `covered(a) >= 0.9` and `covered(b) >= 0.9`: `Identical` when score >= 0.97, else
  `SameContent`. The user's pair 3 (3 s intro on one side, 1 s cut on the other) lands here, and
  so does pair 1 (72 s of intro and outro on a 41 minute film: both covered above 0.9).
- Otherwise, when the shorter file is contained in the longer one (`covered(shorter) >= 0.9`):
  `SubClip { offset_ms, clip_is }`, clip = shorter file, `offset_ms` = where the clip starts in
  the source, clamped at 0. A copy with long additions, more than a tenth of its length, lands
  here with the original as the clip.
- Otherwise (both files have material the other lacks, for example an intro added on one side
  and an ending cut on the other): `SameContent` when the overlap is at least
  `subclip_min_fraction` of the longer file, else no match. The alignment in the `PairMatch`
  carries the overlap for `diag`; the Match column shows SameContent, which reads as "same
  content, different edits".
- `Similar` is never produced by this path. `subclip_min_match` keeps its meaning (fraction of
  matched windows) and is applied by `decide_aligned` as today.

`PairMatch` gains `pub alignment: Option<Alignment>` (`None` on the standard path). Group member
kinds and scores keep their shape, so czkawka's Match column is unchanged.

Cost: a confirmed pair costs 2 to 4 dense decodes plus up to 10 window extractions, a few
seconds; pairs rejected by audio never reach ffmpeg.

### 5.5 Compare API and grouping

```rust
pub fn find_similar_with_alignment(
    sigs: &[VideoSignature],
    fingerprints: &[Option<&[u32]>],            // parallel to sigs
    cfg: &CompareConfig,
    sig_cfg: &SignatureConfig,
    stop_flag: &Arc<AtomicBool>,
    progress: &(dyn Fn(usize, usize) + Sync),  // (pairs done, pairs total)
) -> Vec<SimilarGroup>

pub fn compare_signatures_aligned(a, b, fp_a: Option<&[u32]>, fp_b: Option<&[u32]>, cfg, sig_cfg)
    -> Option<PairMatch>
```

`find_similar(sigs, cfg)` stays. `cluster_into_groups` is an order independent star cover of
the match graph (amended 2026-11-02): the unassigned file with the most unassigned neighbours
(ties: longer file, then lower index) becomes a representative and takes all its unassigned
neighbours as members with their stored pair results, until no unassigned file has an unassigned
neighbour. A file left over with an assigned neighbour is then tried once against the
representative of its best scoring assigned neighbour's group with `compare_signatures`, because
that pair was not computed; the re-check applies only within the duration tolerance, since the
standard rule compares windows by index. Members are listed by descending score. With the option
off, grouping differs from the previous release only where the old pair order walk split a true
group (the degree greedy cover merges those). With the option on a copy found only through
alignment joins through its stored result instead of failing the standard re-check. `CompareConfig` gains `find_shifted_copies: bool` (false) and
`subclip_min_fraction: f64` (0.40).

### 5.6 Diagnostic subcommand

`similario_cli diag` and `scan` gain `--find-shifted-copies` and `--subclip-min-fraction`; diag
computes fingerprints for the two files when needed. With the option, diag prints after the
existing sections: fingerprint lengths, the matching segments (start in A, start in B, duration,
score), the audio coverage, the chosen offset or the rejection reason, the
fine positions and refined offset, and the per window distances of the confirmation with the
decision.

### 5.7 Tests

Unit tests (`compare/alignment.rs`) on synthetic segment lists (the coverage rule takes a plain
list of (start1, start2, duration, score), so no fingerprints are needed): segments covering
enough of the shorter file are accepted with their offset; coverage below the minimum or
below 20 s rejects; segments above the score limit are ignored; the offset sign convention is
pinned.

Synthetic ffmpeg tests (`tests/synthetic_videos.rs`): a new source with an audio track
(`sine` with changing frequency plus `testsrc2`, 120 s) and fixtures `a_both_trimmed` (3 s cut
at the start, 2 s at the end), `a_wrapped` (4 s intro and 5 s outro of black with silence),
`a_middle` (a 40 s piece from the middle). With the option on, each matches the source with the
expected kind and an offset within 0.3 s; the mandelbrot source matches none of them. With the
option off, the existing tests pass unchanged.

Calibration: the user runs diag on the two shifted pairs and on three unrelated pairs; the
provisional thresholds in 5.1 are adjusted from those numbers and recorded in a section 8.1,
as last time.

## 6. czkawka_core changes

- `SimilarVideosParameters` gains `find_shifted_copies: bool` (default false,
  `DEFAULT_FIND_SHIFTED_COPIES`), `fingerprint_missing_audio: bool` (default false,
  `DEFAULT_FINGERPRINT_MISSING_AUDIO`) and `subclip_min_fraction: f64` (default 0.4,
  `DEFAULT_SUBCLIP_MIN_FRACTION`, `ALLOWED_SUBCLIP_MIN_FRACTION = 0.1..=1.0`), appended to
  `SimilarVideosParameters::new`.
- Visual mode with the option on: after `sort_videos` has the signatures, the audio cache is
  loaded with the existing helpers. With `fingerprint_missing_audio` on, files without an entry
  go through the existing fingerprint pass (same progress step as audio mode, honouring the
  stop flag) and the cache is saved back; with it off they are skipped and reported through the
  warning below. A map from path to fingerprint is built and `find_similar_with_alignment` is
  called with it and a progress closure that updates the comparing step; otherwise
  `find_similar` as today.
- Reference mode kinds use `compare_signatures_aligned` when the option is on.
- Warning key `core_video_no_audio_for_alignment` listing files without a fingerprint, whether
  skipped or failed (they still take part in the standard path), and naming the switch to turn
  on or the audio mode scan that fills the cache.
- No cache version changes. `VideosEntry` and `VideoAudioEntry` keep their shape.
- `write_results` unchanged.

## 7. Krokiet and CLI

- Settings block, visual mode, below "Hide weak matches": checkbox
  `subsettings_videos_find_shifted_copies = Find shifted copies and sub clips (uses audio
  fingerprints)`; when checked, a second checkbox
  `subsettings_videos_fingerprint_missing_audio = Fingerprint files missing from the audio cache
  (reads whole files)` and a slider `subsettings_videos_subclip_min_fraction = Shortest sub clip
  (% of the longer file)` 10 to 100, default 40. Properties
  `similar_videos_find_shifted_copies`, `similar_videos_fingerprint_missing_audio` and
  `similar_videos_subclip_min_fraction` in `settings.slint`, `SettingsCustom` with
  `#[serde(default)]`, load and save, `connect_scan/similar_videos.rs` passes them. Presets
  leave all three at their defaults.
- CLI: `--find-shifted-copies`, `--fingerprint-missing-audio` and
  `--subclip-min-fraction <0.1-1.0>`.
- cedinia and GTK pass the defaults.
- `instructions/Instruction_Krokiet.md` and `Instruction_CLI.md` document the option in one
  sentence each: what it finds, that it needs audio, that the audio cache is reused.

## 8. Validation

1. Unit and synthetic tests green in the fork; czkawka tests green; `just fix` on a machine with
   the libraries.
2. Timing: compare phase with the option on over the user's test folders, recorded in 8.1
   (`match_fingerprints` per pair is already measured in 5.1).
3. Calibration on the user's shifted pairs plus unrelated pairs via diag, thresholds adjusted,
   recorded in 8.1.

### 8.1 Measurements

Wall times of `czkawka_cli video -d <folder>` (release build, `date` based timing, warm = second run).
Option on is `--find-shifted-copies --fingerprint-missing-audio`.

| Folder | Option off, first run (s) | Option off, warm (s) | Option on, first run (s) | Option on, warm (s) |
| --- | --- | --- | --- | --- |
| calib (19 clips) | 5.21 | 0.28 | 20.98 | 3.75 |
| calib_audio (3 clips) | 0.23 | 0.23 | 3.72 | 3.69 |

Grouping with the option on in `calib_audio`: one group, `v_trim_both3_audio.mp4` is Identical to the
reference `base_audio.mp4`.

Synthetic suite (`cargo test -q -p similario_core --test synthetic_videos`): 11 passed, 0 failed,
finished in 124.58 s (wall 127.73 s).

The user's calibration on the real shifted pairs (section 8, item 3) is still open.

Estimated compare cost on the user's library: one `match_fingerprints` call for two one hour
fingerprints measured 2.6 ms (section 5.1). A 3000 file library of 40 to 60 minute files has
about 4.5 million candidate pairs within the 40 % sub clip fraction, which is about 3.2 core
hours, about 24 minutes on 8 cores, on every scan with the option on, before any ffmpeg. Pair
results are not cached between scans. The inverted index pre-filter from 5.1 is the next task if
a real run confirms this estimate.

## 9. Constraints

As in the previous design: repo rules (`[AI] ` commits, plain dashes, fmt nightly then stable,
no clippy warnings, functions 30 to 50 lines, files <= 500 lines, `just fix`), pure Rust
dependencies only, ffmpeg as an external process, only `i18n/en` edited, fork lints clean.

## 10. Decisions made in this document (my calls, user may override)

- Audio fingerprints as the offset source (level 1) instead of a visual track (level 2): the
  fingerprints exist, are cached, tolerate offsets by construction, and cost nothing for a
  library already scanned in audio mode. Chosen by the user on 2026-10-31 over level 2
  because of level 2's one time decode cost (section 12).
- The verdict is always visual: the alignment path is as strict as the standard path.
- Fingerprints are passed to the fork beside the signatures rather than stored in
  `VideoSignature`, so no cache changes shape and the option can be toggled without rehashing.
- B's crop is re-detected from the dense decode of stage 2 instead of being stored.
- Alignment only for pairs the standard rules rejected, only with the option on.
- Default sub clip minimum 40 % (user said 30 to 50).
- Fingerprinting of files missing from the audio cache is a separate switch, off by default
  (user's decision on 2026-10-31; their cache is warm from audio mode scans).
- `cluster_into_groups` prefers the computed pair result and falls back to the re-check, so
  the option-off behaviour is unchanged.
- No custom fingerprint matcher: the single offset of `match_fingerprints` is used, drift is
  caught at stage 2. A pre-filter index is added only if the measured compare cost demands it.
- `Similar` is never produced by the alignment path.
- Partial overlaps on both sides report `SameContent` above the sub clip minimum (section 5.4)
  rather than a new kind, so the Match column and czkawka stay unchanged.

## 11. Left to the builder

- How the kept segments are summed when they overlap.
- Frame picking details for the dense decode and the fps (10 fps is the floor).
- Progress granularity and the Krokiet progress text for the alignment stage.
- Whether diag prints all segments or the top ten by duration.
- Audio and video start time differences inside a container: the +-2 s fine search absorbs
  small ones; ffprobe's `start_time` can correct larger ones if they show up.

## 12. Level 2 (deferred): dense visual alignment track

Recorded so the measurements are not lost. Not built; the user decided on 2026-10-31 that the
one time cost is too high for a 3000 file library (5 minutes to 2 hours per file, most 40 to
60 minutes).

What it would add over level 1: copies playing at a different speed (re-encodes that change the
speed, PAL releases), and shifted copies whose audio differs or is missing.

Design: one extra ffmpeg pass per file decodes the whole video at tiny output size
(`-vf fps=1,scale=4:4:flags=area,format=gray`, `-an -sn`) and stores one 4x4 gray thumbnail per
second (16 bytes per second, 115 KB for a two hour film) in a separate cache store, with the
crop. At compare time the per second mean brightness curves are cross correlated (FFT) over all
offsets and over speed ratios 0.90 to 1.10 (coarse grid 0.02, fine grid 0.0025 around the
best), accepted on normalized cross correlation and thumbnail agreement, then fine aligned and
confirmed exactly as level 1 stages 2 and 3, with the window frame spacing stretched by the
speed ratio. For large libraries a coarse pre-pass on 8 s averaged curves with the speed grid
filters the 4.5 million pairs of a 3000 file library before the fine correlation.

Spike results (throwaway program in `/mnt/c/src/videodedup/temp/track_spike`, brute force
correlation, 10 minute concert segment variants and the real concert encodes):

| Pair | Keyframe only track (2 s hold) | Dense 1 fps track |
|---|---|---|
| 3 s cut at both ends | wrong offset, NCC 0.47 | offset -3 s, NCC 1.00 |
| 4 % faster (`setpts=0.96*PTS`) | NCC 0.99 (same keyframes, not a fair test) | speed found, NCC 0.86 |
| 5 % slower | NCC 1.00 (same keyframes) | not run |
| 180 s piece from the middle | offset found, NCC 0.95 | offset -200 s, NCC 0.94 |
| 480p vs 720p concert, 1 hour | not run | offset 0, NCC 1.00 |
| 480p vs copy with 5 min cut | not run | offset -300 s, NCC 0.99 |
| unrelated pairs (4) | NCC 0.42 to 0.59 | NCC 0.37 to 0.53 |

Keyframe only tracks fail because keyframes sit at different places in two encodes (x264 default
up to 10 s apart), so the held thumbnails are different frames; the shifted pair scored below
unrelated pairs. Dense tracks separate cleanly with a threshold near 0.7, but need a full decode.

Measured decode cost on the sandbox (16 threads, files on the Windows mount): 22 s per hour of
480p, 90 s per hour of 1080p, 40 s per hour for keyframes only (mostly disk reading of the 4 GB
file). `-skip_frame bidir` was slower (52 s and 268 s) and produced decoder errors; do not use
it. Hardware decoding (`-hwaccel d3d11va` on Windows) was not measured and is the lever to try
first if level 2 is ever built. Brute force correlation of two one hour tracks took 210 ms; an
FFT implementation should bring that to a few milliseconds per pair, which the 4.5 million
pairs of the user's library need.
