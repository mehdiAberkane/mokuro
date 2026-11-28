import { Package } from "lucide-react";
import { EmptyState } from "../components/ui/EmptyState";

interface ProgramsPageProps {
  searchQuery: string;
}

export function ProgramsPage({ searchQuery }: ProgramsPageProps) {
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <EmptyState
        icon={Package}
        title={
          searchQuery
            ? `Aucun logiciel correspondant à « ${searchQuery} »`
            : "Catalogue des logiciels en attente de scan"
        }
        description="Ce panneau affichera l'ensemble des logiciels Windows détectés (HKLM/HKCU 32 & 64 bits) avec leur éditeur, version, chemin d'installation et taille réelle."
      />
    </div>
  );
}
