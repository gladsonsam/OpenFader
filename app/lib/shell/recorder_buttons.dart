import 'package:flutter/foundation.dart';

import '../mixer/custom_buttons.dart';
import '../screens/recorder.dart';
import 'recorder_store.dart';

/// What buttons on the mixer page can do with the recorder, by the rules of its
/// own page. Without a recorder there is none.
class RecorderButtons extends ChangeNotifier {
  final ShellRecorderStore _store;

  /// Whether this device has a recorder that it may use.
  final bool Function() _offered;
  RecorderButtons(this._store, this._offered) {
    _store.addListener(_look);
  }

  static const _noTake = 'Open a take in the recorder first.';
  static const _recording = 'Stop recording first.';

  Map<String, dynamic> get _s => _store.state;
  bool get _records => _s['transport'] == 'recording';
  bool get _loaded => _s['input_mode'] == 'soundcheck';
  Map get _caps => switch (_s['capabilities']) {
    final Map caps => caps,
    _ => const {},
  };

  String? _seen;

  /// The store also speaks when nothing here changed.
  void _look() {
    final now = [
      _store.connected,
      _store.canOperate,
      _store.pending,
      _store.hasMarkers,
      _starting,
      for (final key in const [
        'available',
        'transport',
        'input_mode',
        'selected_take_id',
        'capabilities',
      ])
        _s[key],
      recordUnavailable(_store, interface: false),
    ].join('\n');
    if (now == _seen) return;
    _seen = now;
    notifyListeners();
  }

  @override
  void dispose() {
    _store.removeListener(_look);
    super.dispose();
  }

  List<ButtonTarget> get targets {
    if (!_offered()) return const [];
    final away = !_store.connected || _s['available'] != true
        ? recorderBusy(_store)
        : !_store.canOperate
        ? recorderViewOnly
        : null;
    ButtonTarget target(
      String key,
      String name,
      String? reason,
      Future<String?> Function() act, {
      bool? on,
    }) => ButtonTarget(
      ButtonKind.recorder,
      key,
      name,
      reason: away ?? reason,
      on: on,
      act: act,
    );

    final waits = _store.pending ? recorderWaits : null;
    final take = _records
        ? _recording
        : _loaded
        ? null
        : _noTake;
    final wind = take ??
        (_caps['seek'] == true ? null : 'Not possible with this recorder');
    final plays = _caps['prepare_playback'] != false;
    final marks = !_store.connected || _store.hasMarkers;
    return [
      _record(away, waits),
      if (plays) ...[
        target(
          recorderPlay,
          'Play',
          take ?? waits,
          _play,
          on: _s['transport'] == 'playing',
        ),
        target(recorderStop, 'Stop playback', take ?? waits, _stopPlaying),
      ],
      if (marks) ...[
        target(
          recorderMarker,
          'Add marker',
          _records || _loaded ? null : 'Start recording or open a take first.',
          () => _inTurn(_mark),
        ),
        if (plays) ...[
          target(
            recorderPrevious,
            'Previous marker',
            wind,
            () => _inTurn(() => _toMarker(next: false)),
          ),
          target(
            recorderNext,
            'Next marker',
            wind,
            () => _inTurn(() => _toMarker(next: true)),
          ),
        ],
      ],
    ];
  }

  /// One tap starts it. To stop it is a question, as a slip would end the take.
  ButtonTarget _record(String? away, String? waits) {
    const name = 'Record';
    if (!_records) {
      return ButtonTarget(
        ButtonKind.recorder,
        recorderRecord,
        name,
        on: false,
        // The list of interfaces can be old here, so it is read first.
        reason: _starting
            ? recorderWaits
            : recordUnavailable(_store, interface: false),
        act: _start,
      );
    }
    final id = _s['selected_take_id'];
    Future<String?>? stopped;
    return ButtonTarget(
      ButtonKind.recorder,
      recorderRecord,
      name,
      on: true,
      reason: away ?? waits,
      result: () => stopped ?? Future.value(),
      review: (
        title: 'Stop recording?',
        detail: 'The take ends here.',
        action: 'Stop',
        // The question can stay open while another take begins.
        confirm: () => stopped = _run('stop', {
          if (id is String) 'only_take': id,
        }),
      ),
    );
  }

