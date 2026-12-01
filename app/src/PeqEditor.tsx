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

const SVG_W = 760;
const SVG_H = 260;
const PAD_L = 42;
const PAD_R = 16;
const PAD_T = 18;
const PAD_B = 28;
const PLOT_W = SVG_W - PAD_L - PAD_R;
const PLOT_H = SVG_H - PAD_T - PAD_B;
const FREQ_TICKS = [30, 60, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const DB_TICKS = [-12, -6, 0, 6, 12];
const DEBOUNCE_MS = 110;

function formatFreqTick(f: number): string {
  return f >= 1000 ? `${(f / 1000).toFixed(f % 1000 === 0 ? 0 : 1)}k` : String(f);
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
  const activePresetInfo = catalog.eq_presets.find((p) => p.id === state.eq_preset);
  const isEditablePreset = activePresetInfo ? activePresetInfo.custom : false;
  const canEdit = state.connected && supportsPeq && isEditablePreset;

  const bands = useMemo(
    () => (state.peq_bands.length > 0 ? state.peq_bands : makeFlatBands()),
    [state.peq_bands],
  );
  const masterGain = state.master_gain_db ?? 0;

  const [selectedIdx, setSelectedIdx] = useState<number>(0);
  const [showAllBands, setShowAllBands] = useState(false);
  const [armedReset, setArmedReset] = useState(false);
  const [draggingIdx, setDraggingIdx] = useState<number | null>(null);
  const [profileName, setProfileName] = useState("");
  const [revertSnapshot, setRevertSnapshot] = useState<{
    key: string;
    masterGain: number;
    bands: PeqBand[];
  } | null>(null);

  const svgRef = useRef<SVGSVGElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const ioMenuRef = useRef<HTMLDetailsElement | null>(null);
  const fileModeRef = useRef<"autoeq" | "json">("autoeq");
  const dragModeRef = useRef<{ kind: "pos" } | { kind: "q"; startY: number; startQ: number }>({
    kind: "pos",
  });
  const bandTimersRef = useRef<Map<number, number>>(new Map());
  const masterTimerRef = useRef<number | null>(null);
  const wheelCtxRef = useRef({
    canEdit,
    selectedIdx,
    bands,
    scheduleBandWrite: (_b: PeqBand) => {},
  });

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
    setArmedReset(false);
  }, [snapshotKey]);

  useEffect(() => {
    if (!armedReset) return;
    const t = window.setTimeout(() => setArmedReset(false), 6000);
    return () => window.clearTimeout(t);
  }, [armedReset]);

  useEffect(() => {
    return () => {
      bandTimersRef.current.forEach((t) => window.clearTimeout(t));
      if (masterTimerRef.current !== null) {
        window.clearTimeout(masterTimerRef.current);
      }
    };
  }, []);

  function closeIoMenu() {
    if (ioMenuRef.current) ioMenuRef.current.open = false;
  }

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

  wheelCtxRef.current = { canEdit, selectedIdx, bands, scheduleBandWrite };

  // Native non-passive wheel listener: Cmd/Ctrl + scroll adjusts Q without scrolling the window.
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    function onWheel(e: WheelEvent) {
      if (!(e.metaKey || e.ctrlKey)) return;
      const ctx = wheelCtxRef.current;
      if (!ctx.canEdit) return;
      e.preventDefault();
      const target = e.target as Element | null;
      const attr = target?.getAttribute("data-band-index");
      const targetIdx = attr !== null && attr !== undefined ? Number(attr) : ctx.selectedIdx;
      const current = ctx.bands.find((b) => b.index === targetIdx);
      if (!current) return;
      if (targetIdx !== ctx.selectedIdx) setSelectedIdx(targetIdx);
      const factor = Math.exp(-e.deltaY * 0.004);
      const nextQ = Math.round(Math.min(Math.max(current.q * factor, 0.1), 20) * 100) / 100;
      if (nextQ !== current.q) {
        ctx.scheduleBandWrite({ ...current, q: nextQ });
      }
    }
    svg.addEventListener("wheel", onWheel, { passive: false });
    return () => svg.removeEventListener("wheel", onWheel);
  }, [state.connected, isUsb, state.eq_preset]);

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
    setSelectedIdx(idx);
    if (!canEdit) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const current = bands.find((b) => b.index === idx);
    if (e.altKey && current) {
      dragModeRef.current = { kind: "q", startY: e.clientY, startQ: current.q };
    } else {
      dragModeRef.current = { kind: "pos" };
    }
    setDraggingIdx(idx);
  }

  function handleSvgPointerMove(e: React.PointerEvent<SVGSVGElement>) {
    if (draggingIdx === null || !canEdit) return;
    const current = bands.find((b) => b.index === draggingIdx);
    if (!current) return;
    if (dragModeRef.current.kind === "q") {
      const dy = dragModeRef.current.startY - e.clientY;
      const nextQ =
        Math.round(Math.min(Math.max(dragModeRef.current.startQ * Math.exp(dy / 70), 0.1), 20) * 100) /
        100;
      if (nextQ !== current.q) {
        scheduleBandWrite({ ...current, q: nextQ });
      }
      return;
    }
    const pt = svgCoords(e.clientX, e.clientY);
    if (!pt) return;
    const freq_hz = xToFreq(pt.x, PAD_L, PLOT_W);
    const gain_db = yToDb(pt.y, PAD_T, PLOT_H);
    scheduleBandWrite({ ...current, freq_hz, gain_db });
  }

  function handleSvgPointerUp() {
    setDraggingIdx(null);
    dragModeRef.current = { kind: "pos" };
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
    closeIoMenu();
    const profile: PeqProfileData = {
      name: profileName.trim() || `DacPilot-PEQ`,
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

  const isDirty = useMemo(() => {
    if (!revertSnapshot || revertSnapshot.key !== snapshotKey) return false;
    if (Math.abs(revertSnapshot.masterGain - masterGain) >= 0.05) return true;
    if (revertSnapshot.bands.length !== bands.length) return true;
    return bands.some((b, i) => {
      const s = revertSnapshot.bands[i];
      return (
        !s ||
        s.freq_hz !== b.freq_hz ||
        Math.abs(s.gain_db - b.gain_db) >= 0.05 ||
        Math.abs(s.q - b.q) >= 0.005 ||
        s.filter_type !== b.filter_type
      );
    });
  }, [revertSnapshot, snapshotKey, masterGain, bands]);

  const isFlat = useMemo(() => {
    if (Math.abs(masterGain) >= 0.05) return false;
    const flat = makeFlatBands();
    if (bands.length !== flat.length) return false;
    return bands.every((b, i) => {
      const f = flat[i];
      return (
        b.freq_hz === f.freq_hz &&
        Math.abs(b.gain_db) < 0.05 &&
        Math.abs(b.q - f.q) < 0.005 &&
        b.filter_type === f.filter_type
      );
    });
  }, [masterGain, bands]);

  const usbPresets = catalog.eq_presets.filter((p) => p.custom || p.id === 240);

  return (
    <>
      <article className="card">
        <div className="peq-header-bar">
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

            {state.connected && !(isUsb && state.eq_preset === 0) && (
              <div className="master-gain-bar">
                <span className="label">Preamp</span>
                <input
                  type="range"
                  aria-label="Master Gain Preamp"
                  min={-24}
                  max={12}
                  step={0.1}
                  value={masterGain}
                  disabled={!canEdit || busy}
                  onChange={(e) => scheduleMasterGainWrite(Number(e.target.value))}
                />
                <strong className="tabular preamp-val">
                  {masterGain >= 0 ? `+${masterGain.toFixed(1)}` : masterGain.toFixed(1)} dB
                </strong>
              </div>
            )}
          </div>

          <div className="actions">
            <button
              className="btn btn-sm"
              title="Revert changes made since loading this preset"
              disabled={!canEdit || busy || !isDirty}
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

            {armedReset ? (
              <>
                <button
                  className="btn btn-sm btn-danger"
                  disabled={!canEdit || busy}
                  onClick={() => {
                    setArmedReset(false);
                    setRevertSnapshot({
                      key: snapshotKey,
                      masterGain,
                      bands: bands.map((b) => ({ ...b })),
                    });
                    runCmd(
                      () =>
                        invoke<DeviceState>("apply_peq_bands", {
                          masterGainDb: 0,
                          bands: makeFlatBands(),
                        }),
                      onStateChange,
                    );
                  }}
                >
                  Confirm Reset {activePresetInfo?.label ?? ""}?
                </button>
                <button
                  className="btn btn-sm btn-ghost"
                  disabled={busy}
                  onClick={() => setArmedReset(false)}
                >
                  Cancel
                </button>
              </>
            ) : (
              <button
                className="btn btn-sm"
                title="Reset current preset to flat (0 dB); requires confirmation and can be undone via Revert"
                disabled={!canEdit || busy || isFlat}
                onClick={() => setArmedReset(true)}
              >
                Reset
              </button>
            )}

            <details ref={ioMenuRef} className="menu-dropdown">
              <summary className="btn btn-sm">Import / Export ▾</summary>
              <div className="menu-popover">
                <button
                  className="menu-item"
                  disabled={!canEdit || busy}
                  onClick={() => {
                    closeIoMenu();
                    fileModeRef.current = "autoeq";
                    fileInputRef.current?.click();
                  }}
                >
                  Import AutoEQ (.txt)
                </button>
                <button className="menu-item" disabled={busy} onClick={() => handleExport("autoeq")}>
                  Export AutoEQ (.txt)
                </button>
                <button
                  className="menu-item"
                  disabled={!canEdit || busy}
                  onClick={() => {
                    closeIoMenu();
                    fileModeRef.current = "json";
                    fileInputRef.current?.click();
                  }}
                >
                  Import JSON (fiiocontrol)
                </button>
                <button className="menu-item" disabled={busy} onClick={() => handleExport("json")}>
                  Export JSON
                </button>
              </div>
            </details>
            <input
              ref={fileInputRef}
              type="file"
              accept=".txt,.json"
              hidden
              onChange={handleFileSelected}
            />

            {needsSaveToDac && (
              <button
                className="btn btn-primary btn-sm"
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
            Connect your DAC via Bluetooth or USB to inspect and shape the 10-band hardware PEQ curve.
          </p>
        ) : isUsb && state.eq_preset === 0 ? (
          <p className="muted-note">
            USB UAC PEQ is currently OFF. Choose a USER1–USER10 preset above to load and edit bands.
          </p>
        ) : (
          <>
            {!isEditablePreset && (
              <div className="readonly-bar">
                <span className="label">
                  <strong>{activePresetInfo?.label ?? "Current preset"}</strong> is read-only. Select a
                  USER1–USER10 slot to edit PEQ bands.
                </span>
                <button
                  className="btn btn-sm"
                  disabled={busy}
                  onClick={() =>
                    runCmd(async () => {
                      if (isBle && !state.eq_enabled) {
                        await invoke<DeviceState>("set_eq_enabled", { enabled: true });
                      }
                      return invoke<DeviceState>("set_eq_preset", { id: 160 });
                    }, onStateChange)
                  }
                >
                  Switch to USER1
                </button>
              </div>
            )}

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
                        data-band-index={b.index}
                        data-selected={isSelected ? "true" : "false"}
                        data-disabled={!canEdit ? "true" : "false"}
                        cx={cx}
                        cy={cy}
                        r={isSelected ? 9 : 7}
                        onPointerDown={(e) => handleNodePointerDown(b.index, e)}
                      />
                      <text className="peq-node-label" x={cx} y={cy + 3.5} textAnchor="middle">
                        {b.index + 1}
                      </text>
                    </g>
                  );
                })}
              </svg>
            </div>

            <div className="band-strip-bar">
              <div className="band-pills" role="group" aria-label="Select EQ band">
                {bands.map((b) => {
                  const activeGain = Math.abs(b.gain_db) >= 0.05;
                  return (
                    <button
                      key={b.index}
                      type="button"
                      className="band-pill"
                      aria-pressed={b.index === selectedIdx}
                      data-active-gain={activeGain ? "true" : "false"}
                      onClick={() => setSelectedIdx(b.index)}
                    >
                      <span className="band-pill-num">#{b.index + 1}</span>
                      <span className="band-pill-freq tabular">{formatFreqTick(b.freq_hz)}</span>
                    </button>
                  );
                })}
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setShowAllBands((v) => !v)}
              >
                {showAllBands ? "Single Band" : "All 10 Bands"}
              </button>
            </div>

            {!showAllBands && selectedBand ? (
              <div className="band-inspector">
                <div className="peq-row peq-header">
                  <span>Band</span>
                  <span>Type</span>
                  <span>Freq (Hz)</span>
                  <span>Gain (±12 dB)</span>
                  <span>dB</span>
                  <span>Q</span>
                </div>
                <div className="peq-row" data-selected="true">
                  <span className="peq-idx">#{selectedBand.index + 1}</span>
                  <select
                    aria-label={`Band ${selectedBand.index + 1} filter type`}
                    disabled={!canEdit || busy}
                    value={selectedBand.filter_type}
                    onChange={(e) =>
                      scheduleBandWrite({
                        ...selectedBand,
                        filter_type: e.target.value as PeqFilterType,
                      })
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
                    value={selectedBand.freq_hz}
                    disabled={!canEdit || busy}
                    onChange={(e) => {
                      const f = Math.min(Math.max(Math.round(Number(e.target.value) || 20), 20), 20000);
                      scheduleBandWrite({ ...selectedBand, freq_hz: f });
                    }}
                  />
                  <input
                    type="range"
                    min={-12}
                    max={12}
                    step={0.1}
                    value={selectedBand.gain_db}
                    disabled={!canEdit || busy}
                    onChange={(e) =>
                      scheduleBandWrite({ ...selectedBand, gain_db: Number(e.target.value) })
                    }
                  />
                  <span className="tabular">
                    {selectedBand.gain_db >= 0
                      ? `+${selectedBand.gain_db.toFixed(1)}`
                      : selectedBand.gain_db.toFixed(1)}
                  </span>
                  <input
                    className="num-input"
                    type="number"
                    min={0.1}
                    max={20}
                    step={0.05}
                    value={selectedBand.q}
                    disabled={!canEdit || busy}
                    onChange={(e) => {
                      const q =
                        Math.round(Math.min(Math.max(Number(e.target.value) || 0.71, 0.1), 20) * 100) /
                        100;
                      scheduleBandWrite({ ...selectedBand, q });
                    }}
                  />
                </div>
                <p className="muted-note">
                  Drag nodes for frequency and gain · ⌘/Ctrl + scroll on graph (or ⌥ + vertical drag on a node) to adjust Q.
                </p>
              </div>
            ) : (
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
                        const q =
                          Math.round(Math.min(Math.max(Number(e.target.value) || 0.71, 0.1), 20) * 100) /
                          100;
                        scheduleBandWrite({ ...b, q });
                      }}
                    />
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </article>

      <article className="card">
        <div className="card-header">
          <h2>Headphone Profiles</h2>
          <span className="label">Saves PEQ + Preamp + Gain + DAC Filter</span>
        </div>

        <div className="profile-form">
          <input
            className="text-input grow-input"
            type="text"
            placeholder="Profile name (e.g. Sennheiser HD600 Harman)"
            value={profileName}
            onChange={(e) => setProfileName(e.target.value)}
          />
          <button className="btn" disabled={busy} onClick={handleSaveHeadphoneProfile}>
            Save Current
          </button>
        </div>

        {profiles.length === 0 ? (
          <p className="muted-note">
            No saved profiles yet. Saved profiles appear in Overview for instant 1-click switching.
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
                  className="btn btn-icon btn-ghost"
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
      </article>
    </>
  );
}
