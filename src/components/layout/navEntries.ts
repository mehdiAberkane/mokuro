import {
  ArrowLeftRight,
  ArrowUpCircle,
  Box,
  Eraser,
  FolderSearch,
  Gamepad2,
  HardDrive,
  HeartPulse,
  History,
  LayoutDashboard,
  ListChecks,
  Package,
  Power,
  Puzzle,
  RotateCcw,
  Settings,
  Sparkles,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { PageId } from "../../types/navigation";

export interface NavEntry {
  id: PageId;
  label: string;
  icon: LucideIcon;
  countKey?: "programs" | "games";
}

export const PRIMARY_NAV: NavEntry[] = [
  { id: "dashboard", label: "Tableau de bord", icon: LayoutDashboard },
  { id: "health", label: "Bilan de santé", icon: HeartPulse },
  { id: "programs", label: "Logiciels", icon: Package, countKey: "programs" },
  { id: "games", label: "Jeux vidéo", icon: Gamepad2, countKey: "games" },
  { id: "storage", label: "Stockage", icon: HardDrive },
  { id: "cleanup", label: "Libérer de l'espace", icon: Sparkles },
  { id: "evolution", label: "Évolution", icon: History },
  { id: "updates", label: "Mises à jour", icon: ArrowUpCircle },
  { id: "reinstall", label: "Pack & Diff PC", icon: ArrowLeftRight },
  { id: "leftovers", label: "Résidus", icon: FolderSearch },
  { id: "system-clean", label: "Nettoyage système", icon: Eraser },
  { id: "startup", label: "Démarrage", icon: Power },
  { id: "extensions", label: "Extensions", icon: Puzzle },
  { id: "virtualization", label: "Virtualisation", icon: Box },
  { id: "uninstall", label: "File & journal", icon: ListChecks },
  { id: "restore", label: "Restaurer", icon: RotateCcw },
];

export const SETTINGS_NAV: NavEntry = { id: "settings", label: "Paramètres", icon: Settings };
