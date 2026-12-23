// Température de la puce Apple (MOK-72), lue par le widget lui-même, même si Mokuro est fermé.
//
// Mêmes capteurs que la carte « Températures » de l'application (crate `sysinfo`) : IOHID, une
// interface d'IOKit qu'Apple ne documente pas. Elle répond depuis le bac à sable sans droit
// supplémentaire. Les fonctions sont cherchées à l'exécution : si l'une disparaît, le widget
// affiche « indisponible » au lieu de planter.
import Foundation

enum ChipTemperature {
  enum Level {
    case normal, warm, critical
  }

  /// Seuils de l'application pour un processeur (`classify_thermal_level`).
  static func level(_ celsius: Double) -> Level {
    celsius >= 85 ? .critical : celsius >= 70 ? .warm : .normal
  }

  /// Capteurs de la puce, d'après leur nom : « PMU tdie1 », « SOC MTR Temp Sensor0 »…
  static func isChipSensor(_ name: String) -> Bool {
    let lower = name.lowercased()
    return lower.contains("tdie") || lower.contains("soc")
  }

  private typealias CreateClient = @convention(c) (CFAllocator?) -> Unmanaged<CFTypeRef>?
  private typealias SetMatching = @convention(c) (CFTypeRef, CFDictionary) -> Int32
  private typealias CopyServices = @convention(c) (CFTypeRef) -> Unmanaged<CFArray>?
  private typealias CopyProperty = @convention(c) (CFTypeRef, CFString) -> Unmanaged<CFTypeRef>?
  private typealias CopyEvent = @convention(c) (CFTypeRef, Int64, Int32, Int64) -> Unmanaged<CFTypeRef>?
  private typealias FloatValue = @convention(c) (CFTypeRef, UInt32) -> Double

  private static let temperatureEvent: Int64 = 15

  /// Valeur du capteur le plus chaud de la puce, ou `nil` si aucun n'est lisible.
  static func hottest() -> Double? {
    guard let library = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_LAZY)
    else { return nil }
    defer { dlclose(library) }
    func function<T>(_ name: String, as type: T.Type) -> T? {
      dlsym(library, name).map { unsafeBitCast($0, to: type) }
    }
    guard let createClient = function("IOHIDEventSystemClientCreate", as: CreateClient.self),
      let setMatching = function("IOHIDEventSystemClientSetMatching", as: SetMatching.self),
      let copyServices = function("IOHIDEventSystemClientCopyServices", as: CopyServices.self),
      let copyProperty = function("IOHIDServiceClientCopyProperty", as: CopyProperty.self),
      let copyEvent = function("IOHIDServiceClientCopyEvent", as: CopyEvent.self),
      let floatValue = function("IOHIDEventGetFloatValue", as: FloatValue.self),
      let client = createClient(kCFAllocatorDefault)?.takeRetainedValue()
    else { return nil }

    // Page « AppleVendor », usage « capteur de température ».
    _ = setMatching(client, ["PrimaryUsagePage": 0xff00, "PrimaryUsage": 5] as CFDictionary)
    let services = copyServices(client)?.takeRetainedValue() as? [CFTypeRef] ?? []
    return services.compactMap { service -> Double? in
      guard
        let name = copyProperty(service, "Product" as CFString)?.takeRetainedValue() as? String,
        isChipSensor(name),
        let event = copyEvent(service, temperatureEvent, 0, 0)?.takeRetainedValue()
      else { return nil }
      let celsius = floatValue(event, UInt32(temperatureEvent << 16))
      return celsius > 0 && celsius <= 140 ? celsius : nil
    }.max()
  }
}
