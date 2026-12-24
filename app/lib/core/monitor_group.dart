import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'plain_error.dart';
import 'plain_key.dart';
import 'send_receipt.dart';

/// Local groups save ordered identities only. Main groups can also pin
/// explicitly selected pairs. No control value or permit is persisted.
class MonitorGroup {
  final String id, name;
  final List<String> strips;
  final List<(String, String)> pairs;

  MonitorGroup({
    required this.id,
    required this.name,
    required List<String> strips,
    List<(String, String)> pairs = const [],
  }) : strips = List.unmodifiable(strips),
       pairs = List.unmodifiable(pairs);

  /// No field is the original, independent format. Malformed declarations
  /// must never become independent strips by dropping a pair.
  static List<(String, String)>? readPairs(Map row) {
    if (!row.containsKey('pairs')) return const [];
    final raw = row['pairs'];
    if (raw is! List) return null;
    final seen = <String>{}, result = <(String, String)>[];
    for (final pair in raw) {
      if (pair case [String a, String b]
          when a.isNotEmpty &&
              b.isNotEmpty &&
              a.length <= 128 &&
              b.length <= 128 &&
              seen.add(a) &&
              seen.add(b)) {
        result.add((a, b));
      } else {
        return null;
      }
    }
    return List.unmodifiable(result);
  }

  /// Null when one of them is damaged. None is ever left out silently.
  static List<MonitorGroup>? readList(Object? data) {
    if (data is! List) return null;
    final groups = <MonitorGroup>[];
    final ids = <String>{};
    for (final Object? row in data) {
      if (row is! Map) return null;
      if (row
          case {
            'id': final String id,
            'name': final String name,
            'strips': final List strips,
          }
          when strips.every((key) => key is String)) {
        final pairs = readPairs(row);
        if (pairs == null) return null;
        final group = MonitorGroup(
          id: id,
          name: name,
          strips: List<String>.from(strips),
          pairs: pairs,
        );
        if (!group.valid || !ids.add(id)) return null;
        groups.add(group);
      } else {
        return null;
      }
    }
    return List.unmodifiable(groups);
  }

  bool get _orderedPairs {
    var start = 0;
    for (final (first, second) in pairs) {
      final i = strips.indexOf(first, start);
      if (i < 0 || i + 1 >= strips.length || strips[i + 1] != second) {
        return false;
      }
      start = i + 2;
    }
    return true;
  }

  bool get valid =>
      id.isNotEmpty &&
      id.length <= 128 &&
      name.trim().isNotEmpty &&
      name.length <= 48 &&
      strips.isNotEmpty &&
      strips.length <= 256 &&
      strips.every((key) => key.isNotEmpty && key.length <= 128) &&
      strips.toSet().length == strips.length &&
      _orderedPairs;

  bool matches(MonitorGroup other) => id == other.id && sameContent(other);

  bool sameContent(MonitorGroup other) =>
      name == other.name &&
      listEquals(strips, other.strips) &&
      listEquals(pairs, other.pairs);

  Map<String, Object> toJson() => {
    'id': id,
    'name': name,
    'strips': strips,
    if (pairs.isNotEmpty)
      'pairs': [
        for (final (a, b) in pairs) [a, b],
      ],
  };
}

class MonitorGroupException implements Exception {
  final String message;
  const MonitorGroupException(this.message);
}

class MonitorGroupMenu {
  final Object owner;
  final String destination, title;
  final List<String> outputs;
  final Map<String, String> fields, identities, names;
  final Map<String, List<String>> levelGroups;
  final bool sharedLevels;
  final double minDb, maxDb;
  const MonitorGroupMenu({
    required this.owner,
    required this.destination,
    required this.title,
    required this.outputs,
    required this.fields,
    required this.identities,
    required this.names,
    required this.levelGroups,
    required this.sharedLevels,
    required this.minDb,
    required this.maxDb,
  });

  List<String> levelScope(String key) => levelGroups[key] ?? [key];

  List<String> levelKeys(Iterable<String> strips) =>
      {for (final key in strips) levelScope(key).first}.toList(growable: false);

