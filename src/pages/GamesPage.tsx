import { Gamepad2 } from "lucide-react";
import { EmptyState } from "../components/ui/EmptyState";

interface GamesPageProps {
  searchQuery: string;
}

export function GamesPage({ searchQuery }: GamesPageProps) {
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <EmptyState
        icon={Gamepad2}
        title={
          searchQuery
            ? `Aucun jeu correspondant à « ${searchQuery} »`
            : "Bibliothèque de jeux en attente de scan"
        }
        description="Les jeux installés sur Steam (et les futurs launchers PC) seront listés ici avec leur dossier d'installation, taille sur disque et dernière session sans doublon avec le Registre."
      />
    </div>
  );
}
