import { forwardRef } from "react";
import { cn } from "./utils";

type Variant = "primary" | "ghost" | "outline" | "danger";
type Size = "sm" | "md";

const variants: Record<Variant, string> = {
  primary:
    "border border-primary bg-primary text-primary-foreground font-semibold hover:border-primary/90 hover:bg-primary/90",
  ghost: "border border-transparent bg-transparent text-muted hover:border-line hover:bg-raised hover:text-fg",
  outline: "border border-line bg-transparent text-fg hover:border-muted hover:bg-raised",
  danger: "border border-up bg-up text-white font-semibold hover:opacity-90",
};

const sizes: Record<Size, string> = {
  sm: "min-h-7 px-2.5 text-[11.5px]",
  md: "min-h-8 px-3 text-[12.5px]",
};

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant = "primary", size = "md", type = "button", ...props },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      className={cn(
        "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-[2px] tracking-[0.02em] transition-colors active:translate-y-px",
        "disabled:cursor-not-allowed disabled:opacity-45 disabled:active:translate-y-0",
        variants[variant],
        sizes[size],
        className,
      )}
      {...props}
    />
  );
});
