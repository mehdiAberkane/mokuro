import { useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Gamepad2, Package } from "lucide-react";
import type { InstalledItem } from "../../types/inventory";

interface ItemIconProps {
  item: Pick<InstalledItem, "name" | "kind" | "iconCachePath" | "steamAppId">;
  size?: "sm" | "md" | "lg";
}

const SIZE_CLASSES = {
  sm: { box: "h-7 w-7 rounded-lg", glyph: "h-3.5 w-3.5" },
  md: { box: "h-8 w-8 rounded-lg", glyph: "h-4 w-4" },
  lg: { box: "h-12 w-12 rounded-xl", glyph: "h-6 w-6" },
} as const;

function resolveIconUrl(path: string | null | undefined): string | null {
  if (!path) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

export function ItemIcon({ item, size = "md" }: ItemIconProps) {
  const [failedPath, setFailedPath] = useState<string | null>(null);
  const isGame = item.kind === "game";
  const dims = SIZE_CLASSES[size];

  const cachePath = item.iconCachePath ?? null;
  const imgUrl = cachePath && failedPath !== cachePath ? resolveIconUrl(cachePath) : null;
  const isCoverArt =
    cachePath !== null &&
    (cachePath.toLowerCase().endsWith(".jpg") || cachePath.toLowerCase().endsWith(".webp"));

  return (
    <div
      className={`flex ${dims.box} shrink-0 items-center justify-center overflow-hidden border ${
        imgUrl
          ? "border-zinc-700/70 bg-surface-950/90"
          : isGame
            ? "border-emerald-500/25 bg-emerald-500/10 text-emerald-400"
            : "border-indigo-500/25 bg-indigo-500/10 text-indigo-400"
      }`}
    >
      {imgUrl ? (
        <img
          src={imgUrl}
          alt=""
          aria-hidden="true"
          loading="lazy"
          decoding="async"
          onError={() => setFailedPath(cachePath)}
          className={
            isCoverArt ? "h-full w-full object-cover" : "h-full w-full object-contain p-0.5"
          }
        />
      ) : isGame ? (
        <Gamepad2 className={dims.glyph} />
      ) : (
        <Package className={dims.glyph} />
      )}
    </div>
  );
}
