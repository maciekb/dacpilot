import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { ToggleSwitch } from "./ToggleSwitch";
import type { DfuReport, TraceEntry } from "./types";

interface DiagnosticsPanelProps {
  inspectorEnabled: boolean;
  onToggleInspector: (enabled: boolean) => void;
  busy: boolean;
  onError: (msg: string | null) => void;
}

function formatTime(ms: number): string {
  const d = new Date(ms);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  const mmm = String(d.getMilliseconds()).padStart(3, "0");
  return `${hh}:${mm}:${ss}.${mmm}`;
}

function downloadLog(filename: string, content: string) {
  const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

export function DiagnosticsPanel({
  inspectorEnabled,
  onToggleInspector,
  busy,
  onError,
}: DiagnosticsPanelProps) {
  const [entries, setEntries] = useState<TraceEntry[]>([]);
  const [dfuReport, setDfuReport] = useState<DfuReport | null>(null);
  const [dfuFileName, setDfuFileName] = useState<string | null>(null);
  const [dfuBusy, setDfuBusy] = useState(false);
  const dfuInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!inspectorEnabled) return;
    invoke<TraceEntry[]>("get_protocol_trace")
      .then(setEntries)
      .catch(() => {});

    let unlisten: (() => void) | undefined;
    listen<TraceEntry>("protocol-trace", (ev) => {
      setEntries((prev) => {
        const next = [...prev, ev.payload];
        return next.length > 250 ? next.slice(next.length - 250) : next;
      });
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      unlisten?.();
    };
  }, [inspectorEnabled]);

  async function handleExportTrace() {
    try {
      const log = await invoke<string>("export_protocol_trace");
      downloadLog("dacpilot-protocol-trace.log", log);
    } catch (e) {
      onError(String(e));
    }
  }

  async function handleClearTrace() {
    try {
      await invoke("clear_protocol_trace");
      setEntries([]);
    } catch (e) {
      onError(String(e));
    }
  }

  async function handleDfuFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setDfuBusy(true);
    onError(null);
    try {
      const buf = await file.arrayBuffer();
      const bytes = Array.from(new Uint8Array(buf));
      const report = await invoke<DfuReport>("inspect_dfu_bytes", { bytes });
      setDfuFileName(file.name);
      setDfuReport(report);
    } catch (err) {
      setDfuReport(null);
      setDfuFileName(null);
      onError(`DFU inspect error: ${String(err)}`);
    } finally {
      setDfuBusy(false);
    }
  }

  return (
    <>
      <article className="card">
        <div className="row wrap-row">
          <div className="setting-copy">
            <div className="brand">
              <h2>Protocol Inspector</h2>
              {inspectorEnabled && (
                <span className="pill" data-status="connected">
                  {entries.length} frames
                </span>
              )}
            </div>
            <span className="label">
              Capture raw BLE GATT &amp; USB HID frames with anonymized export (redacts BT device name).
            </span>
          </div>
          <div className="actions">
            {inspectorEnabled && (
              <>
                <button
                  className="btn btn-sm"
                  onClick={handleExportTrace}
                  disabled={entries.length === 0}
                >
                  Export Log
                </button>
                <button
                  className="btn btn-sm btn-ghost"
                  onClick={handleClearTrace}
                  disabled={entries.length === 0}
                >
                  Clear
                </button>
              </>
            )}
            <ToggleSwitch
              label="Enable Protocol Inspector"
              checked={inspectorEnabled}
              disabled={busy}
              onChange={onToggleInspector}
            />
          </div>
        </div>

        {inspectorEnabled &&
          (entries.length === 0 ? (
            <p className="muted-note">
              Listening for raw BLE GATT and USB HID frames. Interact with your DAC or wait for a poll tick.
            </p>
          ) : (
            <div className="trace-log" role="log" aria-live="polite">
              {[...entries].reverse().map((e) => (
                <div key={e.seq} className="trace-row" data-dir={e.direction}>
                  <span className="mono trace-time">{formatTime(e.timestamp_ms)}</span>
                  <span className="trace-badge" data-dir={e.direction}>
                    {e.direction.toUpperCase()}
                  </span>
                  <span className="trace-summary">{e.summary}</span>
                  <code className="mono trace-hex">{e.hex}</code>
                </div>
              ))}
            </div>
          ))}
      </article>

      <details className="card devices-details">
        <summary className="devices-summary">
          <span>DFU Firmware Inspector (APPUHDR5 · Read-Only)</span>
          <span className="label">Developer Diagnostics ▾</span>
        </summary>
        <div className="dfu-body">
          <div className="row wrap-row">
            <p className="muted-note">
              Inspect a downloaded Qualcomm/FiiO `.bin` DFU image locally without flashing or touching hardware.
            </p>
            <div className="actions">
              <button
                className="btn btn-sm"
                disabled={dfuBusy}
                onClick={() => dfuInputRef.current?.click()}
              >
                {dfuBusy ? "Inspecting…" : "Select .bin Image"}
              </button>
              <input
                ref={dfuInputRef}
                type="file"
                accept=".bin"
                hidden
                onChange={handleDfuFile}
              />
            </div>
          </div>

          {dfuReport && (
            <div className="dfu-report">
              <div className="dfu-meta">
                <div>
                  <span className="label">File</span>
                  <strong className="mono">{dfuFileName}</strong>
                </div>
                <div>
                  <span className="label">Magic / Size</span>
                  <strong className="tabular">
                    {dfuReport.magic} · {(dfuReport.file_size / 1024).toFixed(1)} KiB
                  </strong>
                </div>
                <div>
                  <span className="label">SoC</span>
                  <strong>{dfuReport.soc_hint ?? dfuReport.header_id ?? "Unknown"}</strong>
                </div>
                <div>
                  <span className="label">FW Version</span>
                  <strong>{dfuReport.fiio_version ?? "—"}</strong>
                </div>
                <div className="dfu-sha">
                  <span className="label">SHA-256</span>
                  <code className="mono">{dfuReport.sha256_hex}</code>
                </div>
              </div>

              {dfuReport.build_dates.length > 0 && (
                <div className="row-col">
                  <span className="label">Build Dates</span>
                  <div className="device-tags">
                    {dfuReport.build_dates.map((d) => (
                      <span key={d} className="tag">
                        {d}
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {dfuReport.detected_dsp_codecs.length > 0 && (
                <div className="row-col">
                  <span className="label">Detected DSP / BT Codecs (ro_fs)</span>
                  <div className="device-tags">
                    {dfuReport.detected_dsp_codecs.map((c) => (
                      <span key={c} className="tag">
                        {c}
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {dfuReport.partitions.length > 0 && (
                <div className="row-col">
                  <span className="label">Partitions ({dfuReport.partitions.length})</span>
                  <div className="dfu-parts">
                    {dfuReport.partitions.map((p) => (
                      <div key={p.index} className="dfu-part-row mono">
                        <span>#{p.index}</span>
                        <span>type 0x{p.partition_type.toString(16).padStart(4, "0")}</span>
                        <span>@ 0x{p.offset.toString(16).padStart(8, "0")}</span>
                        <span>{p.length.toLocaleString()} B</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      </details>
    </>
  );
}
