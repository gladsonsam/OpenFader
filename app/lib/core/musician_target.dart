import 'dart:typed_data';

import 'package:flutter/foundation.dart' show listEquals;

import 'channel_views.dart' show FaderQuantization;
import 'fader_law.dart';
import 'send_receipt.dart';

typedef MusicianDetent = ({double position, double db});

/// Position is the provider's physical travel, including all finite levels
/// below the standard ruler. Pending moves keep the last verified value.
typedef MusicianTargetLevel = ({
  double position,
  double db,
  bool silent,
  bool pending,
  MusicianTargetProfile profile,
  MusicianDetent? higher,
  MusicianDetent? lower,
});

abstract interface class MusicianTargetGesture {
  bool offer(double position);
  Future<String?> release();
  void cancel();
}

/// This profile is deliberately narrower than the monitor group picker.
/// In particular a group member need not support absolute send positions.
final class MusicianTargetProfile {
  final Set<String> destinations, sources;
  final double minDb, maxDb, offDb;
  final bool shared;
  final FaderQuantization? _grid;
  bool get isMain => _grid != null;
  final FaderLaw law;
  final List<MusicianDetent> levels;
  final Map<double, int> _byDb;

  /// Whether the mixer also has levels between [levels]. Those are shown as
  /// they are, and a move ends on one of [levels].
  final bool anyLevel;
  const MusicianTargetProfile._(
    this.destinations,
    this.sources,
    this.minDb,
    this.maxDb,
    this.offDb,
    this.shared,
    this.law,
    this.levels,
    this._byDb, {
    this.anyLevel = false,
    FaderQuantization? grid,
  }) : _grid = grid;

  static Set<String>? _keys(Object? raw) {
    if (raw is! List ||
        raw.isEmpty ||
        raw.length > 256 ||
        raw.any((v) => v is! String || v.isEmpty || v.length > 128)) {
      return null;
    }
    final keys = Set<String>.unmodifiable(raw.cast<String>());
    return keys.length == raw.length ? keys : null;
  }

  /// A channel fader is indexed by its protocol tick. A monitor send has
  /// its own dB grid, including on mixers that use the same transfer law.
  static MusicianTargetProfile? parseMain(
    Map result,
    FaderLaw? law,
    FaderQuantization? grid,
  ) {
    final main = result['main'];
    if (result['status'] != 'available' ||
        main is! Map ||
        grid == null ||
        law == null ||
        !law.floorDb.isFinite ||
        !law.topDb.isFinite ||
        law.toDb(0) != double.negativeInfinity ||
        law.fromDb(law.floorDb) != 0 ||
        main['intervals'] is! int ||
        main['intervals'] != grid.intervals ||
        main['shared_levels'] is! bool) {
      return null;
    }
    final destinations = _keys([main['destination']]);
    final sources = _keys(main['strips']);
    if (destinations == null ||
        sources == null ||
        sources.contains(destinations.single)) {
      return null;
    }
    final levels = <MusicianDetent>[], byDb = <double, int>{};
    for (var tick = 0; tick <= grid.intervals; tick++) {
      final position = SendReceipt.number(tick / grid.intervals);
      if (position == null ||
          grid.readback(position) != tick / grid.intervals) {
        return null;
      }
      final db = tick == 0 ? law.floorDb : law.toDb(position);
      if (!db.isFinite ||
          SendReceipt.number(law.fromDb(db)) != position ||
          levels.isNotEmpty &&
              (db <= levels.last.db || position <= levels.last.position)) {
        return null;
      }
      byDb[db] = tick;
      levels.add((position: position, db: db));
    }
    if (levels.last.db != law.topDb) return null;
    return MusicianTargetProfile._(
      destinations,
      sources,
      levels[1].db,
      law.topDb,
      law.floorDb,
      main['shared_levels'] as bool,
      law,
      List.unmodifiable(levels),
      Map.unmodifiable(byDb),
      grid: grid,
    );
  }

