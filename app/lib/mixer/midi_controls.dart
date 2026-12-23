part of 'controller.dart';

class MidiPort {
  final String? id;
  final String name;
  const MidiPort._(this.id, this.name);
  const MidiPort.virtual() : this._(null, 'Virtual port');

  Map<String, Object?> toJson() =>
      id == null ? {'kind': 'virtual'} : {'kind': 'existing', 'id': id, 'name': name};
}

typedef MidiAddress = ({int channel, int cc});
typedef MidiCapture = ({MidiAddress address, MidiPort port, Object revision});
typedef MidiRoute = ({
  MusicianTile tile,
  MidiAddress input,
  MidiAddress? feedback,
  MidiCapture? learned,
});
typedef MidiPickup = ({MidiAddress address, int target, bool captured});
typedef _MidiLearn = ({
  MidiPort input,
  List<MidiAddress> reserved,
  bool Function() current,
  ValueChanged<MidiCapture> receive,
});
typedef _MidiPoint = ({double display, double confirmed});
typedef _MidiFrame = ({Map<String, Object?> json, Map<String, _MidiPoint> positions});

class _MidiError implements Exception {
  final String message;
  const _MidiError(this.message);
}

class _MidiBinding {
  final LocalMidiEngine api;
  final Object owner;
  final _MidiLearn? learn;
  final String layer;
  final List<MusicianHandle> handles;
  final Stopwatch heartbeat = Stopwatch();
  int? token;

  _MidiBinding(this.api, this.owner, this.layer, this.handles, this.learn);
}

/// One explicit, foreground-only lease. No endpoint is discovered, opened,
/// remembered or reconnected on startup. The shell is the only poller.
class MidiControls extends ChangeNotifier {
  MidiControls._(this._mixer);
  final MixerController _mixer;
  LocalMidiEngine? get _api => _mixer.store.localMidi;
  bool get supported => _api != null;
  bool _disposed = false;
  bool _busy = false;
  bool _ticking = false;
  _MidiBinding? _binding;
  bool get busy => _busy;
  bool get learning => _binding?.learn != null;
  bool get armed => !learning && _binding?.token != null;
  String? _error;
  String? get error => _error;
  MidiPickup? _pickup;
  MidiPickup? get pickup => _pickup;
  List<MidiPort> _inputs = const [], _outputs = const [];
  List<MidiPort> get inputs => _inputs;
  List<MidiPort> get outputs => _outputs;
  List<MidiRoute> _routes = const [];
  List<MidiRoute> get routes => _routes;
  MidiPort? _input, _output;
  MidiPort? get input => _input;
  MidiPort? get output => _output;

  static const _changed = 'Mix or access changed. Reopen MIDI.';
  static const _unavailable = 'MIDI unavailable on this device.';

  List<MusicianTile> get faders => [
    for (final tile in _mixer.musicianLayout?.tiles ?? const <MusicianTile>[])
      if (tile.control == MusicianControl.level && tile.mix == _mixer.musicianMix) tile,
  ];

  /// Whether the open page has a fader for a MIDI control.
  bool get offered =>
      supported &&
      _mixer.musicianLayout?.tiles.any(
            (tile) => tile.control == MusicianControl.level,
          ) ==
          true;

  bool available(MusicianTile tile) {
    final handle = _mixer.musicianHandle(tile, midi: true);
    return handle != null &&
        tile.control == MusicianControl.level &&
        _mixer.store.musicianReadback(handle._binding)?.pending == false;
  }

  Future<Map<String, dynamic>> _request(
    Map<String, Object?> request, {
    LocalMidiEngine? original,
  }) async {
    final api = original ?? _api;
    if (api == null) throw const _MidiError(_unavailable);
    final raw = await api.surfaceMidi(jsonEncode(request));
    final reply = jsonDecode(raw);
    if (reply is! Map<String, dynamic>) throw const _MidiError(_unavailable);
    if (reply['error'] case final String error) throw _MidiError(error);
    return reply;
  }

  void _report(Object error) {
    _error = error is _MidiError ? error.message : _unavailable;
  }

  Future<void> refreshPorts() async {
    if (_disposed || _busy || _binding != null) return;
    _busy = true;
    _error = null;
    _inputs = _outputs = const [];
    notifyListeners();
    try {
      final reply = await _request({'op': 'ports'});
      List<MidiPort> ports(String key) => List.unmodifiable([
        for (final row in reply[key] as List)
          if (row case {'kind': 'existing', 'id': String id, 'name': String name})
            MidiPort._(id, name),
        if (reply['virtual_ports'] == true) const MidiPort.virtual(),
      ]);
      _inputs = ports('inputs');
      _outputs = ports('outputs');
      if (_inputs.isEmpty) _error = 'No MIDI input found.';
    } catch (error) {
      _report(error);
    } finally {
      _busy = false;
      if (!_disposed) notifyListeners();
    }
  }

