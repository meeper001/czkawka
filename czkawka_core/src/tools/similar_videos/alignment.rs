use std::collections::{BTreeMap, HashMap};
use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use crossbeam_channel::Sender;
use indexmap::IndexMap;
use rayon::prelude::*;
use similario_core::compare::{SimilarGroup, find_similar};
use similario_core::find_similar_with_alignment;
use similario_core::visual::VideoSignature;

use crate::common::audio_fingerprint::calc_fingerprint_and_duration;
use crate::common::cache::{load_and_split_cache_generalized_by_path, save_and_connect_cache_generalized_by_path};
use crate::common::model::WorkContinueStatus;
use crate::common::progress_data::{CacheLoadPhase, ProgressData, SimilarVideosMode, SimilarVideosStage, ToolStage};
use crate::common::progress_stop_handler::{ProgressThreadHandler, check_if_stop_received, prepare_thread_handler_common};
use crate::flc;
use crate::helpers::long_operation_watcher::run_with_long_operation_warnings;
use crate::tools::similar_videos::core::get_similar_videos_audio_cache_file;
use crate::tools::similar_videos::{SimilarVideos, VideoAudioEntry, VideosEntry};

type AudioCacheSplit = (BTreeMap<String, VideoAudioEntry>, BTreeMap<String, VideoAudioEntry>, BTreeMap<String, VideoAudioEntry>);

impl SimilarVideos {
    fn similar_videos_mode(&self) -> SimilarVideosMode {
        if self.params.check_audio_content {
            SimilarVideosMode::AudioContent
        } else {
            SimilarVideosMode::VisualHash
        }
    }

    /// Loads the audio cache for `audio_to_check`; with `compute_missing` fingerprints the rest and saves the cache.
    /// Afterwards `audio_to_check` holds only entries that have a fingerprint.
    pub(crate) fn fill_audio_fingerprints(&mut self, compute_missing: bool, stop_flag: &Arc<AtomicBool>, progress_sender: Option<&Sender<ProgressData>>) -> WorkContinueStatus {
        if self.audio_to_check.is_empty() {
            return WorkContinueStatus::Continue;
        }
        let mode = self.similar_videos_mode();
        let (loaded_hash_map, records_already_cached, non_cached_files_to_check) = self.load_audio_cache(mode, progress_sender);
        if check_if_stop_received(stop_flag) {
            return WorkContinueStatus::Stop;
        }

        let mut audio_entries = if compute_missing {
            self.compute_audio_fingerprints(non_cached_files_to_check, mode, stop_flag, progress_sender)
        } else {
            Vec::new()
        };
        audio_entries.extend(records_already_cached.into_values());
        if compute_missing {
            self.save_audio_cache(&audio_entries, loaded_hash_map, mode, progress_sender);
        }
        self.audio_to_check = audio_entries.into_iter().map(|e| (e.path.to_string_lossy().to_string(), e)).collect();

        if check_if_stop_received(stop_flag) {
            return WorkContinueStatus::Stop;
        }
        WorkContinueStatus::Continue
    }

    fn load_audio_cache(&mut self, mode: SimilarVideosMode, progress_sender: Option<&Sender<ProgressData>>) -> AudioCacheSplit {
        let stage = ToolStage::SimilarVideos(mode, SimilarVideosStage::LoadingAudioCache(CacheLoadPhase::Loading));
        let progress_handler = prepare_thread_handler_common(progress_sender, stage, 0, 0);
        let split = load_and_split_cache_generalized_by_path(&get_similar_videos_audio_cache_file(), mem::take(&mut self.audio_to_check), self);
        progress_handler.join_thread();
        split
    }

    fn compute_audio_fingerprints(
        &self,
        non_cached_files_to_check: BTreeMap<String, VideoAudioEntry>,
        mode: SimilarVideosMode,
        stop_flag: &Arc<AtomicBool>,
        progress_sender: Option<&Sender<ProgressData>>,
    ) -> Vec<VideoAudioEntry> {
        let progress_handler = prepare_thread_handler_common(
            progress_sender,
            ToolStage::SimilarVideos(mode, SimilarVideosStage::CalculatingAudioFingerprints),
            non_cached_files_to_check.len(),
            non_cached_files_to_check.values().map(|e| e.size).sum::<u64>(),
        );
        let configuration = &self.audio_config;

        let non_cached_vec: Vec<_> = non_cached_files_to_check.into_iter().collect();
        let audio_entries = non_cached_vec
            .into_par_iter()
            .with_max_len(2)
            .map(|(path, mut audio_entry)| {
                if check_if_stop_received(stop_flag) {
                    return None;
                }

                let size = audio_entry.size;
                let res = run_with_long_operation_warnings("similar_videos_audio_fingerprint", &path, || calc_fingerprint_and_duration(&path, configuration, stop_flag));
                progress_handler.increase_size(size);
                progress_handler.increase_items(1);

                match res {
                    Err(_e) => Some(None),
                    Ok(None) => None,
                    Ok(Some((fingerprint, duration_seconds))) => {
                        audio_entry.fingerprint = fingerprint;
                        audio_entry.audio_duration_seconds = duration_seconds;
                        Some(Some(audio_entry))
                    }
                }
            })
            .while_some()
            .flatten()
            .collect();

        progress_handler.join_thread();
        audio_entries
    }

