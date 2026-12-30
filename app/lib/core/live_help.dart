import 'dart:math' as math;

/// What a channel carries, as far as its icon or its name tells.
enum LiveRole {
  voice,
  instrument,

  /// Such as a microphone that has the name of a person.
  unknown;

  static const _voice = {
    'voc', 'vocal', 'vocals', 'vox', 'voice', 'voices', 'bv', 'bvs', 'bgv', //
    'bgvs', 'singer', 'choir', 'lead', 'speech', 'speaker', 'pulpit', 'lectern',
    'pastor', 'preacher', 'host', 'mc', 'lav', 'lapel', 'headset', 'handheld',
  };
  static const _instrument = {
    'kick', 'kik', 'bd', 'snare', 'snr', 'sd', 'hat', 'hats', 'hh', 'tom', //
    'toms', 'floor', 'oh', 'overhead', 'overheads', 'cymbal', 'cymbals', 'ride',
    'crash', 'drum', 'drums', 'kit', 'perc', 'percussion', 'cajon', 'conga',
    'congas', 'djembe', 'shaker', 'bass', 'gtr', 'gtrs', 'guitar', 'guitars',
    'acoustic', 'electric', 'ac', 'ag', 'eg', 'elec', 'amp', 'key', 'keys',
    'keyboard', 'keyboards', 'piano', 'pno', 'organ', 'synth', 'pad', 'pads',
    'violin', 'viola', 'cello', 'strings', 'fiddle', 'ukulele', 'uke', 'mandolin',
    'banjo', 'harp', 'flute', 'sax', 'trumpet', 'trombone', 'horn', 'horns',
    'brass', 'clarinet', 'harmonica', 'track', 'tracks', 'click', 'cue',
    'playback', 'loop', 'loops', 'mp3', 'laptop', 'pc', 'mac', 'ipad', 'phone',
    'usb', 'bluetooth', 'bt', 'video', 'media', 'aux', 'fx', 'reverb', 'delay',
    'room', 'ambient', 'ambience', 'audience', 'crowd', 'talkback', 'tb',
    'main', 'mix', 'sub', 'monitor', 'record', 'recording', 'stream',
  };

  static LiveRole of({String name = '', String? iconCategory, String? icon}) {
    if (icon == 'talkback') return instrument;
    if (iconCategory != null && iconCategory != 'Other') {
      return iconCategory == 'Vocals' ? voice : instrument;
    }
    final words = name
        .toLowerCase()
        .split(RegExp('[^a-z]+'))
        .where((word) => word.isNotEmpty);
    // "Keys vox" is a singer at the keys.
    if (words.any(_voice.contains)) return voice;
    return words.any(_instrument.contains) ? instrument : unknown;
  }
}

/// The most urgent one first.
enum LiveProblem {
  feedback(quiet: 60),
  mainHot(quiet: 300),
  clipping(quiet: 300),
  mutedVoice(quiet: 600),
  lost(quiet: 900),
  hot(quiet: 900),
  quietVoice(quiet: 1800);

  /// Seconds until the same thing may be told again.
  final double quiet;
  const LiveProblem({required this.quiet});

  /// It harms the sound now, so it does not wait behind another hint.
  bool get urgent => index <= clipping.index;
}

/// One input, with its level before the mute and the fader.
class LiveInput {
  final int ch;
  final LiveRole role;

  /// In dBFS. Not finite without sound, NaN without a measurement.
  final double db;

  /// By its own key or by a group.
  final bool muted;

  /// In dB. Null while it is not known.
  final double? faderDb;
  const LiveInput(
    this.ch,
    this.db, {
    this.role = LiveRole.unknown,
    this.muted = false,
    this.faderDb = 0,
  });
}

class LiveHint {
  final LiveProblem problem;

  /// Null for the main mix.
  final int? ch;

  /// When it was told, on the clock of the levels.
  final double at;

  /// How much lower the gain has to be, or how far a voice is behind.
  final double db;

  /// The band in which a tone grows.
  final ({double low, double high})? band;
  const LiveHint(this.problem, this.ch, this.at, {this.db = 0, this.band});

  double? get hz => switch (band) {
    null => null,
    (:final low, :final high) => math.sqrt(low * high),
  };

  /// Narrow, and still as wide as the band in which the tone can be.
  double get q => switch (band) {
    null => 0,
    (:final low, :final high) => math.min(8, hz! / (high - low)),
  };
}

/// Listens to the levels of a service and tells what matters, one thing at a
/// time. It has no timer: the caller says what time it is, in seconds.
class LiveWatch {
  /// Levels are judged by their peaks of half a second, however often they
  /// come.
  static const _step = .5;

  /// The time between two hints that can wait.
  static const _pause = 60.0;

