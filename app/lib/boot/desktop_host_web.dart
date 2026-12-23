import 'host_transport.dart';

/// Local desktop administration is unavailable to browser clients.
String get hostComputerName => '';

abstract class DesktopHost implements HostTransport {
  String get instanceId;
  int get adminChanges;
  static Future<void> shutdownExisting() async {}
  static Future<DesktopHost> start() async =>
      throw UnsupportedError('The browser connects to the computer it was opened from.');
  Future<Map<String, dynamic>> remoteAdminRequest(
    String path, {
    Map<String, dynamic>? body,
    Duration timeout = const Duration(seconds: 4),
  });
}
