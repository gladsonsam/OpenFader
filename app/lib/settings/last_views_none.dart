/// A browser reads the view from its host, so nothing is kept here.
abstract final class LastViews {
  static Future<String?> read(String addr) async => null;
  static Future<void> save(String addr, String view) async {}
  static Future<void> forget(String addr) async {}
  static Future<void> forgetAll() async {}
}
