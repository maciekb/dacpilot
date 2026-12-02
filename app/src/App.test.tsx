import { useState, type ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

import { PeqEditor, type UsbSlotDrafts } from "./PeqEditor";
import { App } from "./App";
import type { DacClient, PeqTarget, ProfileFeedback, UsbSlotAction, UsbSlotCurve, UsbSlotResult, UsbUnitChoice } from "./dacClient";
import {
  DEFAULT_SETTINGS,
  EMPTY_CATALOG,
  EMPTY_STATE,
  type AppSettings,
  type DangerAction,
  type DeviceCapabilities,
  type DeviceCatalog,
  type DeviceCommand,
  type DeviceState,
  type HeadphoneProfile,
} from "./types";

afterEach(() => {
  cleanup();
});

function makeBleCapabilities(): DeviceCapabilities {
  return {
    supports_ble: true,
    supports_usb_hid: true,
    has_battery: true,
    has_bluetooth_codec: true,
    has_usb_audio_stream: false,
    has_volume: true,
    volume_scales: [60, 120],
    has_volume_limit: true,
    has_call_tip_volume: true,
    has_channel_balance: true,
    has_gain: true,
    has_dac_filter: true,
    has_distortion_comp: true,
    has_eq_switch: true,
    peq_switch_on_device: false,
    has_peq: true,
    peq_bands: 10,
    peq_needs_save_to_dac: false,
    has_display: true,
    has_screen_rotation: true,
    has_charge_protection: true,
    has_car_mode: true,
    has_uac_mode: true,
    has_bt_multipoint: true,
    has_bt_codec_mask: true,
    has_button_mapping: true,
    has_device_rename: true,
    has_idle_power_off: true,
    has_danger_zone: true,
  };
}

function makeUsbCapabilities(): DeviceCapabilities {
  return {
    ...makeBleCapabilities(),
    has_battery: false,
    has_bluetooth_codec: false,
    has_usb_audio_stream: true,
    has_volume: false,
    volume_scales: [],
    has_volume_limit: false,
    has_call_tip_volume: false,
    has_channel_balance: false,
    has_gain: false,
    has_dac_filter: false,
    has_distortion_comp: false,
    has_eq_switch: false,
    peq_switch_on_device: true,
    peq_needs_save_to_dac: true,
    has_display: false,
    has_screen_rotation: false,
    has_charge_protection: false,
    has_car_mode: false,
    has_uac_mode: false,
    has_bt_multipoint: false,
    has_bt_codec_mask: false,
    has_button_mapping: false,
    has_device_rename: false,
    has_idle_power_off: false,
    has_danger_zone: false,
  };
}

function makeTestCatalog(): DeviceCatalog {
  return {
    ...EMPTY_CATALOG,
    dac_filters: [
      { id: 0, name: "Minimum phase" },
      { id: 2, name: "Fast-linear phase" },
    ],
    eq_presets: [
      { id: 0, label: "Jazz", custom: false },
      { id: 2, label: "Rock", custom: false },
      { id: 160, label: "USER1", custom: true },
      { id: 240, label: "Bypass", custom: false },
    ],
    default_flat_bands: Array.from({ length: 10 }, (_, index) => ({
      index,
      freq_hz: 32 * Math.pow(2, index),
      gain_db: 0,
      q: 0.71,
      filter_type: "pk" as const,
    })),
  };
}

class FakeDacClient implements DacClient {
  state: DeviceState;
  settings: AppSettings = { ...DEFAULT_SETTINGS };
  catalog: DeviceCatalog = makeTestCatalog();
  profiles: HeadphoneProfile[] = [];
  commands: DeviceCommand[] = [];
  dangers: { action: DangerAction; confirmToken: "CONFIRM" }[] = [];

  constructor(initialState: DeviceState) {
    this.state = initialState;
  }

  async getCatalog() {
    return this.catalog;
  }
  async getState() {
    return this.state;
  }
  async getAppSettings() {
    return this.settings;
  }
  async setAppSettings(next: AppSettings) {
    this.settings = next;
    return next;
  }
  async connectDevice() {
    return this.state;
  }
  async disconnectDevice() {
    this.state = { ...EMPTY_STATE };
    return this.state;
  }
  setAutomaticUsbProfile = vi.fn(async () => this.settings);
  chooseUsbUnit = vi.fn(async (connection: number, choice: UsbUnitChoice) => {
    let id = choice.type === "select" ? choice.id : null;
    if (choice.type === "add") {
      id = "local:1";
      this.settings = { ...this.settings, named_usb_units: [...this.settings.named_usb_units, { id, name: choice.name }] };
      this.settingsListener?.(this.settings);
    }
    this.state = { ...this.state, usb_unit: { connection, deferred: choice.type === "later", id } };
    return this.state;
  });
  discoverBle = vi.fn(async (_generation: number, _selection: string | null) => this.state);
  answerBlePrompt = vi.fn(async (_generation: number, _token: number, _id: string, _allow: boolean) => {});
  completeProfileSettings = vi.fn(async () => this.state);
  async refreshState() {
    return this.state;
  }
  async executeCommand(command: DeviceCommand) {
    this.commands.push(command);
    if (command.type === "set_gain") {
      this.state = { ...this.state, gain: command.gain };
    } else if (command.type === "set_eq_enabled") {
      this.state = { ...this.state, eq_enabled: command.enabled };
    } else if (command.type === "set_eq_preset") {
      this.state = { ...this.state, eq_preset: command.id };
    }
    return this.state;
  }
  async editUsbSlot(_curve: UsbSlotCurve, _action: UsbSlotAction, _target: PeqTarget): Promise<UsbSlotResult> { return { status: "save_sent" }; }
  async dangerAction(action: DangerAction, confirmToken: "CONFIRM") {
    this.dangers.push({ action, confirmToken });
    return this.state;
  }
  async listProfiles() {
    return this.profiles;
  }
  async saveProfile(profile: HeadphoneProfile) {
    this.profiles = [...this.profiles, profile];
    return this.profiles;
  }
  async deleteProfile(id: string) {
    this.profiles = this.profiles.filter((p) => p.id !== id);
    return this.profiles;
  }
  async applyProfile() {
    return this.state;
  }
  async parseAutoEq(): Promise<never> {
    throw new Error("not used");
  }
  async exportAutoEq() {
    return "";
  }
  async parsePeqJson(): Promise<never> {
    throw new Error("not used");
  }
  async exportPeqJson() {
    return "{}";
  }
  async getNowPlaying() {
    return null;
  }
  async getProtocolTrace() {
    return [];
  }
  async clearProtocolTrace() {}
  async exportProtocolTrace() {
    return "";
  }
  async inspectDfuBytes(): Promise<never> {
    throw new Error("not used");
  }
  profileFeedback: ProfileFeedback[] = [];
  profileListener?: () => void;
  async onProfileFeedback(listener: () => void) {
    this.profileListener = listener;
    return () => { this.profileListener = undefined; };
  }
  async takeProfileFeedback() {
    return this.profileFeedback.splice(0);
  }
  async onDeviceState() {
    return () => {};
  }
  settingsListener?: (settings: AppSettings) => void;
  async onAppSettings(listener: (settings: AppSettings) => void) {
    this.settingsListener = listener;
    return () => { this.settingsListener = undefined; };
  }
  async onNowPlaying() {
    return () => {};
  }
  async onProtocolTrace() {
    return () => {};
  }
}

describe("App over DacClient seam", () => {
  it("selects a BLE source by full ID and answers only the current session prompt", async () => {
    const first = { name: "BTR17", id: "host-12345678" };
    const second = { name: "BTR17", id: "host-87654321" };
    const initial: DeviceState = {
      ...EMPTY_STATE, connected: true, transport: "usb_hid", session_generation: 9,
      driver_id: "fiio-btr17", model: "FiiO BTR17", ble_control_linked: true,
      capabilities: makeBleCapabilities(),
      ble_companion: { candidates: [first, second], selected: first, verified: false,
        write_confirmed: false, prompt: null, partial_profile: null },
    };
    const client = new FakeDacClient(initial);
    const view = render(<App client={client} />);
    expect(await screen.findByText("BLE · matched by model")).toBeTruthy();
    expect(screen.getByText("Read only")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Read from BTR17 · 87654321" }));
    expect(client.discoverBle).toHaveBeenCalledWith(9, second.id);
    view.unmount();

    client.state = { ...initial, ble_companion: { ...initial.ble_companion!,
      prompt: { token: 17, action: "set volume to 22" } } };
    render(<App client={client} />);
    expect(await screen.findByRole("dialog", { name: /BTR17 · 12345678/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(client.answerBlePrompt).toHaveBeenCalledWith(9, 17, first.id, false);
    fireEvent.click(screen.getByRole("button", { name: "Enable control and set volume to 22" }));
    expect(client.answerBlePrompt).toHaveBeenCalledWith(9, 17, first.id, true);
    expect(client.commands).toHaveLength(0);
  });

  it("shows only the connected unit's recovery readback and retries explicitly", async () => {
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, transport: "usb_hid", driver_id: "fiio-btr17",
      capabilities: makeUsbCapabilities(), session_generation: 9, eq_preset: 162,
      usb_unit: { connection: 9, id: "local:2", deferred: false },
      usb_profile_recoveries: { "local:1": { name: "IE 600", profile_id: "ie", slot: 162 } },
      usb_profile_readback: { slot: 162, master_gain_db: -1.5, bands: makeTestCatalog().default_flat_bands.slice(0, 3) },
    });
    client.settings = { ...DEFAULT_SETTINGS, named_usb_units: [{ id: "local:1", name: "Home" }],
      automatic_usb_profiles: { "local:1": "ie" }, usb_profile_slots: { "local:1": { ie: 162 } } };
    client.profiles = [{ id: "ie", name: "IE 600", gain: null, dac_filter: null,
      master_gain_db: -2, bands: makeTestCatalog().default_flat_bands }];
    const apply = vi.spyOn(client, "applyProfile");
    const office = render(<App client={client} />);
    await screen.findByText("BTR17 identified");
    expect(screen.queryByText(/application interrupted/i)).toBeNull();
    office.unmount();
    client.state.usb_unit = { connection: 9, id: null, deferred: false };
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("button", { name: "Use Home" }));
    expect(client.chooseUsbUnit).toHaveBeenCalledWith(9, { type: "select", id: "local:1", profile_id: undefined });
    expect(await screen.findByText(/IE 600 application interrupted/i)).toBeTruthy();
    expect(screen.getByText(/incomplete read.*3 of 10 bands/i)).toBeTruthy();
    expect(screen.getByText(/Preamp.*-1.5 dB/i)).toBeTruthy();
    expect(screen.queryByText(/Active curve verified/i)).toBeNull();
    expect(apply).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Reapply IE 600 to USER3" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith(
      expect.objectContaining({ id: "ie" }), { generation: 9, preset: 162 }, undefined,
    ));
  });

  it("adds a named BTR17 and prompts again on USB reconnect", async () => {
    const usb: DeviceState = {
      ...EMPTY_STATE, connected: true, transport: "usb_hid", driver_id: "fiio-btr17",
      model: "FiiO BTR17", capabilities: makeUsbCapabilities(),
      usb_unit: { connection: 7, id: null, deferred: false },
    };
    const client = new FakeDacClient(usb);
    render(<App client={client} />);
    const add = await screen.findByRole("button", { name: "Add and use unit" });
    expect((add as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByRole("textbox", { name: "New BTR17 name" }), { target: { value: "Home BTR17" } });
    fireEvent.click(add);
    expect(await screen.findByText("Connected unit: Home BTR17")).toBeTruthy();
    expect(client.chooseUsbUnit).toHaveBeenLastCalledWith(7, { type: "add", name: "Home BTR17" });
    fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    const connect = await screen.findByRole("button", { name: "USB" });
    client.connectDevice = async () => ({ ...usb, usb_unit: { connection: 9, deferred: false, id: null } });
    fireEvent.click(connect);
    expect(await screen.findByRole("button", { name: "Use Home BTR17" })).toBeTruthy();
    expect(screen.queryByText("Connected unit: Home BTR17")).toBeNull();
    expect(client.commands).toHaveLength(0);
  });

  it("can defer identification, use the preset control, and return to choose the connected BTR17", async () => {
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, transport: "usb_hid", driver_id: "fiio-btr17",
      model: "FiiO BTR17", capabilities: makeUsbCapabilities(), eq_preset: 160, eq_enabled: true,
      usb_unit: { connection: 7, id: null, deferred: false },
    });
    client.settings.named_usb_units = [
      { id: "local:1", name: "Home BTR17" }, { id: "local:2", name: "Office BTR17" },
    ];
    client.settings.automatic_usb_profiles = { "local:2": "hd" };
    client.settings.usb_profile_slots = { "local:2": { hd: 163 } };
    client.profiles = [{ id: "hd", name: "HD 6XX", master_gain_db: -2, bands: [], gain: null, dac_filter: null }];
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("button", { name: "Later" }));
    const reopen = await screen.findByRole("button", { name: "Choose BTR17 unit" });
    expect(screen.queryByRole("button", { name: "Use Home BTR17" })).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "USB PEQ Preset" }), { target: { value: "2" } });
    await waitFor(() => expect(client.commands).toEqual([{ type: "set_eq_preset", id: 2 }]));
    fireEvent.click(reopen);
    fireEvent.click(await screen.findByRole("button", { name: "Use Office BTR17 and apply HD 6XX" }));
    expect(await screen.findByText("Connected unit: Office BTR17")).toBeTruthy();
    expect(client.chooseUsbUnit).toHaveBeenLastCalledWith(7, { type: "select", id: "local:2", profile_id: "hd" });
  });

  it("offers the old USB profile on the chosen unit and asks for its USER slot before applying", async () => {
    const client = new FakeDacClient({ ...EMPTY_STATE, connected: true, driver_id: "fiio-btr17",
      transport: "usb_hid", session_generation: 7, eq_preset: 0, eq_enabled: true,
      capabilities: makeUsbCapabilities(), usb_unit: { connection: 7, id: "local:1", deferred: false } });
    client.settings = { ...client.settings, named_usb_units: [{ id: "local:1", name: "Home BTR17" }],
      usb_profile_suggestion: "ie" };
    client.profiles = [{ id: "ie", name: "IE 600", master_gain_db: -2, bands: [], gain: null, dac_filter: null }];
    const apply = vi.spyOn(client, "applyProfile");
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("button", { name: "Set up IE 600 on Home BTR17" }));
    expect(apply).not.toHaveBeenCalled();
    const dialog = await screen.findByRole("dialog", { name: /IE 600/ });
    fireEvent.click(within(dialog).getByRole("button", { name: "Set as automatic and apply IE 600 to USER1" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith(client.profiles[0],
      { generation: 7, preset: 0 }, { connection: 7, unit_id: "local:1", slot: 160, previous_profile_id: null, automatic: true }));
  });

  it("explains USER slot replacement, cancels without applying, and confirms a named transfer", async () => {
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, driver_id: "fiio-btr17", transport: "usb_hid",
      capabilities: makeUsbCapabilities(), session_generation: 7, eq_preset: 0, eq_enabled: true,
      display: { ...EMPTY_STATE.display, sections: { ...EMPTY_STATE.display.sections, peq_tab: true } },
      usb_unit: { connection: 7, id: "local:1", deferred: false },
    });
    client.settings = { ...client.settings, named_usb_units: [{ id: "local:1", name: "Home BTR17" }],
      usb_profile_slots: { "local:1": { ie: 162 } } };
    const hd = { id: "hd", name: "HD 6XX", master_gain_db: -2, bands: [], gain: null, dac_filter: null };
    client.profiles = [hd, { ...hd, id: "ie", name: "IE 600" }];
    client.catalog.eq_presets.push({ id: 162, label: "USER3", custom: true });
    const apply = vi.spyOn(client, "applyProfile");
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("button", { name: "HD 6XX" }));
    expect(await screen.findByRole("dialog", { name: /HD 6XX/ })).toBeTruthy();
    expect(screen.getByText(/unassigned slot may already contain a curve/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(apply).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("tab", { name: "Equalizer" }));
    fireEvent.click(await screen.findByRole("button", { name: "HD 6XX" }));
    fireEvent.change(await screen.findByRole("combobox", { name: "USER slot" }), { target: { value: "162" } });
    expect(screen.getByText(/replace the active curve in USER3/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Transfer USER3 from IE 600 and apply HD 6XX" }));
    await waitFor(() => expect(apply).toHaveBeenCalledWith(hd, { generation: 7, preset: 0 },
      { connection: 7, unit_id: "local:1", slot: 162, previous_profile_id: "ie" }));
    expect(client.commands).toEqual([]);
  });

  it("shows a native profile request in the same slot picker and leaves the playing curve on cancel", async () => {
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, driver_id: "fiio-btr17", transport: "usb_hid",
      capabilities: makeUsbCapabilities(), session_generation: 7, eq_preset: 162, eq_enabled: true,
      master_gain_db: -2, peq_bands: makeTestCatalog().default_flat_bands,
      usb_unit: { connection: 7, id: "local:1", deferred: false },
    });
    const hd = { id: "hd", name: "HD 6XX", master_gain_db: -4, bands: [], gain: null, dac_filter: null };
    const ie = { ...hd, id: "ie", name: "IE 600" };
    client.profiles = [ie, hd];
    client.settings = { ...client.settings, usb_profile_slots: { "local:1": { ie: 162 } } };
    client.profileFeedback.push({ type: "applied", profile: ie, state: client.state });
    const apply = vi.spyOn(client, "applyProfile");
    render(<App client={client} />);
    await screen.findByText("Applied IE 600 to USER3. Active curve verified.");
    act(() => {
      client.profileFeedback.push({ type: "choose_slot", profile: hd, connection: 7, unit_id: "local:1",
        target: { generation: 7, preset: 162 } });
      client.profileListener?.();
    });
    await screen.findByRole("dialog", { name: /HD 6XX/ });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Applied IE 600 to USER3. Active curve verified.")).toBeTruthy();
    expect(apply).not.toHaveBeenCalled();
    expect(client.commands).toEqual([]);

    act(() => {
      client.profileFeedback.push({ type: "failed", message: "Enable EQ on the BTR17 and retry." });
      client.profileListener?.();
    });
    await screen.findByText("Enable EQ on the BTR17 and retry.");
    expect(apply).not.toHaveBeenCalled();
  });

  it.each(["applied", "partial", "skipped", "unchanged", "failed"])("keeps the correct USER1 draft when identification is %s", async (outcome) => {
    const bands = makeTestCatalog().default_flat_bands;
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, driver_id: "fiio-btr17", transport: "usb_hid",
      capabilities: makeUsbCapabilities(), session_generation: 1, eq_preset: 160, eq_enabled: true,
      peq_bands: bands, master_gain_db: 0,
      display: { ...EMPTY_STATE.display, sections: { ...EMPTY_STATE.display.sections, peq_tab: true } },
      usb_unit: { connection: 1, id: null, deferred: true, profile_revision: 3 },
    });
    client.settings = { ...client.settings, named_usb_units: [{ id: "local:1", name: "Home BTR17" }],
      usb_profile_slots: { "local:1": { ie: 160 } }, automatic_usb_profiles: { "local:1": "ie" } };
    client.profiles = [{ id: "ie", name: "IE 600", master_gain_db: -2, bands, gain: null, dac_filter: null }];
    const verified = outcome === "applied" || outcome === "partial";
    client.chooseUsbUnit.mockImplementation(async () => {
      if (outcome === "failed") throw Error("USB read failed");
      return { ...client.state, master_gain_db: verified ? -2 : 0,
        ble_companion: outcome === "partial" ? { candidates: [], selected: null, verified: true, write_confirmed: false,
          prompt: null, partial_profile: { slot: 160, id: "ie", name: "IE 600", gain: null, dac_filter: 3, error: "Filter write failed" } } : undefined,
        usb_unit: { connection: 1, id: "local:1", deferred: false, profile_revision: verified ? 4 : 3,
          automatic_notice: outcome === "skipped" ? "Skipped" : undefined } };
    });
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("tab", { name: "Equalizer" }));
    const preamp = screen.getByLabelText("Master Gain Preamp") as HTMLInputElement;
    fireEvent.change(preamp, { target: { value: "-4" } });
    fireEvent.click(screen.getByRole("button", { name: "Choose BTR17 unit" }));
    fireEvent.click(screen.getByRole("button", { name: "Use Home BTR17 and apply IE 600" }));
    await screen.findByText(outcome === "failed" ? /USB read failed/ : "Connected unit: Home BTR17");
    expect(preamp.value).toBe(verified ? "-2" : "-4");
    if (outcome === "partial") expect(screen.getByRole("alert").textContent).toContain("Filter write failed");
  });

  it.each(["complete", "partial", "native partial"])("saves the verified USB curve after a %s profile application", async (outcome) => {
    const bands = makeTestCatalog().default_flat_bands;
    const client = new FakeDacClient({
      ...EMPTY_STATE, connected: true, driver_id: "fiio-btr17", transport: "usb_hid",
      capabilities: makeUsbCapabilities(), session_generation: 1, eq_preset: 160, eq_enabled: true,
      peq_bands: bands, master_gain_db: 0,
      display: { ...EMPTY_STATE.display, sections: { ...EMPTY_STATE.display.sections, peq_tab: true } },
      usb_unit: { connection: 1, id: "local:1", deferred: false, profile_revision: 3 },
    });
    client.settings = { ...client.settings, usb_profile_slots: { "local:1": { ie: 160 } } };
    client.profiles = [{ id: "ie", name: "IE 600", master_gain_db: -2, bands, gain: null, dac_filter: null }];
    const slotLabel = outcome === "complete" ? "Studio" : "USER1";
    client.catalog.eq_presets = client.catalog.eq_presets.map((p) => p.id === 160 ? { ...p, label: slotLabel } : p);
    const next = { ...client.state, master_gain_db: -2,
      usb_unit: { ...client.state.usb_unit!, profile_revision: 4 },
      ble_control_linked: true,
      ble_companion: { candidates: [], selected: null, verified: true, write_confirmed: false, prompt: null,
        partial_profile: outcome === "complete" ? null : { slot: 160, id: "ie", name: "IE 600",
          gain: null, dac_filter: 3, error: "Filter write failed" } },
    };
    vi.spyOn(client, "applyProfile").mockResolvedValue(next);
    const save = vi.spyOn(client, "editUsbSlot");
    render(<App client={client} />);
    fireEvent.click(await screen.findByRole("tab", { name: "Equalizer" }));
    const preamp = screen.getByLabelText("Master Gain Preamp") as HTMLInputElement;
    fireEvent.change(preamp, { target: { value: "-4" } });
    if (outcome === "native partial") {
      act(() => {
        client.profileFeedback.push({ type: "applied", profile: client.profiles[0], state: next });
        client.profileListener?.();
      });
    } else {
      fireEvent.click(screen.getByRole("button", { name: "IE 600" }));
    }
    await screen.findByText(`Applied IE 600 to ${slotLabel}. Active curve verified.`);
    expect(preamp.value).toBe("-2");
    if (outcome !== "complete") {
      expect(screen.getByRole("alert").textContent).toContain("Filter write failed");
      expect(screen.getByRole("button", { name: "Apply DAC filter" })).toBeTruthy();
    }
    expect(save).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: `Save to ${slotLabel}` }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(
      { slot: 160, master_gain_db: -2, bands }, "save", { generation: 1, preset: 160, profile_revision: 4 },
    ));
  });

  it("offers only the skipped DAC filter when the BLE companion is linked", async () => {
    const peer = { name: "BTR17", id: "ble-one" };
    const pending = { slot: 162, id: "ie-600", name: "IE 600", gain: null, dac_filter: 0 };
    const initial: DeviceState = {
      ...EMPTY_STATE, connected: true, transport: "usb_hid", session_generation: 9,
      driver_id: "fiio-btr17", eq_preset: 162, capabilities: makeBleCapabilities(),
      ble_companion: { candidates: [], selected: null, verified: false,
        write_confirmed: false, prompt: null, partial_profile: pending },
    };
    const client = new FakeDacClient(initial);
    const applyProfile = vi.spyOn(client, "applyProfile");
    const view = render(<App client={client} />);
    expect(await screen.findByText("USB EQ applied for IE 600. Skipped DAC filter.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Apply DAC filter" })).toBeNull();
    view.unmount();

    client.state = { ...initial, ble_control_linked: true, ble_companion: {
      ...initial.ble_companion!, selected: peer, candidates: [peer],
    }};
    render(<App client={client} />);
    const action = await screen.findByRole("button", { name: "Apply DAC filter" });
    fireEvent.click(action);
    expect(client.completeProfileSettings).toHaveBeenCalledWith(
      { generation: 9, preset: 162 }, "ie-600",
    );
    expect(applyProfile).not.toHaveBeenCalled();
  });

  it("shows the selected USB slot separately from the BTR17 EQ power state", async () => {
    const usbState: DeviceState = {
      ...EMPTY_STATE,
      connected: true,
      driver_id: "fiio-btr17",
      transport: "usb_hid",
      model: "FiiO BTR17",
      capabilities: makeUsbCapabilities(),
      eq_enabled: false,
      eq_preset: 0,
      usb_audio_format: {
        device_name: "FIIO BTR17",
        sample_rate_hz: 96_000,
        bit_depth: 24,
        channels: 2,
      },
      display: {
        codec_label: "—",
        usb_stream_label: "96 kHz / 24-bit",
        active_eq_preset_label: "OFF",
        dac_filter_name: null,
        sections: {
          overview_audio: false,
          quick_device_strip: false,
          peq_tab: true,
          device_tab: false,
          display_power_card: false,
          audio_card: false,
          bt_buttons_card: false,
          danger_zone: false,
        },
      },
    };
    const client = new FakeDacClient(usbState);
    render(<App client={client} />);

    await waitFor(() => {
      expect(screen.getByText("USB · 96 kHz / 24-bit")).toBeTruthy();
    });
    expect(screen.queryByRole("tab", { name: "Device" })).toBeNull();
    const preset = screen.getByRole("combobox", { name: "USB PEQ Preset" });
    expect((preset as HTMLSelectElement).selectedOptions[0].text).toBe("Jazz");
    expect(screen.getByText(/Enable it on the BTR17/)).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Equalizer" })).toBeTruthy();
    fireEvent.change(preset, { target: { value: "2" } });
    await waitFor(() => expect(client.commands).toContainEqual({ type: "set_eq_preset", id: 2 }));
    fireEvent.click(screen.getByRole("tab", { name: "Equalizer" }));
    const editorPreset = screen.getByRole("combobox", { name: "USB PEQ Preset" }) as HTMLSelectElement;
    expect(editorPreset.selectedOptions[0].text).toBe("Rock");
    fireEvent.change(editorPreset, { target: { value: "0" } });
    await waitFor(() => expect(client.commands).toContainEqual({ type: "set_eq_preset", id: 0 }));
    expect(client.commands.map((command) => command.type)).toEqual(["set_eq_preset", "set_eq_preset"]);
  });

  it("requires two-step confirmation before firing DangerAction and dispatches typed DeviceCommands", async () => {
    const bleState: DeviceState = {
      ...EMPTY_STATE,
      connected: true,
      driver_id: "fiio-btr17",
      transport: "ble",
      model: "FiiO BTR17",
      capabilities: makeBleCapabilities(),
      volume: 30,
      gain: "low",
      eq_enabled: false,
      eq_preset: 0,
      display: {
        codec_label: "LDAC",
        usb_stream_label: "USB Audio",
        active_eq_preset_label: "Jazz",
        dac_filter_name: "Minimum phase",
        sections: {
          overview_audio: true,
          quick_device_strip: true,
          peq_tab: true,
          device_tab: true,
          display_power_card: true,
          audio_card: true,
          bt_buttons_card: true,
          danger_zone: true,
        },
      },
    };
    const client = new FakeDacClient(bleState);
    render(<App client={client} />);

    await waitFor(() => {
      expect(screen.getByText("BLE · LDAC")).toBeTruthy();
    });

    // Overview gain click dispatches typed DeviceCommand
    fireEvent.click(screen.getByRole("button", { name: "High" }));
    await waitFor(() => {
      expect(client.commands).toContainEqual({ type: "set_gain", gain: "high" });
    });

    // Switch to Device tab and test two-step Power Off confirmation
    fireEvent.click(screen.getByRole("tab", { name: "Device" }));
    const powerOffBtn = await screen.findByRole("button", { name: "Power Off" });
    fireEvent.click(powerOffBtn);
    expect(client.dangers).toHaveLength(0);

    const confirmBtn = await screen.findByRole("button", { name: "Confirm Power Off" });
    fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(client.dangers).toEqual([{ action: "power_off", confirmToken: "CONFIRM" }]);
    });

    // Switch to Equalizer tab and verify read-only preset "Switch to USER1" sequence
    fireEvent.click(screen.getByRole("tab", { name: /Equalizer/i }));
    const switchBtn = await screen.findByRole("button", { name: "Switch to USER1" });
    fireEvent.click(switchBtn);
    await waitFor(() => {
      expect(client.commands).toContainEqual({ type: "set_eq_enabled", enabled: true });
      expect(client.commands).toContainEqual({ type: "set_eq_preset", id: 160 });
    });
  });

  it("renders hybrid USB + BLE badge, USB PEQ selector, and Device tab when BLE control is linked", async () => {
    const hybridCaps: DeviceCapabilities = {
      ...makeBleCapabilities(),
      has_bluetooth_codec: false,
      has_usb_audio_stream: true,
      has_eq_switch: false,
      peq_switch_on_device: true,
      peq_needs_save_to_dac: true,
    };
    const hybridState: DeviceState = {
      ...EMPTY_STATE,
      connected: true,
      driver_id: "fiio-btr17",
      transport: "usb_hid",
      ble_control_linked: true,
      model: "FiiO BTR17",
      capabilities: hybridCaps,
      volume: 54,
      gain: "low",
      dac_filter: 0,
      eq_enabled: true,
      eq_preset: 0,
      battery_percent: 80,
      display: {
        codec_label: "—",
        usb_stream_label: "96 kHz / 16-bit",
        active_eq_preset_label: "Jazz",
        dac_filter_name: "Minimum phase",
        sections: {
          overview_audio: true,
          quick_device_strip: true,
          peq_tab: true,
          device_tab: true,
          display_power_card: true,
          audio_card: true,
          bt_buttons_card: true,
          danger_zone: true,
        },
      },
    };
    const client = new FakeDacClient(hybridState);
    render(<App client={client} />);

    await waitFor(() => {
      expect(screen.getByText("USB + BLE · 96 kHz / 16-bit")).toBeTruthy();
    });
    expect(screen.getByRole("tab", { name: "Device" })).toBeTruthy();
    expect(screen.getByLabelText("DAC Filter")).toBeTruthy();
    const selected = () => (screen.getByLabelText("USB PEQ Preset") as HTMLSelectElement).selectedOptions[0].text;
    expect(selected()).toBe("Jazz");
    fireEvent.click(screen.getByRole("tab", { name: /Equalizer/ }));
    expect(selected()).toBe("Jazz");
    expect(screen.getByRole("img", { name: /frequency response graph/ })).toBeTruthy();
    expect((screen.getByLabelText("Master Gain Preamp") as HTMLInputElement).disabled).toBe(true);
  });
});

