interface NumericInputProps {
  value: number;
  onChange: (n: number) => void;
  min?: number;
  max?: number;
  step?: number;
  className?: string;
}

export function NumericInput({ value, onChange, min, max, step = 0.01, className = "" }: NumericInputProps) {
  return (
    <input
      type="number"
      value={value}
      min={min}
      max={max}
      step={step}
      onChange={(e) => onChange(parseFloat(e.target.value) || 0)}
      className={`w-full rounded border border-border bg-transparent px-2 py-1 text-xs ${className}`}
    />
  );
}
