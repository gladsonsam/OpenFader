import 'package:flutter/foundation.dart';

import 'channel_views.dart' show EqFilterShape;
import 'take_check.dart';

/// What a track is taken for.
enum MixRole {
  leadVocal('lead_vocal', 'Lead vocal'),
  backingVocal('backing_vocal', 'Backing vocal'),
  speech('speech', 'Speech'),
  drums('drums', 'Drums'),
  kick('kick', 'Kick'),
  snare('snare', 'Snare'),
  cymbals('cymbals', 'Cymbals'),
  bass('bass', 'Bass'),
  acousticGuitar('acoustic_guitar', 'Acoustic guitar'),
  electricGuitar('electric_guitar', 'Electric guitar'),
  keys('keys', 'Keys'),
  other('other', 'Other'),
  mainMix('main_mix', 'Main mix');

  const MixRole(this.id, this.label);
  final String id, label;

  static MixRole read(Object? id) =>
      values.where((role) => role.id == id).firstOrNull ?? other;
}

@immutable
class MixFilter {
  /// A low cut, a bell or a shelf. The low cut has neither gain nor width.
  final EqFilterShape shape;
  final double hz, db;
  final double? q;
  const MixFilter(this.shape, this.hz, {this.db = 0, this.q});

  static MixFilter? _read(Object? value) {
    if (value is! Map) return null;
    final hz = _number(value['hz']);
    final shape = switch (value['type']) {
      'low_cut' => EqFilterShape.lowCut,
      'bell' => EqFilterShape.bell,
      'low_shelf' => EqFilterShape.lowShelf,
      'high_shelf' => EqFilterShape.highShelf,
      _ => null,
    };
    final db = _number(value['db']);
    if (hz == null || shape == null || shape != EqFilterShape.lowCut && db == null) {
      return null;
    }
    return MixFilter(shape, hz, db: db ?? 0, q: _number(value['q']));
  }

  String get words => switch (shape) {
    EqFilterShape.lowCut => 'Low cut ${checkHz(hz)}',
    EqFilterShape.lowShelf => 'Low shelf ${mixDb(db)} at ${checkHz(hz)}',
    EqFilterShape.highShelf => 'High shelf ${mixDb(db)} at ${checkHz(hz)}',
    _ =>
      '${mixDb(db)} at ${checkHz(hz)}'
          '${q == null ? '' : ', Q ${checkNumber(q!)}'}',
  };
}

typedef MixGate = ({
  double threshold,
  double range,
  double attack,
  double hold,
  double release,
});
typedef MixComp = ({
  double threshold,
  double ratio,
  double attack,
  double release,
  double makeup,
});

/// What is set on one track. Thresholds are for the signal as it was recorded,
/// and levels are relative to it.
@immutable
class TrackMix {
  final int track;
  final MixRole role;

  /// Whether the role was heard clearly or chosen by a person.
  final bool sure;

  /// Why the track is not in the mix: `silent`, `left` or `main_mix`.
  final String? skipped;
  final List<MixFilter> filters;
  final MixGate? gate;
  final MixComp? comp;
  final double level, pan;

  /// Send levels behind the fader, or null for none.
  final double? reverb, delay;
  const TrackMix({
    required this.track,
    required this.role,
    required this.sure,
    this.skipped,
    this.filters = const [],
    this.gate,
    this.comp,
    this.level = 0,
    this.pan = 0,
    this.reverb,
    this.delay,
  });

  static TrackMix _read(Object? value) {
    if (value is! Map || value['track'] is! num) throw _invalid;
    final filters = value['filters'];
    return TrackMix(
      track: (value['track'] as num).toInt(),
      role: MixRole.read(value['role']),
      sure: value['sure'] == true,
      skipped: value['skipped'] as String?,
      filters: [
        if (filters is List)
          for (final filter in filters) MixFilter._read(filter) ?? (throw _invalid),
      ],
      gate: switch (value['gate']) {
        null => null,
        final Map gate => (
          threshold: _needed(gate, 'threshold_db'),
          range: _needed(gate, 'range_db').abs(),
          attack: _needed(gate, 'attack_ms'),
          hold: _needed(gate, 'hold_ms'),
          release: _needed(gate, 'release_ms'),
        ),
        _ => throw _invalid,
      },
      comp: switch (value['comp']) {
        null => null,
        final Map comp => (
          threshold: _needed(comp, 'threshold_db'),
          ratio: _needed(comp, 'ratio'),
          attack: _needed(comp, 'attack_ms'),
          release: _needed(comp, 'release_ms'),
          makeup: _needed(comp, 'makeup_db'),
        ),
        _ => throw _invalid,
      },
      level: _number(value['level_db']) ?? 0,
      pan: (_number(value['pan']) ?? 0).clamp(-1, 1).toDouble(),
      reverb: _number(value['reverb_db']),
      delay: _number(value['delay_db']),
    );
  }