function TestEditor(props: Omit<ComponentProps<typeof PeqEditor>, "draftStore">) {
  const draftStore = useState<UsbSlotDrafts>({});
  return <PeqEditor {...props} draftStore={draftStore} />;
}

describe("PEQ edits on USB", () => {
  function editor(btr17 = false) {
    const state: DeviceState = {
      ...EMPTY_STATE, connected: true, transport: "usb_hid", eq_preset: 160,
      capabilities: makeUsbCapabilities(), peq_bands: makeTestCatalog().default_flat_bands,
      driver_id: btr17 ? "fiio-btr17" : null, master_gain_db: 0, eq_enabled: true,
    };
    const client = new FakeDacClient(state);
    const onError = vi.fn();
    const props = {
      client, catalog: client.catalog, profiles: [], busy: false, state,
      onApplyProfile: vi.fn(), onStateChange: vi.fn(), onLocalPatch: vi.fn(), onProfilesChange: vi.fn(), onError,
      runCmd: async <T,>(fn: () => Promise<T>) => {
        try { await fn(); } catch (error) { onError(String(error)); }
      },
    };
    const screen = render(<TestEditor {...props} />);
    return { client, props, screen };
  }

  it("saves the intended unassigned USER1 curve only after a pending edit finishes", async () => {
    const { client } = editor(true);
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    vi.spyOn(client, "executeCommand").mockImplementation(async () => { await pending; return client.state; });
    const save = vi.spyOn(client, "editUsbSlot");
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-3" } });
    fireEvent.click(screen.getByRole("button", { name: "Save to USER1" }));
    await act(async () => {});
    expect(save).not.toHaveBeenCalled();
    await act(async () => { finish(); });
    expect(save).toHaveBeenCalledWith(
      { slot: 160, master_gain_db: -3, bands: client.catalog.default_flat_bands },
      "save", { generation: 0, preset: 160 },
    );
    expect(screen.getByText(/Save sent to USER1. Persistence unconfirmed/)).toBeTruthy();
    expect(client.profiles).toEqual([]);
  });

  it("retains a draft across physical preset changes and resolves a different device curve explicitly", async () => {
    const { client, props, screen: view } = editor(true);
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-4" } });
    view.rerender(<TestEditor {...props} state={{ ...props.state, eq_preset: 2 }} />);
    expect(screen.getByText(/Draft retained for USER1/)).toBeTruthy();
    view.rerender(<TestEditor {...props} />);
    const preamp = screen.getByLabelText("Master Gain Preamp") as HTMLInputElement;
    expect(preamp.value).toBe("-4");
    const deviceCurve = { slot: 160, master_gain_db: -1, bands: client.catalog.default_flat_bands };
    const edit = vi.spyOn(client, "editUsbSlot").mockResolvedValueOnce({ status: "curve_changed", curve: deviceCurve });
    fireEvent.click(screen.getByRole("button", { name: "Save to USER1" }));
    const reapply = await screen.findByRole("button", { name: "Reapply draft" });
    expect(preamp.value).toBe("-4");
    expect((screen.getByRole("button", { name: "Save to USER1" }) as HTMLButtonElement).disabled).toBe(true);
    edit.mockRejectedValueOnce("USB disconnected");
    fireEvent.click(reapply);
    await act(async () => {});
    expect(props.onError).toHaveBeenCalledWith("USB disconnected");
    expect(screen.getByRole("button", { name: "Load device curve" })).toBeTruthy();
    edit.mockResolvedValueOnce({ status: "reapplied" });
    fireEvent.click(screen.getByRole("button", { name: "Reapply draft" }));
    await screen.findByText(/Draft reapplied to USER1. Active curve verified/);
    expect(edit.mock.calls.map(([, action]) => action)).toEqual(["save", "reapply", "reapply"]);
    edit.mockResolvedValueOnce({ status: "curve_changed", curve: deviceCurve });
    fireEvent.click(screen.getByRole("button", { name: "Save to USER1" }));
    fireEvent.click(await screen.findByRole("button", { name: "Load device curve" }));
    expect(preamp.value).toBe("-1");
  });

  it("keeps the previous connection's draft available without applying it to the next unit", async () => {
    const { client, props, screen: view } = editor(true);
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-4" } });
    view.rerender(<TestEditor {...props} state={{ ...props.state, session_generation: 5 }} />);
    expect((screen.getByLabelText("Master Gain Preamp") as HTMLInputElement).value).toBe("0");
    expect(screen.getByRole("button", { name: "Export USER1 draft" })).toBeTruthy();
    expect(client.commands).toEqual([]);
  });

  it("keeps the active USB draft when BLE joins the same connection", () => {
    const { props, screen: view } = editor(true);
    const unit = { connection: 7, id: null, deferred: true };
    view.rerender(<TestEditor {...props} state={{ ...props.state, usb_unit: unit }} />);
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-4" } });
    view.rerender(<TestEditor {...props} state={{ ...props.state, usb_unit: unit, ble_control_linked: true, session_generation: 9 }} />);
    expect((screen.getByLabelText("Master Gain Preamp") as HTMLInputElement).value).toBe("-4");
  });

  it("uses the reset curve as the draft after auditioning it", async () => {
    const { client } = editor(true);
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-4" } });
    fireEvent.click(screen.getByRole("button", { name: "Reset" }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm Reset USER1/ }));
    await act(async () => {});
    const save = vi.spyOn(client, "editUsbSlot");
    fireEvent.click(screen.getByRole("button", { name: "Save to USER1" }));
    await act(async () => {});
    expect(save.mock.calls[0][0].master_gain_db).toBe(0);
  });

  it("waits for the edited preamp to be acknowledged before saving", async () => {
    vi.useFakeTimers();
    try {
      const { client } = editor();
      let acknowledge!: () => void;
      const response = new Promise<void>((resolve) => { acknowledge = resolve; });
      const execute = vi.spyOn(client, "executeCommand").mockImplementation(async (command) => {
        if (command.type === "set_master_gain") await response;
        return client.state;
      });
      fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-3" } });
      fireEvent.click(screen.getByRole("button", { name: "Save to DAC" }));
      await act(async () => {});
      expect(execute.mock.calls.map(([command]) => command)).toEqual([{ type: "set_master_gain", gain_db: -3 }]);
      await act(async () => { acknowledge(); });
      await act(() => vi.advanceTimersByTimeAsync(200));
      expect(execute.mock.calls.map(([command]) => command.type)).toEqual(["set_master_gain", "save_usb_peq"]);
    } finally { vi.useRealTimers(); }
  });

  it("saves the latest edit to each band once", async () => {
    const { client } = editor();
    fireEvent.click(screen.getByRole("button", { name: "All 10 Bands" }));
    const first = screen.getByLabelText("Band 1 filter type");
    fireEvent.change(first, { target: { value: "lsc" } });
    fireEvent.change(screen.getByLabelText("Band 2 filter type"), { target: { value: "lsc" } });
    fireEvent.change(first, { target: { value: "hsc" } });
    fireEvent.click(screen.getByRole("button", { name: "Save to DAC" }));
    await act(async () => {});
    expect(client.commands).toEqual([
      { type: "set_peq_band", band: { ...client.catalog.default_flat_bands[0], filter_type: "hsc" } },
      { type: "set_peq_band", band: { ...client.catalog.default_flat_bands[1], filter_type: "lsc" } },
      { type: "save_usb_peq" },
    ]);
  });

  it("reports failed edits, then retries them before changing the preset", async () => {
    const { client, props } = editor();
    const execute = vi.spyOn(client, "executeCommand").mockRejectedValueOnce(new Error("USB write failed"));
    fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-2" } });
    fireEvent.click(screen.getByRole("button", { name: "Save to DAC" }));
    await act(async () => {});
    expect(props.onError).toHaveBeenCalledWith("Error: USB write failed");
    expect(execute).toHaveBeenCalledTimes(1);
    fireEvent.change(screen.getByLabelText("USB PEQ Preset"), { target: { value: "240" } });
    await act(async () => {});
    expect(execute.mock.calls.map(([command]) => command.type)).toEqual(["set_master_gain", "set_master_gain", "set_eq_preset"]);
  });

  it("discards unsent edits when another device opens the same preset", async () => {
    vi.useFakeTimers();
    try {
      const { client, props, screen: view } = editor();
      fireEvent.change(screen.getByLabelText("Master Gain Preamp"), { target: { value: "-3" } });
      view.rerender(<TestEditor {...props} state={{ ...props.state, session_generation: 2 }} />);
      await act(() => vi.advanceTimersByTimeAsync(200));
      expect(client.commands).toEqual([]);
    } finally { vi.useRealTimers(); }
  });
});
