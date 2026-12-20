//! Scenarios of the fonts the views draw with.

use gpui::TestAppContext;

use super::support::{run_scenario, scenario_path};
use crate::theme::materials;

#[gpui::test]
fn test_ui_fonts_ui_font_lists_emoji_fallback_once_font_is_available(cx: &mut TestAppContext) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let fallbacks = |cx: &mut TestAppContext| cx.update(|cx| materials::ui_font(cx).fallbacks);
        assert_eq!(fallbacks(cx), None);

        // -- Exec
        cx.update(|cx| cx.set_global(materials::EmojiFallback));

        // -- Check
        let listed = fallbacks(cx).ok_or("Should list a font fallback")?;
        assert_eq!(listed.fallback_list(), ["Noto Color Emoji"]);

        Ok(())
    });
}

#[gpui::test]
fn test_ui_fonts_load_emoji_fallback_needs_installed_family_or_readable_font_file(
    cx: &mut TestAppContext,
) {
    run_scenario(cx, |cx| {
        // -- Setup & Fixtures
        let text_system = cx.update(|cx| std::sync::Arc::clone(cx.text_system()));
        let installed = ["Noto Color Emoji".to_owned()];
        let missing = scenario_path("no-emoji-font");

        // -- Exec & Check
        assert!(crate::cli::load_emoji_fallback(
            &text_system,
            &installed,
            None
        ));
        assert!(!crate::cli::load_emoji_fallback(&text_system, &[], None));
        assert!(!crate::cli::load_emoji_fallback(
            &text_system,
            &[],
            Some(&missing)
        ));

        Ok(())
    });
}