  /// In one line.
  String get summary {
    final cut = filters.where((f) => f.shape == EqFilterShape.lowCut);
    final bands = filters.length - cut.length;
    return [
      for (final filter in cut) filter.words,
      if (bands > 0) bands == 1 ? '1 EQ band' : '$bands EQ bands',
      if (gate != null) 'Gate',
      if (comp case final comp?) 'Compressor ${checkNumber(comp.ratio)}:1',
      mixDb(level),
      if (mixPan(pan) case final place when pan.abs() >= .01) place,
      if (reverb != null) 'Reverb',
      if (delay != null) 'Delay',
    ].join(', ');
  }

  /// Everything, a line for each kind.
  List<String> get lines => [
    if (filters.isNotEmpty) filters.map((f) => f.words).join('; '),
    if (gate case final gate?)
      'Gate at ${checkDb(gate.threshold)}, closes by ${checkDb(gate.range)}, '
          '${checkNumber(gate.attack)} / ${checkNumber(gate.hold)} / '
          '${checkNumber(gate.release)} ms',
    if (comp case final comp?)
      'Compressor at ${checkDb(comp.threshold)}, '
          '${checkNumber(comp.ratio)}:1, ${checkNumber(comp.attack)} / '
          '${checkNumber(comp.release)} ms, makeup ${mixDb(comp.makeup)}',
    [
      'Level ${mixDb(level)}',
      'pan ${mixPan(pan)}',
      if (reverb case final db?) 'reverb ${mixDb(db)}',
      if (delay case final db?) 'delay ${mixDb(db)}',
    ].join(', '),
  ];
}

@immutable
class TakeMix {
  /// As the recorder computer sent it. It is given back to play the mix.
  final Map<String, dynamic> plan;
  final List<TrackMix> tracks;

  /// A good place in the take to hear it.
  final int frame;
  const TakeMix._(this.plan, this.tracks, this.frame);

  factory TakeMix.read(Map<String, dynamic> value) {
    final tracks = value['tracks'];
    if (value['version'] != 1 || tracks is! List) throw _invalid;
    return TakeMix._(
      Map.unmodifiable(value),
      List.unmodifiable(tracks.map(TrackMix._read)),
      (value['place_frame'] as num? ?? 0).toInt(),
    );
  }

  /// What the plan has for the mix as a whole. A person sets it on the mixer.
  List<String> get whole {
    final reverb = plan['reverb'], delay = plan['delay'];
    final seconds = reverb is Map ? _number(reverb['seconds']) : null;
    final ms = delay is Map ? _number(delay['ms']) : null;
    return [
      if (seconds != null && tracks.any((t) => t.reverb != null))
        'Reverb of ${checkNumber(seconds)} s',
      if (ms != null && tracks.any((t) => t.delay != null))
        'Delay of ${checkNumber(ms)} ms',
    ];
  }
}

const _invalid = FormatException('This mix cannot be read. Update OpenFader.');
double? _number(Object? value) =>
    value is num && value.isFinite ? value.toDouble() : null;
double _needed(Map values, String key) =>
    _number(values[key]) ?? (throw _invalid);

/// A gain, with its sign.
String mixDb(double value) => value == double.negativeInfinity
    ? '−∞ dB'
    : '${value > .05 ? '+' : ''}${checkDb(value.abs() < .05 ? 0 : value)}';

/// A place between left and right, -1 to 1.
String mixPan(double value) => value.abs() < .01
    ? 'centre'
    : '${value < 0 ? 'left' : 'right'} ${(value.abs() * 100).round()}%';

/// What can be put on a mixer or left out, in the order it is set. A fader that
/// goes up comes last, and one that goes down comes first.
enum MixPart {
  eq('EQ'),
  gate('Gate'),
  comp('Comp'),
  effects('Effects'),
  pan('Pan'),
  level('Level');

