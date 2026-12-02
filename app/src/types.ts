export type TransportKind = "ble" | "usb_hid" | "spp";
export type GainLevel = "low" | "high";
export type VolumeSteps = "steps60" | "steps120";
export type UacMode = "uac1" | "uac2";
export type ScreenRotation = "deg0" | "deg90" | "deg180" | "deg270";
export type PeqFilterType = "pk" | "lsc" | "hsc";
export type ButtonSlot =
  | "prev_single"
  | "prev_double"
  | "next_single"
  | "next_double"
  | "wheel_double";
export type DangerAction = "power_off" | "clear_pairing" | "factory_reset";

export type DeviceCommand =
  | { type: "set_volume"; value: number }
  | { type: "set_volume_limit"; limit: number }
  | { type: "set_call_volume"; value: number }
  | { type: "set_tip_volume"; value: number }
  | { type: "set_channel_balance"; db: number }
  | { type: "set_volume_steps"; steps: VolumeSteps }
  | { type: "set_gain"; gain: GainLevel }
  | { type: "set_dac_filter"; id: number }
  | { type: "set_distortion_comp"; h2: number; h3: number }
  | { type: "set_eq_enabled"; enabled: boolean }
  | { type: "set_eq_preset"; id: number }
  | { type: "set_peq_band"; band: PeqBand }
  | { type: "set_master_gain"; gain_db: number }
  | { type: "apply_peq_bands"; master_gain_db: number; bands: PeqBand[] }
  | { type: "reset_eq" }
  | { type: "save_usb_peq" }
  | { type: "set_brightness"; level: number }
  | { type: "set_screen_timeout"; seconds: number }
  | { type: "set_wake_screen_power_only"; power_only: boolean }
  | { type: "set_screen_rotation"; rotation: ScreenRotation }
  | { type: "set_charge_protection"; enabled: boolean }
  | { type: "set_car_mode"; enabled: boolean }
  | { type: "set_uac_mode"; mode: UacMode }
  | { type: "set_bt_multipoint"; enabled: boolean }
  | { type: "set_bt_codecs_mask"; mask: number }
  | { type: "set_idle_power_off"; minutes: number }
  | { type: "set_lockscreen_buttons"; enabled: boolean }
  | { type: "set_button_mapping"; slot: ButtonSlot; action: number }
  | { type: "set_device_name"; name: string };
export type ProtocolFamily =
  | "fiio_gaia_v3_4"
  | "fiio_gaia_v3_1"
  | "fiio_usb_hid"
  | "fiio_gaia_legacy"
  | "qudelix";

export interface DeviceCapabilities {
  supports_ble: boolean;
  supports_usb_hid: boolean;
  has_battery: boolean;
  has_bluetooth_codec: boolean;
  has_usb_audio_stream: boolean;
  has_volume: boolean;
  volume_scales: number[];
  has_volume_limit: boolean;
  has_call_tip_volume: boolean;
  has_channel_balance: boolean;
  has_gain: boolean;
  has_dac_filter: boolean;
  has_distortion_comp: boolean;
  has_eq_switch: boolean;
  peq_switch_on_device: boolean;
  has_peq: boolean;
  peq_bands: number;
  peq_needs_save_to_dac: boolean;
  has_display: boolean;
  has_screen_rotation: boolean;
  has_charge_protection: boolean;
  has_car_mode: boolean;
  has_uac_mode: boolean;
  has_bt_multipoint: boolean;
  has_bt_codec_mask: boolean;
  has_button_mapping: boolean;
  has_device_rename: boolean;
  has_idle_power_off: boolean;
  has_danger_zone: boolean;
}

export interface SupportedDeviceInfo {
  id: string;
  vendor: string;
  model: string;
  ble_protocol: ProtocolFamily | null;
  usb_protocol: ProtocolFamily | null;
  usb_vid: number | null;
  usb_pid: number | null;
  verified_on_hardware: boolean;
}

export interface PeqBand {
  index: number;
  freq_hz: number;
  gain_db: number;
  q: number;
  filter_type: PeqFilterType;
}

export interface PeqProfileData {
  name: string;
  preamp_db: number;
  bands: PeqBand[];
}

