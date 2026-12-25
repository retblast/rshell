//! Per-monitor rcomp color management section for the Displays settings page.

use std::rc::Rc;

use gpui::{ClickEvent, IntoElement, Role, Window, div, prelude::*, px};

use crate::services::rcomp_color::{
    ColorMode, ColorTelemetry, MonitorColorConfig, NIGHT_LIGHT_MAX_KELVIN, NIGHT_LIGHT_MIN_KELVIN,
    PEAK_MAX_NITS, PEAK_MIN_NITS, SDR_WHITE_MAX_NITS, SDR_WHITE_MIN_NITS, ToneMapMode,
};
use crate::theme::{Tokens, controls, materials, row::Row, toggle};

type Action = Box<dyn Fn(&mut Window, &mut gpui::App)>;
type ValueAction<T> = Box<dyn Fn(T, &mut Window, &mut gpui::App)>;

/// Callback hooks for mutating the active connector's color config.
pub(super) struct ColorActions {
    pub on_mode: ValueAction<ColorMode>,
    pub on_sdr_white_delta: ValueAction<f32>,
    pub on_peak_override_toggle: Action,
    pub on_peak_delta: ValueAction<f32>,
    pub on_tone_map: ValueAction<ToneMapMode>,
    pub on_night_light_delta: ValueAction<i32>,
    pub on_auto_hdr_toggle: Action,
    pub on_edid_compare_toggle: Action,
}

/// Render per-monitor HDR, tone-mapping, night-light, A/B compare, and telemetry controls.
pub(super) fn render(
    config: &MonitorColorConfig,
    telemetry: &ColorTelemetry,
    warnings: &[String],
    tokens: &Tokens,
    actions: ColorActions,
) -> impl IntoElement {
    let (_, ink, secondary) = materials::frost_palette(tokens);
    let danger = materials::to_rgba(tokens.colors.danger);
    let edid_peak = telemetry.edid.effective_peak_nits();
    let effective_peak = config.effective_peak_nits(&telemetry.edid);

    let ColorActions {
        on_mode,
        on_sdr_white_delta,
        on_peak_override_toggle,
        on_peak_delta,
        on_tone_map,
        on_night_light_delta,
        on_auto_hdr_toggle,
        on_edid_compare_toggle,
    } = actions;

    let on_mode = std::rc::Rc::new(on_mode);
    let on_sdr_white_delta = std::rc::Rc::new(on_sdr_white_delta);
    let on_peak_delta = std::rc::Rc::new(on_peak_delta);
    let on_tone_map = std::rc::Rc::new(on_tone_map);
    let on_night_light_delta = std::rc::Rc::new(on_night_light_delta);

    let mut mode_buttons = div()
        .id("rcomp-color-mode")
        .role(Role::RadioGroup)
        .aria_label("Color mode")
        .flex()
        .flex_wrap()
        .gap_1();
    for mode in ColorMode::SELECTABLE {
        let selected = config.mode == mode;
        let handler = std::rc::Rc::clone(&on_mode);
        mode_buttons = mode_buttons.child(choice_chip(
            format!("color-mode-{}", mode.label()),
            mode.label().to_owned(),
            selected,
            move |_, window, cx| handler(mode, window, cx),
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
        let handler = std::rc::Rc::clone(&on_tone_map);
        tone_buttons = tone_buttons.child(choice_chip(
            format!("tone-map-{}", tone.label()),
            tone.label().to_owned(),
            selected,
            move |_, window, cx| handler(tone, window, cx),
            tokens,
        ));
    }

    let peak_label = match config.peak_luminance_nits {
        Some(override_nits) => format!("Override ({override_nits:.0} nits)"),
        None => format!("Auto (EDID · {edid_peak:.0} nits)"),
    };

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
            std::rc::Rc::clone(&on_sdr_white_delta),
            -20.0,
            20.0,
            tokens,
        ))
        .child(controls::projective_press(
            toggle::row(
                "toggle-peak-override",
                format!("Explicit peak luminance override · {peak_label}"),
                config.peak_luminance_nits.is_some(),
                tokens,
            )
            .on_click(move |_, window, cx| on_peak_override_toggle(window, cx)),
            tokens,
        ));

    if config.peak_luminance_nits.is_some() {
        root = root.child(stepper_row(
            "peak-nits",
            format!(
                "Peak luminance · {effective_peak:.0} nits ({PEAK_MIN_NITS:.0}–{PEAK_MAX_NITS:.0})"
            ),
            on_peak_delta,
            -100.0,
            100.0,
            tokens,
        ));
    }

    root = root
        .child(
            div()
                .text_color(secondary)
                .text_size(px(13.))
                .child("Tone mapping"),
        )
        .child(tone_buttons)
        .child(stepper_row_i32(
            "night-light-kelvin",
            format!(
                "White point · {} K ({NIGHT_LIGHT_MIN_KELVIN}–{NIGHT_LIGHT_MAX_KELVIN})",
                config.night_light_kelvin
            ),
            on_night_light_delta,
            -250,
            250,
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
            .on_click(move |_, window, cx| on_auto_hdr_toggle(window, cx)),
            tokens,
        ))
        .child(controls::projective_press(
            toggle::row(
                "toggle-edid-compare",
                "Compare with EDID defaults (keeps saved overrides)",
                config.use_edid_defaults,
                tokens,
            )
            .on_click(move |_, window, cx| on_edid_compare_toggle(window, cx)),
            tokens,
        ));

    for warning in warnings {
        root = root.child(
            div()
                .text_color(danger)
                .text_size(px(13.))
                .child(warning.clone()),
        );
    }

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
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    tokens: &Tokens,
) -> impl IntoElement {
    Row::new(id, label.clone())
        .role(Role::RadioButton)
        .aria_label(label)
        .aria_toggled(selected)
        .selected(selected)
        .full_width(false)
        .on_click(on_click)
        .build(tokens)
}

fn stepper_row(
    id_prefix: &str,
    label: String,
    handler: Rc<ValueAction<f32>>,
    minus: f32,
    plus: f32,
    tokens: &Tokens,
) -> impl IntoElement {
    let (_, _, secondary) = materials::frost_palette(tokens);
    let dec = std::rc::Rc::clone(&handler);
    let inc = handler;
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
                .child(choice_chip(
                    format!("{id_prefix}-dec"),
                    "−".to_owned(),
                    false,
                    move |_, window, cx| dec(minus, window, cx),
                    tokens,
                ))
                .child(choice_chip(
                    format!("{id_prefix}-inc"),
                    "+".to_owned(),
                    false,
                    move |_, window, cx| inc(plus, window, cx),
                    tokens,
                )),
        )
}

fn stepper_row_i32(
    id_prefix: &str,
    label: String,
    handler: Rc<ValueAction<i32>>,
    minus: i32,
    plus: i32,
    tokens: &Tokens,
) -> impl IntoElement {
    let (_, _, secondary) = materials::frost_palette(tokens);
    let dec = std::rc::Rc::clone(&handler);
    let inc = handler;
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
                .child(choice_chip(
                    format!("{id_prefix}-dec"),
                    "−".to_owned(),
                    false,
                    move |_, window, cx| dec(minus, window, cx),
                    tokens,
                ))
                .child(choice_chip(
                    format!("{id_prefix}-inc"),
                    "+".to_owned(),
                    false,
                    move |_, window, cx| inc(plus, window, cx),
                    tokens,
                )),
        )
}
