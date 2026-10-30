use rayon::prelude::*;
use similario_core::compare::CompareConfig;
use similario_core::compare_signatures;
use similario_core::visual::VideoSignature;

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
pub(crate) fn assign_reference_kinds(groups: &mut [(VideosEntry, Vec<VideosEntry>)], cfg: &CompareConfig) {
    groups.par_iter_mut().for_each(|(header, members)| {
        header.match_kind = None;
        for member in members.iter_mut() {
            let direct = match (&member.signature, &header.signature) {
                (Some(member_sig), Some(header_sig)) => compare_signatures(member_sig, header_sig, cfg),
                _ => None,
            };
            member.match_kind = Some(direct.map_or(VideoMatchKind::Similar, |m| VideoMatchKind::from(&m.kind)));
        }
    });
}
