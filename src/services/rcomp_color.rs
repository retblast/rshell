//! rcomp color-management types, configuration persistence, and IPC requests.
//!
//! These types match rcomp's `src/color/` and `src/ipc/action.rs` wire format
//! so rshell can read optional `outputs[].color` telemetry snapshots, validate
//! and clamp per-connector settings, and build live `set_color` / `reload_color`
//! IPC requests without restarting outputs.

use std::{collections::BTreeMap, fmt, io::ErrorKind, path::PathBuf};

use log::warn;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Minimum SDR white level in HDR mode (nits).
pub const SDR_WHITE_MIN_NITS: f32 = 80.0;
/// Maximum SDR white level in HDR mode (nits).
pub const SDR_WHITE_MAX_NITS: f32 = 500.0;
/// Default SDR white level in HDR mode (ITU-R BT.2408 reference white, nits).
pub const SDR_WHITE_DEFAULT_NITS: f32 = 203.0;

/// Minimum explicit peak luminance override (nits).
pub const PEAK_MIN_NITS: f32 = 80.0;
/// Maximum explicit peak luminance override (nits).
pub const PEAK_MAX_NITS: f32 = 10_000.0;
/// Fallback peak luminance when EDID provides neither CTA-861 nor DisplayID data.
pub const EDID_FALLBACK_PEAK_NITS: f32 = 1000.0;

/// Minimum color temperature for night light white-point adaptation (Kelvin).
pub const NIGHT_LIGHT_MIN_KELVIN: u32 = 1900;
/// Maximum color temperature for night light white-point adaptation (Kelvin).
pub const NIGHT_LIGHT_MAX_KELVIN: u32 = 12_000;
/// Neutral D65 white-point temperature (Kelvin).
pub const NIGHT_LIGHT_DEFAULT_KELVIN: u32 = 6500;

/// Output color mode advertised and accepted by rcomp.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorMode {
    #[default]
    Default,
    SdrNative,
    Bt2100Pq,
    Bt2100Hlg,
    Custom,
}

impl ColorMode {
    /// Modes shown in the user-facing selector on the Displays page.
    pub const SELECTABLE: [Self; 4] = [
        Self::Default,
        Self::SdrNative,
        Self::Bt2100Pq,
        Self::Bt2100Hlg,
    ];

    /// Whether this mode drives an HDR transfer function (PQ or HLG).
    pub const fn is_hdr(self) -> bool {
        matches!(self, Self::Bt2100Pq | Self::Bt2100Hlg)
    }

    /// Short human-readable label for settings controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::SdrNative => "SDR Native",
            Self::Bt2100Pq => "BT.2100 PQ",
            Self::Bt2100Hlg => "BT.2100 HLG",
            Self::Custom => "Custom",
        }
    }
}

impl fmt::Display for ColorMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Tone-mapping operator used by rcomp's color pipeline.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToneMapMode {
    Clip,
    Reinhard,
    #[default]
    Bt2390,
}

impl ToneMapMode {
    /// All tone-mapping operators offered in settings.
    pub const ALL: [Self; 3] = [Self::Clip, Self::Reinhard, Self::Bt2390];

    /// Short human-readable label for settings controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Clip => "Clip",
            Self::Reinhard => "Reinhard",
            Self::Bt2390 => "BT.2390",
        }
    }
}

impl fmt::Display for ToneMapMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Physical wire bit depth per color component.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WireBpc {
    Bpc8 = 8,
    Bpc10 = 10,
    Bpc12 = 12,
}

impl WireBpc {
    /// Wire bit depth as an integer component width.
    pub const fn bits(self) -> u8 {
        self as u8
    }
}

impl fmt::Display for WireBpc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-bit", self.bits())
    }
}

/// Final quantization dither stage reported by rcomp telemetry.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DitherMode {
    #[default]
    None,
    ShaderBlueNoise,
    ShaderTemporal,
    HardwarePipe,
}

impl fmt::Display for DitherMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::None => "None",
            Self::ShaderBlueNoise => "Shader (blue noise)",
            Self::ShaderTemporal => "Shader (temporal)",
            Self::HardwarePipe => "Hardware pipe",
        };
        f.write_str(label)
    }
}

