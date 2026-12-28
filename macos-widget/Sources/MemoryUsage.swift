// Mémoire utilisée (MOK-82), lue par le widget lui-même, même si Mokuro est fermé.
//
// Même calcul que « Mémoire utilisée » du Moniteur d'activité : mémoire des applications, câblée
// et compressée. Les fichiers gardés en cache n'y sont pas : macOS les libère dès qu'il le faut.
// `host_statistics64` répond depuis le bac à sable sans droit supplémentaire.
import Foundation

struct MemoryUsage {
  let usedBytes: UInt64
  let totalBytes: UInt64

  var usedFraction: Double {
    guard totalBytes > 0 else { return 0 }
    return min(1, Double(usedBytes) / Double(totalBytes))
  }

  /// Mesure du moment, ou `nil` si le système ne répond pas.
  static func current() -> MemoryUsage? {
    let host = mach_host_self()
    defer { mach_port_deallocate(mach_task_self_, host) }

    var pageSize: vm_size_t = 0
    guard host_page_size(host, &pageSize) == KERN_SUCCESS else { return nil }

    var stats = vm_statistics64_data_t()
    var count = mach_msg_type_number_t(
      MemoryLayout<vm_statistics64_data_t>.size / MemoryLayout<integer_t>.size)
    let result = withUnsafeMutablePointer(to: &stats) { pointer in
      pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
        host_statistics64(host, HOST_VM_INFO64, $0, &count)
      }
    }
    guard result == KERN_SUCCESS else { return nil }

    // Une partie de la mémoire des applications est libérable à tout moment (« purgeable »).
    let applications =
      UInt64(stats.internal_page_count) - min(UInt64(stats.internal_page_count), UInt64(stats.purgeable_count))
    let pages = applications + UInt64(stats.wire_count) + UInt64(stats.compressor_page_count)
    let total = ProcessInfo.processInfo.physicalMemory
    return MemoryUsage(usedBytes: min(pages * UInt64(pageSize), total), totalBytes: total)
  }
}
