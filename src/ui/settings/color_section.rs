//! Per-monitor rcomp color management section for the Displays settings page.

use std::rc::Rc;

use gpui::{ClickEvent, IntoElement, Role, Window, div, prelude::*, px};

use crate::services::rcomp_color::{
    ColorIpcCommand, ColorMode, ColorTelemetry, EdidCapabilities, MonitorColorConfig,
    NIGHT_LIGHT_MAX_KELVIN, NIGHT_LIGHT_MIN_KELVIN, PEAK_MAX_NITS, PEAK_MIN_NITS,
    SDR_WHITE_MAX_NITS, SDR_WHITE_MIN_NITS, ToneMapMode,
};
use crate::theme::{Tokens, controls, materials, row::Row, toggle};

type ValueAction<T> = Rc<dyn Fn(T, &mut Window, &mut gpui::App)>;

#[derive(Clone, Copy)]
pub(super) enum ColorEdit {
    Mode(ColorMode),
    SdrWhiteDelta(f32),
    SetPeakOverride,
    PeakDelta(f32),
    ClearPeakOverride,
    ToneMap(ToneMapMode),
    WhitePointDelta(i32),
    ToggleAutoHdr,
    ToggleEdidCompare,
}

impl ColorEdit {
    pub(super) fn command(
        self,
        config: &MonitorColorConfig,
        edid: &EdidCapabilities,
    ) -> Option<ColorIpcCommand> {
        if config.use_edid_defaults && !matches!(self, Self::ToggleEdidCompare) {
            return None;
        }
        let mut next = config.clone();
        match self {
            Self::Mode(mode) => next.mode = mode,
            Self::SdrWhiteDelta(delta) => next.sdr_white_in_hdr_nits += delta,
            Self::SetPeakOverride => {
                if next.peak_luminance_nits.is_some() {
                    return None;
                }
                next.peak_luminance_nits = Some(edid.effective_peak_nits());
            }
            Self::PeakDelta(delta) => *next.peak_luminance_nits.as_mut()? += delta,
            Self::ClearPeakOverride => {
                next.peak_luminance_nits?;
                return Some(ColorIpcCommand::SetColor(
                    MonitorColorConfig::clear_peak_nits_payload(config.connector.clone()),
                ));
            }
            Self::ToneMap(tone) => next.tone_map = tone,
            Self::ToggleAutoHdr => next.auto_hdr.enabled = !next.auto_hdr.enabled,
            Self::ToggleEdidCompare => next.use_edid_defaults = !next.use_edid_defaults,
            Self::WhitePointDelta(delta) => {
                let kelvin = config
                    .night_light_kelvin
                    .saturating_add_signed(delta)
                    .clamp(NIGHT_LIGHT_MIN_KELVIN, NIGHT_LIGHT_MAX_KELVIN);
                return (kelvin != config.night_light_kelvin).then(|| {
                    crate::services::night_light::rcomp_command(&config.connector, kelvin)
                });
            }
        }
        next.validate_and_clamp();
        if next != *config {
            let mut payload = next.set_color_payload();
            if !matches!(self, Self::SetPeakOverride | Self::PeakDelta(_)) {
                payload.peak_nits = None;
            }
            Some(ColorIpcCommand::SetColor(payload))
        } else {
            None
        }
    }
}