/// Reason rcomp fell back from the requested color mode or bit depth.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FallbackReason {
    RequestedBpcExceedsLinkBudget,
    SinkLacksHdrCapability,
    DriverLacksHdrProperties,
    AtomicCommitFailedRolledBack,
}

impl fmt::Display for FallbackReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::RequestedBpcExceedsLinkBudget => "Requested bit depth exceeds link budget",
            Self::SinkLacksHdrCapability => "Display does not advertise HDR capability",
            Self::DriverLacksHdrProperties => "Driver lacks HDR output properties",
            Self::AtomicCommitFailedRolledBack => "Atomic commit failed and rolled back to SDR",
        };
        f.write_str(text)
    }
}

/// Linux ABI CTA-861.3 static HDR metadata Type 1 payload reported by rcomp.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HdrOutputMetadata {
    /// 0 = Traditional gamma SDR, 2 = PQ (ST 2084), 3 = HLG.
    pub eotf: u8,
    pub display_primaries: [[u16; 2]; 3],
    pub white_point: [u16; 2],
    pub max_display_mastering_luminance: u16,
    pub min_display_mastering_luminance: u16,
    pub max_cll: u16,
    pub max_fall: u16,
}

/// Port-independent monitor identity derived from EDID base block header and
/// text descriptors (`0xFC` name, `0xFF` serial).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorIdentity {
    pub manufacturer: String,
    pub product_code: u16,
    #[serde(default)]
    pub serial_number: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
}

/// CIE 1931 xy chromaticity coordinates for RGB primaries and white point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chromaticities {
    pub red: [f32; 2],
    pub green: [f32; 2],
    pub blue: [f32; 2],
    pub white: [f32; 2],
}

/// Subset of EDID base, CTA-861, and DisplayID capabilities exported in telemetry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdidCapabilities {
    pub supports_bt2020_rgb: bool,
    pub supports_dci_p3: bool,
    pub supports_pq: bool,
    pub supports_hlg: bool,
    pub selectable_rgb_quant_range: bool,
    pub max_bpc: Option<u8>,
    pub native_gamma_centi: Option<u16>,
    pub native_primaries: Option<Chromaticities>,
    pub max_tmds_clock_mhz: u32,
    pub static_hdr_max_nits: Option<u32>,
    pub static_hdr_min_nits_milli: Option<u32>,
    pub static_hdr_max_fall_nits: Option<u32>,
    pub displayid_present: bool,
    pub displayid_max_nits: Option<u32>,
    pub identity: Option<MonitorIdentity>,
}

impl EdidCapabilities {
    /// Resolve the monitor's EDID peak luminance: CTA-861 -> DisplayID -> 1000 nits.
    pub fn effective_peak_nits(&self) -> f32 {
        self.static_hdr_max_nits
            .or(self.displayid_max_nits)
            .map_or(EDID_FALLBACK_PEAK_NITS, |nits| nits as f32)
    }
}

/// Runtime color telemetry reported in `outputs[].color` by rcomp snapshots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorTelemetry {
    pub mode: ColorMode,
    pub effective_wire_bpc: WireBpc,
    pub buffer_bpc: u8,
    pub dither_mode: DitherMode,
    pub luminance_factor: f32,

    /// Normalized brightness, when the compositor reports it.
    #[serde(default)]
    pub brightness: Option<f32>,

    #[serde(default)]
    pub use_edid_defaults: bool,
    #[serde(default)]
    pub hdr_metadata: Option<HdrOutputMetadata>,
    #[serde(default)]
    pub fallback_reason: Option<FallbackReason>,
    #[serde(default)]
    pub edid: EdidCapabilities,
    #[serde(default)]
    pub cache_hits: u64,
    #[serde(default)]
    pub cache_misses: u64,
    #[serde(default)]
    pub metadata_changes: u64,
    #[serde(default)]
    pub atomic_commits: u64,
    #[serde(default)]
    pub rollbacks: u64,
}

/// Saved settings and live telemetry by connector.
pub type OutputColors = BTreeMap<String, (MonitorColorConfig, ColorTelemetry)>;

/// Optional wrapper for decoding `outputs[].color` without failing on older rcomp builds.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct OutputColorSnapshot {
    #[serde(default)]
    pub color: Option<ColorTelemetry>,
}

