//! The wallpaper surface.

use gpui_kit::{Context, IntoElement, Render, Window, div, img, prelude::*, px, size};

/// Noninteractive background surface for wallpaper rendering.
pub struct BackgroundSurface {
    render_image: Option<std::sync::Arc<gpui_kit::RenderImage>>,
    image_size: Option<(u32, u32)>,
    fit: crate::services::wallpaper::WallpaperFit,
}

impl BackgroundSurface {
    pub fn set_render_image(
        &mut self,
        render_image: Option<std::sync::Arc<gpui_kit::RenderImage>>,
        image_size: Option<(u32, u32)>,
    ) {
        self.render_image = render_image;
        self.image_size = image_size;
    }

    pub fn set_fit(&mut self, fit: crate::services::wallpaper::WallpaperFit) {
        self.fit = fit;
    }

    pub fn new_from_render_image(
        render_image: Option<std::sync::Arc<gpui_kit::RenderImage>>,
        image_size: Option<(u32, u32)>,
        fit: crate::services::wallpaper::WallpaperFit,
    ) -> Self {
        Self {
            render_image,
            image_size,
            fit,
        }
    }
}

impl Render for BackgroundSurface {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let surface = div()
            .w(viewport.width)
            .h(viewport.height)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        let (Some(image), Some((width, height))) = (&self.render_image, self.image_size) else {
            return surface;
        };
        let image_size = size(px(width as f32), px(height as f32));
        let fitted = wallpaper_size(self.fit, viewport, image_size);
        let overscan = wallpaper_overscan(fitted, image_size);
        // The clip has the fitted size. The image's own edges, which GPUI
        // blends with the empty space beside them, fall outside it.
        surface.child(
            div()
                .w(fitted.width)
                .h(fitted.height)
                .flex_none()
                .relative()
                .overflow_hidden()
                .child(
                    img(gpui_kit::ImageSource::Render(image.clone()))
                        .absolute()
                        .left(-overscan.width / 2.)
                        .top(-overscan.height / 2.)
                        .w(fitted.width + overscan.width)
                        .h(fitted.height + overscan.height)
                        .object_fit(gpui_kit::ObjectFit::Fill),
                ),
        )
    }
}

/// How much larger than its clip a wallpaper is drawn on each axis.
pub(in crate::ui) fn wallpaper_overscan(
    fitted: gpui_kit::Size<gpui_kit::Pixels>,
    image: gpui_kit::Size<gpui_kit::Pixels>,
) -> gpui_kit::Size<gpui_kit::Pixels> {
    let [width, height] = crate::services::wallpaper::wallpaper_overscan(
        [fitted.width.into(), fitted.height.into()],
        [image.width.into(), image.height.into()],
    );
    size(px(width), px(height))
}

pub(in crate::ui) fn wallpaper_size(
    fit: crate::services::wallpaper::WallpaperFit,
    viewport: gpui_kit::Size<gpui_kit::Pixels>,
    image: gpui_kit::Size<gpui_kit::Pixels>,
) -> gpui_kit::Size<gpui_kit::Pixels> {
    let [width, height] = fit.drawn_size(
        [viewport.width.into(), viewport.height.into()],
        [image.width.into(), image.height.into()],
    );
    size(px(width), px(height))
}
