# Similar videos: accuracy and speed redesign

Date: 2026-10-30
Status: approved 2026-10-30 (builder check done, three points settled in sections 6.1, 6.4, 8)
Repos: `czkawka` (this repo) and the sibling `similario` fork, both forks of qarmin's projects
under `github.com/meeper001`. Local layout: both checked out side by side, so `../similario`
from the czkawka root.

## 1. Intent

The Similar Videos tool in czkawka groups unrelated videos together and at the same time misses
real duplicates. The user has two files that are true copies of the same content and could only
make them land in one group with extreme settings (tolerance 13 of 20, skip 45 s, hash 15 s,
10 windows, duration tolerance 30 %, 30 % matching windows). With the settings that found those
copies, and even with much stricter ones (tolerance 7-8, 8 windows, 70 % matching), unrelated
videos were grouped. Scanning is also slow.

Both failure modes trace back to the comparison algorithm in `similario_core` and to how
czkawka drives it. This document describes the changes to both crates and to the Krokiet UI.

Priority order agreed with the user: accuracy first, speed second. A one time recompute of all
cached video signatures is acceptable.

## 2. Goals, non-goals, anti-goals

Goals

- Two copies of the same content match reliably when they differ by codec, resolution, bitrate,
  container, letterboxing, a few percent of reported duration, or a trimmed or extended start
  or end.
- Unrelated videos do not match merely because both contain black, faded, static, or otherwise
  low detail footage.
- Every group member carries a match kind that the UI shows, and weak matches can be hidden.
- The scan does not get slower than today for the same window count, and does fewer external
  process launches per file.
- Results can be validated on the user's labelled footage with a tool that prints per window
  distances, before and after the change.

Non-goals (this round)

- Finding a clip that starts at an arbitrary position inside a longer source. Sub clip
  detection stays best effort (see 5.6) and is explicitly not promised.
- Changing the per window hash itself (16 frames, 16 x 16 gray, 3D DCT, 1000 sign bits).
- Audio fingerprint mode. It is untouched except where a shared struct changes shape.
- The GTK frontend (`czkawka_gui`, maintenance mode) and cedinia (audio only) get the minimum
  edits needed to compile.

Anti-goals (would make the work a failure even if it technically works)

- Fixing false negatives by loosening thresholds so that false positives return.
- Making the default scan markedly slower than today.
- Silently changing the meaning of a user visible slider without the UI and defaults following.

## 3. Current behaviour and root causes

Source: `similario_core` 0.2.1 (`similario_core/src/visual/mod.rs`, `compare/mod.rs`,
`visual/extract.rs`) and czkawka (`czkawka_core/src/tools/similar_videos/core.rs`).

Signature. For each file: ffprobe for metadata, then N windows evenly spread over
`[min(skip, 15 % of duration), duration - 0.5 s]`. One ffmpeg process per window plus one
crop detect pre scan process, all `-threads 1`, each decoding the full window at native
resolution and scaling to 16 x 16 gray. Black frames inside a window are replaced by the nearest
non black frame of that window, or by zero frames if the whole window is black.

Compare. Duration buckets, then for each pair: pre filter on the middle window; "SameContent"
if at least `min_matching_windows` of index aligned windows are within tolerance; else a
sliding sub clip search (only when window counts differ); else, if the middle window alone is
within tolerance, a "Similar" match. Groups are formed by a representative check.

Root causes found

1. Windows are placed relative to each file's own duration. Two encodes of the same film whose
   containers report durations 1 % apart have their mid film windows shifted by 0.5 % of the
   runtime, which is 36 s on a two hour film. Hashes of different moments do not match. This
   is the most likely reason the user's true duplicates needed extreme settings. Any trimmed
   intro or outro has the same effect.
2. A window of constant frames (black, white, a fade, a padded window) produces a DCT with no
   positive coefficient, so its hash is all zero bits. Every such window in every file is
   identical. Two unrelated videos that both contain one black window get a distance 0 window
   pair. Near constant dark footage behaves similarly with strongly correlated bits. Nothing
   excludes such windows from the evidence.
