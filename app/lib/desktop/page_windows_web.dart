import 'page_window_ask.dart';

/// A browser opens its own windows.
class PageWindows {
  PageWindows({required void Function(PageWindowAsk ask) onAsked});
  static bool get supported => false;
  Future<void> open(String page, String scope) async {}
  void closeAll() {}
  void dispose() {}
}

class PageWindowLink {
  static bool asked(List<String> arguments) => false;
  static Future<PageWindowLink> join(List<String> arguments) async =>
      throw UnsupportedError('A browser has no page windows.');
  void ask(PageWindowAsk ask) {}
  void showTitle(String title) {}
}