  /// Some mixers report the same physical tick by multiplying by the
  /// reciprocal. Accept at most one float32 step for live observations.
  MusicianDetent? mainReading(Object? raw) {
    final grid = _grid, value = SendReceipt.number(raw);
    if (grid == null || value == null || value < 0 || value > 1) return null;
    final tick = (value * grid.intervals).round(), level = levels[tick];
    if (value == level.position) return level;
    if (tick == 0 || grid.readback(value) != tick / grid.intervals) return null;
    final floats = Float32List(2)
      ..[0] = value
      ..[1] = level.position;
    final bits = Uint32List.view(floats.buffer);
    return (bits[0] - bits[1]).abs() == 1 ? level : null;
  }

  static MusicianTargetProfile? parse(Map result, FaderLaw? law) {
    final caps = result['capabilities'];
    if (result['status'] != 'available' || caps is! Map || law == null) {
      return null;
    }
    final destinations = _keys(caps['destinations']),
        sources = _keys(caps['strips']);
    final min = SendReceipt.number(caps['min_db']),
        max = SendReceipt.number(caps['max_db']);
    final off = SendReceipt.number(result['off_db']);
    final shared = caps['shared_levels'];
    if (destinations == null ||
        sources == null ||
        min == null ||
        max == null ||
        min >= max ||
        off == null ||
        off > min ||
        shared is! bool) {
      return null;
    }
    final raw = result['levels'];
    if (raw is! List || raw.length < 2 || raw.length > 4097) return null;
    final levels = <MusicianDetent>[];
    final byDb = <double, int>{};
    for (final pair in raw) {
      if (pair is! List || pair.length != 2) return null;
      final position = SendReceipt.number(pair.first);
      final db = SendReceipt.number(pair.last);
      if (position == null ||
          db == null ||
          position < 0 ||
          position > 1 ||
          position != SendReceipt.number(law.fromDb(db)) ||
          (levels.isEmpty
              ? position != 0 || db != off
              : db < min ||
                    db > max ||
                    db <= levels.last.db ||
                    position <= levels.last.position)) {
        return null;
      }
      byDb[db] = levels.length;
      levels.add((position: position, db: db));
    }
    if (levels.last.db != max) return null;
    return MusicianTargetProfile._(
      destinations,
      sources,
      min,
      max,
      off,
      shared,
      law,
      List.unmodifiable(levels),
      Map.unmodifiable(byDb),
      anyLevel: result['any_level'] == true,
    );
  }

  /// Nearer levels are the same one. A mixer can tell a step with a tiny error.
  static const _near = .01;

  bool same(double a, double b) => a == b || !isMain && (a - b).abs() < _near;

  /// The level for a value from the mixer. Null where it has no such level.
  double? reading(double db) {
    if (isMain || _byDb.containsKey(db)) {
      return _byDb.containsKey(db) ? db : null;
    }
    if (db < offDb || db > maxDb) return null;
    final step = nearest(law.fromDb(db)).db;
    return same(step, db)
        ? step
        : anyLevel
        ? db
        : null;
  }

  MusicianDetent? at(double db, {int delta = 0}) {
    if (anyLevel && delta == 0 && !_byDb.containsKey(db)) {
      final position = SendReceipt.number(law.fromDb(db));
      return position == null ? null : (position: position, db: db);
    }
    final i = _byDb[db];
    if (i == null || i + delta < 0 || i + delta >= levels.length) return null;
    return levels[i + delta];
  }

  MusicianDetent? adjacent(double db, bool increase, double ceiling) {
    var index = _byDb[db];
    if (index == null) {
      if (!anyLevel) return null;
      // Between two of the offered levels.
      final above = levels.indexWhere((level) => level.db > db);
      if (above < 0) return null;
      if (increase) {
        return levels[above].position <= ceiling ? levels[above] : null;
      }
      index = above;
    }
    if (increase) {
      final next = at(db, delta: 1);
      return next != null && next.position <= ceiling ? next : null;
    }
    for (int i = index - 1; i >= 0; i--) {
      if (levels[i].position <= ceiling) return levels[i];
    }
    return null;
  }

