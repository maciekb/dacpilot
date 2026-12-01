import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

import {
  buildCurvePath,
  buildSingleBandPath,
  dbToY,
  freqToX,
  xToFreq,
  yToDb,
} from "./peqMath";
import {
  makeFlatBands,
  type DeviceState,
  type HeadphoneProfile,
  type PeqBand,
  type PeqFilterType,
  type PeqProfileData,
  type StaticCatalog,
} from "./types";

interface PeqEditorProps {
  state: DeviceState;
  catalog: StaticCatalog;
  profiles: HeadphoneProfile[];
  busy: boolean;
  onStateChange: (next: DeviceState) => void;
  onLocalPatch: (updater: (prev: DeviceState) => DeviceState) => void;
  onProfilesChange: (next: HeadphoneProfile[]) => void;
  onError: (msg: string | null) => void;
  runCmd: <T>(fn: () => Promise<T>, onOk?: (res: T) => void) => Promise<void>;
}

const SVG_W = 720;
const SVG_H = 250;
const PAD_L = 42;
const PAD_R = 16;
const PAD_T = 16;
const PAD_B = 28;
const PLOT_W = SVG_W - PAD_L - PAD_R;
const PLOT_H = SVG_H - PAD_T - PAD_B;
const FREQ_TICKS = [30, 60, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const DB_TICKS = [-12, -6, 0, 6, 12];
const DEBOUNCE_MS = 110;

function formatFreqTick(f: number): string {
  return f >= 1000 ? `${f / 1000}k` : String(f);
}

function downloadTextFile(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

export function PeqEditor({
  state,
  catalog,
  profiles,
  busy,
  onStateChange,
  onLocalPatch,
  onProfilesChange,
  onError,
  runCmd,
}: PeqEditorProps) {
  const isBle = state.connected && state.transport === "ble";
  const isUsb = state.connected && state.transport === "usb_hid";
  const caps = state.capabilities;
  const supportsPeq = caps ? caps.has_peq : true;
  const needsSaveToDac = caps ? caps.peq_needs_save_to_dac : isUsb;
  const canEdit =
    state.connected &&
    supportsPeq &&
    ((isUsb && state.eq_preset !== 0 && state.eq_preset !== 240) || isBle);

  const bands = useMemo(
    () => (state.peq_bands.length > 0 ? state.peq_bands : makeFlatBands()),
    [state.peq_bands],
  );
  const masterGain = state.master_gain_db ?? 0;

  const [selectedIdx, setSelectedIdx] = useState<number>(0);
  const [draggingIdx, setDraggingIdx] = useState<number | null>(null);
  const [profileName, setProfileName] = useState("");
  const [revertSnapshot, setRevertSnapshot] = useState<{
    key: string;
    masterGain: number;
    bands: PeqBand[];
  } | null>(null);

  const svgRef = useRef<SVGSVGElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const fileModeRef = useRef<"autoeq" | "json">("autoeq");
  const bandTimersRef = useRef<Map<number, number>>(new Map());
  const masterTimerRef = useRef<number | null>(null);

  // Capture a clean Revert snapshot whenever transport or preset changes with loaded bands
  const snapshotKey = `${state.transport ?? "none"}:${state.eq_preset ?? -1}`;
  useEffect(() => {
    if (state.connected && state.peq_bands.length > 0) {
      setRevertSnapshot((prev) => {
        if (prev && prev.key === snapshotKey) return prev;
        return {
          key: snapshotKey,
          masterGain: state.master_gain_db ?? 0,
          bands: state.peq_bands.map((b) => ({ ...b })),
        };
      });
    }
  }, [snapshotKey, state.connected, state.peq_bands, state.master_gain_db]);

  useEffect(() => {
    return () => {
      bandTimersRef.current.forEach((t) => window.clearTimeout(t));
      if (masterTimerRef.current !== null) {
        window.clearTimeout(masterTimerRef.current);
      }
    };
  }, []);

  function scheduleBandWrite(updated: PeqBand) {
    onLocalPatch((prev) => ({
      ...prev,
      peq_bands:
        prev.peq_bands.length > 0
          ? prev.peq_bands.map((b) => (b.index === updated.index ? updated : b))
          : makeFlatBands().map((b) => (b.index === updated.index ? updated : b)),
    }));
    const existing = bandTimersRef.current.get(updated.index);
    if (existing !== undefined) {
      window.clearTimeout(existing);
    }
    const timer = window.setTimeout(() => {
      bandTimersRef.current.delete(updated.index);
      invoke<DeviceState>("set_peq_band", { band: updated })
        .then(onStateChange)
        .catch((e) => onError(String(e)));
    }, DEBOUNCE_MS);
    bandTimersRef.current.set(updated.index, timer);
  }

  function scheduleMasterGainWrite(gainDb: number) {
    const rounded = Math.round(Math.min(Math.max(gainDb, -24), 12) * 10) / 10;
    onLocalPatch((prev) => ({ ...prev, master_gain_db: rounded }));
    if (masterTimerRef.current !== null) {
      window.clearTimeout(masterTimerRef.current);
    }
    masterTimerRef.current = window.setTimeout(() => {
      masterTimerRef.current = null;
      invoke<DeviceState>("set_master_gain", { gainDb: rounded })
        .then(onStateChange)
        .catch((e) => onError(String(e)));
    }, DEBOUNCE_MS);
  }

  function svgCoords(clientX: number, clientY: number): { x: number; y: number } | null {
    const svg = svgRef.current;
    if (!svg) return null;
    const rect = svg.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return null;
    return {
      x: ((clientX - rect.left) / rect.width) * SVG_W,
      y: ((clientY - rect.top) / rect.height) * SVG_H,
    };
  }

  function handleNodePointerDown(idx: number, e: React.PointerEvent<SVGCircleElement>) {
    if (!canEdit) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    setSelectedIdx(idx);
    setDraggingIdx(idx);
  }

  function handleSvgPointerMove(e: React.PointerEvent<SVGSVGElement>) {
    if (draggingIdx === null || !canEdit) return;
    const pt = svgCoords(e.clientX, e.clientY);
    if (!pt) return;
    const current = bands.find((b) => b.index === draggingIdx);
    if (!current) return;
    const freq_hz = xToFreq(pt.x, PAD_L, PLOT_W);
    const gain_db = yToDb(pt.y, PAD_T, PLOT_H);
    scheduleBandWrite({ ...current, freq_hz, gain_db });
  }

  function handleSvgPointerUp() {
    setDraggingIdx(null);
  }

  function handleNodeWheel(idx: number, e: React.WheelEvent) {
    if (!canEdit) return;
    e.preventDefault();
    setSelectedIdx(idx);
    const current = bands.find((b) => b.index === idx);
    if (!current) return;
    const factor = e.deltaY < 0 ? 1.1 : 1 / 1.1;
    const nextQ = Math.round(Math.min(Math.max(current.q * factor, 0.1), 20) * 100) / 100;
    scheduleBandWrite({ ...current, q: nextQ });
  }

  async function handleFileSelected(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    const text = await file.text();
    const baseName = file.name.replace(/\.(txt|json)$/i, "");
    const cmdName = fileModeRef.current === "autoeq" ? "parse_autoeq_text" : "parse_peq_json_text";
    const arg = fileModeRef.current === "autoeq" ? { text, name: baseName } : { json: text, name: baseName };

    await runCmd(async () => {
      const parsed = await invoke<PeqProfileData>(cmdName, arg);
      setProfileName(parsed.name);
      return invoke<DeviceState>("apply_peq_bands", {
        masterGainDb: parsed.preamp_db,
        bands: parsed.bands,
      });
    }, onStateChange);
  }

  async function handleExport(kind: "autoeq" | "json") {
    const profile: PeqProfileData = {
      name: profileName.trim() || `BTR17-PEQ`,
      preamp_db: masterGain,
      bands,
    };
    await runCmd(async () => {
      if (kind === "autoeq") {
        const txt = await invoke<string>("export_autoeq_text", { profile });
        downloadTextFile(`${profile.name}.txt`, txt, "text/plain;charset=utf-8");
      } else {
        const json = await invoke<string>("export_peq_json_text", { profile });
        downloadTextFile(`${profile.name}.json`, json, "application/json;charset=utf-8");
      }
    });
  }

  async function handleSaveHeadphoneProfile() {
    const name = profileName.trim();
    if (!name) {
      onError("Enter a profile name first (e.g. Sennheiser HD650).");
      return;
    }
    const existing = profiles.find((p) => p.name.toLowerCase() === name.toLowerCase());
    const payload: HeadphoneProfile = {
      id: existing?.id ?? "",
      name,
      master_gain_db: masterGain,
      bands,
      gain: state.gain,
      dac_filter: state.dac_filter,
    };
    await runCmd(() => invoke<HeadphoneProfile[]>("save_profile", { profile: payload }), (next) => {
      onProfilesChange(next);
      setProfileName("");
    });
  }

  const { linePath, areaPath } = useMemo(
    () => buildCurvePath(bands, masterGain, PAD_L, PAD_T, PLOT_W, PLOT_H),
    [bands, masterGain],
  );

  const selectedBand = bands.find((b) => b.index === selectedIdx) ?? bands[0];
  const selectedBandPath = useMemo(
    () =>
      selectedBand
        ? buildSingleBandPath(selectedBand, PAD_L, PAD_T, PLOT_W, PLOT_H)
        : "",
    [selectedBand],
  );

  const usbPresets = catalog.eq_presets.filter((p) => p.custom || p.id === 240);

  return (
    <article className="card">
      <div className="row wrap-row">
        <div className="brand">
          <h2>Parametric EQ (10-Band)</h2>
          <span className="pill" data-status={canEdit ? "connected" : "idle"}>
            {isUsb ? "USB HID" : isBle ? "Bluetooth BLE" : "Offline"}
          </span>
        </div>

        <div className="actions">
          {isUsb && (
            <select
              aria-label="USB PEQ Preset"
              disabled={busy}
              value={state.eq_preset ?? 0}
              onChange={(e) =>
                runCmd(() => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }), onStateChange)
              }
            >
              <option value={0}>OFF</option>
              {usbPresets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          )}
          {isBle && (
            <select
              aria-label="Bluetooth EQ Preset"
              disabled={busy}
              value={state.eq_preset ?? 160}
              onChange={(e) =>
                runCmd(() => invoke<DeviceState>("set_eq_preset", { id: Number(e.target.value) }), onStateChange)
              }
            >
              {catalog.eq_presets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          )}

          <button
            className="btn"
            disabled={!canEdit || busy}
            onClick={() =>
              runCmd(
                () =>
                  invoke<DeviceState>("apply_peq_bands", {
                    masterGainDb: 0,
                    bands: makeFlatBands(),
                  }),
                onStateChange,
              )
            }
          >
            Flat
          </button>

          <button
            className="btn"
            disabled={!canEdit || busy || !revertSnapshot}
            onClick={() => {
              if (!revertSnapshot) return;
              runCmd(
                () =>
                  invoke<DeviceState>("apply_peq_bands", {
                    masterGainDb: revertSnapshot.masterGain,
                    bands: revertSnapshot.bands,
                  }),
                onStateChange,
              );
            }}
          >
            Revert
          </button>

          {isBle && (
            <button
              className="btn"
              disabled={busy}
              onClick={() => runCmd(() => invoke<DeviceState>("reset_eq"), onStateChange)}
            >
              Reset Preset
            </button>
          )}

          {needsSaveToDac && (
            <button
              className="btn btn-primary"
              disabled={!canEdit || busy}
              onClick={() => runCmd(() => invoke("save_usb_peq"))}
            >
              Save to DAC
            </button>
          )}
        </div>
      </div>

      {!state.connected ? (
        <p className="muted-note">
          Connect BTR17 via Bluetooth or USB to inspect and shape the 10-band hardware PEQ curve.
        </p>
      ) : isUsb && state.eq_preset === 0 ? (
        <p className="muted-note">
          USB UAC PEQ is currently OFF. Choose a USER1–USER10 preset above (or from the menu bar) to load and edit bands.
        </p>
      ) : (
        <>
          <div className="peq-toolbar">
            <div className="actions">
              <button
                className="btn"
                disabled={!canEdit || busy}
                onClick={() => {
                  fileModeRef.current = "autoeq";
                  fileInputRef.current?.click();
                }}
              >
                Import AutoEQ .txt
              </button>
              <button className="btn" disabled={busy} onClick={() => handleExport("autoeq")}>
                Export .txt
              </button>
              <button
                className="btn"
                disabled={!canEdit || busy}
                onClick={() => {
                  fileModeRef.current = "json";
                  fileInputRef.current?.click();
                }}
              >
                Import JSON
              </button>
              <button className="btn" disabled={busy} onClick={() => handleExport("json")}>
                Export JSON
              </button>
              <input
                ref={fileInputRef}
                type="file"
                accept=".txt,.json"
                hidden
                onChange={handleFileSelected}
              />
            </div>

            <div className="master-gain-bar">
              <span className="label">Master Gain</span>
              <input
                type="range"
                min={-24}
                max={12}
                step={0.1}
                value={masterGain}
                disabled={!canEdit || busy}
                onChange={(e) => scheduleMasterGainWrite(Number(e.target.value))}
              />
              <strong className="tabular">
                {masterGain >= 0 ? `+${masterGain.toFixed(1)}` : masterGain.toFixed(1)} dB
              </strong>
            </div>
          </div>

          <div className="peq-chart-wrap">
            <svg
              ref={svgRef}
              className="peq-svg"
              viewBox={`0 0 ${SVG_W} ${SVG_H}`}
              role="img"
              aria-label="Interactive PEQ frequency response graph (20 Hz to 20 kHz)"
              onPointerMove={handleSvgPointerMove}
              onPointerUp={handleSvgPointerUp}
              onPointerCancel={handleSvgPointerUp}
            >
              {FREQ_TICKS.map((f) => {
                const x = freqToX(f, PAD_L, PLOT_W);
                return (
                  <g key={f}>
                    <line className="peq-grid" x1={x} y1={PAD_T} x2={x} y2={PAD_T + PLOT_H} />
                    <text className="peq-axis-label" x={x} y={SVG_H - 8} textAnchor="middle">
                      {formatFreqTick(f)}
                    </text>
                  </g>
                );
              })}

              {DB_TICKS.map((db) => {
                const y = dbToY(db, PAD_T, PLOT_H);
                return (
                  <g key={db}>
                    <line
                      className={db === 0 ? "peq-zero-line" : "peq-grid"}
                      x1={PAD_L}
                      y1={y}
                      x2={PAD_L + PLOT_W}
                      y2={y}
                    />
                    <text className="peq-axis-label" x={PAD_L - 6} y={y + 4} textAnchor="end">
                      {db > 0 ? `+${db}` : db}
                    </text>
                  </g>
                );
              })}

              <path className="peq-area" d={areaPath} />
              {selectedBandPath && <path className="peq-band-curve" d={selectedBandPath} />}
              <path className="peq-curve" d={linePath} />

              {bands.map((b) => {
                const cx = freqToX(b.freq_hz, PAD_L, PLOT_W);
                const cy = dbToY(b.gain_db, PAD_T, PLOT_H);
                const isSelected = b.index === selectedIdx;
                return (
                  <g key={b.index}>
                    <circle
                      className="peq-node"
                      data-selected={isSelected ? "true" : "false"}
                      cx={cx}
                      cy={cy}
                      r={isSelected ? 9 : 7}
                      onPointerDown={(e) => handleNodePointerDown(b.index, e)}
                      onWheel={(e) => handleNodeWheel(b.index, e)}
                    />
                    <text className="peq-node-label" x={cx} y={cy + 3.5} textAnchor="middle">
                      {b.index + 1}
                    </text>
                  </g>
                );
              })}
            </svg>
            <p className="muted-note">
              Drag nodes horizontally for frequency (20 Hz–20 kHz) and vertically for gain (±12 dB). Scroll mouse wheel on a node to adjust Q.
            </p>
          </div>

          <div className="peq-table">
            <div className="peq-row peq-header">
              <span>Band</span>
              <span>Type</span>
              <span>Freq (Hz)</span>
              <span>Gain</span>
              <span>dB</span>
              <span>Q</span>
            </div>
            {bands.map((b) => (
              <div
                key={b.index}
                className="peq-row"
                data-selected={b.index === selectedIdx ? "true" : "false"}
                onClick={() => setSelectedIdx(b.index)}
              >
                <span className="peq-idx">#{b.index + 1}</span>
                <select
                  aria-label={`Band ${b.index + 1} filter type`}
                  disabled={!canEdit || busy}
                  value={b.filter_type}
                  onChange={(e) =>
                    scheduleBandWrite({ ...b, filter_type: e.target.value as PeqFilterType })
                  }
                >
                  <option value="pk">PK</option>
                  <option value="lsc">LSC</option>
                  <option value="hsc">HSC</option>
                </select>
                <input
                  className="num-input"
                  type="number"
                  min={20}
                  max={20000}
                  step={1}
                  value={b.freq_hz}
                  disabled={!canEdit || busy}
                  onChange={(e) => {
                    const f = Math.min(Math.max(Math.round(Number(e.target.value) || 20), 20), 20000);
                    scheduleBandWrite({ ...b, freq_hz: f });
                  }}
                />
                <input
                  type="range"
                  min={-12}
                  max={12}
                  step={0.1}
                  value={b.gain_db}
                  disabled={!canEdit || busy}
                  onChange={(e) => scheduleBandWrite({ ...b, gain_db: Number(e.target.value) })}
                />
                <span className="tabular">
                  {b.gain_db >= 0 ? `+${b.gain_db.toFixed(1)}` : b.gain_db.toFixed(1)}
                </span>
                <input
                  className="num-input"
                  type="number"
                  min={0.1}
                  max={20}
                  step={0.05}
                  value={b.q}
                  disabled={!canEdit || busy}
                  onChange={(e) => {
                    const q = Math.round(Math.min(Math.max(Number(e.target.value) || 0.71, 0.1), 20) * 100) / 100;
                    scheduleBandWrite({ ...b, q });
                  }}
                />
              </div>
            ))}
          </div>
        </>
      )}

      <div className="profiles-section">
        <div className="row wrap-row">
          <h3>Headphone Profiles</h3>
          <div className="actions">
            <input
              className="text-input"
              type="text"
              placeholder="Profile name (e.g. HD600 Harman)"
              value={profileName}
              onChange={(e) => setProfileName(e.target.value)}
            />
            <button className="btn" disabled={busy} onClick={handleSaveHeadphoneProfile}>
              Save Current
            </button>
          </div>
        </div>

        {profiles.length === 0 ? (
          <p className="muted-note">
            No saved profiles yet. Save your current PEQ + Gain + DAC filter setup for 1-click switching per headphone.
          </p>
        ) : (
          <div className="profile-chips">
            {profiles.map((p) => (
              <div key={p.id} className="profile-chip">
                <button
                  className="btn"
                  disabled={!canEdit || busy}
                  title={`Apply ${p.name} (Preamp ${p.master_gain_db.toFixed(1)} dB)`}
                  onClick={() =>
                    runCmd(() => invoke<DeviceState>("apply_profile", { profile: p }), onStateChange)
                  }
                >
                  {p.name}
                </button>
                <button
                  className="btn btn-icon"
                  aria-label={`Delete ${p.name}`}
                  disabled={busy}
                  onClick={() =>
                    runCmd(() => invoke<HeadphoneProfile[]>("delete_profile", { id: p.id }), onProfilesChange)
                  }
                >
                  ×
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </article>
  );
}
