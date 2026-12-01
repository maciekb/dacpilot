import type { PeqBand, PeqFilterType } from "./types";

interface PeqBandRowProps {
  band: PeqBand;
  selected: boolean;
  disabled: boolean;
  onSelect?: () => void;
  onChange: (updated: PeqBand) => void;
}

/**
 * Shared PEQ band editor row used by both the single-band inspector and the full-table view.
 */
export function PeqBandRow({
  band,
  selected,
  disabled,
  onSelect,
  onChange,
}: PeqBandRowProps) {
  return (
    <div
      className="peq-row"
      data-selected={selected ? "true" : "false"}
      onClick={onSelect}
    >
      <span className="peq-idx">#{band.index + 1}</span>
      <select
        aria-label={`Band ${band.index + 1} filter type`}
        disabled={disabled}
        value={band.filter_type}
        onChange={(e) =>
          onChange({
            ...band,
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
        value={band.freq_hz}
        disabled={disabled}
        onChange={(e) => {
          const f = Math.min(Math.max(Math.round(Number(e.target.value) || 20), 20), 20000);
          onChange({ ...band, freq_hz: f });
        }}
      />
      <input
        type="range"
        min={-12}
        max={12}
        step={0.1}
        value={band.gain_db}
        disabled={disabled}
        onChange={(e) => onChange({ ...band, gain_db: Number(e.target.value) })}
      />
      <span className="tabular">
        {band.gain_db >= 0 ? `+${band.gain_db.toFixed(1)}` : band.gain_db.toFixed(1)}
      </span>
      <input
        className="num-input"
        type="number"
        min={0.1}
        max={20}
        step={0.05}
        value={band.q}
        disabled={disabled}
        onChange={(e) => {
          const q =
            Math.round(Math.min(Math.max(Number(e.target.value) || 0.71, 0.1), 20) * 100) / 100;
          onChange({ ...band, q });
        }}
      />
    </div>
  );
}