  /// A hint nobody follows goes to the list by itself. An operator who left it
  /// for so long has seen it.
  static const _shown = 60.0;

  /// Long enough to be read when the reason for it is gone at once.
  static const _least = 8.0;
  static const _kept = 8;

  final _tracks = <int, _Track>{};
  final _tone = _Tone();
  final _told = <(LiveProblem, int?), double>{};
  final _mainHot = <int>[];
  int _steps = 0;
  double _stepAt = double.nan, _at = double.nan, _lastTold = -1e9;
  double _mainPeak = double.negativeInfinity;

  /// Channels nobody wants to hear about.
  Set<int> leftAlone = const {};

  /// What to show now.
  LiveHint? hint;

  /// What was told before, the latest first. The one that shows is the first.
  final List<LiveHint> last = [];

  /// Another mixer, or the same one after some time away.
  void reset() {
    _tracks.clear();
    _tone.clear();
    _told.clear();
    _mainHot.clear();
    last.clear();
    hint = null;
    _stepAt = _at = double.nan;
    _lastTold = -1e9;
    _mainPeak = double.negativeInfinity;
  }

  /// The hint was followed or put away.
  void done() => hint = null;

  /// One look at the levels. [mainDb] is null where nobody measures the main
  /// mix. True when [hint] or [last] has changed.
  bool add(double at, List<LiveInput> inputs, {double? mainDb}) {
    if (!(at - _at < 1.5 && at >= _at)) {
      // Nothing that lasts can be judged over a gap.
      _stepAt = at;
      _tone.clear();
      _mainHot.clear();
      for (final track in _tracks.values) {
        track.interrupt();
      }
    }
    _at = at;
    if (mainDb != null && mainDb > _mainPeak) _mainPeak = mainDb;
    for (final input in inputs) {
      if (input.db.isNaN) continue;
      _tracks.putIfAbsent(input.ch, _Track.new).look(input);
    }
    if (at - _stepAt < _step) return false;
    _stepAt = at;
    _steps++;
    _advance();
    return _choose();
  }

  /// One picture of an analyzer, of one channel or, without [ch], of the main
  /// mix.
  void hear(double at, int? ch, List<double> db, List<double> edges) =>
      _tone.hear(at, ch, db, edges);

  void _advance() {
    final tracks = [
      for (final track in _tracks.values)
        if (track.seen) track,
    ];
    for (final track in tracks) {
      track.level(_steps);
    }
    for (final track in tracks) {
      track.judge(_steps, [
        for (final other in tracks)
          if (other != track) other,
      ]);
    }
    if (_mainPeak >= -1) _mainHot.add(_steps);
    _mainHot.removeWhere((step) => _steps - step >= 20);
    _mainPeak = double.negativeInfinity;
  }

  Iterable<LiveHint> _found() sync* {
    if (_tone.growing(_at)) {
      yield LiveHint(
        LiveProblem.feedback,
        _tone.ch,
        _at,
        db: 6,
        band: _tone.band,
      );
    }
    if (_mainHot.length >= 4) {
      yield LiveHint(LiveProblem.mainHot, null, _at);
    }
    for (final MapEntry(key: ch, value: track) in _tracks.entries) {
      if (leftAlone.contains(ch) || !track.seen) continue;
      for (final (problem, db) in track.found) {
        yield LiveHint(problem, ch, _at, db: db);
      }
    }
  }

  bool _choose() {
    final found = _found()
        .where((hint) => hint.ch == null || !leftAlone.contains(hint.ch))
        .toList()
      ..sort((a, b) => a.problem.index.compareTo(b.problem.index));
    var changed = false;
    if (hint case final shown?) {
      final age = _at - shown.at;
      final holds = found.any(
        (hint) => hint.problem == shown.problem && hint.ch == shown.ch,
      );
      if (age >= _shown || !holds && age >= _least) {
        hint = null;
        changed = true;
      }
    }
    for (final next in found) {
      final key = (next.problem, next.ch);
      final shown = hint;
      if (shown != null &&
          (!next.problem.urgent ||
              next.problem.index >= shown.problem.index)) {
        continue;
      }
      if (!next.problem.urgent && _at - _lastTold < _pause) continue;
      final told = _told[key];
      if (told != null && _at - told < next.problem.quiet) continue;
      // Both ask for less gain, so one of them is enough.
      final same = switch (next.problem) {
        LiveProblem.clipping => _told[(LiveProblem.hot, next.ch)],
        LiveProblem.hot => _told[(LiveProblem.clipping, next.ch)],
        _ => null,
      };
      if (same != null && _at - same < _pause) continue;
      hint = next;
      _told[key] = _lastTold = _at;
      _tracks[next.ch]?.told(next.problem);
      last.insert(0, next);
      if (last.length > _kept) last.removeLast();
      return true;
    }
    return changed;
  }
}

