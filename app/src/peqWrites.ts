import type { DeviceCommand, DeviceState } from "./types";

type Edit = Extract<DeviceCommand, { type: "set_peq_band" | "set_master_gain" }>;

/** Edits and actions share one ordered stream for the current device and preset. */
export class PeqWrites {
  private pending = new Map<number | "preamp", Edit>();
  private acknowledged = new Map<number | "preamp", Edit>();
  private tail: Promise<unknown> = Promise.resolve();
  private timer?: ReturnType<typeof setTimeout>;
  private generation = 0;
  private active = true;

  constructor(
    private execute: (edit: Edit) => Promise<DeviceState>,
    private publish: (state: DeviceState) => void,
    private reportError: (message: string) => void,
  ) {}

  edit(command: Edit) {
    const key = command.type === "set_master_gain" ? "preamp" : command.band.index;
    this.pending.set(key, command);
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      const generation = this.generation;
      void this.afterEdits(() => {}).catch((error) => {
        if (this.generation === generation) this.reportError(String(error));
      });
    }, 110);
  }

  async perform(action: () => Promise<DeviceState | void>): Promise<void> {
    if (!this.active) return;
    const generation = this.generation;
    try {
      const state = await this.afterEdits(action);
      if (state && this.generation === generation) this.publish(state);
    } catch (error) {
      if (this.generation === generation) throw error;
    }
  }

  private afterEdits<T>(action: () => T | Promise<T>): Promise<T> {
    clearTimeout(this.timer);
    const edits = new Map(this.pending);
    const generation = this.generation;
    const checkPreset = () => {
      if (this.generation !== generation) throw new Error("The active PEQ preset changed");
    };
    const work = this.tail.then(async () => {
      checkPreset();
      for (const [key, edit] of edits) {
        if (this.acknowledged.get(key) === edit) continue;
        const state = await this.execute(edit);
        checkPreset();
        this.acknowledged.set(key, edit);
        if (this.pending.get(key) === edit) this.pending.delete(key);
        if (!this.pending.size) this.publish(state);
      }
      return action();
    });
    this.tail = work.catch(() => {});
    return work;
  }

  activate() {
    this.active = true;
  }

  cancel() {
    this.active = false;
    clearTimeout(this.timer);
    this.generation++;
    this.pending.clear();
    this.acknowledged.clear();
  }
}
