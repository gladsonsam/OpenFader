/// A browser has a store of its own.
abstract final class SettingsFile {
  static void use() {}
  static String? takeNotice() => null;
  static Future<void> settled() async {}
}
