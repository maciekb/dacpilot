export type TransportKind = "ble" | "usb_hid" | "spp";
export type GainLevel = "low" | "high";
export type VolumeSteps = "steps60" | "steps120";
export type UacMode = "uac1" | "uac2";
export type ScreenRotation = "deg0" | "deg90" | "deg180" | "deg270";
export type PeqFilterType = "pk" | "lsc" | "hsc";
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

export interface DeviceState {
  connected: boolean;
  stale: boolean;
  driver_id: string | null;
  capabilities: DeviceCapabilities | null;
  transport: TransportKind | null;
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
  protocol_inspector_enabled: boolean;
}

export interface StaticCatalog {
  dac_filters: { id: number; name: string }[];
  eq_presets: { id: number; label: string; custom: boolean }[];
  bt_codec_bits: { bit: number; label: string }[];
  supported_devices: SupportedDeviceInfo[];
}

export const EMPTY_STATE: DeviceState = {
  connected: false,
  stale: false,
  driver_id: null,
  capabilities: null,
  transport: null,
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
  protocol_inspector_enabled: false,
};

export const BTR17_DEFAULT_FREQS = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000] as const;

export function makeFlatBands(): PeqBand[] {
  return BTR17_DEFAULT_FREQS.map((freq_hz, index) => ({
    index,
    freq_hz,
    gain_db: 0,
    q: 0.71,
    filter_type: "pk",
  }));
}