/// What is known of one input.
class _Track {
  static const _silence = -100.0;

  LiveRole _role = LiveRole.unknown;
  bool _muted = false, _wasMuted = false;
  double? _fader;
  double _peak = double.nan;
  bool seen = false;

  /// The peak of this half second, and those before it, the latest first.
  double now = _silence;
  final _before = <double>[];

  /// What is there while nobody uses the microphone: the band, the room.
  double _floor = double.nan;

  /// How loud it is in use.
  double usual = double.nan;

  /// The least sound that came from a channel in order.
  double _low = 0;
  int _heard = 0, _openHeard = 0;

  /// The last half second in use.
  int _activeAt = -1000;
  bool active = false;

  final _clips = <int>[], _hots = <int>[];
  double _hottest = _silence;

  /// Seconds of use while muted, in all and while nobody else was heard.
  double _talk = 0, _alone = 0;
  bool _mutedTold = false;

  /// Since when it is dead, and whether that broke off something.
  int? _deadAt;
  bool _brokeOff = false, _rests = false;

  double _behind = 0;
  int _together = 0;
  bool _far = false;

  List<(LiveProblem, double)> found = const [];

  bool get mayTalk => _role != LiveRole.instrument;

  /// Whether the audience is to hear it.
  bool get open => !_muted && (_fader ?? 0) > -30;

  void interrupt() {
    _before.clear();
    _clips.clear();
    _hots.clear();
    _talk = _alone = 0;
    _deadAt = null;
    _together = 0;
    _far = false;
    found = const [];
  }

  void look(LiveInput input) {
    _role = input.role;
    _muted = input.muted;
    _fader = input.faderDb;
    final db = input.db.isFinite ? math.max(_silence, input.db) : _silence;
    if (!(_peak >= db)) _peak = db;
    seen = true;
  }

  /// Takes the half second in.
  void level(int step) {
    if (_peak.isNaN) {
      // Not measured any more.
      seen = false;
      interrupt();
      return;
    }
    _before.insert(0, now);
    if (_before.length > 6) _before.removeLast();
    now = _peak;
    _peak = double.nan;

    if (_floor.isNaN) _floor = now;
    _floor += now < _floor ? (now - _floor) * .5 : math.min(.15, now - _floor);
    active = now > -50 && now >= _floor + 9;
    if (active) {
      _activeAt = step;
      usual = usual.isNaN ? now : usual + (now - usual) * .05;
      if (open) _openHeard++;
    }
    if (now > -55) _heard++;
  }

  void judge(int step, List<_Track> others) {
    found = [
      ..._loud(step),
      if (_mutedVoice(step, others)) (LiveProblem.mutedVoice, 0),
      if (_lost(step, others)) (LiveProblem.lost, 0),
      if (_quietVoice(others)) (LiveProblem.quietVoice, _behind),
    ];
    _wasMuted = _muted;
  }

  void told(LiveProblem problem) {
    if (problem == LiveProblem.mutedVoice) _mutedTold = true;
  }

  Iterable<(LiveProblem, double)> _loud(int step) sync* {
    if (now >= -3) _hots.add(step);
    if (now >= -.3) _clips.add(step);
    _hots.removeWhere((at) => step - at >= 40);
    _clips.removeWhere((at) => step - at >= 20);
    if (_hots.isEmpty) _hottest = _silence;
    _hottest = math.max(_hottest, now);
    if (!open) return;
    // One alone is a cable that was plugged in, or a dropped microphone.
    if (_clips.length >= 2) {
      yield (LiveProblem.clipping, 6);
    } else if (_hots.length >= 6) {
      yield (LiveProblem.hot, (_hottest + 6).ceilToDouble());
    }
  }

  /// Somebody uses a microphone that is muted. A band that is only heard
  /// through it does not count, nor does somebody who talks beside it.
  bool _mutedVoice(int step, List<_Track> others) {
    if (!_muted) {
      _mutedTold = false;
      _talk = _alone = 0;
      return false;
    }
    if (!_wasMuted) _talk = _alone = 0;
    if (!mayTalk || _mutedTold && _talk == 0) return false;
    final voices = others.where((other) => other.mayTalk);
    final sung = voices.any(
      (other) => other.open && step - other._activeAt <= 4,
    );
    final loudest = voices
        .where((other) => other.active)
        .fold(_silence, (db, other) => math.max(db, other.now));
    final near = usual.isNaN || _openHeard < 40
        ? now >= -36 && now >= loudest - 6
        : now >= usual - 8 && now >= loudest - 12;
    if (active && near) {
      _talk = math.min(_talk + _step, 24);
      if (!sung) _alone = math.min(_alone + _step, 8);
    } else {
      _talk = math.max(0, _talk - _step / 2);
      _alone = math.max(0, _alone - _step / 2);
    }
    if (sung) _alone = 0;
    if (_mutedTold) return _talk > 0;
    // While others sing, only somebody who was part of it is missed.
    return _alone >= 5 || _openHeard >= 120 && _talk >= 15;
  }

