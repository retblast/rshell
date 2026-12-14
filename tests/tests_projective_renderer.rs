use std::error::Error;

use gpui::{
    BorderStyle, Bounds, ContentMask, Corners, DevicePixels, Edges, Hsla, PlatformHeadlessRenderer,
    Point, ProjectiveLayer, ProjectivePass, Quad, Scene, Size,
};
use gpui_test_support as gpui;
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
        let red = |x, y| image.get_pixel(x, y).0[0];
        assert!(red(16, 32) > red(32, 32));
        assert!(red(32, 32) > red(16, 48));
        assert_pixel(&image, 16, 48, BLUE);
        assert_pixel(&image, 50, 32, BLUE);
        Ok(())
    }

    #[test]
    #[ignore = "requires a usable headless WGPU adapter"]
    fn test_tests_projective_renderer_retained_scene_group_preserves_paint_order() -> TestResult<()>
    {
        // -- Setup & Fixtures
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let source = solid_quad(20., 20., 24., 24., gpui::red()).bounds;
        let clip = solid_quad(0., 0., 34., 64., gpui::red()).content_mask;
        let mut previous = Scene::default();
        previous.with_projective_layer(
            ProjectiveLayer {
                source,
                origin: source.center(),
                clip,
                transform: gpui::ProjectiveTransform {
                    perspective: gpui::px(24.),
                    recession: gpui::px(24.),
                    rotate_x: gpui::Radians(0.),
                    rotate_y: gpui::Radians(0.),
                },
                scale_factor: 1.,
            },
            |scene| scene.insert_primitive(solid_quad(24., 24., 16., 16., gpui::red())),
        );
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(0., 0., 64., 64., gpui::blue()));
        scene.replay(0..previous.len(), &previous);
        scene.insert_primitive(solid_quad(32., 31., 2., 2., gpui::green()));
        scene.finish();

        // -- Exec
        let image = renderer.render_scene_to_image(&scene, device_size(64, 64))?;

        // -- Check
        assert_pixel(&image, 25, 32, BLUE);
        assert_pixel(&image, 30, 32, RED);
        assert_pixel(&image, 33, 32, [0, 128, 0, 255]);
        assert_pixel(&image, 35, 32, BLUE);
        let repeated = renderer.render_scene_to_image(&scene, device_size(64, 64))?;
        assert_eq!(image, repeated);
        Ok(())
    }

    #[test]
    #[ignore = "requires a usable headless WGPU adapter"]
    fn test_tests_projective_renderer_cropped_paths_keep_fractional_scale_pixels() -> TestResult<()>
    {
        // -- Setup & Fixtures
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let viewport = device_size(64, 64);

        // -- Exec & Check
        for scale in [4. / 3., 5. / 3.] {
            let paint = |scene: &mut Scene| -> TestResult<()> {
                let mut path = gpui::PathBuilder::fill();
                path.move_to(gpui::point(gpui::px(19.), gpui::px(15.)));
                path.line_to(gpui::point(gpui::px(24.), gpui::px(15.)));
                path.line_to(gpui::point(gpui::px(24.), gpui::px(20.)));
                path.line_to(gpui::point(gpui::px(19.), gpui::px(20.)));
                path.close();
                let mut path = path.build()?.scale(scale);
                path.color = gpui::red().into();
                path.content_mask = ContentMask {
                    bounds: solid_quad(0., 0., 64., 64., gpui::red()).bounds,
                };
                scene.insert_primitive(path);
                Ok(())
            };
            let mut flat = Scene::default();
            paint(&mut flat)?;
            flat.finish();
            let reference = renderer.render_scene_to_image(&flat, viewport)?;

            let source = solid_quad(
                18.1 * scale,
                14.1 * scale,
                6.8 * scale,
                6.8 * scale,
                gpui::red(),
            )
            .bounds;
            let mut captured = Scene::default();
            captured.with_projective_layer(
                ProjectiveLayer {
                    source,
                    origin: source.center(),
                    clip: ContentMask {
                        bounds: solid_quad(0., 0., 64., 64., gpui::red()).bounds,
                    },
                    transform: gpui::ProjectiveTransform {
                        perspective: gpui::px(180.),
                        recession: gpui::px(0.),
                        rotate_x: gpui::Radians(0.),
                        rotate_y: gpui::Radians(0.),
                    },
                    scale_factor: scale,
                },
                paint,
            )?;
            captured.finish();
            assert!(captured.whole_scene_projection().is_some());
            let cropped = renderer.render_scene_to_image(&captured, viewport)?;
            assert_pixel(&cropped, (21. * scale) as u32, (17. * scale) as u32, RED);
            assert_eq!(cropped, reference);
        }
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
    fn test_tests_projective_renderer_whole_scene_projection_requires_one_group() -> TestResult<()>
    {
        // -- Setup & Fixtures
        let mark = solid_quad(0., 0., 32., 32., gpui::red());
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
        };
        let mut scene = Scene::default();

        // -- Exec & Check
        scene.push_layer(mark.bounds);
        scene.with_projective_layer(layer, |scene| scene.insert_primitive(mark));
        scene.pop_layer();
        scene.finish();
        assert!(scene.whole_scene_projection().is_some());

        let mut replay = Scene::default();
        replay.replay(0..scene.len(), &scene);
        assert!(replay.whole_scene_projection().is_some());
        replay.insert_primitive(mark);
        assert!(replay.whole_scene_projection().is_none());
        replay.clear();
        replay.insert_primitive(mark);
        replay.replay(0..scene.len(), &scene);
        assert!(replay.whole_scene_projection().is_none());
        replay.clear();
        replay.with_projective_layer(layer, |inner| inner.replay(0..scene.len(), &scene));
        assert!(replay.whole_scene_projection().is_none());
        replay.clear();
        replay.replay(0..scene.len(), &scene);
        replay.replay(0..scene.len(), &scene);
        assert!(replay.whole_scene_projection().is_none());
        replay.clear();
        replay.with_projective_layer(layer, |_| {});
        assert!(replay.whole_scene_projection().is_none());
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

    fn assert_pixel(image: &image::RgbaImage, x: u32, y: u32, expected: [u8; 4]) {
        let actual = image.get_pixel(x, y).0;
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual.abs_diff(expected) <= 3),
            "pixel ({x}, {y}) was {actual:?}, expected {expected:?}"
        );
    }
}
