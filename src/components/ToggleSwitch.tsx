interface ToggleSwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  ariaLabel: string;
  disabled?: boolean;
}

/** Accessible pill toggle switch following Liquid Glass control geometry. */
export default function ToggleSwitch({ checked, onChange, ariaLabel, disabled = false }: ToggleSwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-all duration-200 cursor-pointer disabled:opacity-45 disabled:cursor-default ${
        checked
          ? "bg-[#E86A17] border-[#FF9B54]/60 shadow-[inset_0_1px_0_rgba(255,255,255,0.25),0_2px_10px_rgba(232,106,23,0.4)]"
          : "bg-white/[0.08] border-white/[0.14] hover:bg-white/[0.12]"
      }`}
    >
      <span
        className={`inline-block h-4 w-4 rounded-full bg-white shadow-sm transition-transform duration-200 ${
          checked ? "translate-x-6" : "translate-x-1"
        }`}
      />
    </button>
  );
}
