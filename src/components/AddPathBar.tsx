import { FolderOpen, Loader2, Plus } from "lucide-react";
import { useState, type FormEvent } from "react";
import { errorMessage, pickFolder } from "../lib/api";

interface Props {
  mode: "SOURCE" | "TARGET";
  onSubmit: (path: string, label: string | null) => Promise<void>;
  onCancel?: () => void;
  autoFocus?: boolean;
}

/** Path entry with native folder picker. Accepts D:\…, \\server\share and \\?\ paths. */
export default function AddPathBar({ mode, onSubmit, onCancel, autoFocus }: Props) {
  const [path, setPath] = useState("");
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isTarget = mode === "TARGET";

  async function submit(e?: FormEvent) {
    e?.preventDefault();
    if (!path.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onSubmit(path, label.trim() || null);
      setPath("");
      setLabel("");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function browse() {
    setError(null);
    try {
      const picked = await pickFolder(isTarget ? "Ziel-Tresor wählen" : "Quellordner wählen");
      if (picked) setPath(picked);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  const accent = isTarget ? "focus-within:border-cyan/60" : "focus-within:border-forge/60";

  return (
    <form onSubmit={submit} className="w-full">
      <div className={`flex items-center gap-2 rounded-xl border border-line bg-ink p-1.5 transition-colors ${accent}`}>
        <input
          value={path}
          onChange={(e) => setPath(e.target.value)}
          placeholder={isTarget ? "Ziel, z. B. F:\\Archiv" : "Pfad, z. B. D:\\BackUp1 oder \\\\192.168.178.50\\BackUp1"}
          autoFocus={autoFocus}
          spellCheck={false}
          className="min-w-0 flex-[3] bg-transparent px-2 py-1.5 font-mono text-sm text-white placeholder:text-dim focus:outline-none"
          aria-label="Pfad"
        />
        <input
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          placeholder="Bezeichnung (optional)"
          maxLength={80}
          className="min-w-0 flex-[1.2] border-l border-line bg-transparent px-3 py-1.5 text-sm text-white placeholder:text-dim focus:outline-none"
          aria-label="Bezeichnung"
        />
        <button
          type="button"
          onClick={browse}
          className="flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-sm text-muted transition-colors hover:bg-panel hover:text-white"
        >
          <FolderOpen size={15} /> Durchsuchen
        </button>
        <button
          type="submit"
          disabled={!path.trim() || busy}
          className={`flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-sm font-semibold text-ink transition-opacity disabled:cursor-not-allowed disabled:opacity-40 ${
            isTarget ? "bg-cyan" : "bg-forge"
          }`}
        >
          {busy ? <Loader2 size={15} className="animate-spin" /> : <Plus size={15} />}
          {isTarget ? "Als Ziel festlegen" : "Quelle hinzufügen"}
        </button>
        {onCancel && (
          <button type="button" onClick={onCancel} className="rounded-lg px-2.5 py-1.5 text-sm text-dim hover:text-white">
            Abbrechen
          </button>
        )}
      </div>
      {error && <p className="mt-2 px-1 text-sm text-bad">{error}</p>}
    </form>
  );
}