  bool _current(_MidiBinding binding) =>
      !_disposed &&
      identical(_binding, binding) &&
      identical(_api, binding.api) &&
      binding.api.midiOwner == binding.owner &&
      _mixer.activeLayer.id == binding.layer &&
      binding.handles.every((handle) => handle._current) &&
      (binding.learn?.current() ?? true);

  void _checkBinding() {
    final binding = _binding;
    if (binding != null && !_current(binding)) disarm(_changed);
  }

  void _pauseForTarget(MusicianTile tile) {
    if (_binding?.handles.any((h) =>
        _mixer.store.musicianTargetSharesLevel(tile, h.tile)) == true) {
      disarm('MIDI paused. Re-arm to continue.');
    }
  }

  _MidiFrame _snapshot(_MidiBinding binding, {bool opening = false}) {
    final store = _mixer.store;
    if (!_current(binding)) throw const _MidiError(_changed);
    final positions = <String, _MidiPoint>{};
    final levels = <String, Object?>{};
    for (final (index, handle) in binding.handles.indexed) {
      final raw = store.musicianReadback(handle._binding);
      if (raw == null || opening && raw.pending) {
        throw const _MidiError('Waiting for verified faders.');
      }
      final strip = handle.tile.strip!;
      final position = raw.pending ? null : MixerFaderScale.fromEngine(raw.position);
      if (position != null) {
        positions[strip] = (display: position, confirmed: raw.position);
      }
      levels[strip] = position == null ? null : {'revision': index, 'position': position};
    }
    final engine = store.engine;
    return (
      json: {
        'scope': {
          'endpoint': store.musicianEndpoint,
          'writer': engine.clientId,
          'layer': binding.layer,
          'mix': _mixer.musicianMix,
          'session': engine.session,
          'sync_epoch': engine.syncEpoch,
          'access_epoch': store.controlAccessEpoch,
        },
        'levels': levels,
      },
      positions: positions,
    );
  }

  Future<bool> arm({required MidiPort input, MidiPort? output, required List<MidiRoute> routes}) =>
      _open(
        input,
        [for (final route in routes) route.tile],
        output: output,
        routes: List.unmodifiable(routes),
      );

  /// Listen on one selected input. A result only fills the draft address.
  /// The operator must separately arm, then pick up the fader.
  Future<bool> learn({
    required MidiPort input,
    required MusicianTile tile,
    required Iterable<MusicianTile> others,
    required List<MidiAddress> reserved,
    required bool Function() current,
    required ValueChanged<MidiCapture> receive,
  }) => _open(
    input,
    [tile, ...others],
    learn: (
      input: input,
      reserved: List.unmodifiable(reserved),
      current: current,
      receive: receive,
    ),
  );

  Future<bool> _open(
    MidiPort input,
    Iterable<MusicianTile> tiles, {
    MidiPort? output,
    List<MidiRoute> routes = const [],
    _MidiLearn? learn,
  }) async {
    if (_disposed || _busy || _binding != null) return false;
    _busy = true;
    _error = null;
    notifyListeners();
    try {
      final api = _api;
      final owner = api?.midiOwner;
      if (api == null ||
          owner == null ||
          !_inputs.contains(input) ||
          output != null && !_outputs.contains(output)) {
        throw const _MidiError('Select the current MIDI ports.');
      }
      final handles = <MusicianHandle>[];
      final seen = <int>{};
      for (final tile in tiles) {
        final handle = _mixer.musicianHandle(tile, midi: true);
        final source = handle?._binding.channel;
        if (handle == null ||
            source == null ||
            tile.control != MusicianControl.level ||
            !seen.add(_mixer._linkedPair(source)?.first ?? source)) {
          throw const _MidiError('Select distinct, available faders.');
        }
        // Check all selected targets for duplicate linked members, but
        // only the first fader belongs to a Learn lease.
        if (learn == null || handles.isEmpty) handles.add(handle);
      }
      if (handles.isEmpty) throw const _MidiError('Choose a fader.');
      for (final (index, route) in routes.indexed) {
        final learned = route.learned;
        if (learned != null &&
            (learned.port != input ||
                learned.address != route.input ||
                learned.revision != handles[index].revision)) {
          throw const _MidiError('Binding changed. Learn again.');
        }
      }
      final binding = _MidiBinding(api, owner, _mixer.activeLayer.id, handles, learn);
      _binding = binding;
      _mixer.addListener(_checkBinding);
      if (learn != null) notifyListeners();
      Map<String, int> address(MidiAddress a) => {'channel': a.channel, 'cc': a.cc};
      final reply = await _request({
        'input': input,
        'snapshot': _snapshot(binding, opening: true).json,
        if (learn != null) ...{
          'op': 'learn',
          'reserved': learn.reserved.map(address).toList(),
        } else ...{
          'op': 'arm',
          'output': output,
          'mappings': [
            for (final route in routes)
              {
                'strip': route.tile.strip,
                'input': address(route.input),
                if (route.feedback != null) 'feedback': address(route.feedback!),
              },
          ],
        },
      });
      final token = reply['token'] as int;
      if (!_current(binding)) {
        await _close(binding.api, token);
        if (identical(_binding, binding)) disarm(_changed);
        return false;
      }
      binding.token = token;
      binding.heartbeat.start();
      if (learn == null) {
        _input = input;
        _output = output;
        _routes = routes;
      }
      return true;
    } catch (error) {
      _report(error);
      disarm(_error);
      return false;
    } finally {
      _busy = false;
      if (!_disposed) notifyListeners();
    }
  }

