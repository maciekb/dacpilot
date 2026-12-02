import { useState } from "react";

import type { UsbUnitChoice } from "./dacClient";
import type { HeadphoneProfile, NamedUsbUnit, UsbUnitSession } from "./types";

interface Props {
  unit: UsbUnitSession;
  entries: NamedUsbUnit[];
  automaticProfile: (unitId: string) => HeadphoneProfile | undefined;
  busy: boolean;
  onChoose: (connection: number, choice: UsbUnitChoice) => void;
}

export function UsbUnitPicker({ unit, entries, automaticProfile, busy, onChoose }: Props) {
  const [reopened, setReopened] = useState(false);
  const [name, setName] = useState("");
  const selected = entries.find((entry) => entry.id === unit.id);
  if (unit.id) {
    return <p className="label" role="status">{selected ? `Connected unit: ${selected.name}` : "BTR17 identified"}</p>;
  }
  if (unit.deferred && !reopened) {
    return <div className="actions"><button type="button" className="btn btn-sm"
      disabled={busy} onClick={() => setReopened(true)}>Choose BTR17 unit</button></div>;
  }
  return (
    <section className="card" aria-labelledby="usb-unit-title">
      <div className="card-header"><h2 id="usb-unit-title">Which BTR17 is connected?</h2></div>
      <p className="label">Choose a unit to use its headphone profiles. You can listen and edit USER slots before choosing.</p>
      <form className="actions" onSubmit={(event) => {
        event.preventDefault();
        if (name.trim()) onChoose(unit.connection, { type: "add", name: name.trim() });
      }}>
        <label htmlFor="usb-unit-name" className="label">New BTR17 name</label>
        <input id="usb-unit-name" className="text-input" value={name} disabled={busy}
          placeholder="Home BTR17" onChange={(event) => setName(event.currentTarget.value)} />
        <button type="submit" className="btn btn-sm" disabled={busy || !name.trim()}>Add and use unit</button>
      </form>
      <div className="actions">
        {entries.map((entry) => {
          const profile = automaticProfile(entry.id);
          return <button key={entry.id} type="button" className="btn btn-sm" disabled={busy}
            onClick={() => onChoose(unit.connection, { type: "select", id: entry.id, profile_id: profile?.id })}>
            Use {entry.name}{profile && ` and apply ${profile.name}`}
          </button>;
        })}
        <button type="button" className="btn btn-ghost btn-sm" disabled={busy}
          onClick={() => { setReopened(false); onChoose(unit.connection, { type: "later" }); }}>Later</button>
      </div>
    </section>
  );
}
