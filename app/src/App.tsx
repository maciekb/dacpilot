import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { AdvancedSettings } from "./AdvancedSettings";
import { DiagnosticsPanel } from "./DiagnosticsPanel";
import { PeqEditor } from "./PeqEditor";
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

function formatCodec(codec: DeviceState["active_codec"]): string {
  if (!codec) return "—";
  if (typeof codec === "object") return `#${codec.unknown}`;
  const map: Record<string, string> = {
    none: "N/A",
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
  if (!fmt) return "—";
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
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const pillStatus = state.connected ? "connected" : state.stale ? "stale" : "idle";

  const showAudioDacCard =
    !state.connected ||
    !caps ||
    caps.has_volume ||
    caps.has_gain ||
    caps.has_dac_filter ||
    caps.has_eq_switch;

  const showDisplaySystemCard =
    !state.connected ||
    !caps ||
    caps.has_display ||
    caps.has_screen_rotation ||
    caps.has_charge_protection ||
    caps.has_bt_multipoint ||
    caps.has_uac_mode ||
    caps.has_car_mode;

  const showPeqCard = !state.connected || !caps || caps.has_peq;

  return (
    <main className="content-grid">
      <header className="topbar">
        <div className="brand">
          <h1>DacPilot</h1>
          <span className="pill" data-status={pillStatus}>
            {state.connected
              ? `${state.device_name || state.model} · ${state.transport === "usb_hid" ? "USB HID" : "BLE"}`
              : state.stale
                ? `${state.model} · Stale${settings.auto_switch ? " · Reconnecting…" : ""}`
                : "Disconnected"}
          </span>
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
                className="btn"
                disabled={busy}
                onClick={() => runCmd(() => invoke<DeviceState>("refresh_state"), setState)}
              >
                Refresh
              </button>
              <button
                className="btn"
                disabled={busy}
                onClick={() => runCmd(() => invoke<DeviceState>("disconnect_device"), setState)}
              >
                Disconnect
              </button>
            </>
          )}
        </div>
      </header>

      {error && <div className="banner-error">{error}</div>}
      {state.stale && !state.connected && (
        <div className="banner-warn">
          Device disconnected — displaying last known telemetry.
          {settings.auto_switch
            ? " Watching USB HID and BLE advertisements to reconnect automatically."
            : " Re-enable Auto-Switch or click Auto Connect."}
        </div>
      )}

      <section className="metrics-grid" aria-label="Live telemetry" data-stale={state.stale ? "true" : "false"}>
        {(!state.connected || !caps || caps.has_battery) && (
          <div className="metric-card">
            <span className="metric-label">Battery</span>
            <span className="metric-value">
              {state.battery_percent !== null ? `${state.battery_percent}%` : "—"}
            </span>
          </div>
        )}

        {(!state.connected || !caps || caps.has_bluetooth_codec || caps.has_usb_audio_stream) && (
          <div className="metric-card">
            <span className="metric-label">
              {caps?.has_usb_audio_stream || state.transport === "usb_hid" ? "USB Audio Stream" : "Codec"}
            </span>
            <span className="metric-value">
              {caps?.has_usb_audio_stream || state.transport === "usb_hid"
                ? formatUsbStream(state.usb_audio_format)
                : formatCodec(state.active_codec)}
            </span>
          </div>
        )}

        {(!state.connected || !caps || caps.has_volume) && (
          <div className="metric-card">
            <span className="metric-label">Volume</span>
            <span className="metric-value">
              {state.volume !== null ? `${state.volume} / ${maxVol}` : "—"}
            </span>
          </div>
        )}

        {(!state.connected || state.firmware_version !== null) && (
          <div className="metric-card">
            <span className="metric-label">Firmware</span>
            <span className="metric-value">
              {state.firmware_version ? `v${state.firmware_version}` : "—"}
            </span>
          </div>
        )}
      </section>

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

      {(showAudioDacCard || showDisplaySystemCard) && (
        <section className="cards-grid">
          {showAudioDacCard && (
            <article className="card">
              <h2>Audio &amp; DAC</h2>

              {(!caps || caps.has_volume) && (
                <div className="row-col">
                  <div className="row">
                    <span className="label">Volume</span>
                    <span className="tabular">{state.volume ?? "—"}</span>
                  </div>
                  <input
                    type="range"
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

              {(!caps || caps.has_gain) && (
                <div className="row">
                  <span className="label">Gain</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.gain === "low"}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_gain", { high: false }), setState)}
                    >
                      Low
                    </button>
                    <button
                      aria-pressed={state.gain === "high"}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_gain", { high: true }), setState)}
                    >
                      High
                    </button>
                  </div>
                </div>
              )}

              {(!caps || caps.has_dac_filter) && (
                <div className="row">
                  <span className="label">DAC Filter (ESS)</span>
                  <select
                    disabled={!canControl || busy}
                    value={state.dac_filter ?? 0}
                    onChange={(e) =>
                      runCmd(() => invoke<DeviceState>("set_dac_filter", { id: Number(e.target.value) }), setState)
                    }
                  >
                    {catalog.dac_filters.map((f) => (
                      <option key={f.id} value={f.id}>
                        {f.id}: {f.name}
                      </option>
                    ))}
                  </select>
                </div>
              )}

              {(!caps || caps.volume_scales.length > 1) && (
                <div className="row">
                  <span className="label">Volume Steps</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.volume_steps === "steps60"}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_volume_steps", { steps120: false }), setState)
                      }
                    >
                      60
                    </button>
                    <button
                      aria-pressed={state.volume_steps === "steps120"}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_volume_steps", { steps120: true }), setState)
                      }
                    >
                      120
                    </button>
                  </div>
                </div>
              )}

              {(!caps || caps.has_eq_switch) && (
                <>
                  <div className="row">
                    <span className="label">EQ Switch</span>
                    <div className="segmented">
                      <button
                        aria-pressed={state.eq_enabled === false}
                        disabled={!canControl || busy}
                        onClick={() =>
                          runCmd(() => invoke<DeviceState>("set_eq_enabled", { enabled: false }), setState)
                        }
                      >
                        OFF
                      </button>
                      <button
                        aria-pressed={state.eq_enabled === true}
                        disabled={!canControl || busy}
                        onClick={() =>
                          runCmd(() => invoke<DeviceState>("set_eq_enabled", { enabled: true }), setState)
                        }
                      >
                        ON
                      </button>
                    </div>
                  </div>

                  <div className="row">
                    <span className="label">EQ Preset</span>
                    <select
                      disabled={!canControl || busy}
                      value={state.eq_preset ?? 240}
                      onChange={(e) =>
                        runCmd(() => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }), setState)
                      }
                    >
                      {catalog.eq_presets.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </>
              )}
            </article>
          )}

          {showDisplaySystemCard && (
            <article className="card">
              <h2>Display &amp; System</h2>

              {(!caps || caps.has_display) && (
                <>
                  <div className="row-col">
                    <div className="row">
                      <span className="label">Brightness</span>
                      <span className="tabular">{state.brightness !== null ? `${state.brightness} / 5` : "—"}</span>
                    </div>
                    <input
                      type="range"
                      min={1}
                      max={5}
                      step={1}
                      value={state.brightness ?? 2}
                      disabled={!canControl || busy}
                      onChange={(e) => setState((s) => ({ ...s, brightness: Number(e.target.value) }))}
                      onPointerUp={(e) =>
                        runCmd(
                          () => invoke<DeviceState>("set_brightness", { level: Number((e.target as HTMLInputElement).value) }),
                          setState,
                        )
                      }
                      onKeyUp={(e) =>
                        runCmd(
                          () => invoke<DeviceState>("set_brightness", { level: Number((e.target as HTMLInputElement).value) }),
                          setState,
                        )
                      }
                    />
                  </div>

                  <div className="row">
                    <span className="label">Screen Timeout</span>
                    <select
                      disabled={!canControl || busy}
                      value={state.screen_timeout_sec ?? 15}
                      onChange={(e) =>
                        runCmd(
                          () => invoke<DeviceState>("set_screen_timeout", { seconds: Number(e.target.value) }),
                          setState,
                        )
                      }
                    >
                      {(() => {
                        const base = [5, 10, 15, 20, 25, 30];
                        const cur = state.screen_timeout_sec;
                        const opts = cur !== null && !base.includes(cur) ? [...base, cur].sort((a, b) => a - b) : base;
                        return opts.map((s) => (
                          <option key={s} value={s}>
                            {s === 0 ? "Never" : `${s}s`}
                          </option>
                        ));
                      })()}
                    </select>
                  </div>
                </>
              )}

              {(!caps || caps.has_screen_rotation) && (
                <div className="row">
                  <span className="label">Screen Rotation</span>
                  <div className="segmented">
                    {[
                      { code: 0, key: "deg0", label: "0°" },
                      { code: 1, key: "deg90", label: "90°" },
                      { code: 2, key: "deg180", label: "180°" },
                      { code: 3, key: "deg270", label: "270°" },
                    ].map((r) => (
                      <button
                        key={r.code}
                        aria-pressed={state.screen_rotation === r.key}
                        disabled={!canControl || busy}
                        onClick={() =>
                          runCmd(() => invoke<DeviceState>("set_screen_rotation", { code: r.code }), setState)
                        }
                      >
                        {r.label}
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {(!caps || caps.has_charge_protection) && (
                <div className="row">
                  <span className="label">Charge Protection</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.charge_protection === false}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_charge_protection", { enabled: false }), setState)
                      }
                    >
                      OFF
                    </button>
                    <button
                      aria-pressed={state.charge_protection === true}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_charge_protection", { enabled: true }), setState)
                      }
                    >
                      ON
                    </button>
                  </div>
                </div>
              )}

              {(!caps || caps.has_bt_multipoint) && (
                <div className="row">
                  <span className="label">BT Multipoint</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.bt_multipoint === false}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_bt_multipoint", { enabled: false }), setState)
                      }
                    >
                      OFF
                    </button>
                    <button
                      aria-pressed={state.bt_multipoint === true}
                      disabled={!canControl || busy}
                      onClick={() =>
                        runCmd(() => invoke<DeviceState>("set_bt_multipoint", { enabled: true }), setState)
                      }
                    >
                      ON
                    </button>
                  </div>
                </div>
              )}

              {(!caps || caps.has_uac_mode) && (
                <div className="row">
                  <span className="label">UAC Mode</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.uac_mode === "uac1"}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_uac_mode", { uac2: false }), setState)}
                    >
                      UAC 1.0
                    </button>
                    <button
                      aria-pressed={state.uac_mode === "uac2"}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_uac_mode", { uac2: true }), setState)}
                    >
                      UAC 2.0
                    </button>
                  </div>
                </div>
              )}

              {(!caps || caps.has_car_mode) && (
                <div className="row">
                  <span className="label">Car Mode</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.car_mode === false}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_car_mode", { enabled: false }), setState)}
                    >
                      OFF
                    </button>
                    <button
                      aria-pressed={state.car_mode === true}
                      disabled={!canControl || busy}
                      onClick={() => runCmd(() => invoke<DeviceState>("set_car_mode", { enabled: true }), setState)}
                    >
                      ON
                    </button>
                  </div>
                </div>
              )}
            </article>
          )}
        </section>
      )}

      {showPeqCard && (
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
      )}

      <AdvancedSettings
        state={state}
        catalog={catalog}
        busy={busy}
        onStateChange={setState}
        onLocalPatch={(updater) => setState(updater)}
        runCmd={runCmd}
      />

      <article className="card">
        <h2>Monitoring &amp; Desktop</h2>
        <div className="prefs-grid">
          <div className="row">
            <span className="label">Auto-Switch BT ↔ USB</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.auto_switch}
                disabled={busy}
                onClick={() => updateSetting({ auto_switch: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.auto_switch}
                disabled={busy}
                onClick={() => updateSetting({ auto_switch: true })}
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Close Window to Tray</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.close_to_tray}
                disabled={busy}
                onClick={() => updateSetting({ close_to_tray: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.close_to_tray}
                disabled={busy}
                onClick={() => updateSetting({ close_to_tray: true })}
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Launch at Login</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.autostart}
                disabled={busy}
                onClick={() => updateSetting({ autostart: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.autostart}
                disabled={busy}
                onClick={() => updateSetting({ autostart: true })}
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Live Poll Interval</span>
            <select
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
            <span className="label">Now Playing Widget</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.show_now_playing}
                disabled={busy}
                onClick={() => updateSetting({ show_now_playing: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.show_now_playing}
                disabled={busy}
                onClick={() => updateSetting({ show_now_playing: true })}
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Global Shortcuts</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.global_shortcuts_enabled}
                disabled={busy}
                onClick={() => updateSetting({ global_shortcuts_enabled: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.global_shortcuts_enabled}
                disabled={busy}
                onClick={() => updateSetting({ global_shortcuts_enabled: true })}
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Auto-Profile on BT</span>
            <select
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
            <span className="label">Auto-Profile on USB</span>
            <select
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

          <div className="row">
            <span className="label">Protocol Inspector (Dev)</span>
            <div className="segmented">
              <button
                aria-pressed={!settings.protocol_inspector_enabled}
                disabled={busy}
                onClick={() => updateSetting({ protocol_inspector_enabled: false })}
              >
                OFF
              </button>
              <button
                aria-pressed={settings.protocol_inspector_enabled}
                disabled={busy}
                onClick={() => updateSetting({ protocol_inspector_enabled: true })}
              >
                ON
              </button>
            </div>
          </div>
        </div>
        <p className="muted-note">
          {settings.global_shortcuts_enabled
            ? `Active hotkeys: ${settings.shortcut_toggle_gain} (Toggle Gain) · ${settings.shortcut_cycle_profile} (Cycle Headphone Profile). `
            : ""}
          BLE battery changes arrive immediately via Battery Service (0x2A19) notifications. USB sample rate &amp; bit depth are read live from the OS audio engine.
        </p>
      </article>

      <DiagnosticsPanel
        inspectorEnabled={settings.protocol_inspector_enabled}
        onError={setError}
      />

      {catalog.supported_devices.length > 0 && (
        <details className="card devices-details">
          <summary className="devices-summary">
            <span>Supported DAC/AMP Drivers ({catalog.supported_devices.length})</span>
            <span className="label">Multi-DAC Registry</span>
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
    </main>
  );
}
