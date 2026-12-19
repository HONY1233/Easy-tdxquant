import { forwardRef } from "react";
import { cn } from "./utils";

export const Input = forwardRef<HTMLInputElement, React.InputHTMLAttributes<HTMLInputElement>>(
  function Input({ className, ...props }, ref) {
    return (
      <input
        ref={ref}
        className={cn(
          "h-8 rounded-[3px] border border-input bg-raised px-2.5 text-[13px] text-fg",
          "placeholder:text-faint focus:border-primary",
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
          "rounded-[3px] border border-input bg-raised p-2.5 font-mono text-xs text-fg",
          "placeholder:text-faint focus:border-primary",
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
        "h-8 rounded-[3px] border border-input bg-raised px-2 text-[13px] text-fg",
        "focus:border-primary",
        className,
      )}
      {...props}
    />
  );
}

export function Label({ className, ...props }: React.LabelHTMLAttributes<HTMLLabelElement>) {
  return (
    <label className={cn("block text-xs text-muted mb-1", className)} {...props} />
  );
}
