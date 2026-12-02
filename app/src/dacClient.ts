import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type {
  AppSettings,
  DangerAction,
  DeviceCatalog,
  DeviceCommand,
  DeviceState,
  DfuReport,
  HeadphoneProfile,
  NowPlayingInfo,
  PeqProfileData,
  PeqBand,
  TraceEntry,
} from "./types";

export type ConnectMode = "auto" | "ble" | "usb";

export type UsbUnitChoice = { type: "select"; id: string; profile_id?: string } | { type: "add"; name: string } | { type: "later" };

export interface UsbSlotChoice {
  connection: number;
  unit_id: string;
  slot: number;
  previous_profile_id: string | null;
  automatic?: boolean;
}

export interface PeqTarget {
  generation: number;
  profile_revision?: number | null;
  preset: number | null;
}

export type ProfileFeedback =
  | { type: "choose_slot"; profile: HeadphoneProfile; connection: number; unit_id: string; target: PeqTarget }
  | { type: "applied"; profile: HeadphoneProfile; state: DeviceState }
  | { type: "failed"; message: string };

export interface UsbSlotCurve {
  slot: number;
  master_gain_db: number;
  bands: PeqBand[];
}

export type UsbSlotAction = "save" | "reapply";
export type UsbSlotResult =
  | { status: "save_sent" | "reapplied" }
  | { status: "curve_changed"; curve: UsbSlotCurve };

/**
 * Typed frontend seam isolating all Tauri IPC calls and event subscriptions.
 * Production uses `createTauriDacClient()`; Vitest tests inject an in-memory adapter.
 */
export interface DacClient {
  getCatalog(): Promise<DeviceCatalog>;
  getState(): Promise<DeviceState>;
  getAppSettings(): Promise<AppSettings>;
  setAppSettings(settings: AppSettings): Promise<AppSettings>;
  connectDevice(mode: ConnectMode): Promise<DeviceState>;
  disconnectDevice(): Promise<DeviceState>;
  refreshState(): Promise<DeviceState>;
  setAutomaticUsbProfile(connection: number, unitId: string, profileId: string | null): Promise<AppSettings>;
  chooseUsbUnit(connection: number, choice: UsbUnitChoice): Promise<DeviceState>;
  discoverBle(generation: number, selection: string | null): Promise<DeviceState>;
  answerBlePrompt(generation: number, token: number, id: string, allow: boolean): Promise<void>;
  editUsbSlot(curve: UsbSlotCurve, action: UsbSlotAction, target: PeqTarget): Promise<UsbSlotResult>;
  executeCommand(command: DeviceCommand, target?: PeqTarget): Promise<DeviceState>;
  dangerAction(action: DangerAction, confirmToken: "CONFIRM"): Promise<DeviceState>;
  listProfiles(): Promise<HeadphoneProfile[]>;
  saveProfile(profile: HeadphoneProfile): Promise<HeadphoneProfile[]>;
  deleteProfile(id: string): Promise<HeadphoneProfile[]>;
  completeProfileSettings(target: PeqTarget, profileId: string): Promise<DeviceState>;
  applyProfile(profile: HeadphoneProfile, target?: PeqTarget, choice?: UsbSlotChoice): Promise<DeviceState>;
  parseAutoEq(text: string, name: string): Promise<PeqProfileData>;
  exportAutoEq(profile: PeqProfileData): Promise<string>;
  parsePeqJson(json: string, name: string): Promise<PeqProfileData>;
  exportPeqJson(profile: PeqProfileData): Promise<string>;
  getNowPlaying(): Promise<NowPlayingInfo | null>;
  getProtocolTrace(): Promise<TraceEntry[]>;
  clearProtocolTrace(): Promise<void>;
  exportProtocolTrace(): Promise<string>;
  inspectDfuBytes(bytes: number[]): Promise<DfuReport>;
  takeProfileFeedback(): Promise<ProfileFeedback[]>;
  onProfileFeedback(cb: () => void): Promise<() => void>;
  onDeviceState(cb: (state: DeviceState) => void): Promise<() => void>;
  onAppSettings(cb: (settings: AppSettings) => void): Promise<() => void>;
  onNowPlaying(cb: (info: NowPlayingInfo | null) => void): Promise<() => void>;
  onProtocolTrace(cb: (entry: TraceEntry) => void): Promise<() => void>;
}

