import { isBtr17UserSlot } from "./btr17UserSlot";
import { useEffect, useRef, useState } from "react";

import type { DeviceCatalog, HeadphoneProfile } from "./types";

interface Props {
  unitName: string;
  automatic?: boolean;
  profile: HeadphoneProfile;
  profiles: HeadphoneProfile[];
  presets: DeviceCatalog["eq_presets"];
  assignments: Record<string, number>;
  onCancel: () => void;
  onApply: (slot: number, previousProfileId: string | null) => void;
}

export function UsbProfileSlotPicker({ unitName, automatic, profile, profiles, presets, assignments, onCancel, onApply }: Props) {
  const assigned = assignments[profile.id];
  const slots = presets.filter((preset) => preset.custom && isBtr17UserSlot(preset.id)
    && (assigned === undefined || preset.id === assigned));
  const owners = new Map(Object.entries(assignments).map(([id, slot]) => [slot, id]));
  const [selected, setSelected] = useState<number | null>(null);
  const slot = slots.find((preset) => preset.id === selected)
    ?? slots.find((preset) => !owners.has(preset.id)) ?? slots[0];
  const ownerId = slot ? owners.get(slot.id) : undefined;
  const ownerName = ownerId === profile.id ? undefined : profiles.find((entry) => entry.id === ownerId)?.name ?? ownerId;
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (element && !element.open) {
      if (typeof element.showModal === "function") element.showModal();
      else element.open = true;
    }
  }, []);
  return (
    <dialog ref={dialog} className="card confirm-dialog" aria-labelledby="slot-choice-title"
      onCancel={(event) => { event.preventDefault(); onCancel(); }}>
      <h2 id="slot-choice-title">Choose a USER slot for {profile.name}</h2>
      <p>{unitName} · An unassigned slot may already contain a curve.</p>
      <label className="label">USER slot
        <select value={slot?.id ?? ""} onChange={(event) => setSelected(Number(event.currentTarget.value))}>
          {slots.map((preset) => {
            const owner = owners.get(preset.id);
            return <option key={preset.id} value={preset.id}>
              {preset.label} · {profiles.find((entry) => entry.id === owner)?.name ?? owner ?? "Unassigned"}
            </option>;
          })}
        </select>
      </label>
      {slot && <p>Applying {profile.name} will replace the active curve in {slot.label}.</p>}
      {ownerName && <p>{ownerName} will stay in your library and will need another slot on this unit.</p>}
      <div className="actions">
        <button autoFocus className="btn" onClick={onCancel}>Cancel</button>
        <button className="btn btn-primary" disabled={!slot}
          onClick={() => slot && onApply(slot.id, ownerId ?? null)}>
          {automatic && "Set as automatic and "}{ownerName ? `${automatic ? "transfer" : "Transfer"} ${slot?.label} from ${ownerName} and apply ${profile.name}`
            : `${automatic ? "apply" : "Apply"} ${profile.name} to ${slot?.label ?? "slot"}`}
        </button>
      </div>
    </dialog>
  );
}
