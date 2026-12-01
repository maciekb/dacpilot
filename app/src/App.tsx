import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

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

interface DeviceState {
  connected: boolean;
  transport: TransportKind | null;
  model: string;
  device_name: string | null;
  firmware_version: string | null;
  battery_percent: number | null;
  active_codec: string | { unknown: number } | null;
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

interface StaticCatalog {
  dac_filters: { id: number; name: string }[];
  eq_presets: { id: number; label: string; custom: boolean }[];
}

const EMPTY_STATE: DeviceState = {
  connected: false,
  transport: null,
  model: "No device",
  device_name: null,
  firmware_version: null,
  battery_percent: null,
  active_codec: null,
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

export function App() {
  const [state, setState] = useState<DeviceState>(EMPTY_STATE);
  const [catalog, setCatalog] = useState<StaticCatalog>({ dac_filters: [], eq_presets: [] });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<StaticCatalog>("get_catalog").then(setCatalog).catch(() => {});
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

  const isBle = state.connected && state.transport === "ble";
  const isUsb = state.connected && state.transport === "usb_hid";
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;

  return (
    <main className="content-grid">
      <header className="topbar">
        <div className="brand">
          <h1>DacPilot</h1>
          <span className="pill" data-status={state.connected ? "connected" : "idle"}>
            {state.connected
              ? `${state.model} · ${state.transport === "usb_hid" ? "USB HID" : "BLE"}`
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

      <section className="metrics-grid" aria-label="Live telemetry">
        <div className="metric-card">
          <span className="metric-label">Battery</span>
          <span className="metric-value">
            {state.battery_percent !== null ? `${state.battery_percent}%` : "—"}
          </span>
        </div>
        <div className="metric-card">
          <span className="metric-label">Codec</span>
          <span className="metric-value">{formatCodec(state.active_codec)}</span>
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
              onMouseUp={(e) => {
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
              onMouseUp={(e) =>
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
              {[5, 10, 15, 20, 25, 30].map((s) => (
                <option key={s} value={s}>
                  {s}s
                </option>
              ))}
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
            <button
              className="btn btn-primary"
              disabled={busy}
              onClick={() => runCmd(() => invoke("save_usb_peq"))}
            >
              Save to DAC
            </button>
          )}
        </div>

        {!isUsb ? (
          <p className="muted-note">
            Connect BTR17 in USB (PC) mode to inspect and edit hardware UAC PEQ bands (HID Report 0x07).
          </p>
        ) : (
          <div className="peq-table">
            <div className="row">
              <span className="label">Master Gain</span>
              <strong>{state.master_gain_db !== null ? `${state.master_gain_db.toFixed(1)} dB` : "—"}</strong>
            </div>
            {state.peq_bands.map((b) => (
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
                  onMouseUp={(e) => {
                    const updated = { ...b, gain_db: Number((e.target as HTMLInputElement).value) };
                    runCmd(() => invoke<DeviceState>("set_usb_peq_band", { band: updated }), setState);
                  }}
                />
                <span>{b.gain_db >= 0 ? `+${b.gain_db.toFixed(1)}` : b.gain_db.toFixed(1)} dB</span>
                <span>Q {b.q.toFixed(2)}</span>
              </div>
            ))}
          </div>
        )}
      </article>
    </main>
  );
}
