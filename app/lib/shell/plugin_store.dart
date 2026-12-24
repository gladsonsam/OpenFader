import 'dart:async';

import 'package:flutter/foundation.dart';

import '../boot/host_transport.dart';
import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../core/recorder_error.dart';
import '../screens/recorder.dart' show RecorderStore;
import 'live_insert_store.dart';

/// Reads and changes the plugins on the audio host, over the connection of
/// the recorder. It owns no timer: the loop of the shell calls [tick].
class ShellPluginStore extends PluginStore {
  ShellPluginStore(this._host, this._recorder)
    : inserts = ShellLiveInserts(_host, _recorder);
  final HostTransport _host;
  final RecorderStore _recorder;
  @override
  final ShellLiveInserts inserts;

  /// While a plugin screen is open, and otherwise.
  static const _often = Duration(milliseconds: 400);
  static const _seldom = Duration(seconds: 5);

  /// The host itself gives up a little earlier.
  static const _answerLimit = Duration(seconds: 30);

  PluginRack _rack = const PluginRack();
  String? _problem;
  final _watching = Map<Object, PluginScope?>.identity();
  final _open = <_ShellPluginParams>{};

  /// Changes on their way. A second tap on the same thing joins the first.
  final _sent = <String, Future<Map<String, dynamic>>>{};
  final _sinceRead = Stopwatch();
  bool _reading = false, _disposed = false;

  /// Counts the states taken in, to tell late answers from a new host.
  int _taken = 0;

  /// The plugins of a take were loaded, by this app or for playback, and make
  /// room for those of the inputs when nothing needs them any more.
  bool _giveBack = false;
  final _sinceGiven = Stopwatch();

  /// Nothing looks for plugins by itself, so the first screen does it once.
  bool _looked = false;
  String? _notFound;

  @override
  bool get local => _host.supportsAdministration;
  @override
  bool get mayChange => _recorder.canOperate;

  @override
  PluginRack get rack => _rack;
  @override
  String? get problem => _problem ?? _notFound;
  @override
  bool get busy => _sent.isNotEmpty;

  @override
  void watch(Object owner, {PluginScope? scope}) => _watching[owner] = scope;
  @override
  void unwatch(Object owner) => _watching.remove(owner);

  void tick() {
    if (_disposed) return;
    inserts.tick(watched: _watching.isNotEmpty);
    _settle();
    if (_reading) return;
    final wait = _watching.isEmpty ? _seldom : _often;
    if (_sinceRead.isRunning && _sinceRead.elapsed < wait) return;
    unawaited(_read());
  }

  /// A take is on its way to the outputs, or its routing is not undone yet.
  bool get _playing {
    final mode = _recorder.state['input_mode'];
    return mode is String && mode != 'live' ||
        _recorder.state['soundcheck_pending'] == true;
  }

  void _settle() {
    if (!_rack.available || _problem != null) return;
    if (_playing) {
      // Playback loads the plugins of its take by itself.
      if (local) _giveBack = true;
      return;
    }
    if (busy || _recorder.pending) return;
    final scan = _rack.scan;
    if (local &&
        !_looked &&
        _watching.isNotEmpty &&
        !scan.running &&
        scan.total == 0 &&
        scan.found == 0 &&
        scan.failed.isEmpty) {
      _looked = true;
      unawaited(_look());
    }
    if (!_giveBack ||
        _watching.values.any((scope) => scope?.take != null) ||
        _sinceGiven.isRunning && _sinceGiven.elapsed < _seldom) {
      return;
    }
    _sinceGiven
      ..reset()
      ..start();
    unawaited(_backToInputs());
  }

  Future<void> _look() async {
    try {
      await scan();
    } on PluginFailure catch (failure) {
      _notFound = failure.message;
      if (!_disposed) notifyListeners();
    }
  }

  Future<void> _backToInputs() async {
    try {
      await _load(const PluginScope.inputs());
    } on PluginFailure {
      // Tried again later. A screen for the inputs says what is loaded.
    }
  }

  Future<void> _load(PluginScope scope) async {
    await _change('scope', {'scope': scope.json});
    _giveBack = scope.take != null;
  }

  Future<void> _read() async {
    _reading = true;
    final asked = _taken;
    try {
      final state = await _host.recorderRequest('plugins');
      if (!_take(state, asked)) {
        _fail('The plugins gave an answer that OpenFader does not know.');
      }
    } catch (_) {
      _fail(
        local
            ? 'The plugins on this computer do not answer.'
            : 'The recorder computer does not answer.',
      );
    } finally {
      _reading = false;
      _sinceRead
        ..reset()
        ..start();
    }
  }

  void _fail(String problem) {
    if (_disposed || _problem == problem) return;
    _problem = problem;
    notifyListeners();
  }

