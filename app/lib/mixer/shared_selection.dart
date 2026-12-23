import 'package:flutter/gestures.dart';

import '../settings/prefs.dart';
import '../state/app_store.dart';
import 'controller.dart';

/// Keeps the selected channel the same on every device that has this on.
/// Nothing changes under a finger: it waits until the last one is up.
class SharedSelection {
  SharedSelection(this._store, this._mixer, {required this._away}) {
    _seen = _store.engine.selectedRevision;
    _store.addListener(_follow);
    _mixer.onSelected = _lead;
    GestureBinding.instance.pointerRouter.addGlobalRoute(_touch);
  }

  final AppStore _store;
  final MixerController _mixer;

  /// Whether this device shows something with a channel of its own.
  final bool Function() _away;
  final _fingers = <int>{};
  int _seen = 0;
  bool _following = false;

  void dispose() {
    _store.removeListener(_follow);
    _mixer.onSelected = null;
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_touch);
  }

  void _touch(PointerEvent event) {
    if (event is PointerDownEvent) {
      _fingers.add(event.pointer);
    } else if (event is PointerUpEvent || event is PointerCancelEvent) {
      _fingers.remove(event.pointer);
      if (_fingers.isEmpty) _follow();
    }
  }

  bool get _on =>
      PrefsService.instance.followSelection &&
      !_away() &&
      !_mixer.edit.active &&
      !_mixer.choice.active;

  void _lead(String key) {
    if (_following || !_on) return;
    // This is newer than one that still waits for the finger.
    _seen = _store.engine.selectedRevision;
    _store.shareSelection(key);
  }

  void _follow() {
    final revision = _store.engine.selectedRevision;
    if (_following || _seen == revision) return;
    if (_on && _fingers.isNotEmpty) return;
    _seen = revision;
    if (!_on) return;
    final key = _store.engine.selectedElsewhere;
    final strip = _store.engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip == null || _mixer.selected?.key == key) return;
    _following = true;
    try {
      _mixer.goTo(strip.ch, following: true);
    } finally {
      _following = false;
    }
  }
}
