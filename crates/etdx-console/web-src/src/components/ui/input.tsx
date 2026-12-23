import { forwardRef } from "react";
import { cn } from "./utils";

export const Input = forwardRef<HTMLInputElement, React.InputHTMLAttributes<HTMLInputElement>>(
  function Input({ className, ...props }, ref) {
    return (
      <input
        ref={ref}
        className={cn(
          "h-8 min-w-0 rounded-[2px] border border-line bg-bg px-2.5 text-[12.5px] text-fg transition-colors",
          "placeholder:text-faint hover:border-line focus:border-primary",
          className,
        )}
        {...props}
      />
    );
  },
);

export const Textarea = forwardRef<HTMLTextAreaElement, React.TextareaHTMLAttributes<HTMLTextAreaElement>>(
  function Textarea({ className, ...props }, ref) {
    return (
      <textarea
        ref={ref}
        className={cn(
          "rounded-[2px] border border-line bg-bg p-2.5 font-mono text-xs leading-relaxed text-fg transition-colors",
          "placeholder:text-faint hover:border-line focus:border-primary",
          className,
        )}
        {...props}
      />
    );
  },
);

export function Select({ className, ...props }: React.SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select
      className={cn(
        "h-8 min-w-0 rounded-[2px] border border-line bg-bg px-2 text-[12.5px] text-fg transition-colors hover:border-line focus:border-primary",
        className,
      )}
      {...props}
    />
  );
}

export function Label({ className, ...props }: React.LabelHTMLAttributes<HTMLLabelElement>) {
  return (
    <label className={cn("mb-1 block text-[11px] tracking-[0.02em] text-faint", className)} {...props} />
  );
}