  /// [asked] is what [_taken] was when the request went out.
  bool _take(Object? state, int asked) {
    final next = PluginRack.read(state);
    if (next == null) return false;
    if (_disposed) return true;
    // An older state that arrives late. After a restart of the host the
    // numbers are lower too, but then nothing newer came in between.
    if (next.revision < _rack.revision && asked != _taken) return true;
    final changed =
        _problem != null || _taken == 0 || next.revision != _rack.revision;
    _taken++;
    _problem = null;
    _rack = next;
    if (changed) notifyListeners();
    for (final params in _open.toList()) {
      params._follow();
    }
    return true;
  }

  Future<Map<String, dynamic>> _post(
    String action,
    Map<String, Object?> args,
  ) async {
    if (_disposed) throw const PluginFailure('OpenFader is closing.');
    final asked = _taken;
    final Map<String, dynamic> answer;
    try {
      answer = await _host.recorderRequest(
        'plugins/command',
        body: {'action': action, ...args},
        timeout: _answerLimit,
      );
    } on TimeoutException {
      throw const PluginFailure(
        'The plugins did not answer. Check them before you try again.',
      );
    } catch (_) {
      throw PluginFailure(
        local
            ? 'The plugins on this computer do not answer.'
            : 'The recorder computer did not accept that.',
      );
    }
    _take(answer['state'], asked);
    if (answer['ok'] == true) return answer;
    throw PluginFailure(pluginError(answer['error']));
  }

  Future<Map<String, dynamic>> _change(
    String action, [
    Map<String, Object?> args = const {},
  ]) {
    final key = '$action $args';
    final there = _sent[key];
    if (there != null) return there;
    final answer = _post(action, args).whenComplete(() {
      _sent.remove(key);
      if (!_disposed) notifyListeners();
    });
    _sent[key] = answer;
    notifyListeners();
    return answer;
  }

  @override
  Future<void> open(PluginScope scope) async {
    // Playback may have loaded others since the last look.
    if (!_reading) await _read();
    if (_problem == null && _rack.scope == scope) return;
    if (_playing) {
      throw const PluginFailure('Return to live inputs first.');
    }
    if (_recorder.pending) {
      throw const PluginFailure('The recorder is busy. Try again in a moment.');
    }
    // The host would end them without asking.
    if (scope.take != null && await inserts.check()) {
      throw const PluginFailure(
        'Live inserts are on. Turn them off before you open these plugins.',
      );
    }
    await _load(scope);
  }

  @override
  Future<void> scan({bool again = false}) async {
    _looked = true;
    await _change('scan', {'again': again});
    _notFound = null;
  }

  @override
  Future<List<PluginRef>> catalog() async =>
      readAll((await _post('catalog', const {}))['plugins'], (entry) {
        // Instruments make sound of their own; a channel has no use for them.
        return entry['effect'] == false ? null : PluginRef.read(entry);
      });

  @override
  Future<void> add(int channel, PluginRef plugin) => _change('add', {
    'channel': channel,
    'format': plugin.format,
    'id': plugin.id,
  });
  @override
  Future<void> move(String slot, int index) =>
      _change('move', {'slot': slot, 'index': index});
  @override
  Future<void> remove(String slot) => _change('remove', {'slot': slot});
  @override
  Future<void> restart(String slot) => _change('restart', {'slot': slot});
  @override
  Future<void> setBypass(String slot, bool bypass) =>
      _change('bypass', {'slot': slot, 'on': bypass});
  @override
  Future<void> setChainOn(String chain, bool on) =>
      _change('chain', {'chain': chain, 'on': on});
  @override
  Future<void> pair(int channel, bool on) =>
      _change('pair', {'channel': channel, 'on': on});
  @override
  Future<void> setWindow(String slot, bool open) =>
      _change(open ? 'open_window' : 'close_window', {'slot': slot});

  /// Also those that were opened since the last look.
  Future<void> closeWindows() async {
    if (!local || !_rack.available) return;
    try {
      await _change('close_windows');
    } on PluginFailure {
      // They stay open; the plugins do not answer.
    }
  }

  @override
  Future<List<PluginPreset>> presets({String? slot}) async => readAll(
    (await _post('presets', {'slot': ?slot}))['presets'],
    PluginPreset.read,
  );
  @override
  Future<void> savePlugin(String name, String slot, {bool replace = false}) =>
      _change('save_preset', {'name': name, 'slot': slot, 'replace': replace});
  @override
  Future<void> saveChain(String name, String chain, {bool replace = false}) =>
      _change('save_preset', {
        'name': name,
        'chain': chain,
        'replace': replace,
      });
  @override
  Future<void> loadPlugin(String preset, String slot) =>
      _change('load_preset', {'id': preset, 'slot': slot});
  @override
  Future<void> loadChain(String preset, int channel) =>
      _change('load_preset', {'id': preset, 'channel': channel});
  @override
  Future<void> deletePreset(String preset) =>
      _change('delete_preset', {'id': preset});
  @override
  Future<int> copyFrom(PluginScope scope) async {
    final answer = await _change('copy_from', {'take': scope.take ?? 'live'});
    final left = answer['left_out'];
    return left is int && left > 0 ? left : 0;
  }

