import type { DeviceCatalog } from "./types";

const firstUserSlot = 0xa0;
const lastUserSlot = 0xa9;

export function isBtr17UserSlot(id: number | null | undefined): id is number {
  return id != null && Number.isInteger(id) && id >= firstUserSlot && id <= lastUserSlot;
}

// Recovery and retained drafts can outlive the connection that supplied the catalog.
export function btr17UserSlotLabel(id: number, presets: DeviceCatalog["eq_presets"]): string {
  return presets.find((preset) => preset.id === id)?.label
    ?? (isBtr17UserSlot(id) ? `USER${id - firstUserSlot + 1}` : `preset ${id}`);
}
