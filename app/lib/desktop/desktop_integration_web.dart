import 'package:material_ui/material_ui.dart';

/// Browser windows remain owned by the browser, never the desktop host.
class DesktopIntegration {
  static bool get supported => false;
  static Future<DesktopIntegration?> initialize({
    bool startInTray = false,
  }) async => null;
  final navigatorKey = GlobalKey<NavigatorState>();
  void attach(
    Object owner,
    Future<bool> Function() prepareQuit, {
    VoidCallback? hidden,
  }) {}
  void detach(Object owner) {}
  void updateStatus(String status) {}
  void pointerDown(PointerDownEvent event) {}
  void pointerEnded(PointerEvent event) {}
  bool get closeToTray => false;
  bool get startupSupported => false;
  bool get startAtSignIn => false;
  Future<void> setCloseToTray(bool value) async {}
  Future<void> setStartAtSignIn(bool value) async {}
  Future<void> finishLaunch({required bool startInTray}) async {}
  Future<void> show() async {}
  Future<void> requestQuit({String? reopen}) async {}
}
