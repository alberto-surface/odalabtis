export type ToastKind = "success" | "error" | "info";

export interface ToastItem {
  id: number;
  kind: ToastKind;
  text: string;
  ttl: number;
}

type Listener = (t: ToastItem) => void;

const listeners = new Set<Listener>();
let seq = 0;

export function toast(kind: ToastKind, text: string, ttl = 3200) {
  const item: ToastItem = { id: ++seq, kind, text, ttl };
  listeners.forEach((fn) => fn(item));
}

export function subscribe(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}
