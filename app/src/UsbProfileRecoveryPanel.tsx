import { btr17UserSlotLabel } from "./btr17UserSlot";
import type { DeviceCatalog, InterruptedUsbProfile, UsbCurveReadback } from "./types";

interface Props {
  interrupted: InterruptedUsbProfile;
  unitName: string;
  readback?: UsbCurveReadback;
  presets: DeviceCatalog["eq_presets"];
  assignedSlot?: number;
  disabled: boolean;
  onRead?: () => void;
  onReapply?: () => void;
}

export function UsbProfileRecoveryPanel({
  interrupted, unitName, readback, presets, assignedSlot, disabled, onRead, onReapply,
}: Props) {
  const complete = readback?.slot != null && readback.master_gain_db !== null
    && readback.bands.length === 10 && readback.bands.every((band, index) => band.index === index);
  const preset = presets.find((p) => p.id === readback?.slot)?.label;
  return (
    <section className="card" aria-label="Interrupted USB profile">
      <h2>{interrupted.name} application interrupted</h2>
      <p>Some settings may have reached {unitName} while applying the profile to {btr17UserSlotLabel(interrupted.slot, presets)}.</p>
      {readback ? (
        <>
          <p role="status">{complete ? "Read back all 10 bands from the device."
            : `Incomplete read. Active curve unconfirmed (${readback.bands.length} of 10 bands received).`}</p>
          <p>Selected preset: {preset ?? readback.slot ?? "unknown"} · Preamp: {readback.master_gain_db === null
            ? "unknown" : `${readback.master_gain_db} dB`}</p>
          {readback.bands.length > 0 && (
            <details>
              <summary>Inspect bands read from the BTR17</summary>
              <ol>{readback.bands.map((band) => (
                <li key={band.index} value={band.index + 1}>
                  {band.freq_hz} Hz · {band.gain_db} dB · Q {band.q} · {band.filter_type}
                </li>
              ))}</ol>
            </details>
          )}
        </>
      ) : <p>{onRead ? "Read the active curve before deciding whether to reapply."
        : "Reconnect this BTR17 to read its active slot and curve."}</p>}
      <div className="actions">
        {onRead && <button className="btn btn-sm" disabled={disabled} onClick={onRead}>Read device curve</button>}
        {onReapply && <button className="btn btn-sm" disabled={disabled} onClick={onReapply}>
          Reapply {interrupted.name}{assignedSlot === undefined ? "" : ` to ${btr17UserSlotLabel(assignedSlot, presets)}`}
        </button>}
      </div>
    </section>
  );
}
