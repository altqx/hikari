use serde_json::Value;

use crate::mux::{
    MuxError, MuxProblem, MuxSource, SourceAttachment, SourceTrack, TrackFlags, TrackType,
};

/// Parses `mkvmerge -J` JSON output (MKVToolNix 54.0 through 104.0+) into [`MuxSource`].
pub fn parse_mkvmerge_identify_json(bytes: &[u8]) -> Result<MuxSource, MuxError> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Invalid mkvmerge -J JSON: {e}"),
        )
    })?;
    let Some(obj) = root.as_object() else {
        return Err(MuxError::new(
            MuxProblem::InvalidInput,
            "mkvmerge -J root must be a JSON object.",
        ));
    };

    let file_name = obj
        .get("file_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let container = obj.get("container");
    let container_type = container
        .and_then(|c| c.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let supported = container
        .and_then(|c| c.get("supported"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let container_props = container.and_then(|c| c.get("properties"));
    let title = container_props
        .and_then(|p| p.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let duration_ns = container_props
        .and_then(|p| p.get("duration"))
        .and_then(Value::as_u64);

    let mut tracks = Vec::new();
    for t in obj
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let track_type = match t.get("type").and_then(Value::as_str).unwrap_or("") {
            "video" => TrackType::Video,
            "audio" => TrackType::Audio,
            "subtitles" => TrackType::Subtitles,
            "buttons" => TrackType::Buttons,
            _ => continue,
        };
        let id = t.get("id").and_then(Value::as_u64).unwrap_or(0);
        let codec = t
            .get("codec")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let props = t.get("properties");
        let name = props
            .and_then(|p| p.get("track_name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let language_bcp47 = props
            .and_then(|p| p.get("language_ietf"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let language_legacy = props
            .and_then(|p| p.get("language"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let flags = TrackFlags {
            default: bool_prop(props, "default_track"),
            enabled: bool_prop(props, "enabled_track"),
            forced: bool_prop(props, "forced_track"),
            hearing_impaired: bool_prop(props, "flag_hearing_impaired"),
            visual_impaired: bool_prop(props, "flag_visual_impaired"),
            text_descriptions: bool_prop(props, "flag_text_descriptions"),
            original: bool_prop(props, "flag_original"),
            commentary: bool_prop(props, "flag_commentary"),
        };

        let (pixel_width, pixel_height) = props
            .and_then(|p| p.get("pixel_dimensions"))
            .and_then(Value::as_str)
            .and_then(parse_dimensions)
            .unwrap_or((None, None));

        let codec_private = props
            .and_then(|p| p.get("codec_private_data"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let from_earlier_hikarisub_mux =
            props.and_then(|p| p.get("tag_hikarisub_source")).is_some()
                || hex_contains(codec_private, b"HikariSub Source:");

        tracks.push(SourceTrack {
            id,
            track_type,
            codec,
            name,
            language_bcp47,
            language_legacy,
            flags,
            pixel_width,
            pixel_height,
            from_earlier_hikarisub_mux,
        });
    }

    let mut attachments = Vec::new();
    for a in obj
        .get("attachments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let props = a.get("properties");
        attachments.push(SourceAttachment {
            id: a.get("id").and_then(Value::as_u64).unwrap_or(0),
            file_name: a
                .get("file_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            content_type: a
                .get("content_type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            description: a
                .get("description")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            size: a.get("size").and_then(Value::as_u64).unwrap_or(0),
            uid: props.and_then(|p| p.get("uid")).and_then(Value::as_u64),
        });
    }

    let chapter_count = obj
        .get("chapters")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("num_entries").and_then(Value::as_u64))
                .sum::<u64>() as usize
        })
        .unwrap_or(0);

    let global_tags = obj.get("global_tags").and_then(Value::as_array);
    let global_tags_count = global_tags.map(Vec::len).unwrap_or(0);
    let hikarisub_mux_input_hash = global_tags.and_then(|tags| {
        tags.iter().find_map(|t| {
            t.get("HIKARISUB_MUX_INPUT")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    });

    Ok(MuxSource {
        file_name,
        supported,
        container_type,
        title,
        duration_ns,
        tracks,
        attachments,
        chapter_count,
        global_tags_count,
        hikarisub_mux_input_hash,
    })
}

fn bool_prop(props: Option<&Value>, key: &str) -> Option<bool> {
    props.and_then(|p| p.get(key)).and_then(Value::as_bool)
}

/// `mkvmerge -J` prints a track's private data as hex.
fn hex_contains(hex: &str, wanted: &[u8]) -> bool {
    let bytes: Vec<u8> = hex
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map_while(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    bytes.windows(wanted.len()).any(|part| part == wanted)
}

fn parse_dimensions(dim: &str) -> Option<(Option<u32>, Option<u32>)> {
    let (w, h) = dim.split_once('x')?;
    Some((w.parse::<u32>().ok(), h.parse::<u32>().ok()))
}
