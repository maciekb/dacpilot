import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type TransportKind = "ble" | "usb_hid" | "spp";
type GainLevel = "low" | "high";
type VolumeSteps = "steps60" | "steps120";
type UacMode = "uac1" | "uac2";
type ScreenRotation = "deg0" | "deg90" | "deg180" | "deg270";

interface PeqBand {
  index: number;
  freq_hz: number;
  gain_db: number;
  q: number;
  filter_type: "pk" | "lsc" | "hsc";
}

interface UsbAudioFormat {
  device_name: string;
  sample_rate_hz: number;
  bit_depth: number | null;
  channels: number | null;
}

interface DeviceState {
  connected: boolean;
  stale: boolean;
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
  gain: GainLevel | null;
  dac_filter: number | null;
  eq_enabled: boolean | null;
  eq_preset: number | null;
  master_gain_db: number | null;
  peq_bands: PeqBand[];
  brightness: number | null;
  screen_timeout_sec: number | null;
  screen_rotation: ScreenRotation | null;
  charge_protection: boolean | null;
  car_mode: boolean | null;
  uac_mode: UacMode | null;
  bt_multipoint: boolean | null;
  idle_power_off_min: number | null;
  bt_codecs_mask: number | null;
}

interface AppSettings {
  auto_switch: boolean;
  close_to_tray: boolean;
  poll_interval_sec: number;
  autostart: boolean;
}

interface StaticCatalog {
  dac_filters: { id: number; name: string }[];
  eq_presets: { id: number; label: string; custom: boolean }[];
}

const EMPTY_STATE: DeviceState = {
  connected: false,
  stale: false,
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
  gain: null,
  dac_filter: null,
  eq_enabled: null,
  eq_preset: null,
  master_gain_db: null,
  peq_bands: [],
  brightness: null,
  screen_timeout_sec: null,
  screen_rotation: null,
  charge_protection: null,
  car_mode: null,
  uac_mode: null,
  bt_multipoint: null,
  idle_power_off_min: null,
  bt_codecs_mask: null,
};

const DEFAULT_SETTINGS: AppSettings = {
  auto_switch: true,
  close_to_tray: true,
  poll_interval_sec: 4,
  autostart: false,
};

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
  const [catalog, setCatalog] = useState<StaticCatalog>({ dac_filters: [], eq_presets: [] });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<StaticCatalog>("get_catalog").then(setCatalog).catch(() => {});
    invoke<DeviceState>("get_state").then(setState).catch(() => {});
    invoke<AppSettings>("get_app_settings").then(setSettings).catch(() => {});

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
  const isUsb = state.connected && state.transport === "usb_hid";
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const pillStatus = state.connected ? "connected" : state.stale ? "stale" : "idle";
  const usbPresets = catalog.eq_presets.filter((p) => p.custom || p.id === 240);

  return (
    <main className="content-grid">
      <header className="topbar">
        <div className="brand">
          <h1>DacPilot</h1>
          <span className="pill" data-status={pillStatus}>
            {state.connected
              ? `${state.model} · ${state.transport === "usb_hid" ? "USB HID" : "BLE"}`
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
          <h2>Audio & DAC</h2>

          <div className="row-col">
            <div className="row">
              <span className="label">Volume</span>
              <span>{state.volume ?? "—"}</span>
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
          <h2>Display & System</h2>

          <div className="row-col">
            <div className="row">
              <span className="label">Brightness</span>
              <span>{state.brightness !== null ? `${state.brightness} / 5` : "—"}</span>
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

      <article className="card">
        <div className="row">
          <h2>USB UAC PEQ</h2>
          {isUsb && (
            <div className="actions">
              <select
                aria-label="USB PEQ Preset"
                disabled={busy}
                value={state.eq_preset ?? 0}
                onChange={(e) =>
                  runCmd(() => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }), setState)
                }
              >
                <option value={0}>OFF</option>
                {usbPresets.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={() => runCmd(() => invoke("save_usb_peq"))}
              >
                Save to DAC
              </button>
            </div>
          )}
        </div>

        {!isUsb ? (
          <p className="muted-note">
            Connect BTR17 in USB (PC) mode to inspect OS USB audio format and edit hardware UAC PEQ bands (HID Report 0x07).
          </p>
        ) : (
          <div className="peq-table">
            {state.usb_audio_format && (
              <div className="row">
                <span className="label">OS Audio Endpoint</span>
                <strong>
                  {state.usb_audio_format.device_name} · {formatUsbStream(state.usb_audio_format)}
                  {state.usb_audio_format.channels ? ` · ${state.usb_audio_format.channels}ch` : ""}
                </strong>
              </div>
            )}
            <div className="row">
              <span className="label">Master Gain</span>
              <strong>{state.master_gain_db !== null ? `${state.master_gain_db.toFixed(1)} dB` : "—"}</strong>
            </div>
            {state.eq_preset === 0 ? (
              <p className="muted-note">
                UAC PEQ is currently OFF. Select a USER1–USER10 preset above or from the menu bar to load and edit bands.
              </p>
            ) : (
              state.peq_bands.map((b) => (
                <div key={b.index} className="peq-row">
                  <span>#{b.index + 1}</span>
                  <span>{b.freq_hz} Hz</span>
                  <input
                    type="range"
                    min={-12}
                    max={12}
                    step={0.1}
                    value={b.gain_db}
                    disabled={busy}
                    onChange={(e) => {
                      const g = Number(e.target.value);
                      setState((s) => ({
                        ...s,
                        peq_bands: s.peq_bands.map((x) => (x.index === b.index ? { ...x, gain_db: g } : x)),
                      }));
                    }}
                    onPointerUp={(e) => {
                      const updated = { ...b, gain_db: Number((e.target as HTMLInputElement).value) };
                      runCmd(() => invoke<DeviceState>("set_usb_peq_band", { band: updated }), setState);
                    }}
                    onKeyUp={(e) => {
                      const updated = { ...b, gain_db: Number((e.target as HTMLInputElement).value) };
                      runCmd(() => invoke<DeviceState>("set_usb_peq_band", { band: updated }), setState);
                    }}
                  />
                  <span>{b.gain_db >= 0 ? `+${b.gain_db.toFixed(1)}` : b.gain_db.toFixed(1)} dB</span>
                  <span>Q {b.q.toFixed(2)}</span>
                </div>
              ))
            )}
          </div>
        )}
      </article>

      <article className="card">
        <h2>Monitoring & Desktop</h2>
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
