import { useCallback, useEffect, useRef, useState } from "react";
import type { InstalledItem, UninstallPlan } from "../types/inventory";
import {
  executeItemUninstall,
  inspectItemUninstall,
  listenUninstallFinished,
} from "../services/inventoryService";
import {
  UNINSTALL_JOURNAL_UPDATED_EVENT,
  appendUninstallJournalEntry,
  clearUninstallJournal,
  loadUninstallJournal,
  type UninstallJournalEntry,
  type UninstallOutcome,
} from "../utils/uninstallJournal";

export type QueueItemStatus =
  | "inspecting"
  | "ready"
  | "unavailable"
  | "pending"
  | "running"
  | "done"
  | "failed"
  | "cancelled";

export interface UninstallQueueEntry {
  item: InstalledItem;
  status: QueueItemStatus;
  plan: UninstallPlan | null;
  error: string | null;
}

export interface UseUninstallQueueOptions {
  onQueueCompleted?: (completedCount: number) => void;
}

export interface UninstallQueueController {
  entries: UninstallQueueEntry[];
  running: boolean;
  stopRequested: boolean;
  lastRunSummary: {
    doneCount: number;
    failedCount: number;
    cancelledCount: number;
    estimatedFreedBytes: number;
  } | null;
  journal: UninstallJournalEntry[];
  prepareBatch: (items: InstalledItem[]) => Promise<void>;
  removeEntry: (itemId: string) => void;
  clearQueue: () => void;
  startQueue: () => Promise<void>;
  stopQueue: () => void;
  markCurrentDone: () => void;
  clearJournal: () => void;
  recordSingleUninstall: (
    item: InstalledItem,
    command: string,
    status: UninstallOutcome,
    error?: string | null,
  ) => void;
}

export function canUninstallItem(item: InstalledItem): boolean {
  return Boolean(item.uninstallString) || item.source === "ms_store";
}

export function formatUninstallCommand(plan: UninstallPlan): string {
  const quotedExe = plan.executable.includes(" ") ? `"${plan.executable}"` : plan.executable;
  if (plan.args.length === 0) return quotedExe;
  return [quotedExe, ...plan.args].join(" ");
}