  @override
  Future<void> undo() => _change('undo');
  @override
  Future<void> redo() => _change('redo');

  @override
  PluginParams params(String slot) {
    final params = _ShellPluginParams(this, slot);
    _open.add(params);
    params._follow();
    return params;
  }

  @override
  void dispose() {
    _disposed = true;
    inserts.dispose();
    _open.clear();
    _watching.clear();
    super.dispose();
  }
}

class _ShellPluginParams extends PluginParams {
  _ShellPluginParams(this._store, this.slot);
  final ShellPluginStore _store;
  @override
  final String slot;

  List<PluginParam>? _list;
  String? _error;
  bool _reading = false, _sending = false, _disposed = false;

  final _refused = ValueNotifier<String?>(null);
  @override
  ValueListenable<String?> get refused => _refused;

  /// What the slot said when the list was last asked for.
  (int, bool)? _seen;

  /// The newest value of each parameter that still has to be sent.
  final _waiting = <PluginParam, (double, bool)>{};

  /// Under the finger, or not confirmed yet. The host does not change these.
  final _held = <int>{};

  @override
  List<PluginParam>? get list => _list;
  @override
  String? get error => _error;

  @override
  void retry() {
    _seen = null;
    _error = null;
    if (!_disposed) notifyListeners();
    _follow();
  }

  /// Asks for the list when the plugin has changed by itself.
  void _follow() {
    if (_disposed || _reading) return;
    final now = _store._rack.slot(slot);
    if (now == null || !now.loaded) {
      _seen = null;
      return;
    }
    if (_seen != (now.edited, now.loaded)) unawaited(_read(now));
  }

  Future<void> _read(PluginSlot now) async {
    _reading = true;
    _seen = (now.edited, now.loaded);
    try {
      final answer = await _store._post('params', {'slot': slot});
      if (_disposed) return;
      if (answer['params'] is! List) {
        throw const PluginFailure('This plugin gave no list of parameters.');
      }
      _update(readAll(answer['params'], PluginParam.read));
    } on PluginFailure catch (failure) {
      if (_disposed) return;
      _error = failure.message;
      notifyListeners();
    } finally {
      _reading = false;
    }
    // It may have changed again in the meantime.
    _follow();
  }

  void _update(List<PluginParam> next) {
    final old = {
      for (final param in _list ?? const <PluginParam>[]) param.id: param,
    };
    var same = _list != null && _list!.length == next.length && _error == null;
    final list = <PluginParam>[];
    for (final (index, param) in next.indexed) {
      final there = old[param.id];
      if (there == null || !there.sameControl(param)) {
        same = false;
        list.add(param);
        continue;
      }
      same = same && identical(_list![index], there);
      if (!_held.contains(param.id)) {
        there.value.value = param.value.value;
        there.text.value = param.text.value;
      }
      list.add(there);
    }
    _error = null;
    if (same) return;
    _list = list;
    notifyListeners();
  }

  @override
  void move(PluginParam param, double value, {required bool done}) {
    if (_disposed || param.readOnly) return;
    _refused.value = null;
    final next = param.snap(value);
    // A switch shows the new side when the plugin has taken it.
    if (!param.isSwitch) param.value.value = next;
    _held.add(param.id);
    _waiting[param] = (next, done);
    if (!_sending) unawaited(_send());
  }

  /// One at a time. What moved meanwhile goes out with its newest value.
  Future<void> _send() async {
    _sending = true;
    var failed = false;
    while (_waiting.isNotEmpty) {
      final param = _waiting.keys.first;
      final (value, done) = _waiting.remove(param)!;
      try {
        final answer = await _store._post('set_param', {
          'slot': slot,
          'param': param.id,
          'value': value,
          'done': done,
        });
        if (!_waiting.containsKey(param)) {
          final text = answer['text'];
          if (text is String && text.trim().isNotEmpty) {
            param.text.value = text.trim();
          }
          param.value.value = value;
          if (done) _held.remove(param.id);
        }
      } on PluginFailure catch (failure) {
        failed = true;
        _held.remove(param.id);
        if (!_disposed) _refused.value = failure.message;
      }
    }
    _sending = false;
    if (failed && !_disposed) {
      // Shows what the plugin really has.
      _seen = null;
      _follow();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    // The last value of a movement still goes out.
    _store._open.remove(this);
    _refused.dispose();
    super.dispose();
  }
}
