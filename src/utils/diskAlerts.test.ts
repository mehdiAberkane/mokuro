import { describe, expect, it } from "vitest";
import {
  DEFAULT_DISK_ALERTS_CONFIG,
  evaluateDiskAlerts,
  formatDiskThreshold,
} from "./diskAlerts";

const GB = 1024 * 1024 * 1024;

describe("diskAlerts", () => {
  it("triggers when a volume drops below percent or GB threshold and respects muting", () => {
    const drives = [
      { drive: "C:", totalBytes: 100 * GB, freeBytes: 8 * GB, usedBytes: 92 * GB },
      { drive: "D:", totalBytes: 500 * GB, freeBytes: 30 * GB, usedBytes: 470 * GB },
      { drive: "E:", totalBytes: 0, freeBytes: 0, usedBytes: 0 },
    ];

    const defaultAlerts = evaluateDiskAlerts(drives, DEFAULT_DISK_ALERTS_CONFIG);
    expect(defaultAlerts.map((a) => a.volume.drive)).toEqual(["C:", "D:"]);
    expect(formatDiskThreshold(defaultAlerts[0].rule)).toBe("10 %");

    const customAlerts = evaluateDiskAlerts(drives, {
      enabled: true,
      defaultRule: { enabled: true, unit: "percent", value: 10 },
      perVolume: {
        "C:": { enabled: false, unit: "percent", value: 10 },
        "D:": { enabled: true, unit: "gb", value: 50 },
      },
    });
    expect(customAlerts.map((a) => a.volume.drive)).toEqual(["D:"]);
    expect(formatDiskThreshold(customAlerts[0].rule)).toBe("50 Go");

    expect(
      evaluateDiskAlerts(drives, { ...DEFAULT_DISK_ALERTS_CONFIG, enabled: false }),
    ).toEqual([]);
  });
});
