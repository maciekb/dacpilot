import { btr17UserSlotLabel, isBtr17UserSlot } from "./btr17UserSlot";
import { UsbPresetSelect } from "./UsbPresetSelect";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import { downloadTextFile, type DacClient, type PeqTarget, type UsbSlotAction, type UsbSlotCurve } from "./dacClient";
import { PeqWrites } from "./peqWrites";
import { PeqBandRow } from "./PeqBandRow";
import {
  buildCurvePath,
  buildSingleBandPath,
  dbToY,
  freqToX,
  xToFreq,
  yToDb,
} from "./peqMath";
import {
  flatBandsFromCatalog,
  type DeviceCatalog,
  type DeviceCommand,
  type DeviceState,
  type HeadphoneProfile,
  type PeqBand,
  type PeqProfileData,
} from "./types";

export type UsbSlotDrafts = Record<string, { curve: UsbSlotCurve; deviceCurve?: UsbSlotCurve }>;

interface PeqEditorProps {
  draftStore: [UsbSlotDrafts, React.Dispatch<React.SetStateAction<UsbSlotDrafts>>];
  client: DacClient;
  state: DeviceState;
  catalog: DeviceCatalog;
  profiles: HeadphoneProfile[];
  busy: boolean;
  onStateChange: (next: DeviceState) => void;
  onLocalPatch: (updater: (prev: DeviceState) => DeviceState) => void;
  onApplyProfile: (profile: HeadphoneProfile, target: PeqTarget) => Promise<void>;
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

function formatFreqTick(f: number): string {
  return f >= 1000 ? `${(f / 1000).toFixed(f % 1000 === 0 ? 0 : 1)}k` : String(f);
}

export function PeqEditor({
  client,
  draftStore: [drafts, setDrafts],
  state,
  catalog,
  profiles,
  busy,
  onStateChange,
  onLocalPatch,
  onApplyProfile,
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
  const firstUserPreset = catalog.eq_presets.find((p) => p.custom);
  const isEditablePreset = activePresetInfo ? activePresetInfo.custom : false;
  const usbOff = isUsb && (caps?.peq_switch_on_device
    ? state.eq_enabled === false
    : state.eq_preset === 0);
  const btr17Usb = isUsb && state.driver_id === "fiio-btr17";
  const connection = state.usb_unit?.connection ?? state.session_generation ?? 0;
  const draftKey = `${connection}/${state.eq_preset}`;
  const slot = state.eq_preset;
  const slotLabel = slot === null ? "USER slot" : btr17UserSlotLabel(slot, catalog.eq_presets);
  const draft = btr17Usb ? drafts[draftKey] : undefined;
  const liveCurve = btr17Usb && isBtr17UserSlot(slot)
    && state.master_gain_db !== null && state.peq_bands.length === 10
    ? { slot, master_gain_db: state.master_gain_db, bands: state.peq_bands } : undefined;
  const slotCurve = draft?.curve ?? liveCurve;
  const writableSlot = state.connected && supportsPeq && isEditablePreset && !usbOff
    && (!btr17Usb || (state.eq_enabled === true && !!slotCurve));
  const canEdit = writableSlot && !draft?.deviceCurve;
  const [slotNotice, setSlotNotice] = useState<{ key: string; text: string } | null>(null);

  const bands = useMemo(
    () => draft?.curve.bands ?? (state.peq_bands.length > 0 ? state.peq_bands : flatBandsFromCatalog(catalog)),
    [draft, state.peq_bands, catalog],
  );
  const masterGain = draft?.curve.master_gain_db ?? state.master_gain_db ?? 0;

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
  const wheelCtxRef = useRef({
    canEdit,
    selectedIdx,
    bands,
    scheduleBandWrite: (_b: PeqBand) => {},
  });

  // Capture a clean Revert snapshot whenever transport or preset changes with loaded bands
  const profileRevision = state.usb_unit?.profile_revision;
  const snapshotKey = `${state.connected}:${state.driver_id}:${state.transport}:${state.session_generation ?? 0}:${state.eq_preset}:${profileRevision ?? 0}`;
  const target = useMemo(() => ({
    generation: state.session_generation ?? 0,
    preset: state.eq_preset,
    profile_revision: profileRevision,
  }), [state.session_generation, state.eq_preset, profileRevision]);
  const execute = async (command: DeviceCommand) => {
    const next = await client.executeCommand(command, target);
    if (btr17Usb && slot !== null && command.type === "apply_peq_bands" && next.eq_preset === slot
        && next.peq_bands.length === 10 && next.master_gain_db !== null) {
      rememberDraft({ slot, master_gain_db: next.master_gain_db, bands: next.peq_bands });
    }
    return next;
  };
  const writes = useMemo(
    () => new PeqWrites((edit) => client.executeCommand(edit, target), onStateChange, onError),
    [client, onStateChange, onError, snapshotKey, target],
  );
  useLayoutEffect(() => {
    writes.activate();
    return () => writes.cancel();
  }, [writes]);

  const runPeqAction = (action: () => Promise<DeviceState>) =>
    runCmd(() => writes.perform(action));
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

  function closeIoMenu() {
    if (ioMenuRef.current) ioMenuRef.current.open = false;
  }

  function rememberDraft(curve: UsbSlotCurve) {
    setSlotNotice(null);
    setDrafts((prev) => ({ ...prev, [draftKey]: { curve } }));
  }

  function forgetDraft(key: string) {
    setDrafts((prev) => {
      const next = { ...prev };
      delete next[key];
      return next;
    });
  }

  function editSlot(action: UsbSlotAction) {
    if (!slotCurve) return;
    if (action === "save") rememberDraft(slotCurve);
    void runCmd(() => writes.perform(async () => {
      const result = await client.editUsbSlot(slotCurve, action, target);
      if (result.status === "curve_changed") {
        setDrafts((prev) => ({ ...prev, [draftKey]: { curve: slotCurve, deviceCurve: result.curve } }));
      } else {
        if (result.status === "reapplied") {
          rememberDraft(slotCurve);
        } else {
          forgetDraft(draftKey);
        }
        setSlotNotice({ key: draftKey, text: result.status === "save_sent"
          ? `Active curve verified. Save sent to ${slotLabel}. Persistence unconfirmed.`
          : `Draft reapplied to ${slotLabel}. Active curve verified.` });
      }
    }));
  }

  function scheduleBandWrite(updated: PeqBand) {
    if (slotCurve) rememberDraft({ ...slotCurve, bands: bands.map((b) => b.index === updated.index ? updated : b) });
    onLocalPatch((prev) => ({
      ...prev,
      peq_bands:
        prev.peq_bands.length > 0
          ? prev.peq_bands.map((b) => (b.index === updated.index ? updated : b))
          : flatBandsFromCatalog(catalog).map((b) => (b.index === updated.index ? updated : b)),
    }));
    writes.edit({ type: "set_peq_band", band: updated });
  }

  function scheduleMasterGainWrite(gainDb: number) {
    const rounded = Math.round(Math.min(Math.max(gainDb, -24), 12) * 10) / 10;
    if (slotCurve) rememberDraft({ ...slotCurve, master_gain_db: rounded });
    onLocalPatch((prev) => ({ ...prev, master_gain_db: rounded }));
    writes.edit({ type: "set_master_gain", gain_db: rounded });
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
    const mode = fileModeRef.current;
    const text = await file.text();
    const baseName = file.name.replace(/\.(txt|json)$/i, "");

    await runCmd(async () => {
      const parsed =
        mode === "autoeq"
          ? await client.parseAutoEq(text, baseName)
          : await client.parsePeqJson(text, baseName);
      setProfileName(parsed.name);
      return writes.perform(() => execute({
        type: "apply_peq_bands",
        master_gain_db: parsed.preamp_db,
        bands: parsed.bands,
      }));
    });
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
        const txt = await client.exportAutoEq(profile);
        downloadTextFile(`${profile.name}.txt`, txt, "text/plain;charset=utf-8");
      } else {
        const json = await client.exportPeqJson(profile);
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
    await runCmd(() => client.saveProfile(payload), (next) => {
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
    const flat = flatBandsFromCatalog(catalog);
    if (flat.length === 0) return true;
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
  }, [masterGain, bands, catalog]);

  return (
    <>
      <article className="card">
        <div className="peq-header-bar">
          <div className="actions">
            {isUsb && (
              <UsbPresetSelect
                state={state}
                catalog={catalog}
                disabled={busy}
                onSelect={(id) => void runPeqAction(() => execute({ type: "set_eq_preset", id }))}
              />
            )}
            {isBle && (
              <select
                aria-label="Bluetooth EQ Preset"
                disabled={busy}
                value={state.eq_preset ?? firstUserPreset?.id ?? ""}
                onChange={(e) => {
                  const id = Number(e.currentTarget.value);
                  void runPeqAction(() => execute({ type: "set_eq_preset", id }));
                }}
              >
                {catalog.eq_presets.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>
            )}

            {state.connected && !usbOff && (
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
                runPeqAction(
                  () =>
                    execute({
                      type: "apply_peq_bands",
                      master_gain_db: revertSnapshot.masterGain,
                      bands: revertSnapshot.bands,
                    }),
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
                    runPeqAction(
                      () =>
                        execute({
                          type: "apply_peq_bands",
                          master_gain_db: 0,
                          bands: flatBandsFromCatalog(catalog),
                        }),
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
                disabled={!canEdit || busy || !!draft?.deviceCurve}
                onClick={() => btr17Usb
                  ? editSlot("save")
                  : runPeqAction(() => execute({ type: "save_usb_peq" }))}
              >
                {btr17Usb && isEditablePreset ? `Save to ${slotLabel}` : "Save to DAC"}
              </button>
            )}
          </div>
        </div>

        {slotNotice?.key === draftKey && <p role="status">{slotNotice.text}</p>}
        {btr17Usb && draft?.deviceCurve && !usbOff && (
          <div className="readonly-bar">
            <span>The active curve in {slotLabel} differs from your draft.</span>
            <button className="btn btn-sm" disabled={busy} onClick={() => {
              const current = draft.deviceCurve!;
              rememberDraft(current);
              onLocalPatch((prev) => ({ ...prev, peq_bands: current.bands, master_gain_db: current.master_gain_db }));
            }}>Load device curve</button>
            <button className="btn btn-sm" disabled={busy || !writableSlot} onClick={() => editSlot("reapply")}>Reapply draft</button>
          </div>
        )}
        {btr17Usb && Object.entries(drafts).filter(([key]) => key.startsWith(`${connection}/`) && (key !== draftKey || usbOff))
          .map(([key, saved]) => <p className="muted-note" key={key}>Draft retained for {btr17UserSlotLabel(saved.curve.slot, catalog.eq_presets)}. Return to that slot with EQ enabled to continue.</p>)}

        {Object.entries(drafts).filter(([key]) => !key.startsWith(`${connection}/`)).map(([key, { curve }]) => (
          <div className="readonly-bar" key={key}>
            <span>Draft from a previous USB connection</span>
            <button className="btn btn-sm" disabled={busy} onClick={() => void runCmd(async () => {
              const name = `${btr17UserSlotLabel(curve.slot, catalog.eq_presets)} draft`;
              const json = await client.exportPeqJson({ name, preamp_db: curve.master_gain_db, bands: curve.bands });
              downloadTextFile(`${name}.json`, json, "application/json;charset=utf-8");
            })}>Export {btr17UserSlotLabel(curve.slot, catalog.eq_presets)} draft</button>
            <button className="btn btn-sm" disabled={busy} onClick={() => forgetDraft(key)}>Discard draft</button>
          </div>
        ))}

        {!state.connected ? (
          <p className="muted-note">
            Connect your DAC via Bluetooth or USB to inspect and shape the hardware PEQ curve.
          </p>
        ) : usbOff ? (
          <p className="muted-note">
            {caps?.peq_switch_on_device
              ? "The EQ curve is unavailable while EQ is off."
              : "USB UAC PEQ is currently OFF. Choose a USER1–USER10 preset above to load and edit bands."}
          </p>
        ) : (
          <>
            {!isEditablePreset && (
              <div className="readonly-bar">
                <span className="label">
                  <strong>{activePresetInfo?.label ?? "Current preset"}</strong> is read-only. Select a
                  USER slot to edit PEQ bands.
                </span>
                <button
                  className="btn btn-sm"
                  disabled={busy || !firstUserPreset}
                  onClick={() => firstUserPreset &&
                    runPeqAction(async () => {
                      if (isBle && !state.eq_enabled) {
                        await execute({ type: "set_eq_enabled", enabled: true });
                      }
                      return execute({ type: "set_eq_preset", id: firstUserPreset.id });
                    })
                  }
                >
                  Switch to {firstUserPreset?.label ?? "USER slot"}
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
                {showAllBands ? "Single Band" : `All ${bands.length} Bands`}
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
                <PeqBandRow
                  band={selectedBand}
                  selected={true}
                  disabled={!canEdit || busy}
                  onChange={scheduleBandWrite}
                />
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
                  <PeqBandRow
                    key={b.index}
                    band={b}
                    selected={b.index === selectedIdx}
                    disabled={!canEdit || busy}
                    onSelect={() => setSelectedIdx(b.index)}
                    onChange={scheduleBandWrite}
                  />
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
                  disabled={busy || (state.usb_unit ? !state.connected : !canEdit)}
                  title={`Apply ${p.name} (Preamp ${p.master_gain_db.toFixed(1)} dB)`}
                  onClick={() => void runCmd(() => writes.perform(() => onApplyProfile(p, target)))}
                >
                  {p.name}
                </button>
                <button
                  className="btn btn-icon btn-ghost"
                  aria-label={`Delete ${p.name}`}
                  disabled={busy}
                  onClick={() => runCmd(() => client.deleteProfile(p.id), onProfilesChange)}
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
