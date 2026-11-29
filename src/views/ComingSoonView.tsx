import type { NavItem } from "../lib/nav";

/** Placeholder for views built in later roadmap phases. */
export default function ComingSoonView({ item }: { item: NavItem }) {
  const Icon = item.icon;
  return (
    <div className="flex h-full items-center justify-center p-8">
      <div className="max-w-md text-center">
        <div className="mx-auto mb-5 flex h-20 w-20 items-center justify-center rounded-3xl border border-line bg-panel text-forge">
          <Icon size={36} strokeWidth={1.5} />
        </div>
        <h2 className="text-xl font-semibold text-white">{item.label}</h2>
        <p className="mt-2 text-sm text-muted">{item.description}</p>
        <span className="mt-5 inline-block rounded-full border border-forge/30 bg-forge/10 px-3 py-1 font-mono text-xs text-forge">
          Kommt in Phase {item.phase}
        </span>
      </div>
    </div>
  );
}
