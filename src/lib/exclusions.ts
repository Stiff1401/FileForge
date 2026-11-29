/** Client-side mirror of the backend's exclusion check (Exclusions::covers). */
export function isExcluded(path: string, exclusions: string[]): boolean {
  if (exclusions.length === 0) return false;
  const key = (p: string) => (p.startsWith("/") ? p : p.toLowerCase());
  const k = key(path);
  return exclusions.some((raw) => {
    const ex = key(raw);
    if (k === ex) return true;
    const sep = ex.startsWith("/") ? "/" : "\\";
    const prefix = ex.endsWith(sep) ? ex : ex + sep;
    return k.startsWith(prefix);
  });
}
