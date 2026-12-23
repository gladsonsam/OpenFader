// Android Wi-Fi seam for desk discovery (UDP broadcast/mDNS + unicast).
//
// The desk lives on Wi-Fi (e.g. 192.168.1.120) while the phone may also
// have mobile data. Without binding, Android can route the probe/scan out
// the mobile interface and the desk silently never replies. These helpers
// choose the route before probe/connect ([prepareConnection]), hold a
// multicast lock around scan ([scanStart]/[scanStop]) so discovery replies
// are delivered, and request the runtime grants discovery needs
// ([scanAccess]).
//
// All calls are safe on non-Android / missing platform channel: they catch
// and return false so the sim loopback path keeps working.
library;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:permission_handler/permission_handler.dart';

enum ScanAccess {
  granted,
  denied,
  nearbyBlocked,
  locationBlocked,
  unavailable,
}

class WifiNet {
  static const _ch = MethodChannel('openfader/wifi_net');

  /// Choose the route for a resolved numeric host before opening sockets.
  /// Unicast identification needs INTERNET, not location/nearby scan grants.
  static Future<bool> prepareConnection(String host) async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return true;
    return _invoke('prepareConnection', {'host': host});
  }

  static VoidCallback? _changed;

  /// Calls [changed] when this device has another local network or address.
  /// Android only: elsewhere a lost connection shows it.
  static void watch(VoidCallback changed) {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    _changed = changed;
    _ch.setMethodCallHandler((call) async {
      if (call.method == 'networkChanged') _changed?.call();
    });
  }

  /// The next owner may have taken over already.
  static void unwatch(VoidCallback changed) {
    if (_changed == changed) _changed = null;
  }

  /// Platform result, or false when the channel is missing or fails.
  static Future<bool> _invoke(String method, [Object? arguments]) async {
    try {
      return await _ch.invokeMethod<bool>(method, arguments) ?? false;
    } catch (_) {
      return false;
    }
  }

  static Future<bool> unbindWifi()
 => _invoke('unbindWifi');

  static Future<bool> scanStart() async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return true;
    return _invoke('scanStart');
  }

  static Future<bool> scanStop() async {
    if (kIsWeb) return true;
    return _invoke('scanStop');
  }


  /// Android 13+ separates nearby Wi-Fi access from physical location.
  /// Keep the existing legacy grant on older Android versions; requesting
  /// Location on a modern device must not gate LAN discovery.
  static Future<Permission?> _scanPermission() async {
    final sdk = await _ch.invokeMethod<int>('sdkInt');
    if (sdk == null) return null;
    return sdk >= 33 ? Permission.nearbyWifiDevices : Permission.location;
  }

  static bool _granted(PermissionStatus status) =>
      status.isGranted || status.isLimited || status.isProvisional;

  /// Only a user-initiated discovery may bring up the system prompt.
  static Future<ScanAccess> scanAccess({required bool request}) async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) {
      return ScanAccess.granted;
    }
    try {
      final permission = await _scanPermission();
      if (permission == null) return ScanAccess.unavailable;
      var status = await permission.status;
      if (request && status.isDenied) status = await permission.request();
      if (_granted(status)) return ScanAccess.granted;
      if (status.isDenied) return ScanAccess.denied;
      return permission == Permission.nearbyWifiDevices
          ? ScanAccess.nearbyBlocked
          : ScanAccess.locationBlocked;
    } catch (_) {
      return ScanAccess.unavailable;
    }
  }

  static Future<bool> openPermissionSettings() async {
    try {
      return await openAppSettings();
    } catch (_) {
      return false;
    }
  }
}
