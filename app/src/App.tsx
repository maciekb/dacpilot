import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { AdvancedSettings } from "./AdvancedSettings";
import { DiagnosticsPanel } from "./DiagnosticsPanel";
import { PeqEditor } from "./PeqEditor";
import { ToggleSwitch } from "./ToggleSwitch";
import {
  DEFAULT_SETTINGS,
  EMPTY_STATE,
  type AppSettings,
  type DeviceState,
  type HeadphoneProfile,
  type NowPlayingInfo,
  type ProtocolFamily,
  type StaticCatalog,
  type UsbAudioFormat,
} from "./types";

type ActiveTab = "overview" | "equalizer" | "device" | "settings";

function formatCodec(codec: DeviceState["active_codec"]): string {
  if (!codec) return "—";
  if (typeof codec === "object") return `#${codec.unknown}`;
  const map: Record<string, string> = {
    none: "Idle",
    sbc: "SBC",
    aac: "AAC",
    apt_x: "aptX",
    apt_x_l_l: "aptX-LL",
    apt_x_h_d: "aptX-HD",
    apt_x_adaptive: "aptX Adaptive",
    ldac: "LDAC",
    lhdc: "LHDC",
    apt_x_lossless: "aptX Lossless",
    lc3: "LC3",
    apt_x_lite: "aptX Lite",
  };
  return map[codec] ?? codec.toUpperCase();
}

function formatUsbStream(fmt: UsbAudioFormat | null): string {
  if (!fmt) return "USB Audio";
  const rate =
    fmt.sample_rate_hz % 1000 === 0
      ? `${fmt.sample_rate_hz / 1000} kHz`
      : `${(fmt.sample_rate_hz / 1000).toFixed(1)} kHz`;
  return fmt.bit_depth ? `${rate} / ${fmt.bit_depth}-bit` : rate;
}

function formatProtocolLabel(p: ProtocolFamily): string {
  const map: Record<ProtocolFamily, string> = {
    fiio_gaia_v3_4: "GAIA v3.4",
    fiio_gaia_v3_1: "GAIA v3.1",
    fiio_usb_hid: "USB HID",
    fiio_gaia_legacy: "GAIA Legacy",
    qudelix: "Qudelix",
  };
  return map[p];
}

