import { openUrl } from "@tauri-apps/plugin-opener";
import type { ReactNode } from "react";
import { inApp } from "../lib/engine";

/** A way out of Mountli. The app hands the address to the browser of the system. */
export function Link({ to, className, children }: { to: string; className?: string; children: ReactNode }) {
  return (
    <a
      className={className}
      href={to}
      target="_blank"
      rel="noreferrer"
      onClick={(event) => {
        if (!inApp) return;
        event.preventDefault();
        void openUrl(to);
      }}
    >
      {children}
    </a>
  );
}