/// Opt-in per-output Auto-HDR hysteresis configuration (disabled by default).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AutoHdrConfig {
    pub enabled: bool,
    pub enter_debounce_ms: u64,
    pub exit_grace_ms: u64,
}

impl Default for AutoHdrConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            enter_debounce_ms: 500,
            exit_grace_ms: 1500,
        }
    }
}

/// Persistent per-connector color configuration matching `$XDG_CONFIG_HOME/rcomp/color.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorColorConfig {
    pub connector: String,
    #[serde(default)]
    pub mode: ColorMode,
    #[serde(default = "default_sdr_white")]
    pub sdr_white_in_hdr_nits: f32,
    /// `None` uses EDID (`static_hdr_max_nits` -> `displayid_max_nits` -> `1000.0`).
    /// `Some(n)` overrides EDID everywhere in HDR metadata and tone mapping.
    #[serde(default)]
    pub peak_luminance_nits: Option<f32>,
    #[serde(default)]
    pub tone_map: ToneMapMode,
    #[serde(default = "default_night_light")]
    pub night_light_kelvin: u32,
    #[serde(default)]
    pub auto_hdr: AutoHdrConfig,
    /// When true, rcomp temporarily applies EDID defaults for A/B comparison
    /// without clearing the saved overrides above.
    #[serde(default)]
    pub use_edid_defaults: bool,
}

fn default_sdr_white() -> f32 {
    SDR_WHITE_DEFAULT_NITS
}

fn default_night_light() -> u32 {
    NIGHT_LIGHT_DEFAULT_KELVIN
}

impl MonitorColorConfig {
    /// Build a default SDR configuration for the given connector name.
    pub fn for_connector(connector: impl Into<String>) -> Self {
        Self {
            connector: connector.into(),
            mode: ColorMode::SdrNative,
            sdr_white_in_hdr_nits: SDR_WHITE_DEFAULT_NITS,
            peak_luminance_nits: None,
            tone_map: ToneMapMode::Bt2390,
            night_light_kelvin: NIGHT_LIGHT_DEFAULT_KELVIN,
            auto_hdr: AutoHdrConfig::default(),
            use_edid_defaults: false,
        }
    }

    /// Clamp out-of-range fields and return user-visible warning messages.
    pub fn validate_and_clamp(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.sdr_white_in_hdr_nits.is_finite()
            || !(SDR_WHITE_MIN_NITS..=SDR_WHITE_MAX_NITS).contains(&self.sdr_white_in_hdr_nits)
        {
            warnings.push(format!(
                "Clamped SDR white level from {} to {SDR_WHITE_MIN_NITS}–{SDR_WHITE_MAX_NITS} nits",
                self.sdr_white_in_hdr_nits
            ));
            self.sdr_white_in_hdr_nits = self
                .sdr_white_in_hdr_nits
                .clamp(SDR_WHITE_MIN_NITS, SDR_WHITE_MAX_NITS);
            if !self.sdr_white_in_hdr_nits.is_finite() {
                self.sdr_white_in_hdr_nits = SDR_WHITE_DEFAULT_NITS;
            }
        }
        if let Some(peak) = &mut self.peak_luminance_nits
            && (!peak.is_finite() || !(PEAK_MIN_NITS..=PEAK_MAX_NITS).contains(peak))
        {
            warnings.push(format!(
                "Clamped peak luminance from {peak} to {PEAK_MIN_NITS}–{PEAK_MAX_NITS} nits"
            ));
            *peak = peak.clamp(PEAK_MIN_NITS, PEAK_MAX_NITS);
            if !peak.is_finite() {
                *peak = EDID_FALLBACK_PEAK_NITS;
            }
        }
        if !(NIGHT_LIGHT_MIN_KELVIN..=NIGHT_LIGHT_MAX_KELVIN).contains(&self.night_light_kelvin) {
            warnings.push(format!(
                "Clamped night light temperature from {} K to {NIGHT_LIGHT_MIN_KELVIN}–{NIGHT_LIGHT_MAX_KELVIN} K",
                self.night_light_kelvin
            ));
            self.night_light_kelvin = self
                .night_light_kelvin
                .clamp(NIGHT_LIGHT_MIN_KELVIN, NIGHT_LIGHT_MAX_KELVIN);
        }
        warnings
    }

