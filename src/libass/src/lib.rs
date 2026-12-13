pub mod blend;

#[cfg(feature = "vcpkg")]
pub mod renderer;
#[cfg(feature = "vcpkg")]
pub mod sys;

#[cfg(feature = "vcpkg")]
pub use renderer::LibassRendererFactory;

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
