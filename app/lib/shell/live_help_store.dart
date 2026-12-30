// Shell adapter: live help. The shell owns polling.
import 'dart:async';
import 'dart:math' as math;

import '../core/left_alone.dart';
import '../core/live_help.dart';
import '../core/plain_error.dart';
import '../core/steady_clock.dart';
import '../core/take_check.dart';
import '../engine.dart';
import '../settings/prefs.dart';
import '../widgets/live_help.dart';
import 'store_adapter.dart';

class ShellLiveHelpStore extends ShellStoreAdapter implements LiveHelpStore {
  ShellLiveHelpStore(
    super.app, {
    required this.recorder,
    required this.onOpen,
  }) {
    LeftAlone.instance
      ..addListener(_leftChanged)
      ..load();
  }

  /// Knows which input of the mixer a channel gets.
  final Map<String, dynamic> Function() recorder;
  final void Function(LiveHint hint) onOpen;

  /// Names, mutes and faders are looked at this often, and levels each time.
  static const _every = .25;

  final _watch = LiveWatch();
  final _done = <LiveHint, FixReceipt>{};
  String? _scope;
  double _lookedAt = double.negativeInfinity, _toldAt = 0;
  List<({int place, Strip strip, LiveInput input})> _inputs = const [];
  AudioSpectrumFrame? _heard;
  bool _open = false;

  static double get _now => steadyNow().microsecondsSinceEpoch / 1e6;

  @override
  void dispose() {
    LeftAlone.instance.removeListener(_leftChanged);
    app.listenLive(false);
    super.dispose();
  }

  /// One turn of the shell loop. Without [inUse] nobody is at the mixer.
  void tick({required bool inUse}) {
    final wanted = PrefsService.instance.liveHelp;
    if (!wanted && _scope != null) _forget(null);
    // Of a take that plays, it is known how it sounds.
    final on =
        wanted &&
        inUse &&
        recorder()['listening'] != true &&
        app.liveHelpOffered;
    app.listenLive(on);
    if (!on) return;
    app.readMeters();
    final now = _now;
    if (now - _lookedAt >= _every) {
      _lookedAt = now;
      _look();
    }
    if (_open && now - _toldAt >= .5) {
      // What a fix is for is read meanwhile.
      _toldAt = now;
      notifyListeners();
    }
    if (app.liveMainMuted) {
      // Before and after a service, and nothing is urgent then.
      if (_watch.hint != null) {
        _watch.done();
        notifyListeners();
      }
      return;
    }
    if (app.liveSpectrum case (:final ch, :final frame)?
        when !identical(frame, _heard)) {
      _heard = frame;
      _watch.hear(now, ch, frame.binsDb, frame.bandEdgesHz);
    }
    final peaks = engine.stripMeterPeaks();
    final changed = _watch.add(now, [
      for (final (:place, :strip, :input) in _inputs)
        if (place < peaks.length && engine.strips[place].ch == strip.ch)
          LiveInput(
            input.ch,
            _db(peaks[place]),
            role: input.role,
            muted: input.muted,
            faderDb: input.faderDb,
          ),
    ], mainDb: app.liveMainDb);
    if (changed) {
      _done.removeWhere((hint, _) => !_watch.last.contains(hint));
      _read();
      notifyListeners();
    }
  }

  static double _db(double level) => level.isNaN
      ? level
      : level <= 0
      ? double.negativeInfinity
      : 20 * math.log(level) / math.ln10;

  void _look() {
    if (app.mixerIdentified && app.mixerScope != _scope) {
      _forget(app.mixerScope);
    }
    final places = {
      for (final (place, strip) in engine.strips.indexed) strip.ch: place,
    };
    _inputs = [
      for (final strip in app.liveStrips)
        if (app.liveMuteOf(strip) case final muted?)
          (
            place: places[strip.ch]!,
            strip: strip,
            input: LiveInput(
              strip.ch,
              double.nan,
              role: app.liveRoleOf(strip),
              muted: muted,
              faderDb: app.liveFaderOf(strip),
            ),
          ),
    ];
    _watch.leftAlone = _left();
  }

  /// Another mixer has other channels.
  void _forget(String? scope) {
    _scope = scope;
    _watch.reset();
    _done.clear();
    _heard = null;
    notifyListeners();
  }

  // --- channels nobody wants to hear about -----------------------------------

