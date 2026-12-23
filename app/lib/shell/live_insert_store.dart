import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import '../boot/host_transport.dart';
import '../core/live_inserts.dart';
import '../core/plugin_store.dart' show PluginFailure;
import '../screens/recorder.dart' show RecorderStore;

/// The request may have arrived or not.
class _NoAnswer extends PluginFailure {
  const _NoAnswer(super.message);
}

/// Live inserts over the connection of the recorder. Its commands do not go
/// through the queue of the recorder, and "all off" through none at all.
class ShellLiveInserts extends LiveInserts {
  /// [_owner] is false in a further window of an app that runs already.
  ShellLiveInserts(this._host, this._recorder, this._owner);
  final HostTransport _host;
  final RecorderStore _recorder;
  final bool _owner;

  /// The service can outlive the app. Once in the life of this program, and
  /// only on the computer of the service, what was left on is turned off.
  static bool _cleared = false;
  bool _clearing = false;
  final _sinceCleared = Stopwatch();

  static const _often = Duration(milliseconds: 100);
  static const _seldom = Duration(seconds: 1);
  static const _unwatched = Duration(seconds: 2);

  /// Opening the interface alone may take 30 s.
  static const _startLimit = Duration(seconds: 60);
  static const _answerLimit = Duration(seconds: 20);

  /// They are off long before that; only the answer can wait for others.
  static const _offLimit = Duration(seconds: 6);
  static const _levelPause = Duration(milliseconds: 50);

  final _random = Random.secure();
  LiveInsertState? _state;
  final _levels = <int, ValueNotifier<double>>{};
  final _peaks = <int, ValueNotifier<double>>{};
  final _refused = ValueNotifier<String?>(null);
  final _live = ValueNotifier(false);
  final _starting = <int>{};
  final _sinceRead = Stopwatch();
  int _reading = 0;
  bool _uncertain = false, _disposed = false;

  /// Numbers the requests for the state. An answer to one from before the
  /// newest command, or from before the state shown, is out of date.
  int _asked = 0, _shown = 0;

  /// How often everything was turned off here.
  int _offs = 0;

  /// The newest level of each input that still has to be sent.
  final _waiting = <int, double>{};
  final _moving = <int>{};
  int? _levelSent;
  bool _sending = false;

  bool get _mayShow => !_owner || !_host.supportsAdministration || _cleared;

  @override
  LiveInsertState? get state => _mayShow ? _state : null;
  @override
  bool get active =>
      _starting.isNotEmpty ||
      _uncertain ||
      _state?.pending == true ||
      _state?.inserts.any((insert) => insert.on) == true;
  @override
  ValueListenable<bool> get live => _live;
  @override
  void notifyListeners() {
    _live.value = active || _state?.inserts.isNotEmpty == true;
    super.notifyListeners();
  }

  @override
  bool isStarting(int input) => _starting.contains(input);
  @override
  ValueListenable<String?> get refused => _refused;

  ValueNotifier<double> _level(int input) =>
      _levels[input] ??= ValueNotifier(LiveInserts.lowest);
  ValueNotifier<double> _peak(int input) => _peaks[input] ??= ValueNotifier(0);
  @override
  ValueListenable<double> levelOf(int input) => _level(input);
  @override
  ValueListenable<double> peakOf(int input) => _peak(input);

  @override
  InsertInterface? get device {
    final id = _recorder.state['selected_device_id'];
    final found = _recorder.devices
        .where((device) => device['id'] == id)
        .firstOrNull;
    if (id is! String || found == null) return null;
    final name = found['name'], outputs = found['output_channels'];
    return (
      id: id,
      name: name is String ? name.trim() : '',
      outputs: outputs is num && outputs.isFinite && outputs > 0
          ? outputs.toInt()
          : 0,
    );
  }

