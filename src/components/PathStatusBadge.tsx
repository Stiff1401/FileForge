import { AlertTriangle, CheckCircle2, Clock, Loader2, Lock, XCircle } from "lucide-react";
import type { PathInspection } from "../lib/types";

const STYLES = {
  OK: { label: "Online", cls: "text-ok border-ok/30 bg-ok/10", Icon: CheckCircle2 },
  NOT_FOUND: { label: "Nicht gefunden", cls: "text-bad border-bad/30 bg-bad/10", Icon: XCircle },
  NOT_A_DIRECTORY: { label: "Kein Ordner", cls: "text-bad border-bad/30 bg-bad/10", Icon: XCircle },
  ACCESS_DENIED: { label: "Kein Zugriff", cls: "text-warn border-warn/30 bg-warn/10", Icon: Lock },
  TIMEOUT: { label: "Keine Antwort", cls: "text-warn border-warn/30 bg-warn/10", Icon: Clock },
  ERROR: { label: "Fehler", cls: "text-bad border-bad/30 bg-bad/10", Icon: AlertTriangle },
} as const;

export default function PathStatusBadge({ inspection }: { inspection: PathInspection | undefined }) {
  if (!inspection) {
    return (
      <span className="flex items-center gap-1 rounded-full border border-line-hi px-2 py-0.5 text-[11px] text-dim">
        <Loader2 size={11} className="animate-spin" /> Prüfe …
      </span>
    );
  }
  const { label, cls, Icon } = STYLES[inspection.status];
  return (
    <span className={`flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] ${cls}`} title={inspection.message ?? undefined}>
      <Icon size={11} /> {label}
    </span>
  );
}
