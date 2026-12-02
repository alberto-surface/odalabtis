import { openUrl } from "@tauri-apps/plugin-opener";
import type { PrState } from "./types";

export function open(url: string | null | undefined) {
  if (url) openUrl(url).catch(() => {});
}

export function time(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(iso);
  const today = new Date().toDateString() === d.toDateString();
  return today
    ? d.toLocaleTimeString("it-IT", { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleString("it-IT", {
        day: "2-digit",
        month: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
      });
}

export const STATE_LABEL: Record<PrState, string> = {
  draft: "bozza",
  open: "aperta",
  closed: "chiusa",
  merged: "mergiata",
};

/** Black or white text, whichever reads better on a GitHub label colour. */
export function inkFor(hex: string | null): string {
  if (!hex || !/^[0-9a-f]{6}$/i.test(hex)) return "inherit";
  const n = parseInt(hex, 16);
  const r = (n >> 16) & 255;
  const g = (n >> 8) & 255;
  const b = n & 255;
  return 0.299 * r + 0.587 * g + 0.114 * b > 150 ? "#1f2328" : "#ffffff";
}
