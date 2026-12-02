import { useEffect, useRef, useState } from "react";
import type { DacClient } from "./dacClient";
import type { BleCandidate, BleCompanion, DeviceState } from "./types";

interface Props {
  state: DeviceState;
  info: BleCompanion;
  client: DacClient;
  onError: (message: string) => void;
  busy: boolean;
  completeProfileSettings: (id: string) => Promise<void>;
}

function peerLabel(peer: BleCandidate, candidates: BleCandidate[]) {
  const suffix = peer.id.slice(-8);
  const ambiguous = candidates.some((other) => other.id !== peer.id && other.id.endsWith(suffix));
  return `${peer.name} · ${ambiguous ? peer.id : suffix}`;
}

export function BleCompanionPanel({ state, info, client, onError, busy, completeProfileSettings }: Props) {
  const [scanning, setScanning] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const generation = state.session_generation ?? 0;
  const peer = info.selected;
  const prompt = info.prompt;
  const partial = info.partial_profile;
  const skipped = partial && [
    partial.gain !== null && "gain",
    partial.dac_filter !== null && "DAC filter",
  ].filter(Boolean).join(" and ");
  const label = peer && peerLabel(peer, info.candidates);
  const linked = state.ble_control_linked;
  const source = linked ? (info.verified ? "BLE · serial verified" : "BLE · matched by model")
    : peer ? "BLE connection lost" : "BLE source";
  useEffect(() => {
    const element = dialog.current;
    if (element && prompt && !element.open) {
      if (typeof element.showModal === "function") element.showModal();
      else element.open = true;
    }
  }, [prompt?.token]);

  async function discover(id: string | null) {
    setScanning(true);
    try {
      await client.discoverBle(generation, id);
    } catch (error) {
      onError(String(error));
    } finally {
      setScanning(false);
    }
  }

  async function answer(allow: boolean) {
    if (!prompt || !peer) return;
    try {
      await client.answerBlePrompt(generation, prompt.token, peer.id, allow);
    } catch (error) {
      onError(String(error));
    }
  }

  return (
    <section className="card ble-source" aria-label="BLE source">
      <div className="actions">
        <strong>{source}</strong>
        {peer && <span className="tabular" title={peer.id}>{label}</span>}
        {linked && !info.verified && <span>{info.write_confirmed ? "Control enabled for this session" : "Read only"}</span>}
        <button className="btn btn-sm" disabled={scanning} onClick={() => void discover(null)}>
          {scanning ? "Scanning…" : "Find BLE devices"}
        </button>
      </div>
      {info.candidates.some((c) => c.id !== peer?.id) && (
        <div className="actions" aria-label="Choose BLE source">
          {info.candidates.filter((c) => c.id !== peer?.id).map((c) => (
            <button key={c.id} title={c.id} className="btn btn-sm" disabled={scanning}
              onClick={() => void discover(c.id)}>Read from {peerLabel(c, info.candidates)}</button>
          ))}
        </div>
      )}
      {partial && <div className="actions" role="status">
        <span>USB EQ applied for {partial.name}. {partial.error ? `Remaining settings: ${skipped}.` : `Skipped ${skipped}.`}</span>
        {partial.error && <span role="alert">BLE settings failed. {partial.error}</span>}
        {linked && <button className="btn btn-sm" disabled={busy}
          onClick={() => void completeProfileSettings(partial.id)}>Apply {skipped}</button>}
      </div>}
      {prompt && peer && <dialog ref={dialog} className="card confirm-dialog" aria-labelledby="ble-prompt-title"
        onCancel={(event) => { event.preventDefault(); void answer(false); }}>
        <h2 id="ble-prompt-title">Enable BLE control for {label}?</h2>
        <p>USB and BLE match by model. Confirm this device to allow settings changes for this USB session.</p>
        <div className="actions">
          <button autoFocus className="btn" onClick={() => void answer(false)}>Cancel</button>
          <button className="btn btn-primary" onClick={() => void answer(true)}>Enable control and {prompt.action}</button>
        </div>
      </dialog>}
    </section>
  );
}
