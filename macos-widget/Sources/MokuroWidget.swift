// Widget macOS de Mokuro (MOK-64) : bureau et Centre de notifications.
//
// L'application écrit un résumé de son dernier scan dans
// ~/Library/Application Support/com.mokuro.app/widget/summary.json ; le widget, isolé par le bac à
// sable, ne lit que ce dossier (exception en lecture seule déclarée dans MokuroWidget.entitlements).
// L'espace disque, la température de la puce et la mémoire sont lus en direct par le widget.
import SwiftUI
import WidgetKit

// MARK: - Données

struct LargestItem: Decodable, Hashable {
  let name: String
  let sizeBytes: UInt64
  let kind: String
}

struct WidgetSummary: Decodable {
  let schemaVersion: Int
  let scannedAtMs: UInt64
  let itemCount: Int
  let programCount: Int
  let gameCount: Int
  let totalBytes: UInt64
  let gamesBytes: UInt64
  let largest: [LargestItem]
  let updatesAvailable: Int?

  var scannedAt: Date { Date(timeIntervalSince1970: TimeInterval(scannedAtMs) / 1000) }
}

struct DiskSpace {
  let totalBytes: Int64
  let freeBytes: Int64

  var usedFraction: Double {
    guard totalBytes > 0 else { return 0 }
    return min(1, max(0, Double(totalBytes - freeBytes) / Double(totalBytes)))
  }
}

enum SummaryStore {
  static let supportedSchemaVersion = 1
  static let maxFileBytes = 256 * 1024

  /// Dossier personnel réel : dans le bac à sable, `NSHomeDirectory()` désigne le conteneur.
  static func realHomeDirectory() -> URL? {
    guard let entry = getpwuid(getuid()), let dir = entry.pointee.pw_dir else { return nil }
    return URL(fileURLWithPath: String(cString: dir), isDirectory: true)
  }

  static var summaryURL: URL? {
    realHomeDirectory()?
      .appendingPathComponent("Library/Application Support/com.mokuro.app/widget/summary.json")
  }

  static func load() -> WidgetSummary? {
    guard let url = summaryURL,
      let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
      let size = attributes[.size] as? NSNumber, size.intValue <= maxFileBytes,
      let data = try? Data(contentsOf: url),
      let summary = try? JSONDecoder().decode(WidgetSummary.self, from: data),
      summary.schemaVersion == supportedSchemaVersion
    else { return nil }
    return summary
  }

  static func diskSpace() -> DiskSpace? {
    let keys: Set<URLResourceKey> = [.volumeTotalCapacityKey, .volumeAvailableCapacityForImportantUsageKey]
    guard let values = try? URL(fileURLWithPath: "/").resourceValues(forKeys: keys),
      let total = values.volumeTotalCapacity,
      let free = values.volumeAvailableCapacityForImportantUsage
    else { return nil }
    return DiskSpace(totalBytes: Int64(total), freeBytes: free)
  }
}

// MARK: - Chronologie

struct MokuroEntry: TimelineEntry {
  let date: Date
  let summary: WidgetSummary?
  let disk: DiskSpace?
  /// Lues seulement pour le widget moyen, le seul à les afficher.
  let chipCelsius: Double?
  let memory: MemoryUsage?
}

struct MokuroProvider: TimelineProvider {
  static let refreshInterval: TimeInterval = 30 * 60
  /// Température et mémoire vieillissent vite, mais macOS limite les actualisations à quelques dizaines par jour.
  static let liveRefreshInterval: TimeInterval = 20 * 60

  func placeholder(in context: Context) -> MokuroEntry {
    MokuroEntry(
      date: .now, summary: .sample, disk: DiskSpace(totalBytes: 1_000_000_000_000, freeBytes: 420_000_000_000),
      chipCelsius: 46, memory: MemoryUsage(usedBytes: 11 << 30, totalBytes: 16 << 30))
  }

