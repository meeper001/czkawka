use crate::common::consts::VIDEO_RESOLUTION_LIMIT;
use crate::common::video_utils::VideoMetadata;
use crate::flc;
use crate::tools::similar_videos::VideosEntry;

/// Copies properties from the signature metadata; runs ffprobe only when that metadata lacks dimensions.
pub(crate) fn fill_video_properties(mut file_entry: VideosEntry) -> VideosEntry {
    let Some(metadata) = file_entry.signature.as_ref().and_then(|s| s.metadata.clone()) else {
        return read_video_properties_with_ffprobe(file_entry);
    };
    let (Some(width), Some(height)) = (metadata.width, metadata.height) else {
        return read_video_properties_with_ffprobe(file_entry);
    };
    let limit_error = if width > VIDEO_RESOLUTION_LIMIT {
        Some(flc!("core_video_width_exceeds_limit", width = width, limit = VIDEO_RESOLUTION_LIMIT))
    } else if height > VIDEO_RESOLUTION_LIMIT {
        Some(flc!("core_video_height_exceeds_limit", height = height, limit = VIDEO_RESOLUTION_LIMIT))
    } else {
        None
    };
    if let Some(e) = limit_error {
        let path = file_entry.path.to_string_lossy();
        file_entry.error = format!("Failed to read properties for file \"{path}\": reason {e}");
        return file_entry;
    }
    file_entry.fps = metadata.fps;
    file_entry.codec = metadata.codec;
    file_entry.bitrate = metadata.bitrate_bps;
    file_entry.width = Some(width);
    file_entry.height = Some(height);
    file_entry.duration = Some(metadata.duration_secs);
    file_entry
}

fn read_video_properties_with_ffprobe(mut file_entry: VideosEntry) -> VideosEntry {
    match VideoMetadata::from_path(&file_entry.path) {
        Ok(metadata) => {
            file_entry.fps = metadata.fps;
            file_entry.codec = metadata.codec;
            file_entry.bitrate = metadata.bitrate;
            file_entry.width = metadata.width;
            file_entry.height = metadata.height;
            file_entry.duration = metadata.duration;
        }
        Err(e) => {
            let path = file_entry.path.to_string_lossy();
            file_entry.error = format!("Failed to read properties for file \"{path}\": reason {e}");
        }
    }
    file_entry
}
