import type { InstalledItem } from "../types/inventory";
import { InventoryExplorer } from "../components/inventory/InventoryExplorer";

interface GamesPageProps {
  items: InstalledItem[];
  searchQuery: string;
  selectedItemId: string | null;
  onSelectItem: (item: InstalledItem) => void;
}

export function GamesPage({
  items,
  searchQuery,
  selectedItemId,
  onSelectItem,
}: GamesPageProps) {
  return (
    <div className="mx-auto max-w-7xl">
      <InventoryExplorer
        items={items}
        searchQuery={searchQuery}
        lockedKind="game"
        selectedItemId={selectedItemId}
        onSelectItem={onSelectItem}
        emptyTitle="Aucun jeu vidéo détecté"
        emptyDescription="Les jeux installés dans vos bibliothèques Steam et le Registre Windows apparaissent ici sans doublons."
      />
    </div>
  );
}
