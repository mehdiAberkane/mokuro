import type { InstalledItem } from "../types/inventory";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";

interface ProgramsPageProps {
  items: InstalledItem[];
  searchQuery: string;
  onSearchChange?: (value: string) => void;
  freezeOrder?: boolean;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
  onBatchUninstall?: (items: InstalledItem[]) => void;
}

export function ProgramsPage({
  items,
  searchQuery,
  onSearchChange,
  freezeOrder,
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
  onBatchUninstall,
}: ProgramsPageProps) {
  return (
    <div className="mx-auto max-w-7xl">
      <InventoryExplorer
        items={items}
        searchQuery={searchQuery}
        onSearchChange={onSearchChange}
        freezeOrder={freezeOrder}
        lockedKind="program"
        selectedItemId={selectedItemId}
        onSelectItem={onSelectItem}
        onRequestUninstall={onRequestUninstall}
        onBatchUninstall={onBatchUninstall}
        emptyTitle="Aucun logiciel détecté pour le moment"
        emptyDescription="Cliquez sur « Rafraîchir » dans la barre supérieure pour analyser les programmes installés sur votre PC."
      />
    </div>
  );
}