  Future<String?> _run(
    String action, [
    Map<String, dynamic> args = const {},
  ]) async {
    if (_store.pending) return recorderWaits;
    await _store.command(action, args);
    return _store.error;
  }

  bool _starting = false;

  Future<String?> _start() async {
    if (_starting) return null;
    _starting = true;
    _look();
    try {
      final read = await _store.readAll();
      if (recordUnavailable(_store) case final reason?) return reason;
      if (!read) return _store.error ?? recorderGone(_store);
      final problem = await _run('start_recording', {
        'take_id': newTakeId(),
        'name': nextTakeName(_store.takes),
      });
      // The system can still ask for the microphone.
      return problem ?? (_records ? null : _store.recordingAccessHint);
    } finally {
      _starting = false;
      _look();
    }
  }

  /// Another device can have changed what runs since it was read last.
  Future<String?> _loadedNow() async {
    if (!await _store.refresh() && !_store.connected) {
      return recorderGone(_store);
    }
    return _records
        ? _recording
        : _loaded
        ? null
        : _noTake;
  }

  Future<String?> _play() async {
    final pause = _s['transport'] == 'playing';
    if (await _loadedNow() case final reason?) return reason;
    // It is so already.
    if (pause != (_s['transport'] == 'playing')) return null;
    return _run(pause ? 'pause' : 'play');
  }

  Future<String?> _stopPlaying() async =>
      await _loadedNow() ?? await _run('stop');

  Future<void> _last = Future.value();

  /// The next one begins where the one before ended.
  Future<String?> _inTurn(Future<String?> Function() run) {
    final turn = _last.then((_) => run());
    _last = turn.then((_) {}, onError: (_) {});
    return turn;
  }

  Future<String?> _mark() async {
    // While recording the recorder takes the moment itself.
    if (!_records) {
      if (await _loadedNow() case final reason? when !_records) return reason;
    }
    final id = _s['selected_take_id'];
    if (id is! String) return _noTake;
    if (!_records) await _store.readMarkers(id);
    return addRecorderMarker(_store, id);
  }

  Future<String?> _toMarker({required bool next}) async {
    if (await _loadedNow() case final reason?) return reason;
    final id = _s['selected_take_id'];
    if (id is! String) return _noTake;
    await _store.readMarkers(id);
    final take = _store.takes.where((take) => take['id'] == id).firstOrNull;
    final rate = take?['sample_rate'] ?? _s['sample_rate'];
    final now = _s['position_frames'];
    final marker = markerBeside(
      _store.markersOf(id),
      now is num ? now.toDouble() : 0,
      rate is num ? rate.toDouble() : 0,
      next: next,
    );
    if (marker == null) {
      return next ? 'No marker after this' : 'No marker before this';
    }
    // One beside the part that repeats leaves that part, which stays marked.
    final range = _store.ranges[id];
    if (range != null &&
        !_store.rangesOff.contains(id) &&
        (marker.frame < range.$1 || marker.frame >= range.$2)) {
      _store.rangesOff.add(id);
      final problem = await _run('set_loop', {
        'start_frame': 0,
        'end_frame': range.$2,
        'enabled': false,
      });
      if (problem != null) {
        _store.rangesOff.remove(id);
        return problem;
      }
      _store.undo.add(
        RecorderLoopUndo(
          id,
          'Undo loop change',
          range: range,
          off: false,
          newRange: range,
          newOff: true,
          frames: range.$2,
        ),
      );
    }
    return _run('seek', {'position_frames': marker.frame});
  }
}