    fn save_audio_cache(
        &mut self,
        audio_entries: &[VideoAudioEntry],
        loaded_hash_map: BTreeMap<String, VideoAudioEntry>,
        mode: SimilarVideosMode,
        progress_sender: Option<&Sender<ProgressData>>,
    ) {
        let progress_handler = prepare_thread_handler_common(progress_sender, ToolStage::SimilarVideos(mode, SimilarVideosStage::SavingAudioCache), 0, 0);
        save_and_connect_cache_generalized_by_path(&get_similar_videos_audio_cache_file(), audio_entries, loaded_hash_map, self);
        progress_handler.join_thread();
    }

    /// Visual mode: fills `audio_to_check` with the fingerprints of `entries` from the audio cache, computing the
    /// missing ones only with `fingerprint_missing_audio`. Files left without one are warned about and compared as usual.
    pub(crate) fn load_fingerprints_for_alignment(
        &mut self,
        entries: &IndexMap<String, VideosEntry>,
        stop_flag: &Arc<AtomicBool>,
        progress_sender: Option<&Sender<ProgressData>>,
    ) -> WorkContinueStatus {
        self.audio_to_check = entries.iter().map(|(key, entry)| (key.clone(), audio_entry_for(entry))).collect();
        if self.fill_audio_fingerprints(self.params.fingerprint_missing_audio, stop_flag, progress_sender) == WorkContinueStatus::Stop {
            return WorkContinueStatus::Stop;
        }
        self.warn_missing_fingerprints(entries);
        WorkContinueStatus::Continue
    }

    fn warn_missing_fingerprints(&mut self, entries: &IndexMap<String, VideosEntry>) {
        let missing: Vec<&str> = entries.keys().filter(|key| self.fingerprint_by_key(key).is_none()).map(String::as_str).collect();
        if missing.is_empty() {
            return;
        }
        let (count, paths) = (missing.len(), listed_paths(&missing));
        // With fingerprinting on, a missing fingerprint means the file has no usable audio track
        let warning = if self.params.fingerprint_missing_audio {
            flc!("core_video_no_usable_audio_for_alignment", count = count, paths = paths)
        } else {
            flc!("core_video_no_audio_for_alignment", count = count, paths = paths)
        };
        self.common_data.text_messages.warnings.push(warning);
    }

    fn fingerprint_by_key(&self, key: &str) -> Option<&[u32]> {
        self.audio_to_check.get(key).map(|e| e.fingerprint.as_slice()).filter(|fp| !fp.is_empty())
    }

    /// Fingerprints parallel to `signatures`, looked up by path string in `audio_to_check`.
    pub(crate) fn fingerprints_for(&self, signatures: &[VideoSignature]) -> Vec<Option<&[u32]>> {
        signatures.iter().map(|sig| self.fingerprint_by_key(sig.path.to_string_lossy().as_ref())).collect()
    }

    /// Moves the loaded fingerprints out of `audio_to_check`, keyed by path string.
    pub(crate) fn take_alignment_fingerprints(&mut self) -> HashMap<String, Vec<u32>> {
        mem::take(&mut self.audio_to_check).into_iter().map(|(key, entry)| (key, entry.fingerprint)).collect()
    }

    pub(crate) fn find_groups(&self, signatures: &[VideoSignature], stop_flag: &Arc<AtomicBool>, progress_sender: Option<&Sender<ProgressData>>) -> Vec<SimilarGroup> {
        let cmp_config = self.compare_config();
        if !cmp_config.find_shifted_copies {
            return find_similar(signatures, &cmp_config);
        }
        let fingerprints = self.fingerprints_for(signatures);
        let sig_config = self.signature_config();
        let stage = ToolStage::SimilarVideos(SimilarVideosMode::VisualHash, SimilarVideosStage::ComparingShiftedCopies);
        // The pair total is only known from the first callback, so the handler is created there
        let progress_handler: OnceLock<ProgressThreadHandler> = OnceLock::new();
        let progress = |done: usize, total: usize| {
            let handler = progress_handler.get_or_init(|| prepare_thread_handler_common(progress_sender, stage, total, 0));
            handler.items_counter().fetch_max(done, Ordering::Relaxed);
        };
        let groups = find_similar_with_alignment(signatures, &fingerprints, &cmp_config, &sig_config, stop_flag, &progress);
        if let Some(handler) = progress_handler.into_inner() {
            handler.join_thread();
        }
        groups
    }
}

fn audio_entry_for(entry: &VideosEntry) -> VideoAudioEntry {
    VideoAudioEntry {
        path: entry.path.clone(),
        size: entry.size,
        modified_date: entry.modified_date,
        fingerprint: Vec::new(),
        audio_duration_seconds: 0,
    }
}

const MAX_LISTED_PATHS: usize = 5;

/// The first [`MAX_LISTED_PATHS`] paths joined by ", ", followed by ", ..." when more were left out.
pub(crate) fn listed_paths(paths: &[&str]) -> String {
    let listed = paths.iter().take(MAX_LISTED_PATHS).copied().collect::<Vec<_>>().join(", ");
    if paths.len() > MAX_LISTED_PATHS { format!("{listed}, ...") } else { listed }
}