  bool _dispatch(
    _MidiBinding binding,
    _MidiFrame frame,
    Map proposal,
    int remainingMs,
    Stopwatch elapsed,
  ) {
    final index = proposal['expected']['revision'] as int;
    final handle = binding.handles[index];
    final expected = frame.positions[handle.tile.strip];
    final position = (proposal['position'] as num).toDouble();
    if (expected == null ||
        proposal['strip'] != handle.tile.strip ||
        !position.isFinite ||
        position < 0 ||
        position > 1 ||
        ((proposal['expected']['position'] as num) - expected.display).abs() > 0.000001) {
      return false;
    }
    bool guard() {
      if (!_current(binding) || elapsed.elapsedMilliseconds >= remainingMs) return false;
      final raw = _mixer.store.musicianReadback(handle._binding, dispatch: true);
      return raw != null && raw.position == expected.confirmed;
    }

    return _mixer.store.musicianReadback(handle._binding)?.pending == false &&
        handle.move(position, guard: guard);
  }

  Future<void> _listen(_MidiBinding binding, _MidiLearn learn) async {
    final elapsed = Stopwatch()..start();
    final reply = await _request({
      'op': 'listen',
      'token': binding.token,
      'input': learn.input,
      'snapshot': _snapshot(binding, opening: true).json,
    });
    if (!identical(_binding, binding)) return;
    if (!_current(binding) ||
        elapsed.elapsedMilliseconds >= 250 ||
        !available(binding.handles.single.tile)) {
      throw const _MidiError('MIDI Learn stopped.');
    }
    if (reply.length != 1 || !reply.containsKey('learned')) {
      throw const _MidiError(_unavailable);
    }
    final learned = reply['learned'];
    if (learned == null) return;
    if (learned case {'channel': int channel, 'cc': int cc}
        when channel >= 1 && channel <= 16 && cc >= 0 && cc < 120) {
      final address = (channel: channel, cc: cc);
      if (learn.reserved.contains(address)) throw const _MidiError('CC already in use.');
      // Native Learn has already dropped the input and consumed this token.
      binding.token = null;
      learn.receive((
        address: address,
        port: learn.input,
        revision: binding.handles.single.revision,
      ));
      disarm();
      return;
    }
    throw const _MidiError(_unavailable);
  }

  /// Called only after the shell has drained mixer control frames.
  Future<void> tick() async {
    final binding = _binding;
    if (_disposed || binding == null || binding.token == null || _busy || _ticking) return;
    if (!_mixer.store.musicianDrainComplete) return;
    _ticking = true;
    final elapsed = Stopwatch()..start();
    try {
      if (binding.heartbeat.elapsedMilliseconds > 550) {
        throw _MidiError(learning ? 'MIDI Learn stopped.' : 'MIDI paused. Re-arm to continue.');
      }
      binding.heartbeat.reset();
      if (binding.learn case final learn?) {
        await _listen(binding, learn);
        return;
      }
      final frame = _snapshot(binding);
      final reply = await _request({'op': 'tick', 'token': binding.token, 'snapshot': frame.json});
      if (!identical(_binding, binding)) return;
      if (!_current(binding)) throw const _MidiError(_changed);
      MidiPickup? next = _pickup;
      if (reply['pickup'] case final Map pickup) {
        next = (
          address: (
            channel: pickup['control']['channel'] as int,
            cc: pickup['control']['cc'] as int,
          ),
          target: pickup['target'] as int,
          captured: pickup['captured'] as bool,
        );
      }
      if (reply['proposal'] case final Map proposal) {
        if (!_dispatch(binding, frame, proposal, reply['remaining_ms'] as int, elapsed)) {
          throw const _MidiError(_changed);
        }
      }
      if (next != _pickup && _current(binding)) {
        _pickup = next;
        notifyListeners();
      }
    } catch (error) {
      if (identical(_binding, binding)) {
        _report(error);
        disarm(_error);
      }
    } finally {
      _ticking = false;
    }
  }

  Future<void> _close(LocalMidiEngine api, int token) async {
    try {
      await _request({'op': 'close', 'token': token}, original: api);
    } catch (error) {
      _report(error);
    }
  }

  void disarm([String? reason]) {
    final binding = _binding;
    if (binding == null) return;
    _binding = null;
    _mixer.removeListener(_checkBinding);
    _pickup = null;
    _error = reason;
    final token = binding.token;
    if (token != null) {
      _busy = true;
      unawaited(
        _close(binding.api, token).whenComplete(() {
          _busy = false;
          if (!_disposed) notifyListeners();
        }),
      );
    }
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    disarm();
    super.dispose();
  }
}
