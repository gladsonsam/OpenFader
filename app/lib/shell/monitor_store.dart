// Shell adapter: monitor, talkback, oscillator and USB player. The shell owns polling.
import 'dart:async';

import '../core/destination_controls.dart';
import '../core/monitor_page.dart';
import '../core/talkback_gesture.dart';
import '../mixer/components/talkback_key.dart';
import '../screens/monitor.dart';
import '../settings/prefs.dart';
import 'settings_store.dart';
import 'store_adapter.dart';

class ShellMonitorStore extends ShellStoreAdapter implements MonitorStore {
  final ShellSettingsStore _settings;
  ShellMonitorStore(super.app, this._settings) {
    _settings
      ..addListener(forwardChange)
      ..beforeTalk = _idle;
  }

  /// The mixer takes one change of a group at a time.
  final _lanes = <(String, String), _Lane>{};
  int? _session;

  @override
  void dispose() {
    _settings.removeListener(forwardChange);
    _drop(null);
    super.dispose();
  }

  /// A device with limits, as that of a musician, sees none of it.
  List<DestinationControlVm> get _controls =>
      engine.clientPolicy?.allowsSharedChanges == false
      ? const []
      : engine.destinationControls;

  @override
  List<MonitorPart> get monitor => engine.monitorPage.monitor(_controls);
  @override
  List<MonitorPart> get talkback => engine.monitorPage.talkback(_controls);
  @override
  List<MonitorPart> get oscillator => engine.monitorPage.oscillator(_controls);
  @override
  List<MonitorPart> get player => engine.monitorPage.player(_controls);

  bool get offered =>
      monitor.isNotEmpty ||
      talkback.isNotEmpty ||
      oscillator.isNotEmpty ||
      player.isNotEmpty;

  _Lane? _laneOf(DestinationControlVm control) =>
      _lanes[(control.target, control.surface)];

  @override
  double? value(DestinationControlVm control) {
    final lane = _laneOf(control);
    return lane?.wanted[control.id]?.value ??
        control.value ??
        (lane?.settling == true ? lane!.seen[control.id] : null);
  }

  @override
  bool ready(DestinationControlVm control) =>
      app.destinationControlIsCurrent(control) ||
      engine.connected && !app.locked && _laneOf(control)?.settling == true;

  @override
  Future<String?> set(DestinationControlVm control, double value) {
    if (!ready(control)) return Future.value(_unavailable);
    _checkSession();
    final lane = _lanes.putIfAbsent((
      control.target,
      control.surface,
    ), _Lane.new);
    final want = _Want(value);
    lane.wanted[control.id]?.done.complete(null);
    lane.wanted[control.id] = want;
    forwardChange();
    unawaited(_pump(control.target, control.surface, lane));
    return want.done.future;
  }

  static const _unavailable = 'Not available now.';

  Future<void> _pump(String target, String surface, _Lane lane) async {
    while (!isDisposed && !lane.busy && lane.wanted.isNotEmpty) {
      if (!engine.connected) return _drop('The mixer is not connected.');
      // Another change could keep the talkback from switching off.
      if (_settings.talkbackBusy(target)) return;
      final MapEntry(key: id, value: want) = lane.wanted.entries.first;
      void finish(String? error) {
        if (identical(lane.wanted[id], want)) lane.wanted.remove(id);
        if (!want.done.isCompleted) want.done.complete(error);
        forwardChange();
      }

      final rows = [
        for (final row in engine.destinationControls)
          if (row.target == target && row.surface == surface) row,
      ];
      final row = rows.where((row) => row.id == id).firstOrNull;
      if (row == null || !app.destinationControlIsCurrent(row)) {
        // The mixer reads a group again after each change.
        if (want.age.elapsed < _Lane.settleTime) return;
        finish(_unavailable);
        continue;
      }
      final wire = row.wireValue(want.value);
      if (wire == null || wire == row.value) {
        finish(wire == null ? _unavailable : null);
        continue;
      }
      for (final row in rows) {
        if (row.value case final value?) lane.seen[row.id] = value;
      }
      final idle = lane.idle = Completer<void>();
      String? error;
      try {
        error = await app.setDestinationControl(row, wire);
      } catch (_) {
        error = 'The change could not be sent.';
      }
      lane
        ..idle = null
        ..since = (Stopwatch()..start());
      idle.complete();
      if (error == null) lane.seen[id] = wire;
      if (error != null &&
          !want.again &&
          !engine.destinationControls.contains(row)) {
        // Something else in the group changed at the same moment.
        want.again = true;
        continue;
      }
      finish(error);
    }
  }

