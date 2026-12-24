// The app as the phone's system sees it.
library;

import 'dart:ui' show AppLifecycleState;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'in_sight.dart';

class AppWindow {
  static bool _fullScreen = false;

  /// Whether work that was started, such as copying a mix, goes on. A minimised
  /// window of a computer does that too. A browser slows down a page that is
  /// not shown, and a phone may end the app.
  static bool goesOn(AppLifecycleState? state) {
    final phone =
        defaultTargetPlatform == TargetPlatform.android ||
        defaultTargetPlatform == TargetPlatform.iOS;
    return appInSight(state) ||
        state == AppLifecycleState.hidden && !phone && !kIsWeb;
  }

  /// Hides the system bars. A swipe from the edge shows them for a moment.
  static void fullScreen(bool on) {
    if (on == _fullScreen || kIsWeb) return;
    if (defaultTargetPlatform != TargetPlatform.android &&
        defaultTargetPlatform != TargetPlatform.iOS) {
      return;
    }
    _fullScreen = on;
    SystemChrome.setEnabledSystemUIMode(
      on ? SystemUiMode.immersiveSticky : SystemUiMode.edgeToEdge,
    );
  }

  static const _channel = MethodChannel('openfader/app');

  /// Goes to the home screen like the Home button. The app keeps running, so
  /// the mixer stays connected. Only Android has a Back that needs this.
  static Future<void> toBackground() async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    try {
      await _channel.invokeMethod<bool>('toBackground');
    } catch (_) {
      // Staying in the app is the safe outcome.
    }
  }
}