  static const _step = LiveWatch._step;

  /// The sound stops at once and below all that a working channel lets
  /// through, while it is in use. Somebody who only rests is still heard to
  /// be there, and a note takes time to end.
  bool _lost(int step, List<_Track> others) {
    if (_deadAt == null) {
      final dead = now < -60 && now < _low - 12;
      if (dead && _heard >= 40 && !_rests && _before.length > 3) {
        _deadAt = step;
        final fell = _before[2] - now >= 25;
        final used = mayTalk
            ? step - _activeAt <= 3
            : now < usual - 25 && _before.skip(1).any((db) => db > usual - 15);
        _brokeOff = fell && used && open;
        return false;
      }
      if (_heard >= 40 && now > -90) _low = math.min(_low, now);
      return false;
    }
    if (now >= _low - 6) {
      // It came back by itself, so this is how it is used.
      if (step - _deadAt! >= 4) _rests = true;
      _deadAt = null;
      return false;
    }
    if (!_brokeOff || !open || _rests) return false;
    if (mayTalk) return step - _deadAt! >= 12;
    return step - _deadAt! >= 40 &&
        others.any((other) => !other.mayTalk && other.open && other.now > -45);
  }

  /// One voice cannot be heard beside the others that sing with it.
  bool _quietVoice(List<_Track> others) {
    double? mix(_Track track) =>
        track._fader == null ? null : track.usual + track._fader!;
    final own = mix(this);
    if (!open || !mayTalk || own == null || _openHeard < 40) {
      _together = 0;
      return _far = false;
    }
    if (active) {
      final levels = [
        for (final other in others)
          if (other.mayTalk && other.open && other.active)
            if (mix(other) case final db? when db.isFinite) db,
      ]..sort();
      if (levels.length >= 2) {
        _behind = levels[levels.length ~/ 2] - own;
        _together = _behind >= (_far ? 11 : 15)
            ? math.min(_together + 1, 80)
            : math.max(0, _together - 2);
      }
    }
    return _far = _together >= (_far ? 1 : 60);
  }
}

/// A single tone that stands far over everything else and grows. A note begins
/// at once, holds and fades; a loop through a speaker climbs.
class _Tone {
  int? ch;
  int _bin = -1;
  List<double> _edges = const [];
  double _from = 0, _last = double.nan, _start = 0, _high = 0;
  double _grewAt = double.nan;
  int _climbs = 0;

  ({double low, double high}) get band =>
      (low: _edges[_bin], high: _edges[_bin + 1]);

  void clear() {
    _bin = -1;
    _last = _grewAt = double.nan;
  }

  /// For a moment after it, so that the slower look at the levels sees it.
  bool growing(double at) => _bin >= 0 && at - _grewAt < 3;

  void hear(double at, int? channel, List<double> db, List<double> edges) {
    final bin = _alone(db, edges);
    if (bin == null) {
      // It stays known for the hint that comes from it.
      if (!growing(at)) clear();
      _last = double.nan;
      return;
    }
    final level = db[bin];
    final goes =
        channel == ch &&
        bin == _bin &&
        at - _last <= .4 &&
        level >= _high - 1.5;
    if (!goes) {
      ch = channel;
      _bin = bin;
      _edges = edges;
      _from = _last = at;
      _start = _high = level;
      _climbs = 0;
      _grewAt = double.nan;
      return;
    }
    _last = at;
    if (level >= _high + .3) _climbs++;
    _high = math.max(_high, level);
    final lasts = at - _from;
    if (lasts >= 1.4 && _high - _start >= 4 && _climbs >= 4 ||
        // A fast one is at its limit at once. No voice or string holds a level
        // for so long.
        lasts >= 4 && edges[bin] >= 250 && level >= _high - 1) {
      _grewAt = at;
    }
  }

  static int? _alone(List<double> db, List<double> edges) {
    if (db.length < 5 || edges.length != db.length + 1) return null;
    var top = 0;
    for (var i = 1; i < db.length; i++) {
      if (db[i] > db[top]) top = i;
    }
    if (top < 2 || top + 2 >= db.length || edges[top] < 120) return null;
    // Too wide a band does not tell one tone from many.
    if (edges[top + 1] / edges[top] >= math.sqrt2) return null;
    final peak = db[top];
    for (var i = 0; i < db.length; i++) {
      final away = (i - top).abs();
      if (peak - db[i] < (away == 0 ? 0 : away == 1 ? 4 : away == 2 ? 12 : 9)) {
        return null;
      }
    }
    return top;
  }
}