export function App() {
  const [activeTab, setActiveTab] = useState<ActiveTab>("overview");
  const [state, setState] = useState<DeviceState>(EMPTY_STATE);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [profiles, setProfiles] = useState<HeadphoneProfile[]>([]);
  const [nowPlaying, setNowPlaying] = useState<NowPlayingInfo | null>(null);
  const [catalog, setCatalog] = useState<StaticCatalog>({
    dac_filters: [],
    eq_presets: [],
    bt_codec_bits: [],
    supported_devices: [],
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<StaticCatalog>("get_catalog").then(setCatalog).catch(() => {});
    invoke<DeviceState>("get_state").then(setState).catch(() => {});
    invoke<AppSettings>("get_app_settings").then(setSettings).catch(() => {});
    invoke<HeadphoneProfile[]>("list_profiles").then(setProfiles).catch(() => {});
    invoke<NowPlayingInfo | null>("get_now_playing").then(setNowPlaying).catch(() => {});

    let unlistenState: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;
    let unlistenNowPlaying: (() => void) | undefined;

    listen<DeviceState>("device-state", (event) => {
      setState(event.payload);
    }).then((fn) => {
      unlistenState = fn;
    });

    listen<AppSettings>("app-settings", (event) => {
      setSettings(event.payload);
    }).then((fn) => {
      unlistenSettings = fn;
    });

    listen<NowPlayingInfo | null>("now-playing", (event) => {
      setNowPlaying(event.payload);
    }).then((fn) => {
      unlistenNowPlaying = fn;
    });

    return () => {
      unlistenState?.();
      unlistenSettings?.();
      unlistenNowPlaying?.();
    };
  }, []);

  async function runCmd<T>(fn: () => Promise<T>, onOk?: (res: T) => void) {
    setBusy(true);
    setError(null);
    try {
      const res = await fn();
      onOk?.(res);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  function updateSetting(patch: Partial<AppSettings>) {
    const next = { ...settings, ...patch };
    setSettings(next);
    runCmd(() => invoke<AppSettings>("set_app_settings", { settings: next }), setSettings);
  }

  const caps = state.capabilities;
  const canControl = state.connected;
  const isUsb = state.connected && state.transport === "usb_hid";
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const pillStatus = state.connected ? "connected" : state.stale ? "stale" : "idle";

  const showPeqTab = !state.connected || !caps || caps.has_peq;
  const showDeviceTab =
    !state.connected ||
    !caps ||
    caps.has_display ||
    caps.has_screen_rotation ||
    caps.has_charge_protection ||
    caps.has_bt_multipoint ||
    caps.has_uac_mode ||
    caps.has_car_mode ||
    caps.volume_scales.length > 1 ||
    caps.has_channel_balance ||
    caps.has_volume_limit ||
    caps.has_call_tip_volume ||
    caps.has_distortion_comp ||
    caps.has_device_rename ||
    caps.has_bt_codec_mask ||
    caps.has_idle_power_off ||
    caps.has_button_mapping ||
    caps.has_danger_zone;

  useEffect(() => {
    if (activeTab === "equalizer" && !showPeqTab) setActiveTab("overview");
    if (activeTab === "device" && !showDeviceTab) setActiveTab("overview");
  }, [activeTab, showPeqTab, showDeviceTab]);

  const activePresetLabel =
    catalog.eq_presets.find((p) => p.id === state.eq_preset)?.label ??
    (state.eq_preset === 0 ? "OFF" : null);

  const eqBadge =
    state.connected && state.eq_enabled && activePresetLabel && activePresetLabel !== "OFF"
      ? activePresetLabel
      : null;

  const usbPresets = catalog.eq_presets.filter((p) => p.custom || p.id === 240);

  const showPlaybackControls =
    !state.connected ||
    !caps ||
    caps.has_volume ||
    caps.has_gain ||
    caps.has_dac_filter ||
    caps.has_eq_switch;

  const showQuickDeviceStrip =
    state.connected &&
    caps &&
    (caps.has_display || caps.has_charge_protection);

  function stepVolume(delta: number) {
    if (!canControl || busy || state.volume === null) return;
    const next = Math.min(Math.max(state.volume + delta, 0), maxVol);
    if (next === state.volume) return;
    setState((s) => ({ ...s, volume: next }));
    runCmd(() => invoke<DeviceState>("set_volume", { value: next }), setState);
  }

  return (
    <div className="app-shell">
      <header className="app-chrome">
        <div className="chrome-inner">
          <div className="device-bar">
            <div className="device-identity">
              <span className="status-dot" data-status={pillStatus} aria-hidden="true" />
              <h1>{state.connected ? state.device_name || state.model : "DacPilot"}</h1>
              <span className="pill" data-status={pillStatus}>
                {state.connected
                  ? isUsb
                    ? `USB · ${formatUsbStream(state.usb_audio_format)}`
                    : `BLE · ${formatCodec(state.active_codec)}`
                  : state.stale
                    ? `${state.model} · Stale${settings.auto_switch ? " · Reconnecting…" : ""}`
                    : "Disconnected"}
              </span>
              {state.firmware_version && (
                <span className="meta-chip tabular">v{state.firmware_version}</span>
              )}
              {state.battery_percent !== null && (!caps || caps.has_battery) && (
                <span
                  className="battery-chip tabular"
                  data-low={state.battery_percent <= 20 ? "true" : "false"}
                  title={`Battery ${state.battery_percent}%`}
                >
                  <span className="battery-track" aria-hidden="true">
                    <span
                      className="battery-fill"
                      style={{ inlineSize: `${Math.min(Math.max(state.battery_percent, 0), 100)}%` }}
                    />
                  </span>
                  {state.battery_percent}%
                </span>
              )}
            </div>

            <div className="actions">
              {!state.connected ? (
                <>
                  <button
                    className="btn btn-primary"
                    disabled={busy}
                    onClick={() => runCmd(() => invoke<DeviceState>("connect_device", { mode: "auto" }), setState)}
                  >
                    {busy ? "Connecting…" : "Auto Connect"}
                  </button>
                  <button
                    className="btn"
                    disabled={busy}
                    onClick={() => runCmd(() => invoke<DeviceState>("connect_device", { mode: "ble" }), setState)}
                  >
                    BLE
                  </button>
                  <button
                    className="btn"
                    disabled={busy}
                    onClick={() => runCmd(() => invoke<DeviceState>("connect_device", { mode: "usb" }), setState)}
                  >
                    USB
                  </button>
                </>
              ) : (
                <>
                  <button
                    className="btn btn-ghost"
                    disabled={busy}
                    onClick={() => runCmd(() => invoke<DeviceState>("refresh_state"), setState)}
                  >
                    Refresh
                  </button>
                  <button
                    className="btn btn-ghost"
                    disabled={busy}
                    onClick={() => runCmd(() => invoke<DeviceState>("disconnect_device"), setState)}
                  >
                    Disconnect
                  </button>
                </>
              )}
            </div>
          </div>

          <nav className="tabbar" role="tablist" aria-label="Main sections">
            <button
              role="tab"
              aria-selected={activeTab === "overview"}
              className="tab-btn"
              onClick={() => setActiveTab("overview")}
            >
              Overview
            </button>
            {showPeqTab && (
              <button
                role="tab"
                aria-selected={activeTab === "equalizer"}
                className="tab-btn"
                onClick={() => setActiveTab("equalizer")}
              >
                <span>Equalizer</span>
                {eqBadge && <span className="tab-badge">{eqBadge}</span>}
              </button>
            )}
            {showDeviceTab && (
              <button
                role="tab"
                aria-selected={activeTab === "device"}
                className="tab-btn"
                onClick={() => setActiveTab("device")}
              >
                Device
              </button>
            )}
            <button
              role="tab"
              aria-selected={activeTab === "settings"}
              className="tab-btn"
              onClick={() => setActiveTab("settings")}
            >
              <span>Settings</span>
              {settings.protocol_inspector_enabled && (
                <span className="tab-live-dot" title="Protocol Inspector active" aria-hidden="true" />
              )}
            </button>
          </nav>
        </div>
      </header>

      <div className="app-body">
        <main className="content-grid">
          {error && (
            <div className="banner-error row">
              <span>{error}</span>
              <button className="btn btn-ghost btn-sm" onClick={() => setError(null)}>
                Dismiss
              </button>
            </div>
          )}

          {state.stale && !state.connected && (
            <div className="banner-warn">
              Device disconnected — showing last known state.
              {settings.auto_switch
                ? " Watching USB HID and BLE to reconnect automatically."
                : " Re-enable Auto-Switch or click Auto Connect."}
            </div>
          )}

          {activeTab === "overview" && (
            <div className="view-stack" role="tabpanel" aria-label="Overview">
              {settings.show_now_playing && nowPlaying && (
                <section className="now-playing-bar" aria-label="Now playing on host">
                  <span className="np-dot" data-playing={nowPlaying.playing ? "true" : "false"} />
                  <div className="np-meta">
                    <strong className="np-title">{nowPlaying.title}</strong>
                    {(nowPlaying.artist || nowPlaying.album) && (
                      <span className="label">
                        {[nowPlaying.artist, nowPlaying.album].filter(Boolean).join(" · ")}
                      </span>
                    )}
                  </div>
                  {nowPlaying.app && <span className="tag">{nowPlaying.app}</span>}
                </section>
              )}

              {showPlaybackControls ? (
                <article className="card">
                  <div className="card-header">
                    <h2>Playback &amp; Output</h2>
                  </div>

                  {(!caps || caps.has_volume) && (
                    <div className="volume-hero">
                      <div className="row">
                        <span className="label">Volume</span>
                        <div className="volume-readout">
                          <button
                            className="btn btn-icon btn-sm"
                            aria-label="Decrease volume"
                            disabled={!canControl || busy || state.volume === null || state.volume <= 0}
                            onClick={() => stepVolume(-1)}
                          >
                            −
                          </button>
                          <strong className="volume-number tabular">
                            {state.volume !== null ? state.volume : "—"}
                            <span className="volume-max"> / {maxVol}</span>
                          </strong>
                          <button
                            className="btn btn-icon btn-sm"
                            aria-label="Increase volume"
                            disabled={!canControl || busy || state.volume === null || state.volume >= maxVol}
                            onClick={() => stepVolume(1)}
                          >
                            +
                          </button>
                        </div>
                      </div>
                      <input
                        type="range"
                        aria-label="Master Volume"
                        min={0}
                        max={maxVol}
                        value={state.volume ?? 0}
                        disabled={!canControl || busy}
                        onChange={(e) => {
                          const v = Number(e.target.value);
                          setState((s) => ({ ...s, volume: v }));
                        }}
                        onPointerUp={(e) => {
                          const v = Number((e.target as HTMLInputElement).value);
                          runCmd(() => invoke<DeviceState>("set_volume", { value: v }), setState);
                        }}
                        onKeyUp={(e) => {
                          const v = Number((e.target as HTMLInputElement).value);
                          runCmd(() => invoke<DeviceState>("set_volume", { value: v }), setState);
                        }}
                      />
                    </div>
                  )}

                  <div className="overview-controls">
                    {(!caps || caps.has_gain) && (
                      <div className="row">
                        <span className="label">Gain</span>
                        <div className="segmented">
                          <button
                            aria-pressed={state.gain === "low"}
                            disabled={!canControl || busy}
                            onClick={() =>
                              runCmd(() => invoke<DeviceState>("set_gain", { high: false }), setState)
                            }
                          >
                            Low
                          </button>
                          <button
                            aria-pressed={state.gain === "high"}
                            disabled={!canControl || busy}
                            onClick={() =>
                              runCmd(() => invoke<DeviceState>("set_gain", { high: true }), setState)
                            }
                          >
                            High
                          </button>
                        </div>
                      </div>
                    )}

                    {(!caps || caps.has_dac_filter) && (
                      <div className="row">
                        <span className="label">DAC Filter</span>
                        <select
                          aria-label="DAC Filter"
                          disabled={!canControl || busy}
                          value={state.dac_filter ?? 0}
                          onChange={(e) =>
                            runCmd(
                              () => invoke<DeviceState>("set_dac_filter", { id: Number(e.target.value) }),
                              setState,
                            )
                          }
                        >
                          {catalog.dac_filters.map((f) => (
                            <option key={f.id} value={f.id}>
                              {f.name}
                            </option>
                          ))}
                        </select>
                      </div>
                    )}

                    {(!caps || caps.has_eq_switch) && (
                      <div className="row overview-eq-row">
                        <span className="label">Equalizer</span>
                        <div className="actions">
                          <select
                            aria-label="EQ Preset"
                            disabled={!canControl || busy}
                            value={state.eq_preset ?? 240}
                            onChange={(e) =>
                              runCmd(
                                () => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }),
                                setState,
                              )
                            }
                          >
                            {catalog.eq_presets.map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.label}
                              </option>
                            ))}
                          </select>
                          <ToggleSwitch
                            label="Toggle Equalizer"
                            checked={state.eq_enabled === true}
                            disabled={!canControl || busy}
                            onChange={(enabled) =>
                              runCmd(() => invoke<DeviceState>("set_eq_enabled", { enabled }), setState)
                            }
                          />
                        </div>
                      </div>
                    )}
                  </div>
                </article>
              ) : (
                <article className="card">
                  <div className="card-header">
                    <h2>USB Audio Output</h2>
                    <span className="pill" data-status="connected">
                      {formatUsbStream(state.usb_audio_format)}
                    </span>
                  </div>
                  <div className="row wrap-row">
                    <span className="label">USB PEQ Preset</span>
                    <div className="actions">
                      <select
                        aria-label="USB PEQ Preset"
                        disabled={busy}
                        value={state.eq_preset ?? 0}
                        onChange={(e) =>
                          runCmd(
                            () => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }),
                            setState,
                          )
                        }
                      >
                        <option value={0}>OFF</option>
                        {usbPresets.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.label}
                          </option>
                        ))}
                      </select>
                      <button className="btn" onClick={() => setActiveTab("equalizer")}>
                        Open Equalizer →
                      </button>
                    </div>
                  </div>
                </article>
              )}

              {showPeqTab && (
                <article className="card">
                  <div className="card-header">
                    <h2>Headphone Profiles</h2>
                    <button className="btn btn-ghost btn-sm" onClick={() => setActiveTab("equalizer")}>
                      Edit in Equalizer →
                    </button>
                  </div>
                  {profiles.length === 0 ? (
                    <p className="muted-note">
                      No saved headphone profiles yet. Tune your curve in Equalizer and save a 1-click preset per headphone.
                    </p>
                  ) : (
                    <div className="profile-chips">
                      {profiles.map((p) => (
                        <button
                          key={p.id}
                          className="btn"
                          disabled={!canControl || busy}
                          title={`Apply ${p.name} (Preamp ${p.master_gain_db.toFixed(1)} dB)`}
                          onClick={() =>
                            runCmd(() => invoke<DeviceState>("apply_profile", { profile: p }), setState)
                          }
                        >
                          {p.name}
                        </button>
                      ))}
                    </div>
                  )}
                </article>
              )}

              {showQuickDeviceStrip && (
                <article className="card card-compact">
                  <div className="quick-device-grid">
                    {caps?.has_display && (
                      <div className="quick-slider">
                        <span className="label">Brightness</span>
                        <input
                          type="range"
                          aria-label="Display Brightness"
                          min={1}
                          max={5}
                          step={1}
                          value={state.brightness ?? 2}
                          disabled={!canControl || busy}
                          onChange={(e) =>
                            setState((s) => ({ ...s, brightness: Number(e.target.value) }))
                          }
                          onPointerUp={(e) =>
                            runCmd(
                              () =>
                                invoke<DeviceState>("set_brightness", {
                                  level: Number((e.target as HTMLInputElement).value),
                                }),
                              setState,
                            )
                          }
                          onKeyUp={(e) =>
                            runCmd(
                              () =>
                                invoke<DeviceState>("set_brightness", {
                                  level: Number((e.target as HTMLInputElement).value),
                                }),
                              setState,
                            )
                          }
                        />
                        <span className="tabular label">
                          {state.brightness !== null ? `${state.brightness}/5` : "—"}
                        </span>
                      </div>
                    )}

                    {caps?.has_charge_protection && (
                      <div className="row">
                        <span className="label">Charge Protection</span>
                        <ToggleSwitch
                          label="Charge Protection"
                          checked={state.charge_protection === true}
                          disabled={!canControl || busy}
                          onChange={(enabled) =>
                            runCmd(
                              () => invoke<DeviceState>("set_charge_protection", { enabled }),
                              setState,
                            )
                          }
                        />
                      </div>
                    )}

                    <button
                      className="btn btn-ghost btn-sm quick-more-btn"
                      onClick={() => setActiveTab("device")}
                    >
                      All Device Settings →
                    </button>
                  </div>
                </article>
              )}
            </div>
          )}

          {activeTab === "equalizer" && showPeqTab && (
            <div className="view-stack" role="tabpanel" aria-label="Equalizer">
              <PeqEditor
                state={state}
                catalog={catalog}
                profiles={profiles}
                busy={busy}
                onStateChange={setState}
                onLocalPatch={(updater) => setState(updater)}
                onProfilesChange={setProfiles}
                onError={setError}
                runCmd={runCmd}
              />
            </div>
          )}

          {activeTab === "device" && showDeviceTab && (
            <div className="view-stack" role="tabpanel" aria-label="Device settings">
              <AdvancedSettings
                state={state}
                catalog={catalog}
                busy={busy}
                onStateChange={setState}
                onLocalPatch={(updater) => setState(updater)}
                runCmd={runCmd}
              />
            </div>
          )}

          {activeTab === "settings" && (
            <div className="view-stack" role="tabpanel" aria-label="Application settings">
              <article className="card">
                <h2>Desktop &amp; Automations</h2>
                <div className="settings-list">
                  <div className="row">
                    <div className="setting-copy">
                      <span>Auto-Switch BT ↔ USB</span>
                      <span className="label">Reconnect automatically when moving the hardware mode switch</span>
                    </div>
                    <ToggleSwitch
                      label="Auto-Switch BT and USB"
                      checked={settings.auto_switch}
                      disabled={busy}
                      onChange={(auto_switch) => updateSetting({ auto_switch })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Close Window to Tray</span>
                      <span className="label">Keep running in the menu bar when closing the window</span>
                    </div>
                    <ToggleSwitch
                      label="Close Window to Tray"
                      checked={settings.close_to_tray}
                      disabled={busy}
                      onChange={(close_to_tray) => updateSetting({ close_to_tray })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Launch at Login</span>
                      <span className="label">Start DacPilot automatically when you sign in</span>
                    </div>
                    <ToggleSwitch
                      label="Launch at Login"
                      checked={settings.autostart}
                      disabled={busy}
                      onChange={(autostart) => updateSetting({ autostart })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Now Playing Widget</span>
                      <span className="label">Show active host track in Overview</span>
                    </div>
                    <ToggleSwitch
                      label="Now Playing Widget"
                      checked={settings.show_now_playing}
                      disabled={busy}
                      onChange={(show_now_playing) => updateSetting({ show_now_playing })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Global Shortcuts</span>
                      <span className="label">
                        <kbd>{settings.shortcut_toggle_gain}</kbd> Gain ·{" "}
                        <kbd>{settings.shortcut_cycle_profile}</kbd> Cycle Profile
                      </span>
                    </div>
                    <ToggleSwitch
                      label="Global Shortcuts"
                      checked={settings.global_shortcuts_enabled}
                      disabled={busy}
                      onChange={(global_shortcuts_enabled) => updateSetting({ global_shortcuts_enabled })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Live Poll Interval</span>
                      <span className="label">BLE battery updates arrive instantly via push notifications</span>
                    </div>
                    <select
                      aria-label="Live Poll Interval"
                      disabled={busy}
                      value={settings.poll_interval_sec}
                      onChange={(e) => updateSetting({ poll_interval_sec: Number(e.target.value) })}
                    >
                      <option value={0}>Off (Manual)</option>
                      <option value={3}>Every 3s</option>
                      <option value={4}>Every 4s</option>
                      <option value={5}>Every 5s</option>
                      <option value={10}>Every 10s</option>
                      <option value={30}>Every 30s</option>
                    </select>
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Auto-Profile on Bluetooth</span>
                      <span className="label">Apply a headphone profile automatically on BLE attach</span>
                    </div>
                    <select
                      aria-label="Auto-Profile on Bluetooth"
                      disabled={busy}
                      value={settings.auto_profile_ble_id ?? ""}
                      onChange={(e) =>
                        updateSetting({ auto_profile_ble_id: e.target.value ? e.target.value : null })
                      }
                    >
                      <option value="">None</option>
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Auto-Profile on USB</span>
                      <span className="label">Apply a headphone profile automatically on USB attach</span>
                    </div>
                    <select
                      aria-label="Auto-Profile on USB"
                      disabled={busy}
                      value={settings.auto_profile_usb_id ?? ""}
                      onChange={(e) =>
                        updateSetting({ auto_profile_usb_id: e.target.value ? e.target.value : null })
                      }
                    >
                      <option value="">None</option>
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
              </article>

              <DiagnosticsPanel
                inspectorEnabled={settings.protocol_inspector_enabled}
                onToggleInspector={(protocol_inspector_enabled) =>
                  updateSetting({ protocol_inspector_enabled })
                }
                busy={busy}
                onError={setError}
              />

              {catalog.supported_devices.length > 0 && (
                <details className="card devices-details">
                  <summary className="devices-summary">
                    <span>Supported DAC/AMP Drivers ({catalog.supported_devices.length})</span>
                    <span className="label">Multi-DAC Registry ▾</span>
                  </summary>
                  <div className="devices-grid">
                    {catalog.supported_devices.map((d) => {
                      const active = state.connected && state.driver_id === d.id;
                      return (
                        <div key={d.id} className="device-item" data-active={active ? "true" : "false"}>
                          <div className="row">
                            <strong>{d.model}</strong>
                            {d.verified_on_hardware && (
                              <span className="pill" data-status="connected">
                                Verified
                              </span>
                            )}
                          </div>
                          <div className="device-tags">
                            {d.ble_protocol && <span className="tag">{formatProtocolLabel(d.ble_protocol)}</span>}
                            {d.usb_protocol && <span className="tag">{formatProtocolLabel(d.usb_protocol)}</span>}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </details>
              )}
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