  bool complete(Iterable<String> strips) =>
      strips.every((key) => levelScope(key).every(strips.contains));

  String label(String key, {Map<String, String>? observed}) {
    final keys = levelScope(key);
    final ids = keys.map((k) => identities[k] ?? plainKey(k)).join(' + ');
    final distinct = <String, String>{};
    for (final k in keys) {
      final name = (observed ?? names)[k]?.trim() ?? '';
      final lower = name.toLowerCase();
      if (name.isNotEmpty && lower != identities[k]?.toLowerCase()) {
        distinct.putIfAbsent(lower, () => name);
      }
    }
    return distinct.isEmpty ? ids : '$ids  ${distinct.values.join(' / ')}';
  }
}

typedef MonitorGroupMember = ({
  String key,
  String name,
  bool muted,

  /// The send has a switch of its own, and it is off.
  bool off,
  double? db,
});

class MonitorGroupCapture {
  final MonitorGroupMenu menu;
  final MonitorGroup group;
  final List<MonitorGroupMember> members;
  final List<double> offsets;
  final String? message;

  /// Fired by the session poll only while this review is still open.
  final Future<void>? expired;
  const MonitorGroupCapture._(
    this.menu,
    this.group,
    this.members,
    this.offsets,
    this.message,
    this.expired,
  );

  factory MonitorGroupCapture.parse(
    MonitorGroupMenu menu,
    MonitorGroup group,
    Map<String, dynamic> result, {
    Future<void>? expired,
  }) {
    const invalid = MonitorGroupException(
      'The group was not read completely. Try again.',
    );
    final capture = result['capture'];
    if (capture is! Map) throw invalid;
    final target = capture['destination'];
    final rows = capture['members'];
    final offsets = result['offsets_db'];
    final min = SendReceipt.number(menu.minDb);
    final max = SendReceipt.number(menu.maxDb);
    if (!group.valid ||
        min == null ||
        max == null ||
        min >= max ||
        menu.outputs.isEmpty ||
        menu.outputs.toSet().length != menu.outputs.length ||
        !menu.outputs.contains(menu.destination) ||
        menu.fields.length != menu.outputs.length ||
        menu.fields.values.toSet().length != menu.outputs.length ||
        menu.outputs.any((key) => menu.fields[key]?.isNotEmpty != true) ||
        target is! Map ||
        target['stereo'] is! bool ||
        target['key'] != menu.destination ||
        target['members'] is! List ||
        !listEquals<Object?>(target['members'] as List, menu.outputs) ||
        rows is! List ||
        rows.length != group.strips.length ||
        offsets is! List ||
        offsets.isEmpty) {
      throw invalid;
    }
    final levels = <double>[];
    for (final offset in offsets) {
      final value = SendReceipt.number(offset);
      if (value == null || levels.isNotEmpty && value <= levels.last) {
        throw invalid;
      }
      levels.add(value);
    }
    if (!levels.contains(0)) throw invalid;
    final members = <MonitorGroupMember>[];
    for (final (i, row) in rows.indexed) {
      if (row is! Map ||
          row['key'] != group.strips[i] ||
          row['name'] is! String ||
          row['muted'] is! bool) {
        throw invalid;
      }
      final before = row['before'];
      final scope = menu.levelScope(group.strips[i]);
      final linked = row['level_members'];
      if (!scope.contains(group.strips[i]) ||
          scope.toSet().length != scope.length ||
          scope.length > 1 && !menu.sharedLevels ||
          !scope.every(
            (key) =>
                group.strips.contains(key) &&
                listEquals(menu.levelScope(key), scope),
          ) ||
          (scope.length > 1
              ? linked is! List || !listEquals<Object?>(linked, scope)
              : row.containsKey('level_members'))) {
        throw invalid;
      }
      if (before is! Map || !before.containsKey('level_db')) throw invalid;
      final db = SendReceipt.number(before['level_db']);
      if (before['level_db'] != null) {
        if (db == null) throw invalid;
        final low = SendReceipt.number(db + levels.first);
        final high = SendReceipt.number(db + levels.last);
        if (low == null || low < min || high == null || high > max) {
          throw invalid;
        }
      }
      members.add((
        key: group.strips[i],
        name: row['name'] as String,
        muted: row['muted'] as bool,
        off: before['on'] == false,
        db: db,
      ));
    }
    final byKey = {for (final member in members) member.key: member};
    for (final member in members) {
      if (menu.levelScope(member.key).any((k) => byKey[k]?.db != member.db)) {
        throw invalid;
      }
    }
    if (levels.length > 1 && members.every((member) => member.db == null)) {
      throw invalid;
    }
    return MonitorGroupCapture._(
      menu,
      group,
      List.unmodifiable(members),
      List.unmodifiable(levels),
      switch (result['message']) {
        final String said => plainMessage(said),
        _ => null,
      },
      expired,
    );
  }