    /// Resolve the active peak luminance in nits, preferring explicit override over EDID.
    pub fn effective_peak_nits(&self, edid: &EdidCapabilities) -> f32 {
        if self.use_edid_defaults {
            edid.effective_peak_nits()
        } else {
            self.peak_luminance_nits
                .unwrap_or_else(|| edid.effective_peak_nits())
        }
    }

    /// Build a live `set_color` IPC payload matching rcomp's `Command::SetColor`.
    pub fn set_color_payload(&self) -> SetColorPayload {
        SetColorPayload {
            connector: self.connector.clone(),
            mode: Some(self.mode),
            sdr_white_nits: Some(self.sdr_white_in_hdr_nits),
            peak_nits: Some(self.peak_luminance_nits),
            tone_map: Some(self.tone_map),
            night_light_kelvin: Some(self.night_light_kelvin),
            auto_hdr_enabled: Some(self.auto_hdr.enabled),
            use_edid_defaults: Some(self.use_edid_defaults),
        }
    }

    /// Build a live payload that updates only the SDR white level.
    pub fn set_sdr_white_payload(connector: &str, nits: f32) -> SetColorPayload {
        let nits = if nits.is_nan() {
            SDR_WHITE_DEFAULT_NITS
        } else {
            nits.clamp(SDR_WHITE_MIN_NITS, SDR_WHITE_MAX_NITS)
        };
        SetColorPayload {
            connector: connector.to_owned(),
            mode: None,
            sdr_white_nits: Some(nits),
            peak_nits: None,
            tone_map: None,
            night_light_kelvin: None,
            auto_hdr_enabled: None,
            use_edid_defaults: None,
        }
    }

    /// Build a live A/B compare toggle payload without modifying saved overrides.
    #[cfg(test)]
    pub fn set_edid_compare_payload(
        connector: impl Into<String>,
        use_edid_defaults: bool,
    ) -> SetColorPayload {
        SetColorPayload {
            connector: connector.into(),
            mode: None,
            sdr_white_nits: None,
            peak_nits: None,
            tone_map: None,
            night_light_kelvin: None,
            auto_hdr_enabled: None,
            use_edid_defaults: Some(use_edid_defaults),
        }
    }

    /// Build a live payload that clears a saved peak override: `peak_nits` is
    /// an explicit JSON `null`, not an omitted field, so rcomp clears it.
    pub fn clear_peak_nits_payload(connector: impl Into<String>) -> SetColorPayload {
        SetColorPayload {
            connector: connector.into(),
            mode: None,
            sdr_white_nits: None,
            peak_nits: Some(None),
            tone_map: None,
            night_light_kelvin: None,
            auto_hdr_enabled: None,
            use_edid_defaults: None,
        }
    }

    /// Build a live night-light temperature payload for rcomp white-point adaptation.
    pub fn set_night_light_payload(connector: impl Into<String>, kelvin: u32) -> SetColorPayload {
        SetColorPayload {
            connector: connector.into(),
            mode: None,
            sdr_white_nits: None,
            peak_nits: None,
            tone_map: None,
            night_light_kelvin: Some(kelvin.clamp(NIGHT_LIGHT_MIN_KELVIN, NIGHT_LIGHT_MAX_KELVIN)),
            auto_hdr_enabled: None,
            use_edid_defaults: None,
        }
    }
}

/// Wire payload for rcomp's `set_color` IPC command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetColorPayload {
    pub connector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ColorMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdr_white_nits: Option<f32>,
    /// Tri-state: outer `None` omits the field; `Some(None)` sends an explicit JSON `null` to clear a saved override; `Some(Some(n))` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_nits: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_map: Option<ToneMapMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_light_kelvin: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_hdr_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_edid_defaults: Option<bool>,
}

/// Wire command envelope for live rcomp color IPC requests.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ColorIpcRequest {
    pub version: u8,
    pub generation: String,
    pub action: u64,
    #[serde(flatten)]
    pub command: ColorIpcCommand,
}

/// Supported live color commands on the rcomp IPC socket.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorIpcCommand {
    SetColor(SetColorPayload),
    ReloadColor,
}

