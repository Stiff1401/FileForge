import { Copy, FolderTree, HardDrive, ListChecks, PlayCircle, type LucideIcon } from "lucide-react";

/** Highest roadmap phase that is implemented. */
export const BUILT_PHASE = 5;

export type ViewId = "drives" | "treesize" | "duplicates" | "rules" | "preview";

export interface NavItem {
  id: ViewId;
  number: number;
  label: string;
  description: string;
  icon: LucideIcon;
  /** Roadmap phase in which the view is built (CLAUDE.md §6). */
  phase: number;
}

export const NAV_ITEMS: NavItem[] = [
  {
    id: "drives",
    number: 1,
    label: "Laufwerke & Scan",
    description: "Quellen mit Priorität, Ziel-Tresor und Scan-Steuerung.",
    icon: HardDrive,
    phase: 1,
  },
  {
    id: "treesize",
    number: 2,
    label: "TreeSize Analyse",
    description: "Größenbaum mit Balken, Ring-Diagramm, Treemap und die 100 größten Dateien.",
    icon: FolderTree,
    phase: 2,
  },
  {
    id: "duplicates",
    number: 3,
    label: "Duplikate",
    description: "SHA-256-Duplikatgruppen über alle Laufwerke mit einsparbarem Speicher.",
    icon: Copy,
    phase: 3,
  },
  {
    id: "rules",
    number: 4,
    label: "Sortier-Regeln",
    description: "Ordner-Blueprint, Bild- und Umbenennungsregeln, Dokument-Klassifizierung.",
    icon: ListChecks,
    phase: 4,
  },
  {
    id: "preview",
    number: 5,
    label: "Vorschau & Start",
    description: "Dry-Run-Tabelle, Konfliktlösung, Fortschritt, Verlauf und Rückgängig.",
    icon: PlayCircle,
    phase: 5,
  },
];
