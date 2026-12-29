use hikari_ass::legacy::atoi_saturating;
use hikari_document::script_resolution::layout_resolution_of;
pub use hikari_document::script_resolution::{
    Resolution, lacks_script_resolution, layout_resolution,
};
use hikari_lua_protocol::MacroInfoLine;

pub fn written_staged_script_resolution(info: &[MacroInfoLine]) -> Resolution {
    let mut res = Resolution::default();
    for entry in info {
        if entry.key == "PlayResX" {
            res.width = atoi_saturating(entry.value.as_bytes());
        } else if entry.key == "PlayResY" {
            res.height = atoi_saturating(entry.value.as_bytes());
        }
    }
    res
}

pub fn layout_staged_resolution(
    info: &[MacroInfoLine],
    has_dialogue: bool,
    video: Option<Resolution>,
) -> Resolution {
    layout_resolution_of(written_staged_script_resolution(info), has_dialogue, video)
}

pub fn set_staged_script_info(info: &mut Vec<MacroInfoLine>, key: &str, value: String) {
    for entry in info.iter_mut().rev() {
        if entry.key == key {
            entry.value = value;
            return;
        }
    }
    info.push(MacroInfoLine {
        key: key.to_owned(),
        value,
    });
}

pub fn set_staged_script_resolution(info: &mut Vec<MacroInfoLine>, resolution: Resolution) {
    set_staged_script_info(info, "PlayResX", resolution.width.to_string());
    set_staged_script_info(info, "PlayResY", resolution.height.to_string());
}
