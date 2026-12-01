import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { AdvancedSettings } from "./AdvancedSettings";
import { PeqEditor } from "./PeqEditor";
import {
  DEFAULT_SETTINGS,
  EMPTY_STATE,
  type AppSettings,
  type DeviceState,
  type HeadphoneProfile,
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

export function App() {
  const [state, setState] = useState<DeviceState>(EMPTY_STATE);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [profiles, setProfiles] = useState<HeadphoneProfile[]>([]);
  const [catalog, setCatalog] = useState<StaticCatalog>({
    dac_filters: [],
    eq_presets: [],
    bt_codec_bits: [],
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<StaticCatalog>("get_catalog").then(setCatalog).catch(() => {});
    invoke<DeviceState>("get_state").then(setState).catch(() => {});
    invoke<AppSettings>("get_app_settings").then(setSettings).catch(() => {});
    invoke<HeadphoneProfile[]>("list_profiles").then(setProfiles).catch(() => {});

    let unlistenState: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;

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

    return () => {
      unlistenState?.();
      unlistenSettings?.();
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

  const isBle = state.connected && state.transport === "ble";
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const pillStatus = state.connected ? "connected" : state.stale ? "stale" : "idle";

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
        <div className="metric-card">
          <span className="metric-label">Battery</span>
          <span className="metric-value">
            {state.battery_percent !== null ? `${state.battery_percent}%` : "—"}
          </span>
        </div>
        <div className="metric-card">
          <span className="metric-label">
            {state.transport === "usb_hid" ? "USB Audio Stream" : "Codec"}
          </span>
          <span className="metric-value">
            {state.transport === "usb_hid"
              ? formatUsbStream(state.usb_audio_format)
              : formatCodec(state.active_codec)}
          </span>
        </div>
        <div className="metric-card">
          <span className="metric-label">Volume</span>
          <span className="metric-value">
            {state.volume !== null ? `${state.volume} / ${maxVol}` : "—"}
          </span>
        </div>
        <div className="metric-card">
          <span className="metric-label">Firmware</span>
          <span className="metric-value">
            {state.firmware_version ? `v${state.firmware_version}` : "—"}
          </span>
        </div>
      </section>

      <section className="cards-grid">
        <article className="card">
          <h2>Audio &amp; DAC</h2>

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
              disabled={!isBle || busy}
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

          <div className="row">
            <span className="label">Gain</span>
            <div className="segmented">
              <button
                aria-pressed={state.gain === "low"}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_gain", { high: false }), setState)}
              >
                Low
              </button>
              <button
                aria-pressed={state.gain === "high"}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_gain", { high: true }), setState)}
              >
                High
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">DAC Filter (ESS)</span>
            <select
              disabled={!isBle || busy}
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

          <div className="row">
            <span className="label">Volume Steps</span>
            <div className="segmented">
              <button
                aria-pressed={state.volume_steps === "steps60"}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_volume_steps", { steps120: false }), setState)
                }
              >
                60
              </button>
              <button
                aria-pressed={state.volume_steps === "steps120"}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_volume_steps", { steps120: true }), setState)
                }
              >
                120
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Bluetooth EQ</span>
            <div className="segmented">
              <button
                aria-pressed={state.eq_enabled === false}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_eq_enabled", { enabled: false }), setState)
                }
              >
                OFF
              </button>
              <button
                aria-pressed={state.eq_enabled === true}
                disabled={!isBle || busy}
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
              disabled={!isBle || busy}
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
        </article>

        <article className="card">
          <h2>Display &amp; System</h2>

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
              disabled={!isBle || busy}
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
              disabled={!isBle || busy}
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
                  disabled={!isBle || busy}
                  onClick={() =>
                    runCmd(() => invoke<DeviceState>("set_screen_rotation", { code: r.code }), setState)
                  }
                >
                  {r.label}
                </button>
              ))}
            </div>
          </div>

          <div className="row">
            <span className="label">Charge Protection</span>
            <div className="segmented">
              <button
                aria-pressed={state.charge_protection === false}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_charge_protection", { enabled: false }), setState)
                }
              >
                OFF
              </button>
              <button
                aria-pressed={state.charge_protection === true}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_charge_protection", { enabled: true }), setState)
                }
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">BT Multipoint</span>
            <div className="segmented">
              <button
                aria-pressed={state.bt_multipoint === false}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_bt_multipoint", { enabled: false }), setState)
                }
              >
                OFF
              </button>
              <button
                aria-pressed={state.bt_multipoint === true}
                disabled={!isBle || busy}
                onClick={() =>
                  runCmd(() => invoke<DeviceState>("set_bt_multipoint", { enabled: true }), setState)
                }
              >
                ON
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">UAC Mode</span>
            <div className="segmented">
              <button
                aria-pressed={state.uac_mode === "uac1"}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_uac_mode", { uac2: false }), setState)}
              >
                UAC 1.0
              </button>
              <button
                aria-pressed={state.uac_mode === "uac2"}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_uac_mode", { uac2: true }), setState)}
              >
                UAC 2.0
              </button>
            </div>
          </div>

          <div className="row">
            <span className="label">Car Mode</span>
            <div className="segmented">
              <button
                aria-pressed={state.car_mode === false}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_car_mode", { enabled: false }), setState)}
              >
                OFF
              </button>
              <button
                aria-pressed={state.car_mode === true}
                disabled={!isBle || busy}
                onClick={() => runCmd(() => invoke<DeviceState>("set_car_mode", { enabled: true }), setState)}
              >
                ON
              </button>
            </div>
          </div>
        </article>
      </section>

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
        </div>
        <p className="muted-note">
          BLE battery changes arrive immediately via Battery Service (0x2A19) notifications. USB sample rate &amp; bit depth are read live from the OS audio engine.
        </p>
      </article>
    </main>
  );
}