  func getSnapshot(in context: Context, completion: @escaping (MokuroEntry) -> Void) {
    if context.isPreview {
      completion(placeholder(in: context))
    } else {
      completion(currentEntry(in: context))
    }
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<MokuroEntry>) -> Void) {
    let entry = currentEntry(in: context)
    let interval =
      context.family == .systemMedium ? Self.liveRefreshInterval : Self.refreshInterval
    completion(Timeline(entries: [entry], policy: .after(entry.date.addingTimeInterval(interval))))
  }

  private func currentEntry(in context: Context) -> MokuroEntry {
    let isMedium = context.family == .systemMedium
    return MokuroEntry(
      date: .now, summary: SummaryStore.load(), disk: SummaryStore.diskSpace(),
      chipCelsius: isMedium ? ChipTemperature.hottest() : nil,
      memory: isMedium ? MemoryUsage.current() : nil)
  }
}

extension WidgetSummary {
  static let sample = WidgetSummary(
    schemaVersion: 1,
    scannedAtMs: UInt64(Date.now.addingTimeInterval(-3600).timeIntervalSince1970 * 1000),
    itemCount: 142,
    programCount: 128,
    gameCount: 14,
    totalBytes: 312_000_000_000,
    gamesBytes: 180_000_000_000,
    largest: [
      LargestItem(name: "Jeu", sizeBytes: 95_000_000_000, kind: "game"),
      LargestItem(name: "Suite créative", sizeBytes: 21_000_000_000, kind: "program"),
      LargestItem(name: "Outils de développement", sizeBytes: 12_000_000_000, kind: "program"),
    ],
    updatesAvailable: 3
  )
}

// MARK: - Affichage

func formatBytes<T: BinaryInteger>(_ bytes: T) -> String {
  ByteCountFormatter.string(fromByteCount: Int64(clamping: bytes), countStyle: .file)
}

/// La mémoire se compte en puissances de 1024 : un Mac de 16 Go affiche « 16 Go ».
func formatMemory(_ bytes: UInt64) -> String {
  ByteCountFormatter.string(fromByteCount: Int64(clamping: bytes), countStyle: .memory)
}

struct DiskGauge: View {
  let disk: DiskSpace?

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let disk {
        Text(formatBytes(disk.freeBytes))
          .font(.title2.weight(.semibold))
          .minimumScaleFactor(0.6)
          .lineLimit(1)
        Text("libres sur \(formatBytes(disk.totalBytes))")
          .font(.caption)
          .foregroundStyle(.secondary)
          .lineLimit(1)
        Gauge(value: disk.usedFraction) { EmptyView() }
          .gaugeStyle(.accessoryLinearCapacity)
          .tint(disk.usedFraction > 0.9 ? .red : .accentColor)
      } else {
        Text("Disque indisponible").font(.caption).foregroundStyle(.secondary)
      }
    }
  }
}

struct StatRow: View {
  let label: String
  let value: String

  var body: some View {
    HStack {
      Text(label).foregroundStyle(.secondary)
      Spacer(minLength: 4)
      Text(value).fontWeight(.medium).monospacedDigit()
    }
    .font(.caption)
    .lineLimit(1)
  }
}

struct Header: View {
  var body: some View {
    Label("Mokuro", systemImage: "square.grid.2x2")
      .font(.caption.weight(.semibold))
      .foregroundStyle(.secondary)
  }
}

struct ScanFooter: View {
  let summary: WidgetSummary?

  var body: some View {
    Group {
      if let summary {
        Text("Dernier scan \(summary.scannedAt.formatted(.relative(presentation: .named)))")
      } else {
        Text("Lancez un scan dans Mokuro")
      }
    }
    .font(.caption2)
    .foregroundStyle(.tertiary)
    .lineLimit(1)
  }
}

struct StatsList: View {
  let summary: WidgetSummary

  var body: some View {
    VStack(alignment: .leading, spacing: 3) {
      StatRow(label: "Applications", value: "\(summary.programCount)")
      StatRow(label: "Jeux", value: "\(summary.gameCount)")
      StatRow(label: "Taille totale", value: formatBytes(summary.totalBytes))
      if let updates = summary.updatesAvailable {
        StatRow(label: "Mises à jour", value: "\(updates)")
      }
    }
  }
}

struct LargestList: View {
  let items: [LargestItem]

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      Text("Les plus volumineux").font(.caption.weight(.semibold))
      ForEach(items.prefix(5), id: \.self) { item in
        HStack(spacing: 6) {
          Image(systemName: item.kind == "game" ? "gamecontroller" : "app")
            .foregroundStyle(.secondary)
            .frame(width: 14)
          Text(item.name).lineLimit(1)
          Spacer(minLength: 4)
          Text(formatBytes(item.sizeBytes)).monospacedDigit().foregroundStyle(.secondary)
        }
        .font(.caption)
      }
    }
  }
}