  MusicianDetent nearest(double position) {
    if (position <= 0) return levels.first;
    // Only reaching the end explicitly selects Off.
    var low = 1, high = levels.length - 1;
    while (low < high) {
      final mid = (low + high) ~/ 2;
      if (position > (levels[mid].position + levels[mid + 1].position) / 2) {
        low = mid + 1;
      } else {
        high = mid;
      }
    }
    return levels[low];
  }
}

/// [db] is the offered level, [native] the one that the mixer reports for it.
typedef MusicianTargetPoint = ({
  double position,
  double db,
  double native,
  double offset,
});

/// Keep the driver's exact offsets. A target capture can start at Off, unlike
/// a relative group move, and has a single physical adjustment even on pairs.
final class MusicianTargetCapture {
  final List<MusicianTargetPoint> _points;
  const MusicianTargetCapture._(this._points);

  static MusicianTargetCapture? parse({
    required Map result,
    required MusicianTargetProfile profile,
    required FaderLaw law,
    required String destination,
    required List<String> outputs,
    required List<String> strips,
    required List<String> fields,
    required double db,
    required bool Function(double) allowed,
  }) {
    final capture = result['capture'], target = result['target'];
    if (result['status'] != 'captured' || capture is! Map || target is! Map) {
      return null;
    }
    final bus = capture['destination'], members = capture['members'];
    bool exact(Object? raw, List<String> expected) =>
        raw is List && listEquals<Object?>(raw, expected);
    if (bus is! Map ||
        bus['key'] != destination ||
        !exact(bus['members'], outputs) ||
        bus['stereo'] != (outputs.length > 1) ||
        members is! List ||
        members.length != strips.length ||
        !exact(target['fields'], fields) ||
        SendReceipt.number(target['off_db']) != profile.offDb) {
      return null;
    }
    for (final (index, row) in members.indexed) {
      if (row is! Map ||
          row['key'] != strips[index] ||
          (strips.length > 1
              ? !exact(row['level_members'], strips)
              : row.containsKey('level_members'))) {
        return null;
      }
      final before = row['before'];
      // Group snapshots encode Off as an explicit null. Omission is
      // unknown and never proves silence.
      if (before is! Map ||
          !before.containsKey('level_db') ||
          (before['level_db'] == null
              ? db != profile.offDb
              : !_same(profile, before['level_db'], db))) {
        return null;
      }
    }

    MusicianTargetPoint? point(Object? raw, {required bool start}) {
      if (raw is! Map) return null;
      final position = SendReceipt.number(raw['position']);
      final native = SendReceipt.number(raw['db']);
      final value = native == null ? null : profile.reading(native);
      final level = value == null ? null : profile.at(value);
      final offset = start ? 0.0 : SendReceipt.number(raw['offset_db']);
      if (native == null ||
          value == null ||
          level == null ||
          !start && !profile._byDb.containsKey(value) ||
          position == null ||
          position < 0 ||
          position > 1 ||
          // Between the steps both sides round for themselves.
          (profile.anyLevel
              ? (position - level.position).abs() > 1e-5
              : position != level.position) ||
          level.position != SendReceipt.number(law.fromDb(value)) ||
          raw['silent'] != (value == profile.offDb) ||
          (value == profile.offDb) != (position == 0) ||
          offset == null ||
          !_same(profile, db + offset, value) ||
          !start && (offset == 0 || value == db || !allowed(position))) {
        return null;
      }
      return (
        position: level.position,
        db: value,
        native: native,
        offset: offset,
      );
    }

    final start = point(target['before'], start: true);
    final choices = target['choices'], offsets = result['offsets_db'];
    if (start == null ||
        choices is! List ||
        choices.isEmpty ||
        choices.length > 4096 ||
        offsets is! List ||
        offsets.length != choices.length + 1) {
      return null;
    }
    final points = <MusicianTargetPoint>[];
    for (final row in choices) {
      final next = point(row, start: false);
      if (next == null ||
          next.position == start.position ||
          points.isNotEmpty &&
              (points.last.position >= next.position ||
                  points.last.db >= next.db)) {
        return null;
      }
      points.add(next);
    }
    points.insert(
      points.where((p) => p.position < start.position).length,
      start,
    );
    for (final (i, p) in points.indexed) {
      if (SendReceipt.number(offsets[i]) != p.offset) return null;
    }
    return MusicianTargetCapture._(List.unmodifiable(points));
  }