export interface HeadphoneProfile {
  id: string;
  name: string;
  master_gain_db: number;
  bands: PeqBand[];
  gain: GainLevel | null;
  dac_filter: number | null;
}

export interface UsbAudioFormat {
  device_name: string;
  sample_rate_hz: number;
  bit_depth: number | null;
  channels: number | null;
}

export interface DeviceSections {
  overview_audio: boolean;
  quick_device_strip: boolean;
  peq_tab: boolean;
  device_tab: boolean;
  display_power_card: boolean;
  audio_card: boolean;
  bt_buttons_card: boolean;
  danger_zone: boolean;
}

export interface DeviceDisplay {
  codec_label: string;
  usb_stream_label: string;
  active_eq_preset_label: string | null;
  dac_filter_name: string | null;
  sections: DeviceSections;
}

export interface ButtonOption {
  id: number;
  label: string;
}

export interface ButtonMappingCatalog {
  prev_single: ButtonOption[];
  prev_double: ButtonOption[];
  next: ButtonOption[];
  wheel_double: ButtonOption[];
}

export interface BleCandidate {
  id: string;
  name: string;
}

export interface BleCompanion {
  candidates: BleCandidate[];
  selected: BleCandidate | null;
  verified: boolean;
  write_confirmed: boolean;
  prompt: { token: number; action: string } | null;
  partial_profile: (Pick<HeadphoneProfile, "id" | "name" | "gain" | "dac_filter"> & { slot: number | null; error?: string }) | null;
}

export interface UsbUnitSession {
  connection: number;
  profile_revision?: number;
  id: string | null;
  deferred: boolean;
  automatic_notice?: string;
}

export interface NamedUsbUnit {
  id: string;
  name: string;
}

export interface InterruptedUsbProfile {
  profile_id: string;
  name: string;
  slot: number;
}

export interface UsbCurveReadback {
  slot: number | null;
  master_gain_db: number | null;
  bands: PeqBand[];
}

export interface DeviceState {
  usb_profile_recoveries?: Record<string, InterruptedUsbProfile>;
  usb_profile_readback?: UsbCurveReadback;
  usb_unit?: UsbUnitSession;
  session_generation?: number;
  connected: boolean;
  stale: boolean;
  driver_id: string | null;
  capabilities: DeviceCapabilities | null;
  transport: TransportKind | null;
  ble_control_linked: boolean;
  ble_companion?: BleCompanion;
  model: string;
  device_name: string | null;
  firmware_version: string | null;
  battery_percent: number | null;
  active_codec: string | { unknown: number } | null;
  usb_audio_format: UsbAudioFormat | null;
  volume: number | null;
  volume_steps: VolumeSteps | null;
  volume_limit: number | null;
  call_volume: number | null;
  tip_volume: number | null;
  channel_balance_db: number | null;
  gain: GainLevel | null;
  dac_filter: number | null;
  distortion_h2: number | null;
  distortion_h3: number | null;
  eq_enabled: boolean | null;
  eq_preset: number | null;
  master_gain_db: number | null;
  peq_bands: PeqBand[];
  brightness: number | null;
  screen_timeout_sec: number | null;
  wake_screen_power_only: boolean | null;
  screen_rotation: ScreenRotation | null;
  charge_protection: boolean | null;
  car_mode: boolean | null;
  uac_mode: UacMode | null;
  bt_multipoint: boolean | null;
  idle_power_off_min: number | null;
  lockscreen_buttons: boolean | null;
  prev_single_action: number | null;
  prev_double_action: number | null;
  next_single_action: number | null;
  next_double_action: number | null;
  wheel_double_action: number | null;
  bt_codecs_mask: number | null;
  bt_codecs_supported_mask: number | null;
  display: DeviceDisplay;
}

export interface NowPlayingInfo {
  title: string;
  artist: string | null;
  album: string | null;
  app: string | null;
  playing: boolean;
}

export interface TraceEntry {
  seq: number;
  timestamp_ms: number;
  transport: TransportKind;
  direction: "tx" | "rx";
  summary: string;
  hex: string;
}

export interface DfuPartition {
  index: number;
  partition_type: number;
  offset: number;
  length: number;
}

