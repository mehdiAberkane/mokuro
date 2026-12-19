import type { InstalledItem } from "../types/inventory";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";
import { platformLabels } from "../utils/platform";

interface GamesPageProps {
  items: InstalledItem[];
  searchQuery: string;
  onSearchChange?: (value: string) => void;
  freezeOrder?: boolean;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
}

export function GamesPage({
  items,
  searchQuery,
  onSearchChange,
  freezeOrder,
  selectedItemId,
  onSelectItem,
  onRequestUninstall,
}: GamesPageProps) {
  return (
    <div className="mx-auto max-w-7xl">
      <InventoryExplorer
        items={items}
        searchQuery={searchQuery}
        onSearchChange={onSearchChange}
        freezeOrder={freezeOrder}
        lockedKind="game"
        selectedItemId={selectedItemId}
        onSelectItem={onSelectItem}
        onRequestUninstall={onRequestUninstall}
        emptyTitle="Aucun jeu vidéo détecté"
        emptyDescription={`Les jeux installés dans ${platformLabels().gameSources} apparaissent ici sans doublons.`}
      />
    </div>
  );
}
