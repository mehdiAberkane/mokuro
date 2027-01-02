import type { DiskAlertRule, DiskAlertsConfig, DriveVolumeInfo } from "../types/inventory";

export const DEFAULT_DISK_ALERT_RULE: DiskAlertRule = {
  enabled: true,
  unit: "percent",
  value: 10,
};

export const DEFAULT_DISK_ALERTS_CONFIG: DiskAlertsConfig = {
  enabled: true,
  defaultRule: DEFAULT_DISK_ALERT_RULE,
  perVolume: {},
};

export function normalizeVolumeKey(drive: string): string {
  const trimmed = drive.trim();
  if (trimmed.length === 2 && trimmed.endsWith(":")) {
    return trimmed.toUpperCase();
  }
  return trimmed;
}

export function normalizeDiskAlertsConfig(
  raw?: Partial<DiskAlertsConfig> | null,
): DiskAlertsConfig {
  if (!raw) return DEFAULT_DISK_ALERTS_CONFIG;
  return {
    enabled: raw.enabled ?? true,
    defaultRule: raw.defaultRule ?? DEFAULT_DISK_ALERT_RULE,
    perVolume: raw.perVolume ?? {},
  };
}

export function effectiveRuleForDrive(
  config: DiskAlertsConfig,
  drive: string,
): DiskAlertRule | null {
  if (!config.enabled) return null;
  const key = normalizeVolumeKey(drive);
  const override = Object.entries(config.perVolume).find(
    ([k]) => k.toLowerCase() === key.toLowerCase(),
  )?.[1];
  const rule = override ?? config.defaultRule;
  if (!rule.enabled || rule.value <= 0) return null;
  return rule;
}

export function isRuleTriggered(
  rule: DiskAlertRule,
  totalBytes: number,
  freeBytes: number,
): boolean {
  if (!rule.enabled || rule.value <= 0 || totalBytes <= 0) return false;
  if (rule.unit === "percent") {
    return (freeBytes / totalBytes) * 100 < rule.value;
  }
  const thresholdBytes = rule.value * 1024 * 1024 * 1024;
  return freeBytes < thresholdBytes;
}

export interface TriggeredDiskAlert {
  volume: DriveVolumeInfo;
  rule: DiskAlertRule;
}

export function evaluateDiskAlerts(
  drives: DriveVolumeInfo[],
  config: DiskAlertsConfig,
): TriggeredDiskAlert[] {
  const alerts: TriggeredDiskAlert[] = [];
  for (const volume of drives) {
    if (volume.totalBytes <= 0) continue;
    const rule = effectiveRuleForDrive(config, volume.drive);
    if (rule && isRuleTriggered(rule, volume.totalBytes, volume.freeBytes)) {
      alerts.push({ volume, rule });
    }
  }
  return alerts;
}

export function formatDiskThreshold(rule: DiskAlertRule): string {
  return rule.unit === "percent" ? `${rule.value} %` : `${rule.value} Go`;
}
