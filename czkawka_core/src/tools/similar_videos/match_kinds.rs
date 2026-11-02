use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rayon::prelude::*;
use similario_core::compare::{CompareConfig, PairMatch};
use similario_core::visual::VideoSignature;
use similario_core::{SignatureConfig, compare_signatures, compare_signatures_aligned};

use crate::tools::similar_videos::{VideoMatchKind, VideosEntry};

/// True when the signature has visual windows and every one of them is low detail
/// (black, faded or static footage), so it carries no evidence and can never match.
pub(crate) fn has_no_informative_window(sig: &VideoSignature) -> bool {
    !sig.visual_hashes.is_empty() && sig.visual_hashes.iter().all(|h| h.low_detail)
}

fn is_strong(e: &VideosEntry) -> bool {
    e.match_kind != Some(VideoMatchKind::Similar)
}

/// Removes members that only match as `Similar`, then groups left with fewer than two files.
pub(crate) fn drop_weak_members(groups: Vec<Vec<VideosEntry>>) -> Vec<Vec<VideosEntry>> {
    groups
        .into_iter()
        .map(|group| group.into_iter().filter(is_strong).collect::<Vec<_>>())
        .filter(|group| group.len() > 1)
        .collect()
}

/// Reference mode variant of `drop_weak_members`: the header stays, pairs without members are removed.
pub(crate) fn drop_weak_reference_members(groups: Vec<(VideosEntry, Vec<VideosEntry>)>) -> Vec<(VideosEntry, Vec<VideosEntry>)> {
    groups
        .into_iter()
        .map(|(header, members)| (header, members.into_iter().filter(is_strong).collect::<Vec<_>>()))
        .filter(|(_, members)| !members.is_empty())
        .collect()
}

/// The reference file is generally not similario's representative, so kinds are recomputed against it.
/// Members without a direct match (joined through the group) or without a signature are `Similar`.
/// With `cfg.find_shifted_copies` the aligned compare is used, with fingerprints looked up by path string.
pub(crate) fn assign_reference_kinds(
    groups: &mut [(VideosEntry, Vec<VideosEntry>)],
    cfg: &CompareConfig,
    sig_cfg: &SignatureConfig,
    fingerprints: &HashMap<String, Vec<u32>>,
    stop_flag: &Arc<AtomicBool>,
) {
    groups.par_iter_mut().for_each(|(header, members)| {
        header.match_kind = None;
        for member in members.iter_mut() {
            let direct = match (&member.signature, &header.signature) {
                (Some(member_sig), Some(header_sig)) => direct_match(member_sig, header_sig, cfg, sig_cfg, fingerprints, stop_flag),
                _ => None,
            };
            member.match_kind = Some(direct.map_or(VideoMatchKind::Similar, |m| VideoMatchKind::from(&m.kind)));
        }
    });
}

fn direct_match(
    member: &VideoSignature,
    header: &VideoSignature,
    cfg: &CompareConfig,
    sig_cfg: &SignatureConfig,
    fingerprints: &HashMap<String, Vec<u32>>,
    stop_flag: &Arc<AtomicBool>,
) -> Option<PairMatch> {
    if !cfg.find_shifted_copies {
        return compare_signatures(member, header, cfg);
    }
    let fingerprint_of = |sig: &VideoSignature| fingerprints.get(sig.path.to_string_lossy().as_ref()).map(Vec::as_slice);
    compare_signatures_aligned(member, header, fingerprint_of(member), fingerprint_of(header), cfg, sig_cfg, stop_flag)
}