export interface DfuReport {
  magic: string;
  header_offset: number;
  file_size: number;
  sha256_hex: string;
  header_id: string | null;
  soc_hint: string | null;
  fiio_version: string | null;
  build_dates: string[];
  partitions: DfuPartition[];
  detected_dsp_codecs: string[];
}

export interface AppSettings {
  auto_switch: boolean;
  close_to_tray: boolean;
  poll_interval_sec: number;
  autostart: boolean;
  show_now_playing: boolean;
  global_shortcuts_enabled: boolean;
  shortcut_toggle_gain: string;
  shortcut_cycle_profile: string;
  auto_profile_ble_id: string | null;
  auto_profile_usb_id: string | null;
  usb_profile_suggestion: string | null;
  automatic_usb_profiles: Record<string, string>;
  named_usb_units: NamedUsbUnit[];
  usb_profile_slots: Record<string, Record<string, number>>;
  protocol_inspector_enabled: boolean;
}

export interface DeviceCatalog {
  driver_id: string;
  dac_filters: { id: number; name: string }[];
  eq_presets: { id: number; label: string; custom: boolean }[];
  bt_codec_bits: { bit: number; label: string }[];
  button_options: ButtonMappingCatalog;
  default_flat_bands: PeqBand[];
  supported_devices: SupportedDeviceInfo[];
}

export const EMPTY_CATALOG: DeviceCatalog = {
  driver_id: "fiio-btr17",
  dac_filters: [],
  eq_presets: [],
  bt_codec_bits: [],
  button_options: {
    prev_single: [],
    prev_double: [],
    next: [],
    wheel_double: [],
  },
  default_flat_bands: [],
  supported_devices: [],
};

export const DEFAULT_SECTIONS: DeviceSections = {
  overview_audio: true,
  quick_device_strip: false,
  peq_tab: true,
  device_tab: true,
  display_power_card: true,
  audio_card: true,
  bt_buttons_card: true,
  danger_zone: true,
};

export const EMPTY_STATE: DeviceState = {
  connected: false,
  stale: false,
  driver_id: null,
  capabilities: null,
  transport: null,
  ble_control_linked: false,
  model: "No device",
  device_name: null,
  firmware_version: null,
  battery_percent: null,
  active_codec: null,
  usb_audio_format: null,
  volume: null,
  volume_steps: null,
  volume_limit: null,
  call_volume: null,
  tip_volume: null,
  channel_balance_db: null,
  gain: null,
  dac_filter: null,
  distortion_h2: null,
  distortion_h3: null,
  eq_enabled: null,
  eq_preset: null,
  master_gain_db: null,
  peq_bands: [],
  brightness: null,
  screen_timeout_sec: null,
  wake_screen_power_only: null,
  screen_rotation: null,
  charge_protection: null,
  car_mode: null,
  uac_mode: null,
  bt_multipoint: null,
  idle_power_off_min: null,
  lockscreen_buttons: null,
  prev_single_action: null,
  prev_double_action: null,
  next_single_action: null,
  next_double_action: null,
  wheel_double_action: null,
  bt_codecs_mask: null,
  bt_codecs_supported_mask: null,
  display: {
    codec_label: "—",
    usb_stream_label: "USB Audio",
    active_eq_preset_label: null,
    dac_filter_name: null,
    sections: DEFAULT_SECTIONS,
  },
};

export const DEFAULT_SETTINGS: AppSettings = {
  auto_switch: true,
  close_to_tray: true,
  poll_interval_sec: 4,
  autostart: false,
  show_now_playing: true,
  global_shortcuts_enabled: false,
  shortcut_toggle_gain: "CmdOrCtrl+Shift+G",
  shortcut_cycle_profile: "CmdOrCtrl+Shift+E",
  auto_profile_ble_id: null,
  auto_profile_usb_id: null,
  usb_profile_suggestion: null,
  automatic_usb_profiles: {},
  named_usb_units: [],
  usb_profile_slots: {},
  protocol_inspector_enabled: false,
};

export function flatBandsFromCatalog(catalog: DeviceCatalog): PeqBand[] {
  return catalog.default_flat_bands.map((b) => ({ ...b }));
}
