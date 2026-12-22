import { beforeEach, describe, expect, it } from "vitest";
import {
  anonymizeJournalEntry,
  appendUninstallJournalEntry,
  clearUninstallJournal,
  journalToAnonymizedCsv,
  journalToAnonymizedJson,
  loadUninstallJournal,
  type UninstallJournalEntry,
} from "./uninstallJournal";

describe("uninstallJournal", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("enregistre, recharge et vide les entrées localement", () => {
    expect(loadUninstallJournal()).toEqual([]);

    appendUninstallJournalEntry({
      id: "e1",
      timestamp: "2026-12-22T12:00:00.000Z",
      itemId: "reg:test",
      itemName: "Demo App",
      publisher: "Acme",
      source: "registry_hklm_64",
      command: '"C:\\Program Files\\Acme\\unins000.exe"',
      status: "done",
      estimatedFreedBytes: 512_000_000,
      origin: "batch",
    });

    const loaded = loadUninstallJournal();
    expect(loaded).toHaveLength(1);
    expect(loaded[0].itemName).toBe("Demo App");
    expect(loaded[0].status).toBe("done");

    clearUninstallJournal();
    expect(loadUninstallJournal()).toEqual([]);
  });

  it("anonymise les chemins utilisateur dans les exports JSON et CSV", () => {
    const entry: UninstallJournalEntry = {
      id: "e2",
      timestamp: "2026-12-22T12:05:00.000Z",
      itemId: "portable:C:\\Users\\Alice Dupont\\Apps\\Tool",
      itemName: "=DangerApp",
      publisher: "Acme",
      source: "portable",
      command: '"C:\\Users\\Alice Dupont\\AppData\\Local\\Tool\\uninstall.exe"',
      status: "failed",
      estimatedFreedBytes: 1024,
      error: "Impossible d'ouvrir C:\\Users\\Alice Dupont\\AppData\\Local\\Tool\\uninstall.exe",
      origin: "batch",
    };

    const anon = anonymizeJournalEntry(entry);
    expect(anon.command).not.toContain("Alice Dupont");
    expect(anon.command).toContain("%LOCALAPPDATA%");
    expect(anon.error).not.toContain("Alice Dupont");

    const json = journalToAnonymizedJson([entry]);
    expect(json).not.toContain("Alice Dupont");
    expect(json).toContain('"anonymized": true');

    const csv = journalToAnonymizedCsv([entry]);
    expect(csv).not.toContain("Alice Dupont");
    // Protection anti-injection de formule CSV
    expect(csv).toContain("'=DangerApp");
  });
});
