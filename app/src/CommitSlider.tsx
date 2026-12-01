interface CommitSliderProps {
  ariaLabel: string;
  min: number;
  max: number;
  step?: number;
  value: number;
  disabled: boolean;
  onDraftChange: (value: number) => void;
  onCommit: (value: number) => void;
}

/**
 * Range slider that updates local draft state immediately while dragging
 * and commits a hardware write once on pointer or keyboard release.
 */
export function CommitSlider({
  ariaLabel,
  min,
  max,
  step = 1,
  value,
  disabled,
  onDraftChange,
  onCommit,
}: CommitSliderProps) {
  return (
    <input
      type="range"
      aria-label={ariaLabel}
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      onChange={(e) => onDraftChange(Number(e.target.value))}
      onPointerUp={(e) => onCommit(Number((e.target as HTMLInputElement).value))}
      onKeyUp={(e) => onCommit(Number((e.target as HTMLInputElement).value))}
    />
  );
}