/// Persisted store backing `$XDG_CONFIG_HOME/rcomp/color.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorConfigStore {
    pub monitors: BTreeMap<String, MonitorColorConfig>,
}

impl ColorConfigStore {
    /// Read the compositor's saved settings. A missing file means no saved settings.
    pub async fn load() -> Result<Self> {
        let path = Self::default_path();
        match async_fs::read(&path).await {
            Ok(bytes) => Self::from_json(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Error::custom(format!(
                "Could not read color config {}: {error}",
                path.display()
            ))),
        }
    }

    /// Prefer saved settings so a live fallback does not replace user preferences.
    pub fn config_for(&self, connector: &str, telemetry: &ColorTelemetry) -> MonitorColorConfig {
        let mut config = self.monitors.get(connector).cloned().unwrap_or_else(|| {
            let mut config = MonitorColorConfig::for_connector(connector);
            config.mode = telemetry.mode;
            config.use_edid_defaults = telemetry.use_edid_defaults;
            config
        });
        connector.clone_into(&mut config.connector);
        for warning in config.validate_and_clamp() {
            warn!("Color config {connector}: {warning}");
        }
        config
    }

    /// Resolve `$XDG_CONFIG_HOME/rcomp/color.json` (falling back to `~/.config`).
    fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("rcomp/color.json")
    }

    /// Parse a serialized `color.json` document into a config store.
    fn from_json(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes)
            .map_err(|error| Error::custom(format!("Invalid color config JSON: {error}")))
    }

    /// Serialize the config store as pretty-printed JSON.
    #[cfg(test)]
    fn to_json_pretty(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self)
            .map_err(|error| Error::custom(format!("Failed to serialize color config: {error}")))
    }
}