  const MixPart(this.label);
  final String label;
}

/// One track of a mix and the mixer channel it is for.
@immutable
class MixTarget {
  final int track, channel;
  final TrackMix mix;

  /// The channel gains between the recorded signal and the dynamics of the
  /// channel. Null where the mixer does not tell what it records.
  final List<String>? gains;
  const MixTarget(this.track, this.channel, this.mix, this.gains);
}

/// What one part of a mix does to a channel now.
@immutable
class MixPartView {
  /// Only what differs from the mixer.
  final List<FixValue> values;

  /// What the channel gets.
  final List<String> words;

  /// What it does not get or gets differently, and why.
  final List<String> notes;

  /// Something of the channel is still to be read.
  final bool waits;

  /// A fader goes down.
  final bool lowers;
  const MixPartView({
    this.values = const [],
    this.words = const [],
    this.notes = const [],
    this.waits = false,
    this.lowers = false,
  });
}

/// The fader of a channel, in dB. [planned] is its place in the mix as it was
/// made, and [comp] is how much louder the compressor of the mix makes the
/// channel on average. It may not go higher than [most] in one go. It is [open]
/// where the channel is heard now.
typedef MixFader = ({
  double now,
  double planned,
  double comp,
  double most,
  bool open,
});

/// How far all faders of a mix move together, so that it is about as loud as
/// what is on the mixer now. Null where no channel is open to compare with.
double? mixShift(Iterable<(MixRole, MixFader)> faders) {
  bool leads(MixRole role) => role == MixRole.leadVocal || role == MixRole.speech;
  final open = [
    for (final (role, fader) in faders)
      if (fader.open)
        (lead: leads(role), change: fader.planned + fader.comp - fader.now),
  ]..sort((a, b) => a.change.compareTo(b.change));
  if (open.isEmpty) return null;
  // The lead voices count as much as all the others together.
  final voices = open.where((c) => c.lead).length;
  final lead = voices == 0
      ? 1.0
      : ((open.length - voices) / voices).clamp(2.0, double.infinity);
  double weight(({bool lead, double change}) c) => c.lead ? lead : 1;
  final all = open.fold(0.0, (sum, c) => sum + weight(c));
  var below = 0.0;
  final middle = open.firstWhere((c) => (below += weight(c)) >= all / 2).change;
  // One channel that was nearly closed or far too loud does not move the rest.
  final mean =
      open.fold(
        0.0,
        (sum, c) => sum + weight(c) * c.change.clamp(middle - 12, middle + 12),
      ) /
      all;
  return -mean;
}

/// Puts a mix on the connected mixer, one confirmed value after the other.
abstract interface class ChannelMixStore implements ChannelFixStore {
  /// The [fader] is where the level goes, in dB. Without it that is the place in
  /// the mix as it was made.
  MixPartView mixPart(MixTarget target, MixPart part, {double? fader});

  /// Null while it is read and where the level stays. [comp] tells whether the
  /// compressor is set too.
  MixFader? mixFader(MixTarget target, {required bool comp});

  /// The channels that are changed together with this one.
  List<int> linkedChannels(int channel);

  /// What a person calls a channel.
  String channelName(int channel);

  /// A connection of the mixer, or null while there is none.
  int? get fixSession;
}

/// One channel of a [MixJob].
typedef MixStep = ({
  MixTarget target,
  String name,
  Set<MixPart> parts,
  double? fader,
});

/// Puts channels of a mix on the mixer and takes all of it back.
class MixJob extends ChangeNotifier {
  MixJob(this._store);
  final ChannelMixStore _store;

  final _receipts = <({String name, FixReceipt receipt})>[];
  bool _running = false, _undoing = false, _cancelled = false;
  int _done = 0, _total = 0;
  String? _now;
  List<String> _problems = const [];

  bool get running => _running;
  bool get undoing => _undoing;
  bool get cancelled => _cancelled;
  bool get undoable => _receipts.any((set) => set.receipt.values.isNotEmpty);
  int get done => _done;
  int get total => _total;

  /// The channel that is set now.
  String? get now => _now;

  /// What went wrong the last time.
  List<String> get problems => _problems;

