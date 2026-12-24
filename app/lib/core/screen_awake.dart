import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:wakelock_plus/wakelock_plus.dart';

/// Keeps the screen on while somebody works with a mixer, and only then.
class ScreenAwake with WidgetsBindingObserver {
  ScreenAwake._() {
    if (kIsWeb) WidgetsBinding.instance.addObserver(this);
  }
  static final ScreenAwake instance = ScreenAwake._();

  final _users = <Object>{};
  bool _allowed = false, _held = false, _busy = false;
  bool _wasHidden = false, _waitsForTouch = false;

  bool get _wanted => _allowed && _users.isNotEmpty;

  /// The choice of the user.
  set allowed(bool allowed) {
    _allowed = allowed;
    unawaited(_apply());
  }

  /// Whether [user] has a mixer open. Can be told again and again.
  void use(Object user, bool used) {
    if (used ? _users.add(user) : _users.remove(user)) unawaited(_apply());
  }

  /// Asks the system only for a change. Some systems count every request.
  Future<void> _apply() async {
    if (_busy) return;
    _busy = true;
    try {
      while (_held != _wanted) {
        final wanted = _wanted;
        await WakelockPlus.toggle(enable: wanted);
        _held = wanted;
      }
      _waitForTouch(false);
    } catch (error) {
      // Some desktop sessions have no way to do this. A browser can want a
      // touch first.
      debugPrint('The screen cannot be kept on: $error');
      _waitForTouch(kIsWeb && _wanted);
    } finally {
      _busy = false;
    }
  }

  void _waitForTouch(bool wait) {
    if (_waitsForTouch == wait) return;
    _waitsForTouch = wait;
    final router = GestureBinding.instance.pointerRouter;
    if (wait) {
      router.addGlobalRoute(_touched);
    } else {
      router.removeGlobalRoute(_touched);
    }
  }

  void _touched(PointerEvent event) {
    if (event is PointerUpEvent) unawaited(_apply());
  }

  /// A browser lets the screen go as soon as its page is hidden, and does not
  /// take it back.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final hidden =
        state == AppLifecycleState.hidden || state == AppLifecycleState.paused;
    if (_wasHidden && !hidden) {
      _held = false;
      unawaited(_apply());
    }
    _wasHidden = hidden;
  }
}
