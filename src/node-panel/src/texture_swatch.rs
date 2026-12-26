use std::sync::Arc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ObjectFit, ParentElement as _,
    RenderImage, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, accesskit,
    div, img, px,
};
use hikari_node_effects::TextureLook;
use hikari_shell::LocaleDirectionExt as _;
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::controller::InspectorModel;
use crate::text::tr;
use crate::widgets::{Pal, RADIUS};

/// A texture node's picture in the Node panel.
#[derive(Default)]
pub(crate) struct TextureSwatch {
    drawn: Option<(Arc<TextureLook>, Arc<RenderImage>)>,
}

impl TextureSwatch {
    pub(crate) fn show(
        &mut self,
        node: &InspectorModel,
        pal: &Pal,
        window: &mut Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let look = node.texture.as_ref()?;
        let image = self.image(look, window)?;
        let row = div()
            .id("node-texture")
            .role(accesskit::Role::Image)
            .aria_label(tr(cx, "node-effects-texture"))
            .w_full()
            .h(px(look.height as f32))
            .flex()
            .flex_row_for(pal.dir)
            .overflow_hidden()
            .rounded(px(RADIUS))
            .opacity(if node.texture_kept { 0.5 } else { 1.0 })
            .child(
                img(image)
                    .flex_shrink_0()
                    .w(px(look.width as f32))
                    .h(px(look.height as f32))
                    .rounded(px(RADIUS))
                    .object_fit(ObjectFit::Fill),
            );
        Some(row.into_any_element())
    }

    fn image(&mut self, look: &Arc<TextureLook>, window: &mut Window) -> Option<Arc<RenderImage>> {
        if let Some((drawn, image)) = &self.drawn
            && Arc::ptr_eq(drawn, look)
        {
            return Some(Arc::clone(image));
        }
        let image = image_of(look)?;
        let drawn = (Arc::clone(look), Arc::clone(&image));
        if let Some((_, old)) = self.drawn.replace(drawn) {
            let _ = window.drop_image(old);
        }
        Some(image)
    }
}

fn image_of(look: &TextureLook) -> Option<Arc<RenderImage>> {
    let bgra = look.rgb.iter().flat_map(|&[r, g, b]| [b, g, r, 255]);
    let image = RgbaImage::from_raw(look.width as u32, look.height as u32, bgra.collect())?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(image)])))
}