struct TemperatureView: View {
  let celsius: Double?

  private var status: (label: String, color: Color) {
    switch celsius.map(ChipTemperature.level) {
    case .critical: ("Critique", .red)
    case .warm: ("Chaud", .orange)
    default: ("Normal", .green)
    }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Label("Puce", systemImage: "thermometer.medium")
        .font(.caption)
        .foregroundStyle(.secondary)
      if let celsius {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
          Text("\(Int(celsius.rounded())) °C")
            .font(.title3.weight(.semibold))
            .monospacedDigit()
          Text(status.label).font(.caption.weight(.medium)).foregroundStyle(status.color)
        }
      } else {
        Text("Indisponible").font(.caption).foregroundStyle(.secondary)
      }
    }
    .lineLimit(1)
  }
}

struct MemoryView: View {
  let memory: MemoryUsage?

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Label("Mémoire utilisée", systemImage: "memorychip")
        .font(.caption)
        .foregroundStyle(.secondary)
      if let memory {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
          Text(formatMemory(memory.usedBytes))
            .font(.title3.weight(.semibold))
            .monospacedDigit()
          Text("sur \(formatMemory(memory.totalBytes))")
            .font(.caption)
            .foregroundStyle(.secondary)
        }
        .minimumScaleFactor(0.7)
        // Pas de rouge : une mémoire presque pleine est normale sur un Mac.
        Gauge(value: memory.usedFraction) { EmptyView() }
          .gaugeStyle(.accessoryLinearCapacity)
          .tint(.accentColor)
      } else {
        Text("Indisponible").font(.caption).foregroundStyle(.secondary)
      }
    }
    .lineLimit(1)
  }
}

/// Le contenu du petit widget, plus la température de la puce et la mémoire utilisée.
struct MediumView: View {
  let entry: MokuroEntry

  var body: some View {
    HStack(spacing: 16) {
      SmallView(entry: entry).frame(maxWidth: .infinity, alignment: .leading)
      Divider()
      VStack(alignment: .leading, spacing: 0) {
        TemperatureView(celsius: entry.chipCelsius)
        Spacer(minLength: 4)
        MemoryView(memory: entry.memory)
        Spacer(minLength: 4)
        // Le widget n'est pas en temps réel : l'heure des mesures évite de le croire.
        Text("Mesuré à \(entry.date.formatted(date: .omitted, time: .shortened))")
          .font(.caption2)
          .foregroundStyle(.tertiary)
          .lineLimit(1)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
  }
}

struct SmallView: View {
  let entry: MokuroEntry

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      Header()
      Spacer(minLength: 0)
      DiskGauge(disk: entry.disk)
      Spacer(minLength: 0)
      if let summary = entry.summary {
        Text("\(summary.itemCount) éléments").font(.caption).lineLimit(1)
      }
      ScanFooter(summary: entry.summary)
    }
  }
}

struct MokuroWidgetView: View {
  @Environment(\.widgetFamily) private var family
  let entry: MokuroEntry

  var body: some View {
    switch family {
    case .systemSmall:
      SmallView(entry: entry)
    case .systemLarge:
      VStack(alignment: .leading, spacing: 10) {
        Header()
        DiskGauge(disk: entry.disk)
        if let summary = entry.summary {
          StatsList(summary: summary)
          if !summary.largest.isEmpty {
            Divider()
            LargestList(items: summary.largest)
          }
        }
        Spacer(minLength: 0)
        ScanFooter(summary: entry.summary)
      }
    default:
      MediumView(entry: entry)
    }
  }
}

// MARK: - Déclaration

struct MokuroSummaryWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "MokuroSummary", provider: MokuroProvider()) { entry in
      MokuroWidgetView(entry: entry)
        .containerBackground(.fill.tertiary, for: .widget)
    }
    .configurationDisplayName("Mokuro")
    .description("Espace disque, température de la puce, mémoire utilisée, applications et jeux installés.")
    .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
  }
}

@main
struct MokuroWidgetBundle: WidgetBundle {
  var body: some Widget {
    MokuroSummaryWidget()
  }
}
