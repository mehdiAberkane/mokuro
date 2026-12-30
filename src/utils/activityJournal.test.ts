import { beforeEach, describe, expect, it } from "vitest";
import {
  activityJournalToAnonymizedCsv,
  activityJournalToAnonymizedJson,
  appendActivityEntry,
  clearAllActivityJournals,
  loadActivityJournal,
  loadAllActivityEntries,
} from "./activityJournal";
import { appendUninstallJournalEntry } from "./uninstallJournal";

describe("activityJournal", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("persists activity entries, merges uninstall journal entries and anonymizes exports", () => {
    appendUninstallJournalEntry({
      itemId: "reg:1",
      itemName: "OldTool",
      publisher: "Acme",
      source: "registry_hklm_64",
      command: "C:\\Users\\Alice\\AppData\\Local\\OldTool\\uninst.exe",
      status: "done",
      estimatedFreedBytes: 1024 * 1024,
      origin: "single",
      timestamp: "2026-12-30T08:00:00.000Z",
    });

    appendActivityEntry({
      category: "update",
      title: "Git",
      subtitle: "2.55.0 → 2.56.1 (winget)",
      detail: "Git.Git",
      status: "failed",
      error: "Processus bloquant dans C:\\Users\\Alice\\AppData\\Local\\Temp\\bash.exe",
      timestamp: "2026-12-30T08:05:00.000Z",
    });

    expect(loadActivityJournal()).toHaveLength(1);
    const all = loadAllActivityEntries();
    expect(all).toHaveLength(2);
    expect(all[0].category).toBe("update");
    expect(all[0].status).toBe("failed");
    expect(all[1].category).toBe("uninstall");
    expect(all[1].title).toBe("OldTool");

    const json = activityJournalToAnonymizedJson(all);
    expect(json).not.toContain("Alice");
    expect(json).toContain("Git.Git");

    const csv = activityJournalToAnonymizedCsv(all);
    expect(csv).not.toContain("Alice");
    expect(csv).toContain("Mise à jour");
    expect(csv).toContain("Erreur");

    clearAllActivityJournals();
    expect(loadAllActivityEntries()).toHaveLength(0);
  });
});