  /// Check every physical leg. A verified count alone cannot establish
  /// which send changed or whether an off member stayed off.
  void verify(double offset, Map<String, dynamic> result) {
    if (result['status'] == 'rejected' && result['message'] is String) {
      throw MonitorGroupException(plainMessage(result['message'] as String));
    }
    final progress = result['progress'];
    final complete = result['status'] == 'verified';
    final receipt = SendReceipt();
    final leader = menu.fields[menu.outputs.first]!;
    var changes = 0;
    for (final member in members) {
      if (member.db == null) continue;
      final owner = menu.levelScope(member.key).first;
      if (member.key == owner) changes++;
      for (final field in menu.fields.values) {
        receipt.expect(
          (member.key, field),
          (owner, leader),
          member.db! + offset,
        );
      }
    }
    var detail = '';
    if (offset != 0 &&
        offsets.contains(offset) &&
        changes > 0 &&
        progress is Map &&
        !progress.containsKey('mute_attempted') &&
        !progress.containsKey('destination_muted') &&
        receipt.matches(progress, complete: complete, changes: changes)) {
      if (complete) return;
      final confirmed = progress['confirmed'] as int;
      if (result['status'] == 'uncertain' &&
          confirmed > 0 &&
          confirmed < changes) {
        detail = '$confirmed of $changes confirmed. ';
      }
    }
    throw MonitorGroupException('${detail}The mixer did not confirm all. Check the mix.');
  }
}

abstract interface class MonitorGroupStore implements Listenable {
  Future<MonitorGroupMenu?> inspectMonitorGroups();
  bool monitorGroupsCurrent(MonitorGroupMenu menu);
  bool monitorMemberAvailable(MonitorGroupMenu menu, String key);
  List<MonitorGroup> monitorGroups(MonitorGroupMenu menu);

  /// Adds [group], or changes or removes it. [before] is how it was shown, and
  /// null for a new one.
  Future<void> saveMonitorGroup(
    MonitorGroupMenu menu,
    MonitorGroup group, {
    MonitorGroup? before,
    bool remove = false,
  });

  /// False for a group of all devices without the right to change it.
  bool canEditMonitorGroup(MonitorGroupMenu menu, MonitorGroup group);

  /// Whether the host keeps groups and this one is on this device only.
  bool isUnsharedMonitorGroup(MonitorGroupMenu menu, MonitorGroup group);
  bool mayShareMonitorGroups(MonitorGroupMenu menu);

  /// Groups of this device that the host does not have, and that nobody has
  /// decided about yet.
  List<MonitorGroup> monitorGroupsToShare(MonitorGroupMenu menu);

  /// Gives [groups] of this device to the host, or keeps them here without
  /// asking again.
  Future<void> shareMonitorGroups(
    MonitorGroupMenu menu,
    List<MonitorGroup> groups, {
    required bool share,
  });
  Future<MonitorGroupCapture> captureMonitorGroup(
    MonitorGroupMenu menu,
    MonitorGroup group,
  );
  Future<void> moveMonitorGroup(MonitorGroupCapture capture, double offset);
  void stopMonitorMove(MonitorGroupMenu menu);
  void closeMonitorGroups(MonitorGroupMenu menu);
}