  static bool _same(MusicianTargetProfile profile, Object? a, double b) {
    final value = SendReceipt.number(a);
    return value != null && profile.same(value, b);
  }

  MusicianTargetPoint? at(double position) =>
      _points.where((p) => p.position == position).singleOrNull;
}

typedef MusicianMainMember = ({
  String key,
  String name,
  String source,
  bool muted,
});

/// One reviewed input or a complete pair. The source and mute are required
/// both before the move and after the independently verified receipt.
final class MusicianMainCapture {
  final MusicianTargetProfile profile;
  final List<MusicianMainMember> members;
  final int maxTick;
  const MusicianMainCapture._(this.profile, this.members, this.maxTick);

  static MusicianMainCapture? read({
    required Map result,
    required MusicianTargetProfile profile,
    required List<String> strips,
    required double db,
    required double ceiling,
  }) {
    final main = result['main'];
    if (!profile.isMain ||
        main is! Map ||
        main['destination'] != profile.destinations.single ||
        main['intervals'] is! int ||
        main['intervals'] != profile.levels.length - 1 ||
        strips.isEmpty ||
        strips.length > (profile.shared ? 2 : 1) ||
        strips.toSet().length != strips.length ||
        !profile.sources.containsAll(strips.toSet())) {
      return null;
    }
    final rows = main['members'], maxTick = main['max_tick'];
    final level = profile.at(db);
    if (level == null ||
        rows is! List ||
        rows.length != strips.length ||
        !ceiling.isFinite ||
        ceiling < 0 ||
        ceiling > 1 ||
        maxTick is! int ||
        maxTick < 0 ||
        maxTick >= profile.levels.length ||
        profile.levels[maxTick].position > ceiling ||
        maxTick + 1 < profile.levels.length &&
            profile.levels[maxTick + 1].position <= ceiling) {
      return null;
    }
    final members = <MusicianMainMember>[];
    for (final (i, row) in rows.indexed) {
      if (row is! Map || row['key'] != strips[i]) return null;
      final name = row['name'], source = row['source'], muted = row['muted'];
      final fader = row['fader'];
      if (name is! String ||
          name.length > 128 ||
          source is! String ||
          source.isEmpty ||
          source.length > 128 ||
          muted is! bool ||
          members.isNotEmpty && members.first.muted != muted ||
          row['silent'] != (level.position == 0) ||
          fader is! Map ||
          fader['label'] is! String ||
          (fader['label'] as String).isEmpty ||
          SendReceipt.number(fader['value']) != level.position) {
        return null;
      }
      members.add((key: strips[i], name: name, source: source, muted: muted));
    }
    return MusicianMainCapture._(profile, List.unmodifiable(members), maxTick);
  }

  int? tick(MusicianDetent choice) {
    final index = profile._byDb[choice.db];
    return index != null && index <= maxTick && profile.levels[index] == choice
        ? index
        : null;
  }

  bool confirmed(Map result, MusicianDetent choice) {
    final after = read(
      result: result,
      profile: profile,
      strips: members.map((m) => m.key).toList(),
      db: choice.db,
      ceiling: profile.levels[maxTick].position,
    );
    return after != null &&
        after.maxTick == maxTick &&
        listEquals(members, after.members);
  }
}