  Future<void> _idle(String target) async {
    for (final MapEntry(:key, value: lane) in _lanes.entries.toList()) {
      if (key.$1 == target) await lane.idle?.future;
    }
  }

  void _drop(String? error) {
    for (final lane in _lanes.values) {
      final wanted = lane.wanted.values.toList();
      lane.wanted.clear();
      for (final want in wanted) {
        if (!want.done.isCompleted) want.done.complete(error);
      }
    }
    _lanes.clear();
    forwardChange();
  }

  void _checkSession() {
    if (_session == engine.session) return;
    _session = engine.session;
    if (_lanes.isNotEmpty) _drop(null);
  }

  /// Uses the shell's ticker.
  void poll() {
    if (_lanes.isEmpty) return;
    _checkSession();
    var settled = false;
    for (final MapEntry(:key, value: lane) in _lanes.entries.toList()) {
      if (lane.wanted.isNotEmpty) {
        unawaited(_pump(key.$1, key.$2, lane));
      } else if (!lane.settling) {
        _lanes.remove(key);
        settled = true;
      }
    }
    if (settled) forwardChange();
  }

  @override
  Talkback? talk(MonitorPart part) {
    final enable = part.enable;
    if (enable == null) return null;
    return (
      gesture: _settings.talkbackGesture(enable),
      on: () => engine.destinationControls.any(
        (row) =>
            row.target == enable.target &&
            row.surface == enable.surface &&
            row.id == enable.id &&
            row.value == 1,
      ),
      changes: _settings,
    );
  }

  @override
  void letGo() => _settings.letGoTalkback();

  @override
  TalkbackModePreference get talkbackMode => PrefsService.instance.talkbackMode;
  @override
  Future<void> setTalkbackMode(TalkbackModePreference mode) =>
      PrefsService.instance.setTalkbackMode(mode);

  /// What silences each oscillator that is heard now.
  Iterable<(DestinationControlVm, double)> get _running sync* {
    for (final part in oscillator) {
      if (part.enable case final enable?) {
        if (value(enable) == 1) yield (enable, 0);
        continue;
      }
      final mute = part.control('mute');
      if (mute == null || value(mute) != 0) continue;
      final level = part.control('level');
      final now = level == null ? null : value(level);
      if (now == null || level!.min == null || now > level.min!) {
        yield (mute, 1);
      }
    }
  }

  @override
  bool get oscillatorRuns => _running.isNotEmpty;

  @override
  Future<String?> stopOscillator() async {
    final errors = await Future.wait([
      for (final (control, off) in _running.toList()) set(control, off),
    ]);
    return errors.nonNulls.firstOrNull;
  }
}

class _Want {
  final double value;
  final done = Completer<String?>();
  final age = Stopwatch()..start();
  bool again = false;
  _Want(this.value);
}

class _Lane {
  static const settleTime = Duration(seconds: 3);
  final wanted = <String, _Want>{};

  /// The last values, while the mixer reads them again after a change.
  final seen = <String, double>{};
  Completer<void>? idle;
  Stopwatch? since;
  bool get busy => idle != null;
  bool get settling =>
      busy || wanted.isNotEmpty || since != null && since!.elapsed < settleTime;
}