  /// [watched] while a screen shows live inserts. The toolbar needs to know
  /// at any time, also of those somebody else turned on.
  void tick({required bool watched}) {
    if (_disposed) return;
    if (!_mayShow &&
        !_clearing &&
        (!_sinceCleared.isRunning || _sinceCleared.elapsed >= _seldom)) {
      unawaited(_clear());
    }
    // Also before that has worked: what is on needs the key to stop it.
    if (_reading > 0) return;
    final wait = watched && active
        ? _often
        : watched || _live.value
        ? _seldom
        : _unwatched;
    if (_sinceRead.isRunning && _sinceRead.elapsed < wait) return;
    unawaited(_read());
  }

  Future<void> _clear() async {
    _clearing = true;
    try {
      // Any answer will do: the service acts before it answers.
      await _request('inserts_off', const {}, _answerLimit);
      _cleared = true;
      _notify();
    } catch (_) {
      // Tried again. Until then there is the key to stop them, and no more.
    } finally {
      _clearing = false;
      _sinceCleared
        ..reset()
        ..start();
    }
  }

  /// Asks the host whether one is on.
  Future<bool> check() async {
    await _read();
    return active;
  }

  /// False when there is no answer that counts.
  Future<bool> _read() async {
    final number = ++_asked;
    _reading++;
    try {
      final answer = await _host.recorderRequest('state');
      if (_disposed || number < _shown) return false;
      final next = LiveInsertState.read(answer['inserts']);
      // An error in place of the state does not mean that nothing is on.
      if (next == null && answer['input_mode'] == null) return false;
      _shown = number;
      _take(next);
      return true;
    } catch (_) {
      // What was on is still shown, with the way to turn it off.
      return false;
    } finally {
      _reading--;
      _sinceRead
        ..reset()
        ..start();
    }
  }

  void _take(LiveInsertState? next) {
    final changed = _uncertain || next != _state;
    _uncertain = false;
    _state = next;
    for (final MapEntry(key: input, value: peak) in _peaks.entries) {
      final insert = next?.on(input);
      peak.value = insert != null && insert.on ? insert.peak : 0;
    }
    for (final insert in next?.inserts ?? const <LiveInsert>[]) {
      final input = insert.input;
      if (!insert.on) _moving.remove(input);
      if (!_moving.contains(input) &&
          !_waiting.containsKey(input) &&
          _levelSent != input) {
        _level(input).value = insert.level;
      }
    }
    if (changed) notifyListeners();
  }

  Future<Map<String, dynamic>> _request(
    String action,
    Map<String, Object?> args,
    Duration limit,
  ) => _host.recorderRequest(
    'command',
    body: {
      'request_id': [
        for (var i = 0; i < 16; i++)
          _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
      ].join(),
      'action': action,
      'args': args,
    },
    timeout: limit,
  );

