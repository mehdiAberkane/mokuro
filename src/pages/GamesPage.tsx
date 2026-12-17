import type { InstalledItem } from "../types/inventory";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";

interface GamesPageProps {
  items: InstalledItem[];
  searchQuery: string;
  freezeOrder?: boolean;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
  onRequestUninstall?: (item: InstalledItem) => void;
}

export function GamesPage({
  items,
  searchQuery,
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
        freezeOrder={freezeOrder}
        lockedKind="game"
        selectedItemId={selectedItemId}
        onSelectItem={onSelectItem}
        onRequestUninstall={onRequestUninstall}
        emptyTitle="Aucun jeu vidéo détecté"
        emptyDescription="Les jeux installés dans vos bibliothèques Steam et le Registre Windows apparaissent ici sans doublons."
      />
    </div>
  );
}