3. The final fallback turns a single middle window match into a "Similar" group.
4. czkawka ignores `SimilarGroup.kind`, so the UI cannot tell an Identical group from a lone
   window Similar group.
5. `cluster_into_groups` validates a new member only against the group's representative, and
   the group kind is the kind of the first pair found.
6. `build_duration_buckets` is greedy. The bucket centre is the first (shortest) item of a run,
   so two files a few percent apart can end up in different buckets and are never compared.
7. Sub clip sliding only runs when window counts differ. czkawka gives every file the same
   count, so the sliding path never runs.
8. ffprobe runs twice per file (inside similario, stored in `sig.metadata`, and again in
   czkawka's `read_video_properties`). One ffmpeg process per window plus a separate crop
   pre scan process.
9. Krokiet's slider default was 15 of 20, which maps to a Hamming tolerance of 0.375. The
   library default is 0.30. Thresholds will be recalibrated after the algorithm changes, so the
   current numbers are not treated as meaningful.

## 4. Design overview

Work splits into three layers, delivered in this order so each can be validated before the next.

1. `similario_core` (fork, new minor version 0.3.0): time anchored windows, low detail window
   exclusion, overlap aware comparison without the lone window fallback, exact duration
   neighbour search instead of greedy buckets, per member match kinds, crop detection folded
   into window extraction, and a `diag` CLI subcommand that prints per window distances for a
   pair of files.
2. `czkawka_core`: depend on the fork, map the new signature and result shapes, drop the second
   ffprobe run, expose per entry match kind, add an "exclude weak matches" parameter, bump the
   video cache version.
3. Krokiet: a Match column in the Similar Videos table, a checkbox to hide weak matches, and
   preset values revisited after calibration.

## 5. similario_core changes

### 5.1 Time anchored window grid

Replace duration relative placement with positions on an absolute lattice measured from the
start of the file, plus a second set measured from the end.

Definitions (all in seconds, config in `SignatureConfig`):

- `window_secs` (existing): length of one window.
- `max_windows_per_anchor` (replaces `window_count`): upper bound on windows per anchor set.
- Base stride `B = window_secs`. Stride for a file is `S = B * 2^m` with the smallest `m >= 0`
  such that the start anchored set has at most `max_windows_per_anchor` windows. Because every
  stride is a power of two multiple of `B`, a coarse grid is always a subset of any finer grid.
- Start anchored windows: start times `k * S` for integer `k >= k0`, where `k0` is the smallest
  `k` with `k * S >= min(skip_secs, 0.15 * duration)`, and `k * S + window_secs <= duration - 0.5`.
- End anchored windows: start times `duration - 0.5 - window_secs - k * S` for `k >= 0`, as
  long as the start time is `>= min(skip_secs, 0.15 * duration)`, at most
  `max_windows_per_anchor` of them.
- Very short files: if `duration - 0.5 < window_secs`, one start anchored window covering
  `[0, duration)` and no end anchored window. The window length used for the fps computation is
  the real covered length so the window still yields 16 frames.
  If neither anchor yields a window (durations just above `window_secs + 0.5`), one start
  anchored window over the whole file is used.

Each `TemporalHash` gains `anchor: Anchor { Start, End }` and `index: u32` (the `k` above) in
addition to `start_ms`, `end_ms`, `bits`. `VideoSignature` gains `stride_ms: u64` and
`window_ms: u64` so comparison can relate grids of different stride.

Why both anchors: start anchoring makes duration metadata drift and trimmed endings harmless.
End anchoring makes a different intro length harmless. A file trimmed at both ends is not
handled; see non goals.

Cost: up to `2 * max_windows_per_anchor` windows per file. Default `max_windows_per_anchor = 5`
and `window_secs = 6.0` (library default; czkawka maps its own settings, see 6.3), so a long
film decodes 60 s of footage versus 50 s today with czkawka's current 5 windows of 10 s.

### 5.2 Low detail windows

After extraction, each window is scored for detail before hashing. The score is the standard
deviation of pixel values over all 16 x 16 x 16 samples of the window after crop. A window with
score below `low_detail_threshold` (config, default 8.0 on the 0 to 255 scale, calibrate on
real footage) gets `low_detail = true` on its `TemporalHash`. The hash is still computed and
stored so the diag tool can show it, but comparison ignores low detail windows entirely: they
count neither as matching nor as overlapping.
A file whose every window is low detail (very dark footage) has no evidence and matches nothing;
czkawka reports a warning per such file. A relative fallback (keep the k most detailed windows)
is a calibration follow up.

Zero padding of missing frames and black frame replacement stay as they are. They now only
affect windows that are marked low detail anyway, or windows that still have real content.

### 5.3 Pair comparison

Input: two signatures A and B, `CompareConfig`. Output: `Option<PairMatch { kind, score,
matched, compared }>`.

Alignment candidates, evaluated in this order; the first that yields a match wins:

1. Start anchored, index aligned. If strides differ, the finer grid is subsampled: window with
   index `k` on the coarse grid (`S_c`) pairs with index `k * S_c / S_f` on the fine grid.
2. End anchored, index aligned, same subsampling rule.
3. Sub clip search (5.6), only if neither of the above matched.

For one alignment, let the compared pairs be all index pairs present in both files where
neither window is low detail. `compared` is their count, `matched` the count with normalized
Hamming distance `<= tolerance`, `score` the mean of `1 - distance` over compared pairs.

Decision for an index aligned alignment:

- Reject if `compared < 2`. A single window is never enough evidence.
  Exception: when the shorter file has exactly one window in total (very short clip),
  `compared = 1` is accepted but the window must be within `tolerance / 2`.
- `ratio = matched / compared`.
- `ratio >= min_matching_windows` and `matched >= min(3, compared)`: kind is `Identical` if
  `score >= 0.97`, else `SameContent`. The three window floor (added in calibration) keeps one
  shared credits window plus one chance match out of three compared windows from passing as a
  full match; with fewer than three compared windows all of them must match.
- `ratio >= min_matching_windows / 2` and `matched >= 2`: kind `Similar`.
- Otherwise no match for this alignment.

The middle window pre filter and the lone middle window fallback are removed. The library's
`CompareConfig` keeps `tolerance`, `duration_tolerance_pct`, `min_matching_windows`,
`subclip_min_match`, and the audio fields. `min_matching_windows` default stays 0.6.

### 5.4 Candidate pairs by duration

Replace `build_duration_buckets` with an exact neighbour sweep. Sort signatures by duration.
For each index `i` in parallel, compare with every `j > i` while
`duration_j <= duration_i * (1 + duration_tolerance_pct / 100)`. Every pair within tolerance is
compared exactly once and no pair within tolerance is skipped. Complexity is the same order as
the bucket approach for realistic data.

### 5.5 Grouping and per member kinds

`find_similar` returns

```rust
pub struct SimilarGroup {
    pub representative: PathBuf,
    pub members: Vec<SimilarMember>,   // excludes the representative, at least one entry
}
pub struct SimilarMember {
    pub path: PathBuf,
    pub kind: SimilarityKind,          // kind of this member's match to the representative
    pub score: f32,
}
```

Grouping rule (order independent star cover, amended 2026-11-02): build the match graph of the
computed pairs. Repeat until no unassigned file has an unassigned neighbour: the unassigned file
with the most unassigned neighbours becomes a representative (ties go to the longer file, then the
lower index) and all its unassigned neighbours become its members, each with the stored kind and
score of its pair with the representative. Afterwards every unassigned file with an assigned
neighbour is tried once against the representative of its best scoring assigned neighbour's group
(with `compare_signatures`, since that pair was never computed) and joins on a match. Members are
listed by descending score. Members do not have to match each other: a copy with an added intro
and a copy with a trimmed end never align with each other but both match the original. Daisy
chains are still rejected because a member never pulls in its own neighbours; only files that
match the representative directly join. Walking pairs by score, as first specified, split true
groups when two disjoint pairs of one content scored highest. Option off grouping therefore differs from
the previous release only where the old pair order walk split a true group (the degree greedy
cover merges those). The old `files` and group level `kind` fields are removed; the fork does not
promise API compatibility with the crates.io release and czkawka is its only consumer.

`SimilarityKind` keeps its four variants. `SubClip { offset_ms, clip_is }` is unchanged in
shape.

### 5.6 Sub clip detection (best effort)

Sub clip search is kept with its existing shape but is adapted to anchors: slide the shorter
file's start anchored windows over the longer file's start anchored windows by whole index
offsets, after subsampling to the coarser stride. Low detail windows are excluded, `compared >= 2`
is required, and `subclip_min_match` applies to `matched / compared`. Because both files are
sparsely sampled, this only aligns when the clip starts at a multiple of the coarse stride in
the source. That limitation is documented in the crate docs and in the Krokiet tooltip for the
sub clip slider. Dense sampling for real sub clip search is left for a later round.
Sub clip search needs at least two matching windows and is skipped when the two durations
differ by less than one stride.

### 5.7 Extraction and crop detection

One ffmpeg process per window remains (seek with `-ss` before `-i`, `-threads 1`), but the
separate crop pre scan process is removed. Every window is extracted at 160 x 120 gray instead
of 16 x 16. Letterbox detection runs on all extracted frames of the file
(`detect_letterbox_multi`, most conservative crop wins), the crop is applied in Rust, and the
frames are then downscaled to 16 x 16 (bilinear, `image` crate) before DCT. Memory per window
is 16 x 19.2 KB, released after hashing.

Effect: one fewer process per file, crop detection sees every window instead of the middle one,
and crop detection no longer depends on `cropdetect` having to run before extraction. The
`cropdetect: bool` config flag stays and disables the crop step only.

### 5.8 Cache

`similario_core`'s own cache (`cache/mod.rs`) bumps `CACHE_VERSION` to 2 and includes
`max_windows_per_anchor` and `low_detail_threshold` in the cache key in place of `window_count`.
czkawka does not use this cache (it has its own) but the CLI and GUI of the fork do.

### 5.9 Diagnostic subcommand

`similario_cli diag <file_a> <file_b> [signature and compare flags as for scan]` computes both
signatures (using the cache unless `--no-cache`) and prints:

- per file: duration, stride, window list with anchor, index, start time, low detail flag, and
  detail score;
- per alignment (start, end, sub clip best offset): a table of index, distance, within
  tolerance yes or no, and the resulting `compared`, `matched`, `ratio`, `score`, decision;
- the final kind, or "no match" with the reason (which rule failed).

This is the tool used to validate the change on the user's labelled footage, both before
(running the old crates.io version for the before picture is not required; the current fork
master is the baseline) and after. It is permanent, not throwaway, because it is small and the
fork's maintainer benefits from it.

### 5.10 Tests in similario_core

- Unit tests for grid placement: lattice positions, stride selection, subsampling between
  strides, very short files, both anchors.
- Unit tests for the pair rule with synthetic hashes: no match on one window, low detail windows
  excluded, Identical versus SameContent versus Similar thresholds, end anchored match when
  start anchored fails.
- Unit tests for the neighbour sweep: every pair within tolerance compared once.
- Unit tests for grouping: star rule rejects daisy chains, members need not match each other,
  per member kinds.
- Integration tests behind an `ffmpeg` availability check (skip with a message when ffmpeg is
  absent): generate short synthetic videos with ffmpeg's `testsrc2` and `mandelbrot` sources,
  then derive variants (re encode at lower resolution, add a 4 s black intro, trim 5 s from the
  end, add letterbox bars, a fully black clip) and assert the expected kinds: all variants of one
  source group together, the black clip matches nothing, two different sources never group.
  Generated under a temp dir, no downloads.

## 6. czkawka_core changes

### 6.1 Dependency

`czkawka_core/Cargo.toml`: replace `similario_core = "0.2.0"` with a dependency on the fork.
While the fork's new code is not yet pushed to GitHub, the feature branch uses a path dependency
`similario_core = { path = "../../similario/similario_core" }` so every commit builds in the
side by side checkout. Once the user has pushed the fork, the final commit of the series switches
to `similario_core = { git = "https://github.com/meeper001/similario", rev = "<sha>" }` and the
workspace `Cargo.toml` gains a commented
`[patch."https://github.com/meeper001/similario"] similario_core = { path = "../similario/similario_core" }`
entry next to the existing commented slint patch block. Pushing the fork is the user's action,
not the builder's. Note in `czkawka_core/AGENTS.md` that the dependency is the fork and why.

### 6.2 Signature pipeline

- `check_video_file_entry` stays the single place that calls
  `VideoSignature::from_path`.
- `read_video_properties` no longer runs ffprobe. It copies `fps`, `codec`, `bitrate_bps`,
  `width`, `height`, `duration_secs` from `signature.metadata`. If width or height exceed
  `VIDEO_RESOLUTION_LIMIT`, the entry gets the same error message as today. If `metadata` is
  `None`, fall back to the current ffprobe path so behaviour does not regress for odd files.
- `VideosEntry` gains `pub match_kind: Option<VideoMatchKind>` with `#[serde(default)]`.
  `None` marks the group representative. `VideoMatchKind` is a czkawka enum
  `{ Identical, SameContent, SubClip, Similar }` mirroring the library kind without the payload,
  so the cache and JSON formats do not depend on the library's serde layout.
- `CACHE_VIDEO_VERSION` is bumped (120 to 130). The cache file name also encodes the
  parameters that shape the signature; `window_count` in the name is replaced by the new
  `max_windows_per_anchor` value so old files are never read.

### 6.3 Parameters and mapping

`SimilarVideosParameters`:

- `window_count` keeps its name in czkawka and its range 1..=20 but now feeds
  `max_windows_per_anchor`. Default stays 5. The Krokiet label changes to "Windows per anchor"
  with a tooltip explaining the two anchors.
- `duration` (window seconds) keeps range 2..=60; default changes from 10 to 6 to match the
  library and to pay for the second anchor set. Final value decided in calibration (section 8).
- New `exclude_weak_matches: bool` (default false). When true, members whose kind is `Similar`
  are dropped from groups after `find_similar`, and groups left with fewer than two files are
  dropped.
- `tolerance` 0..=20 keeps the mapping `tolerance / 40.0`. Default slider values are revisited
  in calibration; the constants live in `krokiet/src/settings/model.rs`
  (`DEFAULT_VIDEO_SIMILARITY`) and the three presets in `krokiet/src/connect_translation.rs`.
- Constructor `SimilarVideosParameters::new` gains the new bool. All four call sites are
  updated: Krokiet, CLI (new `--exclude-weak-matches` flag), GTK GUI (pass `false`), cedinia
  (pass `false`, audio mode).

### 6.4 Grouping output

`match_groups_of_videos` builds each `Vec<VideosEntry>` as representative first (with
`match_kind = None`) followed by members with their kinds, then applies the same size and same
resolution exclusions as today. The existing sort by modification date inside a group is
removed so the representative stays first; Krokiet already re sorts rows by size in its own
model, and that sort must keep the representative row first (see 7.1). `Info` is unchanged.

`PrintResults::write_results` prints the kind as an extra field per entry (text and JSON through
the existing serde of `VideosEntry`).

Reference folder mode. `filter_reference_folders` makes an arbitrary reference folder file the
header of each group, which is generally not similario's representative. To keep the Match column
truthful, `similario_core` exposes `compare_signatures(a, b, cfg) -> Option<PairMatch>` publicly
(the same function `find_similar` uses). In reference mode `match_groups_of_videos` recomputes
each member's kind against the chosen reference file; the reference file gets `None`. A member
that does not match the reference file directly (it joined through the group) is labelled
`Similar`. In normal mode no recomputation happens.

### 6.5 Tests in czkawka_core

Existing tests in `tools/similar_videos/tests.rs` are updated for the new constructor. Add a
unit test that `exclude_weak_matches` removes Similar members and collapses groups, using a
hand built group list (no ffmpeg needed).

## 7. Krokiet changes

### 7.1 Results table

Add a "Match" string column at index 1, right after "Selection", mirroring the Similarity column
of Similar Images:

- `StrDataSimilarVideos` gains `MatchKind` as the first variant after the implied selection
  column; all index based code (`common.rs` sort mapping, `prepare_data_model_similar_videos`)
  follows.
- Column names in `krokiet/ui/globals/settings.slint` (`similar_videos_column_name`,
  `similar_videos_column_size`, width 90 px) and the translated names in
  `connect_translation.rs` get the new entry. New Fluent keys in `krokiet/i18n/en/krokiet.ftl`:
  `column_header_match`, plus the kind strings `match_kind_reference`, `match_kind_identical`,
  `match_kind_same_content`, `match_kind_subclip`, `match_kind_similar`.
- The representative row shows "Reference"; other rows show their kind.
- Sorting on the column sorts by string, like Codec.
- The per group size sort in `scan_similar_videos` keeps the representative row first and sorts
  the remaining rows by size descending as today.

### 7.2 Settings

- New checkbox "Hide weak matches (Similar only)" in the Similar Videos block of
  `tool_settings.slint`, placed with the other two checkboxes, visible in all visual presets.
- Property `similar_videos_exclude_weak_matches: bool` in `settings.slint`, field in
  `SettingsCustom` with `#[serde(default)]`, wired in load and save in `settings/mod.rs`, passed
  to the parameters in `connect_scan/similar_videos.rs`. The dead code checks in `just fix`
  must see getter and setter usage.
- Label change for window count (6.3) and a tooltip on sub clip min match noting the limitation
  in 5.6.
- Preset values (Near identical, Similar, Movies) are updated in calibration. Until then they
  keep today's numbers except `vid_hash_duration`, which follows the new default.

### 7.3 cedinia and GTK

No UI changes. Constructor call sites updated only.

## 8. Validation and calibration

The user's labelled footage is not available in the sandbox yet. Calibration is therefore not
a gate for building the three layers. All layers ship with the provisional defaults named in this
document (6 s window, 5 windows per anchor, low detail threshold 8.0, slider default 15 at the time, presets
unchanged apart from window length), and calibration is a follow up step done with the user.

Order of work:

1. `similario_cli diag` lands first, on the unchanged algorithm, so it can produce the before
   picture.
2. similario_core changes land with unit and synthetic integration tests green.
3. czkawka_core and Krokiet changes land, verified by `cargo test` and `just fix`.
4. Calibration, when footage is available: the user runs `similario_cli diag` (Windows build of
   the fork, or footage copied into the sandbox) on the two known true duplicates and the known
   false positive pairs, before and after. Success: the true pair matches as SameContent or
   Identical at the library default tolerance with at least 60 % windows matching, and every
   known false pair reports no match with the same settings. `low_detail_threshold`, the default
   slider value, `window_secs` default, and the three presets are adjusted from the recorded
   distances. These are the only numbers expected to move.
5. Timing: wall clock of a full Krokiet scan on the user's folder before and after, with the
   cache cleared. Target: not slower than before at equal window count.

### 8.1 Calibration record (2026-10-31)

Footage: 4 copies of a one hour concert (1080p, 720p, 480p, and 720p with the first 5 minutes
cut) as the true set, and 31 episodes of a fan dubbed series (640x480 wmv, 7 to 10 minutes,
shared credits screen at the end) as the false set, plus 13 synthetic variants of a 10 minute
concert segment. Hashing all 36 real files took 14 s.

Per window normalized Hamming distance (1000 bit hash):

| Pair type | Distance |
|---|---|
| Same content, 1080p vs 480p, aligned windows | 0.002 to 0.08 |
| Letterbox, heavy compression, 10 fps, brightness and contrast change | 0.024 to 0.074 |
| Pillarbox, 100x50 px logo overlay | 0.103, 0.115 |
| 10 % zoom crop | up to 0.197 |
| Time shift of 0.25 s, 0.5 s, 1 s, 2 s | up to 0.15, 0.23, 0.35, 0.50 |
| Mirrored copy | 0.50 (not detected) |
| Unrelated windows (36710 pairs) | 0.1 % below 0.20, 1.4 % below 0.30, median 0.45 |
| Closest unrelated windows | credits screens with the same layout, 0.095 to 0.17 |

Results: at tolerance 0.15 the true set groups as Identical and the false set produces no
group. At 0.20 one false pair survives (credits window plus one chance match out of three
compared windows, strides 96 s vs 192 s), at 0.30 three false groups, at 0.375 (old slider
default 15) nine. The following numbers moved:

- Library default tolerance 0.30 -> 0.15; slider default 15 -> 6; presets NearIdentical 4,
  Similar 10, Movies 6.
- Full match needs at least three matched windows when three or more are compared.
- Grouping changed from clique to star rule (section 5.5).
- `low_detail_threshold` 8.0 and `window_secs` 6 stay: credits screens have detail 10 to 18,
  legitimate dark concert footage 23 and up, so the threshold cannot separate them and the
  tolerance does the work instead.

Known limitation recorded here: the 3D DCT hash is sensitive to sub second time shifts, so a
copy trimmed by a non multiple of the stride at both ends, or with a speed change, matches on
neither anchor. The sub clip search only tries whole stride shifts. A multi offset hash per
window would address this at roughly ten times the hash storage and compare cost.

## 9. Constraints

- Repo rules in `AGENTS.md` and `czkawka_core/AGENTS.md`: English only, AI commits start with
  `[AI] `, plain `-` dashes only, `cargo +nightly fmt` then `cargo fmt`, no clippy warnings,
  functions around 30 to 50 lines, files at or below 500 lines, `just fix` must pass before a
  task is considered done. The similario fork has its own workspace lints (`clippy.toml`,
  `indexing_slicing = "warn"` etc.) that must stay clean.
- Rust toolchain in the sandbox: cargo 1.99.1 stable. ffmpeg and ffprobe in `/usr/bin`.
- czkawka clone in WSL needs `git config core.autocrlf true`.
- Only `i18n/en/*.ftl` files are edited; other languages come from Crowdin.
- `misc/find_unused_settings_properties.py` and friends run in `just fix`; new Slint
  properties must be read and written from Rust.
- Minimal non Rust dependencies: no new native libraries. ffmpeg stays an external process.

## 10. Decisions made in this document (my calls, user may override)

- Two anchor sets (start and end) instead of one, at the cost of up to twice the windows,
  compensated by a 6 s default window.
- Low detail windows are excluded from evidence rather than down weighted.
- A match needs at least two informative windows; the one window exception uses half tolerance.
- Star rule for joining a group (candidate must match the representative). The first draft
  chose a clique rule; calibration showed it drops legitimate variants (intro added vs end
  trimmed) while the star rule still rejects daisy chains.
- Per member match kinds instead of a single kind per group, with "Reference" for the
  representative row.
- Sub clip detection stays best effort rather than being removed or made dense.
- Diagnostic tool is a permanent `similario_cli diag` subcommand.
- Crop detection moves to Rust on 160 x 120 frames of every window.
- The fork breaks the public API of `similario_core` (group shape, config field rename).
- `exclude_weak_matches` is a core parameter with a CLI flag, not a Krokiet only filter, so
  CLI users get the same behaviour.
- Calibration is a follow up, not a gate; provisional defaults ship (section 8).
- Path dependency on the fork during development, git revision once the user pushes (6.1).
- In reference folder mode, kinds are recomputed against the reference file via a public
  `compare_signatures` (6.4).

## 11. Left to the builder

- Exact module layout inside `similario_core` (the current `compare/mod.rs` will exceed 500
  lines and should be split, for example `compare/align.rs`, `compare/group.rs`,
  `compare/candidates.rs`).
- Internal data structures for the alignment step and how subsampling between strides is
  indexed.
- Whether to add a cheap pre filter before the full alignment (not required; the full
  comparison is at most 20 Hamming distances per alignment).
- Order and granularity of commits, as long as each commit builds and passes `just fix`.
- Wording of tooltips and translation strings beyond the keys named above.
- How the synthetic test videos are generated and cached between test runs.