export function createTauriDacClient(): DacClient {
  return {
    getCatalog: () => invoke<DeviceCatalog>("get_catalog"),
    getState: () => invoke<DeviceState>("get_state"),
    getAppSettings: () => invoke<AppSettings>("get_app_settings"),
    setAppSettings: (settings) => invoke<AppSettings>("set_app_settings", { settings }),
    connectDevice: (mode) => invoke<DeviceState>("connect_device", { mode }),
    disconnectDevice: () => invoke<DeviceState>("disconnect_device"),
    setAutomaticUsbProfile: (connection, unitId, profileId) => invoke("set_automatic_usb_profile", { connection, unitId, profileId }),
    chooseUsbUnit: (connection, choice) => invoke("choose_usb_unit", { connection, choice }),
    discoverBle: (generation, selection) => invoke("discover_ble", { generation, selection }),
    answerBlePrompt: (generation, token, id, allow) => invoke("answer_ble_prompt", { generation, token, id, allow }),
    refreshState: () => invoke<DeviceState>("refresh_state"),
    editUsbSlot: (curve, action, target) => invoke("edit_usb_slot", { curve, action, target }),
    executeCommand: (command, target) => invoke<DeviceState>("execute_device_command", { command, target }),
    dangerAction: (action, confirmToken) =>
      invoke<DeviceState>("danger_action", { action, confirmToken }),
    listProfiles: () => invoke<HeadphoneProfile[]>("list_profiles"),
    saveProfile: (profile) => invoke<HeadphoneProfile[]>("save_profile", { profile }),
    deleteProfile: (id) => invoke<HeadphoneProfile[]>("delete_profile", { id }),
    completeProfileSettings: (target, profileId) => invoke<DeviceState>("complete_profile_settings", { target, profileId }),
    applyProfile: (profile, target, choice) => invoke<DeviceState>("apply_profile", { profile, target, choice }),
    parseAutoEq: (text, name) => invoke<PeqProfileData>("parse_autoeq_text", { text, name }),
    exportAutoEq: (profile) => invoke<string>("export_autoeq_text", { profile }),
    parsePeqJson: (json, name) => invoke<PeqProfileData>("parse_peq_json_text", { json, name }),
    exportPeqJson: (profile) => invoke<string>("export_peq_json_text", { profile }),
    getNowPlaying: () => invoke<NowPlayingInfo | null>("get_now_playing"),
    getProtocolTrace: () => invoke<TraceEntry[]>("get_protocol_trace"),
    clearProtocolTrace: () => invoke<void>("clear_protocol_trace"),
    exportProtocolTrace: () => invoke<string>("export_protocol_trace"),
    inspectDfuBytes: (bytes) => invoke<DfuReport>("inspect_dfu_bytes", { bytes }),
    takeProfileFeedback: () => invoke("take_profile_feedback"),
    onProfileFeedback: (cb) => listen("profile-feedback", cb),
    onDeviceState: (cb) => listen<DeviceState>("device-state", (e) => cb(e.payload)),
    onAppSettings: (cb) => listen<AppSettings>("app-settings", (e) => cb(e.payload)),
    onNowPlaying: (cb) => listen<NowPlayingInfo | null>("now-playing", (e) => cb(e.payload)),
    onProtocolTrace: (cb) => listen<TraceEntry>("protocol-trace", (e) => cb(e.payload)),
  };
}

export const tauriDacClient: DacClient = createTauriDacClient();

export function downloadTextFile(
  filename: string,
  content: string,
  mime = "text/plain;charset=utf-8",
) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}
