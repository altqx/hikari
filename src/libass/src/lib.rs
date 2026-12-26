pub mod blend;

#[cfg(feature = "vcpkg")]
pub mod renderer;
#[cfg(feature = "vcpkg")]
mod stacking;
#[cfg(feature = "vcpkg")]
pub mod sys;

#[cfg(feature = "vcpkg")]
pub use renderer::{AtlasDirtyBand, LibassRendererFactory, PackedAtlasView};

#[cfg(not(feature = "vcpkg"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct LibassRendererFactory;

#[cfg(not(feature = "vcpkg"))]
impl hikari_seams::SubtitleRendererFactory for LibassRendererFactory {
    fn create(
        &self,
    ) -> Result<Box<dyn hikari_seams::SubtitleRenderer>, hikari_seams::ServiceError> {
        Err(hikari_seams::ServiceError::unsupported(
            "libass requires the hikari-libass/vcpkg feature",
        ))
    }
}

#[cfg(feature = "vcpkg")]
pub fn try_new_renderer() -> Option<Box<dyn hikari_video::subtitle_render::SubtitleRendererPort>> {
    Some(Box::new(renderer::LibassRenderer::new()))
}

#[cfg(not(feature = "vcpkg"))]
pub fn try_new_renderer() -> Option<Box<dyn hikari_video::subtitle_render::SubtitleRendererPort>> {
    None
}

/// Summary returned by [`probe_fork_dependency_load`] when verifying the altqx libass fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForkDependencyProbe {
    pub library_version: i32,
    pub atlas_pages: u32,
    pub atlas_instances: usize,
}

/// Verifies the linked altqx libass fork exposes the version, atlas packing, in-place
/// event-modification tracking, font diagnostics, and atlas reset extensions HikariSub requires.
pub fn probe_fork_dependency_load() -> Result<ForkDependencyProbe, String> {
    #[cfg(not(feature = "vcpkg"))]
    {
        Err("hikari-libass/vcpkg feature is disabled".to_owned())
    }
    #[cfg(feature = "vcpkg")]
    {
        use hikari_video::subtitle_render::{
            SubtitleRenderConfig, SubtitleRenderStatus, SubtitleSurface,
        };

        let version = renderer::library_version();
        if version < 0x0170_5050 {
            return Err(format!(
                "libass 0x{version:08x} is older than altqx fork 0x01705050"
            ));
        }
        let mut libass = renderer::LibassRenderer::new();
        libass
            .configure(&SubtitleRenderConfig {
                frame_width: 64,
                frame_height: 64,
                storage_width: 64,
                storage_height: 64,
                system_fonts: true,
                default_family: Some("sans-serif".to_owned()),
                ..SubtitleRenderConfig::default()
            })
            .map_err(|e| format!("libass configure: {e:?}"))?;
        let script = concat!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 64\nPlayResY: 64\n\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
            "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
            "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,sans-serif,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,",
            "0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n",
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(8,8)\\p1}m 0 0 l 16 0 16 16 0 16{\\p0}\n",
        );
        libass
            .set_script(script.as_bytes())
            .map_err(|e| format!("libass parse: {e:?}"))?;

        let (atlas_pages, atlas_instances, dirty_bands) = libass
            .with_packed_atlas_view(500, 256, 0, 1, |view| {
                (view.pages, view.instances.len(), view.dirty_bands.to_vec())
            })
            .map_err(|e| format!("ass_frame_pack_atlas: {e:?}"))?;
        if atlas_pages != 1 || atlas_instances < 1 {
            return Err(format!(
                "ass_frame_pack_atlas packed pages={atlas_pages} instances={atlas_instances}"
            ));
        }
        if dirty_bands.is_empty()
            || dirty_bands
                .iter()
                .any(|b| b.page >= atlas_pages || b.height == 0)
        {
            return Err(format!(
                "ass_frame_atlas_dirty_bands invalid bands={dirty_bands:?}"
            ));
        }

        if !libass.edit_event_start_in_place(0, 2000) {
            return Err("libass track missing event 0".to_owned());
        }
        libass.notify_events_modified(0);
        let mut pixels = vec![0u8; 64 * 64 * 4];
        let mut surface = SubtitleSurface {
            width: 64,
            height: 64,
            stride_bytes: 64 * 4,
            rgba8_premul: &mut pixels,
        };
        let status = libass
            .render_into(2500, None, &mut surface)
            .map_err(|e| format!("libass render after ass_track_events_modified: {e:?}"))?;
        if !matches!(status, SubtitleRenderStatus::Rendered { .. }) {
            return Err(format!(
                "event moved in place did not render at 2500ms: {status:?}"
            ));
        }

        let mut diagnostics = Vec::new();
        libass.font_diagnostics(&mut diagnostics);
        libass.reset_atlas();
        let mut bands_after_reset = Vec::new();
        libass.atlas_dirty_bands(&mut bands_after_reset);
        if !bands_after_reset.is_empty() {
            return Err(format!(
                "ass_frame_atlas_dirty_bands non-empty after reset: {bands_after_reset:?}"
            ));
        }
        Ok(ForkDependencyProbe {
            library_version: version,
            atlas_pages,
            atlas_instances,
        })
    }
}

#[cfg(test)]
mod factory_tests {
    use super::LibassRendererFactory;
    use hikari_seams::SubtitleRendererFactory;

    #[test]
    fn factory_is_never_noop() {
        let factory = LibassRendererFactory;
        assert!(!factory.is_noop());
        #[cfg(feature = "vcpkg")]
        assert!(factory.create().is_ok());
        #[cfg(not(feature = "vcpkg"))]
        assert!(factory.create().is_err_and(|e| e.is_unsupported()));
    }
}
