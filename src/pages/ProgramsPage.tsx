import type { InstalledItem } from "../types/inventory";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";

interface ProgramsPageProps {
  items: InstalledItem[];
  searchQuery: string;
  freezeOrder?: boolean;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
}

export function ProgramsPage({
  items,
  searchQuery,
  freezeOrder,
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
}: ProgramsPageProps) {
  return (
    <div className="mx-auto max-w-7xl">
      <InventoryExplorer
        items={items}
        searchQuery={searchQuery}
        freezeOrder={freezeOrder}
        lockedKind="program"
        selectedItemId={selectedItemId}
        onSelectItem={onSelectItem}
        onRequestUninstall={onRequestUninstall}
        emptyTitle="Aucun logiciel détecté pour le moment"
        emptyDescription="Cliquez sur « Rafraîchir » dans la barre supérieure pour analyser les programmes installés sur votre PC."
      />
    </div>
  );
}