/// Which backend owns night-light color temperature adaptation.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NightLightBackend {
    /// External `gammastep.service` user unit (Hyprland and non-rcomp backends).
    Gammastep,
    /// rcomp linear-light white-point adaptation via `set_color`.
    Rcomp,
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_services_rcomp_color_output_snapshot_missing_color_field() -> Result<()> {
        // -- Setup
        let json = r#"{}"#;

        // -- Exec
        let parsed: OutputColorSnapshot = serde_json::from_str(json)?;

        // -- Check
        assert_eq!(parsed.color, None);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_output_snapshot_full_telemetry() -> Result<()> {
        // -- Setup
        let json = r#"{
            "color": {
                "mode": "bt2100-pq",
                "effective_wire_bpc": "Bpc10",
                "buffer_bpc": 16,
                "dither_mode": "shader-blue-noise",
                "luminance_factor": 0.0203,
                "use_edid_defaults": true,
                "hdr_metadata": null,
                "fallback_reason": "requested-bpc-exceeds-link-budget",
                "edid": {
                    "supports_bt2020_rgb": true,
                    "supports_dci_p3": true,
                    "supports_pq": true,
                    "supports_hlg": false,
                    "selectable_rgb_quant_range": true,
                    "max_bpc": 10,
                    "native_gamma_centi": 220,
                    "native_primaries": {
                        "red": [0.64, 0.33],
                        "green": [0.30, 0.60],
                        "blue": [0.15, 0.06],
                        "white": [0.3127, 0.329]
                    },
                    "max_tmds_clock_mhz": 600,
                    "static_hdr_max_nits": 1200,
                    "static_hdr_min_nits_milli": 50,
                    "static_hdr_max_fall_nits": 600,
                    "displayid_present": true,
                    "displayid_max_nits": 800,
                    "identity": {
                        "manufacturer": "DEL",
                        "product_code": 41234,
                        "model_name": "U2723QE",
                        "serial_number": "ABC123"
                    }
                },
                "cache_hits": 42,
                "cache_misses": 3,
                "metadata_changes": 2,
                "atomic_commits": 5,
                "rollbacks": 1
            }
        }"#;

        // -- Exec
        let parsed: OutputColorSnapshot = serde_json::from_str(json)?;
        let telemetry = parsed.color.ok_or("Should decode telemetry")?;

        // -- Check
        assert_eq!(telemetry.mode, ColorMode::Bt2100Pq);
        assert_eq!(telemetry.effective_wire_bpc, WireBpc::Bpc10);
        assert_eq!(telemetry.buffer_bpc, 16);
        assert_eq!(telemetry.dither_mode, DitherMode::ShaderBlueNoise);
        assert!(telemetry.use_edid_defaults);
        assert_eq!(
            telemetry.fallback_reason,
            Some(FallbackReason::RequestedBpcExceedsLinkBudget)
        );
        assert_eq!(telemetry.edid.effective_peak_nits(), 1200.0);
        assert_eq!(telemetry.edid.static_hdr_min_nits_milli, Some(50));
        assert_eq!(telemetry.edid.static_hdr_max_fall_nits, Some(600));
        assert_eq!(telemetry.edid.max_tmds_clock_mhz, 600);
        assert!(telemetry.edid.displayid_present);
        assert!(telemetry.edid.native_primaries.is_some());
        let identity = telemetry
            .edid
            .identity
            .as_ref()
            .ok_or("Should decode nested monitor identity")?;
        assert_eq!(identity.manufacturer, "DEL");
        assert_eq!(identity.product_code, 41234);
        assert_eq!(identity.model_name.as_deref(), Some("U2723QE"));
        assert_eq!(identity.serial_number.as_deref(), Some("ABC123"));
        assert_eq!(telemetry.cache_hits, 42);
        assert_eq!(telemetry.rollbacks, 1);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_config_validate_and_clamp_reports_warnings() -> Result<()> {
        // -- Setup
        let mut config = MonitorColorConfig::for_connector("DP-1");
        config.sdr_white_in_hdr_nits = 900.0;
        config.peak_luminance_nits = Some(20.0);
        config.night_light_kelvin = 1000;

        // -- Exec
        let warnings = config.validate_and_clamp();

        // -- Check
        assert_eq!(warnings.len(), 3);
        assert_eq!(config.sdr_white_in_hdr_nits, SDR_WHITE_MAX_NITS);
        assert_eq!(config.peak_luminance_nits, Some(PEAK_MIN_NITS));
        assert_eq!(config.night_light_kelvin, NIGHT_LIGHT_MIN_KELVIN);
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_peak_override_and_edid_compare() -> Result<()> {
        // -- Setup
        let edid = EdidCapabilities {
            static_hdr_max_nits: None,
            displayid_max_nits: Some(650),
            ..Default::default()
        };
        let mut config = MonitorColorConfig::for_connector("DP-1");
        config.peak_luminance_nits = Some(1400.0);

        // -- Check
        assert_eq!(edid.effective_peak_nits(), 650.0);
        assert_eq!(config.effective_peak_nits(&edid), 1400.0);

        // -- Exec: enable EDID A/B compare without clearing saved override.
        config.use_edid_defaults = true;

        // -- Check
        assert_eq!(config.effective_peak_nits(&edid), 650.0);
        assert_eq!(config.peak_luminance_nits, Some(1400.0));
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_ipc_request_serializes_set_and_reload() -> Result<()> {
        // -- Setup
        let set_request = ColorIpcRequest {
            version: 1,
            generation: "gen-1".to_owned(),
            action: 7,
            command: ColorIpcCommand::SetColor(MonitorColorConfig::set_edid_compare_payload(
                "HDMI-A-1", true,
            )),
        };
        let reload_request = ColorIpcRequest {
            version: 1,
            generation: "gen-1".to_owned(),
            action: 8,
            command: ColorIpcCommand::ReloadColor,
        };

        // -- Exec
        let set_json = serde_json::to_value(&set_request)?;
        let reload_json = serde_json::to_value(&reload_request)?;

        // -- Check
        assert_eq!(set_json["set_color"]["connector"], "HDMI-A-1");
        assert_eq!(set_json["set_color"]["use_edid_defaults"], true);
        assert_eq!(
            reload_json.get("reload_color"),
            Some(&serde_json::Value::Null)
        );
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_payload_builders_and_hdr_flag() -> Result<()> {
        // -- Setup
        let mut config = MonitorColorConfig::for_connector("DP-1");
        config.mode = ColorMode::Bt2100Pq;
        config.peak_luminance_nits = Some(1200.0);

        // -- Exec
        let full = config.set_color_payload();
        let night = MonitorColorConfig::set_night_light_payload("DP-1", 500);

        // -- Check
        assert!(ColorMode::Bt2100Pq.is_hdr());
        assert!(ColorMode::Bt2100Hlg.is_hdr());
        assert!(!ColorMode::SdrNative.is_hdr());
        assert_eq!(full.mode, Some(ColorMode::Bt2100Pq));
        assert_eq!(full.peak_nits, Some(Some(1200.0)));
        assert_eq!(night.night_light_kelvin, Some(NIGHT_LIGHT_MIN_KELVIN));
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_set_sdr_white_payload_clamps_and_omits_other_fields() -> Result<()>
    {
        // -- Setup & Fixtures
        let levels = [
            (40.0, SDR_WHITE_MIN_NITS),
            (200.0, 200.0),
            (600.0, SDR_WHITE_MAX_NITS),
            (f32::NAN, SDR_WHITE_DEFAULT_NITS),
        ];

        for (requested, expected) in levels {
            // -- Exec
            let payload = MonitorColorConfig::set_sdr_white_payload("DP-1", requested);
            let json = serde_json::to_value(payload)?;

            // -- Check
            assert_eq!(
                json,
                serde_json::json!({"connector": "DP-1", "sdr_white_nits": expected})
            );
        }
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_peak_nits_null_clears_and_value_sets() -> Result<()> {
        let mut config = MonitorColorConfig::for_connector("DP-1");
        let cleared = serde_json::to_value(config.set_color_payload())?;
        assert_eq!(cleared["peak_nits"], serde_json::Value::Null);
        config.peak_luminance_nits = Some(1200.0);
        let set = serde_json::to_value(config.set_color_payload())?;
        assert_eq!(set["peak_nits"], serde_json::json!(1200.0));
        let clear = serde_json::to_value(MonitorColorConfig::clear_peak_nits_payload("DP-1"))?;
        assert_eq!(
            clear,
            serde_json::json!({"connector": "DP-1", "peak_nits": null})
        );
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_peak_nits_omitted_for_unrelated_payloads() -> Result<()> {
        let night =
            serde_json::to_value(MonitorColorConfig::set_night_light_payload("DP-1", 3000))?;
        assert!(night.get("peak_nits").is_none());
        let sdr = serde_json::to_value(MonitorColorConfig::set_sdr_white_payload("DP-1", 200.0))?;
        assert!(sdr.get("peak_nits").is_none());
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_store_round_trip() -> Result<()> {
        // -- Setup
        let mut store = ColorConfigStore::default();
        let mut config = MonitorColorConfig::for_connector("DP-2");
        config.mode = ColorMode::Bt2100Pq;
        config.peak_luminance_nits = Some(1000.0);
        store.monitors.insert("DP-2".to_owned(), config.clone());

        // -- Exec
        let bytes = store.to_json_pretty()?;
        let loaded = ColorConfigStore::from_json(&bytes)?;

        // -- Check
        assert_eq!(loaded.monitors.get("DP-2"), Some(&config));
        assert!(ColorConfigStore::default_path().ends_with("rcomp/color.json"));
        Ok(())
    }

    #[test]
    fn test_services_rcomp_color_config_for_prefers_saved_settings() -> Result<()> {
        // -- Setup
        let store = ColorConfigStore::from_json(
            br#"{"monitors":{"DP-1":{"connector":"DP-9","mode":"bt2100-pq","sdr_white_in_hdr_nits":900}}}"#,
        )?;
        let telemetry = serde_json::from_str(
            r#"{"mode":"sdr-native","effective_wire_bpc":"Bpc8","buffer_bpc":8,"dither_mode":"none","luminance_factor":1.0}"#,
        )?;

        // -- Exec
        let saved = store.config_for("DP-1", &telemetry);
        let fallback = store.config_for("DP-2", &telemetry);

        // -- Check
        assert_eq!(saved.connector, "DP-1");
        assert_eq!(saved.mode, ColorMode::Bt2100Pq);
        assert_eq!(saved.sdr_white_in_hdr_nits, SDR_WHITE_MAX_NITS);
        assert_eq!(fallback.connector, "DP-2");
        assert_eq!(fallback.mode, telemetry.mode);
        assert_eq!(fallback.sdr_white_in_hdr_nits, SDR_WHITE_DEFAULT_NITS);
        Ok(())
    }
}

// endregion: --- Tests
