import type { HTMLAttributes, ReactNode } from "react";

interface CardProps extends HTMLAttributes<HTMLDivElement> {
  children: ReactNode;
  interactive?: boolean;
}

export function Card({ children, interactive = false, className = "", ...rest }: CardProps) {
  return (
    <div
      className={`rounded-xl border border-zinc-800/80 bg-surface-900/90 ${
        interactive ? "transition-colors hover:border-zinc-700 hover:bg-surface-850" : ""
      } ${className}`}
      {...rest}
    >
      {children}
    </div>
  );
}