  /// Stops after what is being set now. What was set stays.
  void cancel() {
    if (!_running || _undoing || _cancelled) return;
    _cancelled = true;
    notifyListeners();
  }

  void _begin(int total, {required bool undoing}) {
    _running = true;
    _undoing = undoing;
    _cancelled = false;
    _done = 0;
    _total = total;
    _problems = const [];
    notifyListeners();
  }

  void _end(List<String> problems) {
    _running = false;
    _now = null;
    _problems = List.unmodifiable(problems);
    notifyListeners();
  }

  /// Sets the [steps] on the mixer of this [session] only. [held] tells why
  /// a step may not be set any more, or null.
  Future<void> put(
    List<MixStep> steps,
    int session,
    String? Function(MixStep step) held,
  ) async {
    if (_running) return;
    final problems = <String>[];
    _begin(steps.length, undoing: false);
    try {
      _store.readForFixes([for (final step in steps) step.target.channel]);
      channels:
      for (final step in steps) {
        _now = step.name;
        notifyListeners();
        // Never louder on the way than before or after.
        var lowers = false, unset = false;
        if (step.parts.contains(MixPart.level)) {
          final level = await _read(step, MixPart.level);
          if (_cancelled) break channels;
          if (level == null) {
            problems.add('${step.name}: the mixer did not tell its fader.');
            _done++;
            notifyListeners();
            continue;
          }
          lowers = level.lowers;
        }
        for (final part in [
          if (lowers) MixPart.level,
          for (final part in MixPart.values)
            if (step.parts.contains(part) && !(lowers && part == MixPart.level))
              part,
        ]) {
          if (_cancelled) break channels;
          final name = '${step.name}, ${part.label}';
          final view = await _read(step, part);
          if (_cancelled) break channels;
          // From here to the first write nothing else can come between.
          final reason = _store.fixSession != session
              ? 'The mixer changed, so this stopped.'
              : held(step);
          if (reason != null) {
            problems.add(reason);
            break channels;
          }
          if (view == null) {
            problems.add('$name: the mixer did not tell its values.');
            unset |= part == MixPart.eq || part == MixPart.comp;
            continue;
          }
          if (view.values.isEmpty) continue;
          if (unset && part == MixPart.level && !view.lowers) {
            problems.add('$name: not raised, as the sound is not all set.');
            continue;
          }
          final result = await _store.applyFix(step.target.channel, view.values);
          if (result.receipt case final receipt?) {
            _receipts.add((name: name, receipt: receipt));
          }
          if (result.error case final error?) {
            problems.add('$name: $error');
            // The rest would be louder than it is meant to be.
            if (lowers && part == MixPart.level) break;
            unset |= part == MixPart.eq || part == MixPart.comp;
          }
        }
        _done++;
        notifyListeners();
      }
    } catch (error) {
      problems.add('$error');
    } finally {
      _store.readForFixes(const []);
      _end(problems);
    }
  }

  /// What is to be set, as soon as the channel is read. The values set before
  /// can change what is asked for.
  Future<MixPartView?> _read(MixStep step, MixPart part) async {
    for (var tries = 0; tries < _readTries; tries++) {
      final view = _store.mixPart(step.target, part, fader: step.fader);
      if (!view.waits) return view;
      if (_cancelled) return null;
      await Future<void>.delayed(_readPause);
    }
    return null;
  }

  static const _readPause = Duration(milliseconds: 100), _readTries = 60;

  /// Puts back what was there before. What somebody changed since stays.
  Future<void> undo() async {
    if (_running || _receipts.isEmpty) return;
    _begin(_receipts.length, undoing: true);
    final problems = <String>[];
    try {
      _store.readForFixes(
        {for (final set in _receipts) set.receipt.channel}.toList(),
      );
      for (final set in _receipts.reversed.toList()) {
        _now = set.name;
        notifyListeners();
        final result = await _store.undoFix(set.receipt);
        if (result.error case final error?) {
          problems.add('${set.name}: $error');
        }
        final at = _receipts.indexOf(set);
        if (result.left case final left?) {
          _receipts[at] = (name: set.name, receipt: left);
        } else {
          _receipts.removeAt(at);
        }
        _done++;
      }
    } catch (error) {
      problems.add('$error');
    } finally {
      _store.readForFixes(const []);
      _end(problems);
    }
  }
}