  Future<void> _command(
    String action,
    Map<String, Object?> args, [
    Duration limit = _answerLimit,
  ]) async {
    if (_disposed) throw const PluginFailure('OpenFader is closing.');
    final Map<String, dynamic> answer;
    try {
      answer = await _request(action, args, limit);
    } on TimeoutException {
      throw const _NoAnswer('The recorder did not answer.');
    } catch (_) {
      throw _NoAnswer(
        _host.supportsAdministration
            ? 'The recorder on this computer does not answer.'
            : 'The recorder computer did not accept that.',
      );
    } finally {
      _shown = ++_asked;
    }
    if (answer['ok'] == true) return;
    final error = answer['error'];
    throw PluginFailure(
      error is String && error.trim().isNotEmpty
          ? error.trim()
          : 'The recorder did not accept that.',
    );
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  static const _meantime = PluginFailure(
    'All live inserts were turned off in the meantime.',
  );

  @override
  Future<void> turnOn(
    InsertInterface device,
    Map<int, int> outputs,
    double level,
  ) async {
    if (outputs.keys.any(_starting.contains)) return;
    final offs = _offs;
    final on = <int>[];
    _starting.addAll(outputs.keys);
    _notify();
    try {
      for (final MapEntry(key: input, value: output) in outputs.entries) {
        try {
          if (on.isNotEmpty) {
            // Somebody else may have turned all off since.
            final sure = await _read() || await _read();
            if (_offs != offs) throw _meantime;
            if (!sure || !on.every(_isOn)) {
              throw const PluginFailure('The first input did not stay on.');
            }
          }
          if (this.device?.id != device.id) {
            throw const PluginFailure(
              'The audio interface has changed. Choose the output again.',
            );
          }
          await _command('arm_insert', {
            'input': input,
            'output': output,
            'level_db': level,
            'confirmed': true,
          }, _startLimit);
          if (_offs != offs) {
            // "All off" was asked for later but arrived first.
            try {
              await _command('inserts_off', const {});
            } on PluginFailure {
              _uncertain = true;
            }
            throw _meantime;
          }
          on.add(input);
        } on PluginFailure catch (failure) {
          throw await _undone(on, input, failure, offs);
        }
      }
    } finally {
      _starting.removeAll(outputs.keys);
      _notify();
      unawaited(_read());
    }
  }

  bool _isOn(int input) => _state?.on(input)?.on == true;

  /// Turns the inputs before a failed one off again, and says what is so now.
  Future<PluginFailure> _undone(
    List<int> on,
    int failed,
    PluginFailure why,
    int offs,
  ) async {
    if (_offs != offs) return _meantime;
    final said = <String>[why.message];
    if (why is _NoAnswer) {
      _uncertain = true;
      said.add(
        'Input ${failed + 1} may still come on. Use All off to be sure.',
      );
    }
    for (final input in on) {
      try {
        await _command('disarm_insert', {'input': input});
        said.add('Input ${input + 1} was turned off again.');
      } on PluginFailure {
        _uncertain = true;
        said.add('Input ${input + 1} may still be on. Use All off.');
      }
    }
    return PluginFailure(said.join(' '));
  }

  @override
  Future<void> turnOff(int input) async {
    _waiting.remove(input);
    _moving.remove(input);
    try {
      await _command('disarm_insert', {'input': input});
    } finally {
      unawaited(_read());
    }
  }

  @override
  Future<void> allOff() async {
    _offs++;
    _waiting.clear();
    _moving.clear();
    try {
      await _command('inserts_off', const {}, _offLimit);
    } on _NoAnswer {
      _uncertain = true;
      _notify();
      throw const PluginFailure(
        'The recorder did not confirm it. Tap All off again, or mute the '
        'outputs on the mixer.',
      );
    } finally {
      unawaited(_read());
    }
  }

  @override
  void setLevel(int input, double level, {required bool done}) {
    if (_disposed || !level.isFinite || !_isOn(input)) return;
    _refused.value = null;
    final next = level.clamp(LiveInserts.lowest, 0.0).toDouble();
    _level(input).value = next;
    _waiting[input] = next;
    done ? _moving.remove(input) : _moving.add(input);
    if (!_sending) unawaited(_sendLevels());
  }

  /// One at a time, with a pause. The newest value always goes out.
  Future<void> _sendLevels() async {
    _sending = true;
    while (_waiting.isNotEmpty && !_disposed) {
      final input = _waiting.keys.first;
      final level = _waiting.remove(input)!;
      final offs = _offs;
      _levelSent = input;
      final pause = Future<void>.delayed(_levelPause);
      try {
        await _command('set_insert_level', {'input': input, 'level_db': level});
      } on PluginFailure catch (failure) {
        // Of no interest for one that has been turned off meanwhile.
        if (!_disposed && _offs == offs && _isOn(input)) {
          _refused.value = failure.message;
        }
      }
      _levelSent = null;
      await pause;
    }
    _sending = false;
  }

  @override
  void dispose() {
    _disposed = true;
    _waiting.clear();
    for (final value in [..._levels.values, ..._peaks.values]) {
      value.dispose();
    }
    _refused.dispose();
    _live.dispose();
    super.dispose();
  }
}