export function useUninstallQueue({
  onQueueCompleted,
}: UseUninstallQueueOptions = {}): UninstallQueueController {
  const [entries, setEntries] = useState<UninstallQueueEntry[]>([]);
  const [running, setRunning] = useState(false);
  const [stopRequested, setStopRequested] = useState(false);
  const [lastRunSummary, setLastRunSummary] =
    useState<UninstallQueueController["lastRunSummary"]>(null);
  const [journal, setJournal] = useState<UninstallJournalEntry[]>(() => loadUninstallJournal());

  useEffect(() => {
    const sync = () => setJournal(loadUninstallJournal());
    window.addEventListener(UNINSTALL_JOURNAL_UPDATED_EVENT, sync);
    return () => window.removeEventListener(UNINSTALL_JOURNAL_UPDATED_EVENT, sync);
  }, []);

  const entriesRef = useRef<UninstallQueueEntry[]>(entries);
  entriesRef.current = entries;

  const stopRequestedRef = useRef(false);
  const waitingFinishRef = useRef<{
    itemId: string;
    resolve: () => void;
  } | null>(null);
  const prepareGenerationRef = useRef(0);
  const onQueueCompletedRef = useRef(onQueueCompleted);
  onQueueCompletedRef.current = onQueueCompleted;

  useEffect(() => {
    if (!running) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    listenUninstallFinished((event) => {
      if (!active) return;
      const waiting = waitingFinishRef.current;
      if (waiting && waiting.itemId === event.itemId) {
        waitingFinishRef.current = null;
        waiting.resolve();
      }
    })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Hors contexte Tauri (tests unitaires)
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [running]);

  const appendJournal = useCallback(
    (
      item: InstalledItem,
      command: string,
      status: UninstallOutcome,
      origin: "batch" | "single",
      error?: string | null,
    ) => {
      const updated = appendUninstallJournalEntry({
        itemId: item.id,
        itemName: item.name,
        publisher: item.publisher,
        source: item.source,
        command,
        status,
        estimatedFreedBytes: status === "done" ? (item.sizeBytes ?? 0) : 0,
        error: error ?? null,
        origin,
      });
      setJournal(updated);
    },
    [],
  );

  const prepareBatch = useCallback(async (items: InstalledItem[]) => {
    if (items.length === 0) return;
    const generation = ++prepareGenerationRef.current;
    setLastRunSummary(null);
    stopRequestedRef.current = false;
    setStopRequested(false);

    // Déduplique tout en préservant l'ordre choisi.
    const seen = new Set<string>();
    const unique: InstalledItem[] = [];
    for (const item of items) {
      if (!seen.has(item.id)) {
        seen.add(item.id);
        unique.push(item);
      }
    }

    setEntries(
      unique.map((item) => ({
        item,
        status: "inspecting",
        plan: null,
        error: null,
      })),
    );

    await Promise.all(
      unique.map(async (item) => {
        try {
          const plan = await inspectItemUninstall(item.id);
          if (prepareGenerationRef.current !== generation) return;
          setEntries((prev) =>
            prev.map((entry) =>
              entry.item.id === item.id
                ? { ...entry, status: "ready", plan, error: null }
                : entry,
            ),
          );
        } catch (err) {
          if (prepareGenerationRef.current !== generation) return;
          const message = err instanceof Error ? err.message : String(err);
          setEntries((prev) =>
            prev.map((entry) =>
              entry.item.id === item.id
                ? { ...entry, status: "unavailable", plan: null, error: message }
                : entry,
            ),
          );
        }
      }),
    );
  }, []);

  const removeEntry = useCallback(
    (itemId: string) => {
      if (running) return;
      setEntries((prev) => prev.filter((e) => e.item.id !== itemId));
    },
    [running],
  );

  const clearQueue = useCallback(() => {
    if (running) return;
    prepareGenerationRef.current += 1;
    setEntries([]);
    setLastRunSummary(null);
  }, [running]);

  const markCurrentDone = useCallback(() => {
    const waiting = waitingFinishRef.current;
    if (waiting) {
      waitingFinishRef.current = null;
      waiting.resolve();
    }
  }, []);

  const stopQueue = useCallback(() => {
    stopRequestedRef.current = true;
    setStopRequested(true);
    setEntries((prev) =>
      prev.map((entry) =>
        entry.status === "pending" ? { ...entry, status: "cancelled" } : entry,
      ),
    );
  }, []);

  const startQueue = useCallback(async () => {
    if (running) return;
    const readyEntries = entriesRef.current.filter(
      (entry) => entry.status === "ready" && entry.plan !== null,
    );
    if (readyEntries.length === 0) return;

    stopRequestedRef.current = false;
    setStopRequested(false);
    setRunning(true);
    setLastRunSummary(null);

    setEntries((prev) =>
      prev.map((entry) =>
        entry.status === "ready" && entry.plan ? { ...entry, status: "pending" } : entry,
      ),
    );

    let doneCount = 0;
    let failedCount = 0;
    let cancelledCount = 0;
    let estimatedFreedBytes = 0;

    for (const entry of readyEntries) {
      const plan = entry.plan;
      if (!plan) continue;

      if (stopRequestedRef.current) {
        cancelledCount += 1;
        setEntries((prev) =>
          prev.map((cur) =>
            cur.item.id === entry.item.id ? { ...cur, status: "cancelled" } : cur,
          ),
        );
        appendJournal(entry.item, formatUninstallCommand(plan), "cancelled", "batch");
        continue;
      }

      setEntries((prev) =>
        prev.map((cur) =>
          cur.item.id === entry.item.id ? { ...cur, status: "running", error: null } : cur,
        ),
      );

      // Prépare la promesse de fin avant de lancer l'exécution pour ne manquer aucun événement rapide.
      const waitForFinish = new Promise<void>((resolve) => {
        waitingFinishRef.current = { itemId: entry.item.id, resolve };
      });

      try {
        await executeItemUninstall(entry.item.id, plan.token);
        // Attendre l'événement `inventory:uninstall-finished` (ou confirmation manuelle).
        await waitForFinish;
        doneCount += 1;
        estimatedFreedBytes += entry.item.sizeBytes ?? 0;
        setEntries((prev) =>
          prev.map((cur) =>
            cur.item.id === entry.item.id ? { ...cur, status: "done", error: null } : cur,
          ),
        );
        appendJournal(entry.item, formatUninstallCommand(plan), "done", "batch");
      } catch (err) {
        if (waitingFinishRef.current?.itemId === entry.item.id) {
          waitingFinishRef.current = null;
        }
        const message = err instanceof Error ? err.message : String(err);
        failedCount += 1;
        setEntries((prev) =>
          prev.map((cur) =>
            cur.item.id === entry.item.id
              ? { ...cur, status: "failed", error: message }
              : cur,
          ),
        );
        appendJournal(entry.item, formatUninstallCommand(plan), "failed", "batch", message);
      }
    }

    setRunning(false);
    setStopRequested(false);
    setLastRunSummary({
      doneCount,
      failedCount,
      cancelledCount,
      estimatedFreedBytes,
    });

    if (doneCount > 0) {
      onQueueCompletedRef.current?.(doneCount);
    }
  }, [appendJournal, running]);

  const handleClearJournal = useCallback(() => {
    clearUninstallJournal();
    setJournal([]);
  }, []);

  const recordSingleUninstall = useCallback(
    (
      item: InstalledItem,
      command: string,
      status: UninstallOutcome,
      error?: string | null,
    ) => {
      appendJournal(item, command, status, "single", error);
    },
    [appendJournal],
  );

  return {
    entries,
    running,
    stopRequested,
    lastRunSummary,
    journal,
    prepareBatch,
    removeEntry,
    clearQueue,
    startQueue,
    stopQueue,
    markCurrentDone,
    clearJournal: handleClearJournal,
    recordSingleUninstall,
  };
}
