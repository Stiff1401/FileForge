import { Ban, CircleCheck, FolderOpen, Route, ZoomIn } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

export interface MenuTarget {
  x: number;
  y: number;
  name: string;
  path: string;
  isDir: boolean;
  /** Directory id to zoom into (folders only). */
  dirId: number | null;
  excluded: boolean;
}

interface Props {
  target: MenuTarget;
  onClose: () => void;
  onReveal: (t: MenuTarget) => void;
  onToggleExclude: (t: MenuTarget) => void;
  onZoom: (dirId: number) => void;
}

function Item({ icon, label, hint, onClick, disabled }: { icon: ReactNode; label: string; hint?: string; onClick?: () => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="menuitem"
      disabled={disabled}
      onClick={onClick}
      className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-sm text-white/90 hover:bg-line disabled:cursor-not-allowed disabled:text-dim disabled:hover:bg-transparent"
    >
      <span className="text-muted">{icon}</span>
      <span className="flex-1">{label}</span>
      {hint && <span className="text-[10px] text-dim">{hint}</span>}
    </button>
  );
}

/** Right-click menu for folders and files in the visualizer. */
export default function ContextMenu({ target, onClose, onReveal, onToggleExclude, onZoom }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: target.x, top: target.y });

  // Keep the menu inside the window.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({
      left: Math.min(target.x, window.innerWidth - r.width - 8),
      top: Math.min(target.y, window.innerHeight - r.height - 8),
    });
  }, [target.x, target.y]);

  useEffect(() => {
    const close = (e: Event) => {
      if (ref.current && e.target instanceof Node && ref.current.contains(e.target)) return;
      onClose();
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("mousedown", close);
    window.addEventListener("wheel", close, { passive: true });
    window.addEventListener("blur", onClose);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("wheel", close);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("keydown", onKey);
    };
  }, [onClose]);

  const act = (fn: () => void) => () => {
    fn();
    onClose();
  };

  return (
    <div
      ref={ref}
      role="menu"
      style={{ left: pos.left, top: pos.top }}
      className="fixed z-50 w-80 rounded-xl border border-line-hi bg-panel-hi p-1.5 shadow-2xl shadow-black/60"
      onContextMenu={(e) => e.preventDefault()}
    >
      <div className="truncate px-2.5 pt-1 pb-1.5 font-mono text-[11px] text-dim" title={target.path}>
        {target.path}
      </div>
      {target.isDir && target.dirId !== null && (
        <Item icon={<ZoomIn size={15} />} label="Hineinzoomen" onClick={act(() => onZoom(target.dirId!))} />
      )}
      <Item icon={<FolderOpen size={15} />} label="Im Explorer zeigen" onClick={act(() => onReveal(target))} />
      <Item
        icon={target.excluded ? <CircleCheck size={15} /> : <Ban size={15} />}
        label={target.excluded ? "Ausschluss aufheben" : "Von Konsolidierung ausschließen"}
        onClick={act(() => onToggleExclude(target))}
      />
      <Item icon={<Route size={15} />} label="Direkte Zielregel zuweisen" hint="ab Phase 4" disabled />
    </div>
  );
}