  String? _sourceOf(int ch) {
    final sources = recorder()['capture_sources'];
    final strips = recorder()['capture_strip_ids'];
    if (sources is! List || strips is! List) return null;
    for (final (lane, ids) in strips.indexed) {
      if (ids is List && ids.length == 1 && ids.single == ch) {
        final source = lane < sources.length ? sources[lane] : null;
        return source is String && source.isNotEmpty ? source : null;
      }
    }
    return null;
  }

  String _stripKey(Strip strip) => 'strip:$_scope/${strip.key}';

  Set<int> _left() {
    final keys = LeftAlone.instance.keys;
    if (keys.isEmpty) return const {};
    return {
      for (final strip in app.liveStrips)
        if (keys.contains(_stripKey(strip)) ||
            keys.contains(_sourceOf(strip.ch)))
          strip.ch,
    };
  }

  void _leftChanged() {
    if (isDisposed) return;
    _watch.leftAlone = _left();
    notifyListeners();
  }

  @override
  Set<int> get leftAlone => _watch.leftAlone;

  @override
  Future<String?> leave(int ch, bool leave) async {
    final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
    if (strip == null) return 'The mixer changed';
    final source = _sourceOf(ch);
    if (leave && _watch.hint?.ch == ch) _watch.done();
    final saved = await LeftAlone.instance.set(
      leave ? [source ?? _stripKey(strip)] : [?source, _stripKey(strip)],
      leave,
    );
    return saved ? null : 'Not saved on this device';
  }

  // --- hints -----------------------------------------------------------------

  @override
  LiveHint? get hint => _watch.hint;
  @override
  List<LiveHint> get last => _watch.last;

  @override
  double ageOf(LiveHint hint) => _now - hint.at;

  @override
  String nameOf(int? ch) => switch (engine.strips
      .where((strip) => strip.ch == ch)
      .firstOrNull) {
    final strip? => engine.stripName(strip),
    null => ch == null ? 'Main mix' : 'Channel',
  };

  @override
  FixView? fixOf(LiveHint hint) {
    final ch = hint.ch;
    if (ch == null) return null;
    switch (hint.problem) {
      case LiveProblem.feedback:
        return app.fixView(ch, [
          CheckFilter(hint.hz!, (db: -hint.db, q: hint.q)),
        ]);
      case LiveProblem.clipping || LiveProblem.hot:
        bool loud(LiveHint other) =>
            other.ch == ch &&
            (other.problem == LiveProblem.clipping ||
                other.problem == LiveProblem.hot);
        // An older one is about a gain that may be lower already.
        return identical(last.where(loud).firstOrNull, hint)
            ? app.gainFix(ch, hint.db)
            : null;
      case LiveProblem.mutedVoice:
        final view = app.unmuteFix(ch);
        return view is FixIsSet ? null : view;
      case LiveProblem.mainHot || LiveProblem.lost || LiveProblem.quietVoice:
        return null;
    }
  }

  @override
  FixReceipt? doneOf(LiveHint hint) => switch (_done[hint]) {
    final receipt? when receipt.session == engine.session => receipt,
    _ => null,
  };

  @override
  Future<String?> apply(LiveHint hint, List<FixValue> values) async {
    try {
      final (:receipt, :error) = await app.applyFix(hint.ch!, values);
      if (receipt != null) {
        _done[hint] = receipt;
        if (identical(_watch.hint, hint)) _watch.done();
      }
      return error;
    } catch (error) {
      return plainError(error);
    } finally {
      if (!isDisposed) notifyListeners();
    }
  }

  @override
  Future<String?> undo(LiveHint hint) async {
    final receipt = doneOf(hint);
    if (receipt == null) return null;
    try {
      final (:error, :left) = await app.undoFix(receipt);
      // What was not put back can be tried again.
      left == null ? _done.remove(hint) : _done[hint] = left;
      return error;
    } catch (error) {
      return plainError(error);
    } finally {
      if (!isDisposed) notifyListeners();
    }
  }

  @override
  void open(LiveHint hint) => onOpen(hint);

  /// The channels that a fix is for are read before the others.
  void _read() => app.readForFixes(
    _open ? {for (final hint in last) ?hint.ch}.toList() : const [],
  );

  @override
  void showList(bool open) {
    _open = open;
    if (!isDisposed) _read();
  }
}