pub(super) fn render(
    config: &MonitorColorConfig,
    telemetry: &ColorTelemetry,
    tokens: &Tokens,
    pending: bool,
    on_edit: impl Fn(ColorEdit, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let (_, ink, secondary) = materials::frost_palette(tokens);
    let danger = materials::frost_palette(&tokens.for_failure()).1;
    let edid_peak = telemetry.edid.effective_peak_nits();
    let effective_peak = config.effective_peak_nits(&telemetry.edid);
    let on_edit: ValueAction<ColorEdit> = Rc::new(on_edit);
    let disabled = pending || config.use_edid_defaults;

    let mut mode_buttons = div()
        .id("rcomp-color-mode")
        .role(Role::RadioGroup)
        .aria_label("Color mode")
        .flex()
        .flex_wrap()
        .gap_1();
    for mode in ColorMode::SELECTABLE {
        let selected = config.mode == mode;
        let handler = Rc::clone(&on_edit);
        mode_buttons = mode_buttons.child(choice_chip(
            format!("color-mode-{}", mode.label()),
            mode.label().to_owned(),
            selected,
            disabled,
            move |_, window, cx| handler(ColorEdit::Mode(mode), window, cx),
            tokens,
        ));
    }

    let mut tone_buttons = div()
        .id("rcomp-tone-map")
        .role(Role::RadioGroup)
        .aria_label("Tone map mode")
        .flex()
        .flex_wrap()
        .gap_1();
    for tone in ToneMapMode::ALL {
        let selected = config.tone_map == tone;
        let handler = Rc::clone(&on_edit);
        tone_buttons = tone_buttons.child(choice_chip(
            format!("tone-map-{}", tone.label()),
            tone.label().to_owned(),
            selected,
            disabled,
            move |_, window, cx| handler(ColorEdit::ToneMap(tone), window, cx),
            tokens,
        ));
    }

    let on_peak_override = Rc::clone(&on_edit);
    let on_auto_hdr = Rc::clone(&on_edit);
    let on_edid_compare = Rc::clone(&on_edit);

    let mut root = div()
        .id("rcomp-color-section")
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_color(ink)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(format!("Color management · {}", config.connector)),
        )
        .child(
            div()
                .text_color(secondary)
                .text_size(px(13.))
                .child("Color mode"),
        )
        .child(mode_buttons)
        .child(stepper_row(
            "sdr-white",
            format!(
                "SDR white in HDR · {:.0} nits ({SDR_WHITE_MIN_NITS:.0}–{SDR_WHITE_MAX_NITS:.0})",
                config.sdr_white_in_hdr_nits
            ),
            Rc::clone(&on_edit),
            ColorEdit::SdrWhiteDelta(-20.0),
            ColorEdit::SdrWhiteDelta(20.0),
            disabled,
            tokens,
        ));

    if let Some(peak) = config.peak_luminance_nits {
        root = root.child(stepper_row(
            "peak-nits",
            format!(
                "Peak luminance override · {peak:.0} nits ({PEAK_MIN_NITS:.0}–{PEAK_MAX_NITS:.0})"
            ),
            Rc::clone(&on_edit),
            ColorEdit::PeakDelta(-100.0),
            ColorEdit::PeakDelta(100.0),
            disabled,
            tokens,
        ));
        let on_clear_peak = Rc::clone(&on_edit);
        root = root.child(
            Row::new("clear-peak-override", "Use Auto (EDID) peak luminance")
                .role(Role::Button)
                .full_width(false)
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    on_clear_peak(ColorEdit::ClearPeakOverride, window, cx);
                })
                .build(tokens),
        );
    } else {
        root = root.child(
            Row::new("set-peak-override", "Set peak luminance override")
                .role(Role::Button)
                .full_width(false)
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    on_peak_override(ColorEdit::SetPeakOverride, window, cx);
                })
                .build(tokens),
        );
    }

    root = root
        .child(
            div()
                .text_color(secondary)
                .text_size(px(13.))
                .child("Tone mapping"),
        )
        .child(tone_buttons)
        .child(stepper_row(
            "night-light-kelvin",
            format!(
                "Night Light · {} K ({NIGHT_LIGHT_MIN_KELVIN}–{NIGHT_LIGHT_MAX_KELVIN})",
                config.night_light_kelvin
            ),
            on_edit,
            ColorEdit::WhitePointDelta(-250),
            ColorEdit::WhitePointDelta(250),
            disabled,
            tokens,
        ))
        .child(controls::projective_press(
            toggle::row(
                "toggle-auto-hdr",
                format!(
                    "Auto-HDR (enter {} ms · exit {} ms)",
                    config.auto_hdr.enter_debounce_ms, config.auto_hdr.exit_grace_ms
                ),
                config.auto_hdr.enabled,
                tokens,
            )
            .when(!disabled, |control| {
                control.on_click(move |_, window, cx| {
                    on_auto_hdr(ColorEdit::ToggleAutoHdr, window, cx);
                })
            })
            .when(disabled, |control| control.aria_disabled(true)),
            tokens,
        ))
        .child(controls::projective_press(
            toggle::row(
                "toggle-edid-compare",
                "Compare with EDID defaults (keeps saved overrides)",
                config.use_edid_defaults,
                tokens,
            )
            .when(!pending, |control| {
                control.on_click(move |_, window, cx| {
                    on_edid_compare(ColorEdit::ToggleEdidCompare, window, cx);
                })
            })
            .when(pending, |control| control.aria_disabled(true)),
            tokens,
        ));

    if let Some(reason) = telemetry.fallback_reason {
        root = root.child(
            div()
                .debug_selector(|| "rcomp-color-fallback-warning".to_owned())
                .text_color(danger)
                .text_size(px(13.))
                .child(format!("Fallback: {reason}")),
        );
    }

    let hdr_meta = if telemetry.hdr_metadata.is_some() {
        "Active"
    } else {
        "None"
    };
    let compare_state = if telemetry.use_edid_defaults {
        "EDID defaults"
    } else {
        "Saved overrides"
    };
    let edid = &telemetry.edid;
    let identity_line = match &edid.identity {
        Some(id) => {
            let model = id.model_name.as_deref().unwrap_or("Unknown model");
            let serial = id.serial_number.as_deref().unwrap_or("n/a");
            format!(
                "Display: {} {model} (product {}, serial {serial})",
                id.manufacturer, id.product_code
            )
        }
        None => "Display identity: unavailable".to_owned(),
    };
    let gamma_label = edid.native_gamma_centi.map_or_else(
        || "n/a".to_owned(),
        |centi| format!("{:.2}", f32::from(centi) / 100.0),
    );
    let min_nits_label = edid.static_hdr_min_nits_milli.map_or_else(
        || "n/a".to_owned(),
        |milli| format!("{:.3} nits", milli as f32 / 1000.0),
    );
    let max_fall_label = edid
        .static_hdr_max_fall_nits
        .map_or_else(|| "n/a".to_owned(), |nits| format!("{nits} nits"));
    let max_bpc_label = edid
        .max_bpc
        .map_or_else(|| "n/a".to_owned(), |bpc| format!("{bpc}-bit"));
    let primaries_line = edid.native_primaries.map(|p| {
        format!(
            "Primaries xy: R ({:.3}, {:.3}) · G ({:.3}, {:.3}) · B ({:.3}, {:.3}) · W ({:.3}, {:.3})",
            p.red[0], p.red[1], p.green[0], p.green[1], p.blue[0], p.blue[1], p.white[0], p.white[1]
        )
    });

    root.child(
        div()
            .debug_selector(|| "rcomp-display-info".to_owned())
            .flex()
            .flex_col()
            .gap_1()
            .text_color(secondary)
            .text_size(px(12.))
            .child(identity_line)
            .child(format!(
                "Wire {} (sink max {max_bpc_label}) · Buffer {}-bit · Dither: {} · Source: {compare_state} · HDR metadata: {hdr_meta}",
                telemetry.effective_wire_bpc, telemetry.buffer_bpc, telemetry.dither_mode
            ))
            .child(format!(
                "Luminance: SDR {:.0} nits · Peak {effective_peak:.0} nits (EDID {edid_peak:.0}) · MaxFALL {max_fall_label} · Min {min_nits_label} · Scale {:.4}",
                config.sdr_white_in_hdr_nits, telemetry.luminance_factor
            ))
            .child(format!(
                "EDID: BT.2020 {} · DCI-P3 {} · PQ {} · HLG {} · QS {} · Gamma {gamma_label} · TMDS {} MHz · DisplayID {}",
                yes_no(edid.supports_bt2020_rgb),
                yes_no(edid.supports_dci_p3),
                yes_no(edid.supports_pq),
                yes_no(edid.supports_hlg),
                yes_no(edid.selectable_rgb_quant_range),
                edid.max_tmds_clock_mhz,
                yes_no(edid.displayid_present),
            ))
            .when_some(primaries_line, |el, line| el.child(line))
            .child(format!(
                "Commits {} · Metadata changes {} · Rollbacks {} · Cache hits/misses {}/{}",
                telemetry.atomic_commits,
                telemetry.metadata_changes,
                telemetry.rollbacks,
                telemetry.cache_hits,
                telemetry.cache_misses
            )),
    )
}

const fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

fn choice_chip(
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    tokens: &Tokens,
) -> impl IntoElement {
    Row::new(id, label.clone())
        .role(Role::RadioButton)
        .aria_label(label)
        .aria_toggled(selected)
        .selected(selected)
        .disabled(disabled)
        .full_width(false)
        .on_click(on_click)
        .build(tokens)
}

fn stepper_row(
    id_prefix: &str,
    label: String,
    handler: ValueAction<ColorEdit>,
    minus: ColorEdit,
    plus: ColorEdit,
    pending: bool,
    tokens: &Tokens,
) -> impl IntoElement {
    let (_, _, secondary) = materials::frost_palette(tokens);
    let dec = Rc::clone(&handler);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().text_color(secondary).text_size(px(13.)).child(label))
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    Row::new(format!("{id_prefix}-dec"), "−")
                        .role(Role::Button)
                        .aria_label(format!("Decrease {id_prefix}"))
                        .full_width(false)
                        .disabled(pending)
                        .on_click(move |_, window, cx| dec(minus, window, cx))
                        .build(tokens),
                )
                .child(
                    Row::new(format!("{id_prefix}-inc"), "+")
                        .role(Role::Button)
                        .aria_label(format!("Increase {id_prefix}"))
                        .full_width(false)
                        .disabled(pending)
                        .on_click(move |_, window, cx| handler(plus, window, cx))
                        .build(tokens),
                ),
        )
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn test_ui_settings_color_section_command_preserves_overrides_in_compare_mode() -> Result<()> {
        // -- Setup & Fixtures
        let mut config = MonitorColorConfig::for_connector("DP-1");
        config.use_edid_defaults = true;
        config.peak_luminance_nits = Some(1600.0);
        let edid = EdidCapabilities::default();

        // -- Exec
        let peak = ColorEdit::PeakDelta(-100.0).command(&config, &edid);
        let compare = ColorEdit::ToggleEdidCompare.command(&config, &edid);

        // -- Check
        assert!(peak.is_none());
        let Some(ColorIpcCommand::SetColor(payload)) = compare else {
            return Err("Should send a color edit to leave EDID compare mode".into());
        };
        assert_eq!(payload.use_edid_defaults, Some(false));
        assert_eq!(payload.peak_nits, None); // Unrelated edits omit peak_nits so the saved override is preserved.
        assert!(config.use_edid_defaults);
        Ok(())
    }

    #[test]
    fn test_ui_settings_color_section_command_clear_peak_sends_null() -> Result<()> {
        let mut config = MonitorColorConfig::for_connector("DP-1");
        config.peak_luminance_nits = Some(1600.0);
        let Some(ColorIpcCommand::SetColor(payload)) =
            ColorEdit::ClearPeakOverride.command(&config, &EdidCapabilities::default())
        else {
            return Err("Should send a clear peak edit".into());
        };
        assert_eq!(payload.peak_nits, Some(None));
        assert_eq!(
            serde_json::to_value(&payload)?["peak_nits"],
            serde_json::Value::Null
        );
        assert!(
            ColorEdit::ClearPeakOverride
                .command(
                    &MonitorColorConfig::for_connector("DP-1"),
                    &EdidCapabilities::default()
                )
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn test_ui_settings_color_section_command_changes_only_white_point() -> Result<()> {
        // -- Setup & Fixtures
        let config = MonitorColorConfig::for_connector("DP-2");

        // -- Exec
        let command =
            ColorEdit::WhitePointDelta(i32::MIN).command(&config, &EdidCapabilities::default());

        // -- Check
        let Some(ColorIpcCommand::SetColor(payload)) = command else {
            return Err("Should send a white point edit".into());
        };
        assert_eq!(payload.connector, "DP-2");
        assert_eq!(payload.night_light_kelvin, Some(NIGHT_LIGHT_MIN_KELVIN));
        assert_eq!(payload.mode, None);
        assert_eq!(payload.peak_nits, None);
        Ok(())
    }
}

// endregion: --- Tests
