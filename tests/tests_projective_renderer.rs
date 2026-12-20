use std::error::Error;

use gpui::{
    BorderStyle, Bounds, ContentMask, Corners, DevicePixels, Edges, Hsla, PlatformHeadlessRenderer,
    Point, ProjectiveLayer, ProjectivePass, Quad, ScaledPixels, Scene, Size,
};
use gpui_wgpu::WgpuHeadlessRenderer;

mod tests_projective_renderer {
    use super::*;

    type TestResult<T> = Result<T, Box<dyn Error>>;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    #[ignore = "requires a usable headless WGPU adapter"]
    fn test_tests_projective_renderer_radial_light_tracks_center_and_radii() -> TestResult<()> {
        // -- Setup & Fixtures
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(0., 0., 64., 64., gpui::blue()));
        let mut light = solid_quad(0., 0., 64., 64., gpui::red());
        light.background = gpui::Background::radial_light(gpui::red(), [0.25, 0.5], [0.5, 0.25]);
        scene.insert_primitive(light);
        scene.finish();

        // -- Exec
        let image = renderer.render_scene_to_image(&scene, device_size(64, 64))?;

        // -- Check
        let red = |x, y| pixel(&image, x, y)[0];
        assert!(red(16, 32) > red(32, 32));
        assert!(red(32, 32) > red(16, 48));
        assert_pixel(&image, 16, 48, BLUE);
        assert_pixel(&image, 50, 32, BLUE);
        Ok(())
    }

    #[test]
    fn test_tests_projective_renderer_splits_nested_groups_and_ordinary_frames() -> TestResult<()> {
        // -- Setup & Fixtures
        let mut scene = Scene::default();
        let mark = solid_quad(20., 20., 24., 24., gpui::red());
        scene.insert_primitive(mark);
        assert!(scene.projective_passes().is_none());
        let layer = ProjectiveLayer {
            source: mark.bounds,
            origin: mark.bounds.center(),
            clip: mark.content_mask,
            transform: gpui::ProjectiveTransform {
                perspective: gpui::px(180.),
                recession: gpui::px(4.),
                rotate_x: gpui::Radians(0.1),
                rotate_y: gpui::Radians(0.2),
            },
            scale_factor: 1.,
            blur: ScaledPixels(0.),
            mask: None,
        };
        scene.with_projective_layer(layer, |scene| {
            scene.insert_primitive(mark);
            scene.with_projective_layer(layer, |scene| scene.insert_primitive(mark));
            scene.insert_primitive(mark);
        });
        scene.insert_primitive(mark);

        // -- Exec
        let passes = scene
            .projective_passes()
            .ok_or_else(|| std::io::Error::other("Should retain the projective pass"))?;

        // -- Check
        assert_eq!(scene.quads.len(), 5);
        let [
            ProjectivePass::Draw(before),
            ProjectivePass::Composite(_, group),
            ProjectivePass::Draw(after),
        ] = passes.as_slice()
        else {
            return Err(std::io::Error::other("Should preserve root paint order").into());
        };
        assert_eq!(before.quads.len(), 1);
        assert_eq!(after.quads.len(), 1);
        let [
            ProjectivePass::Draw(before),
            ProjectivePass::Composite(_, nested),
            ProjectivePass::Draw(after),
        ] = group.as_slice()
        else {
            return Err(std::io::Error::other("Should preserve nested paint order").into());
        };
        assert_eq!(before.quads.len(), 1);
        assert_eq!(after.quads.len(), 1);
        assert!(
            matches!(nested.as_slice(), [ProjectivePass::Draw(scene)] if scene.quads.len() == 1)
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires a usable headless WGPU adapter"]
    fn test_tests_projective_renderer_first_composite_clears_reused_targets() -> TestResult<()> {
        // -- Setup & Fixtures
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let mark = solid_quad(0., 0., 32., 32., gpui::red());
        let layer = ProjectiveLayer {
            source: mark.bounds,
            origin: mark.bounds.center(),
            clip: mark.content_mask,
            transform: gpui::ProjectiveTransform {
                perspective: gpui::px(180.),
                recession: gpui::px(0.),
                rotate_x: gpui::Radians(0.),
                rotate_y: gpui::Radians(0.),
            },
            scale_factor: 1.,
            blur: ScaledPixels(0.),
            mask: None,
        };

        // -- Exec
        for visible in [true, false, true] {
            let mut scene = Scene::default();
            let mut child = layer;
            if !visible {
                child.clip.bounds.size.width = 0.0.into();
            }
            scene.with_projective_layer(layer, |scene| {
                scene.with_projective_layer(child, |scene| scene.insert_primitive(mark));
                scene.insert_primitive(solid_quad(0., 0., 8., 8., gpui::blue()));
            });
            // The sibling reuses the same texture and shared instance buffers.
            // Its transparent area must preserve the first composite.
            scene.with_projective_layer(layer, |scene| {
                scene.insert_primitive(solid_quad(24., 24., 8., 8., gpui::green()));
            });
            scene.finish();
            let image = renderer.render_scene_to_image(&scene, device_size(32, 32))?;

            // -- Check
            assert_pixel(&image, 4, 4, BLUE);
            assert_pixel(&image, 28, 28, [0, 128, 0, 255]);
            assert_pixel(&image, 16, 16, if visible { RED } else { [0, 0, 0, 255] });
        }
        Ok(())
    }

    // -- Test Support
    fn device_size(width: i32, height: i32) -> Size<DevicePixels> {
        Size {
            width: DevicePixels(width),
            height: DevicePixels(height),
        }
    }

    fn solid_quad(x: f32, y: f32, width: f32, height: f32, color: Hsla) -> Quad {
        let bounds = Bounds {
            origin: Point {
                x: x.into(),
                y: y.into(),
            },
            size: Size {
                width: width.into(),
                height: height.into(),
            },
        };
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            border_color: color,
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn pixel(image: &gpui::BgraImage, x: u32, y: u32) -> [u8; 4] {
        let width = image.size().width.0 as u32;
        let offset = ((y * width + x) * 4) as usize;
        let bytes = image.as_bytes();
        [
            bytes[offset + 2],
            bytes[offset + 1],
            bytes[offset],
            bytes[offset + 3],
        ]
    }

    fn assert_pixel(image: &gpui::BgraImage, x: u32, y: u32, expected: [u8; 4]) {
        let actual = pixel(image, x, y);
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual.abs_diff(expected) <= 3),
            "pixel ({x}, {y}) was {actual:?}, expected {expected:?}"
        );
    }
}
