pub mod blend;

#[cfg(feature = "vcpkg")]
pub mod renderer;
#[cfg(feature = "vcpkg")]
pub mod sys;

#[cfg(feature = "vcpkg")]
pub fn try_new_renderer() -> Option<Box<dyn hikari_video::subtitle_render::SubtitleRendererPort>> {
    Some(Box::new(renderer::LibassRenderer::new()))
}

#[cfg(not(feature = "vcpkg"))]
pub fn try_new_renderer() -> Option<Box<dyn hikari_video::subtitle_render::SubtitleRendererPort>> {
    None
}
