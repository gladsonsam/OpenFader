import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'channel_views.dart' show DynKind, ParameterGrid;
import 'layer_action.dart';
import 'monitor_group.dart';
import 'plain_error.dart';
import 'plain_key.dart';

export 'monitor_group.dart' show MonitorGroup, MonitorGroupException;

part 'processor_group.dart';

/// A local definition is just an ordered list of keys. Nothing in this
/// contract lets a saved group supply positions, unmute flags or a token.
class LocalGroupMenu {
  final Object owner;
  final String destination, title;
  final int maxMembers;
  final Map<String, String> identities, names;
  final List<(String, String)> pairs;

  const LocalGroupMenu({
    required this.owner,
    required this.destination,
    required this.title,
    required this.maxMembers,
    required this.identities,
    required this.names,
    this.pairs = const [],
  });

  (String, String)? pair(String key) =>
      pairs.where((p) => p.$1 == key || p.$2 == key).singleOrNull;

  List<String> unit(String key) {
    final linked = pair(key);
    return linked == null ? [key] : [linked.$1, linked.$2];
  }

  List<String> unitKeys(Iterable<String> keys) =>
      {for (final key in keys) pair(key)?.$1 ?? key}.toList(growable: false);

  String unitLabel(String key) {
    final keys = unit(key);
    if (keys.length == 1) return label(key);
    final ids = keys.map((k) => identities[k] ?? plainKey(k)).join(' + ');
    final namesShown = <String>{};
    for (final k in keys) {
      final name = names[k]?.trim() ?? '';
      if (name.isNotEmpty &&
          name.toLowerCase() != identities[k]?.toLowerCase()) {
        namesShown.add(name);
      }
    }
    return namesShown.isEmpty ? ids : '$ids  ${namesShown.join(' / ')}';
  }

  /// A pair is one selected control with two named physical members.
  /// Never widen an older saved selection when the desk links change.
  List<(String, String)>? selection(List<String> keys) {
    final rows = <(String, String)>[];
    for (var i = 0; i < keys.length; i++) {
      final p = pair(keys[i]);
      if (p == null) continue;
      if (p.$1 != keys[i] || i + 1 == keys.length || p.$2 != keys[i + 1]) {
        return null;
      }
      rows.add(p);
      i++;
    }
    return rows;
  }

  bool compatible(MonitorGroup group) =>
      listEquals(selection(group.strips), group.pairs);

  String label(String key, {Map<String, String>? observed}) {
    final id = identities[key] ?? plainKey(key);
    final name = (observed?[key] ?? names[key] ?? '').trim();
    return name.isEmpty || name.toLowerCase() == id.toLowerCase()
        ? id
        : '$id  $name';
  }
}

class LocalGroupException extends MonitorGroupException {
  final List<String> confirmed;
  final String? pending;
  const LocalGroupException(
    super.message, {
    this.confirmed = const [],
    this.pending,
  });

  factory LocalGroupException.fromResult(Map result, {required bool writing}) {
    final progress = result['progress'];
    final rows = progress is Map ? progress['confirmed'] : null;
    final pending = progress is Map ? progress['pending'] : null;
    if (writing && result['status'] != 'refused') {
      return LocalGroupException(
        'Check the affected inputs',
        confirmed: rows is List && rows.every((v) => v is String)
            ? List<String>.unmodifiable(rows)
            : const [],
        pending: pending is String ? pending : null,
      );
    }
    final message = switch (result['message']) {
      final String said => plainMessage(said),
      _ => null,
    };
    return LocalGroupException(
      message != null &&
              message.isNotEmpty &&
              message.length <= 54 &&
              !message.contains('/') &&
              !_control.hasMatch(message)
          ? message
          : 'Review the group again',
    );
  }
}

typedef LocalGroupLevel = ({double value, String label});
typedef LocalGroupMember = ({
  String key,
  String name,
  String source,
  LocalGroupLevel fader,
  bool muted,
  bool silent,
});
typedef LocalGroupMove = ({double offsetDb, List<LocalGroupLevel> levels});

final _control = RegExp(r'[\x00-\x1f\x7f]');
const _invalid = LocalGroupException('Read the group again');
const _unconfirmed = LocalGroupException('Check the affected inputs');

LocalGroupLevel _level(Object? raw) {
  final value = LayerField.fader.parse(raw);
  if (value == null) throw _invalid;
  return (value: value.value as double, label: value.label);
}

List<LocalGroupMember> _members(Object? raw, List<String> keys) {
  if (raw is! List || raw.length != keys.length) throw _invalid;
  final rows = <LocalGroupMember>[];
  for (var i = 0; i < keys.length; i++) {
    final row = raw[i];
    if (row is! Map || row['key'] != keys[i]) throw _invalid;
    final name = row['name'],
        source = row['source'],
        muted = row['muted'],
        silent = row['silent'];
    if (name is! String ||
        name.length > 128 ||
        _control.hasMatch(name) ||
        source is! String ||
        source.trim().isEmpty ||
        source.length > 128 ||
        _control.hasMatch(source) ||
        muted is! bool ||
        silent is! bool) {
      throw _invalid;
    }
    rows.add((
      key: keys[i],
      name: name,
      source: source,
      fader: _level(row['fader']),
      muted: muted,
      silent: silent,
    ));
  }
  return List.unmodifiable(rows);
}

class LocalGroupCapture {
  final LocalGroupMenu menu;
  final MonitorGroup group;
  final List<LocalGroupMember> members;
  final List<LocalGroupMove> moves;
  final bool canMute;
  final Future<void> expired;

  const LocalGroupCapture._(
    this.menu,
    this.group,
    this.members,
    this.moves,
    this.canMute,
    this.expired,
  );

  factory LocalGroupCapture.parse(
    LocalGroupMenu menu,
    MonitorGroup group,
    Map result,
    Future<void> expired,
  ) {
    final value = result['group'];
    if (!group.valid ||
        group.strips.length < 2 ||
        group.strips.length > menu.maxMembers ||
        !group.strips.every(menu.identities.containsKey) ||
        !menu.compatible(group) ||
        !listEquals(MonitorGroup.readPairs(result), group.pairs) ||
        result['status'] != 'captured' ||
        value is! Map) {
      throw _invalid;
    }
    final rows = _members(value['members'], group.strips);
    final moves = <LocalGroupMove>[];
    final raw = value['moves'], mute = value['can_mute'];
    if (raw is! List ||
        mute is! bool ||
        mute && rows.every((r) => r.muted) ||
        raw.isEmpty && !mute ||
        raw.isNotEmpty && rows.every((r) => r.silent)) {
      throw _invalid;
    }
    for (final row in raw) {
      if (row is! Map) throw _invalid;
      final offset = row['offset_db'], values = row['levels'];
      if (offset is! num ||
          !offset.isFinite ||
          offset == 0 ||
          moves.isNotEmpty && offset <= moves.last.offsetDb ||
          values is! List ||
          values.length != rows.length) {
        throw _invalid;
      }
      final levels = List<LocalGroupLevel>.unmodifiable(values.map(_level));
      for (var i = 0; i < rows.length; i++) {
        final member = rows[i], level = levels[i];
        if (member.silent
            ? level != member.fader
            : offset > 0
            ? level.value <= member.fader.value
            : level.value >= member.fader.value) {
          throw _invalid;
        }
      }
      moves.add((offsetDb: offset.toDouble(), levels: levels));
    }
    for (final (first, _) in group.pairs) {
      final i = group.strips.indexOf(first);
      final a = rows[i], b = rows[i + 1];
      if (a.muted != b.muted ||
          a.silent != b.silent ||
          a.fader != b.fader ||
          moves.any((m) => m.levels[i] != m.levels[i + 1])) {
        throw _invalid;
      }
    }
    return LocalGroupCapture._(
      menu,
      group,
      rows,
      List.unmodifiable(moves),
      mute,
      expired,
    );
  }

  List<LocalGroupMember> _expected(int? choice) {
    if (choice == null ? !canMute : choice < 0 || choice >= moves.length) {
      throw _invalid;
    }
    return [
      for (final (index, m) in members.indexed)
        (
          key: m.key,
          name: m.name,
          source: m.source,
          fader: choice == null ? m.fader : moves[choice].levels[index],
          muted: choice == null || m.muted,
          silent: m.silent,
        ),
    ];
  }
}

class LocalGroupReceipt {
  final LocalGroupCapture capture;
  final int? choice;
  final List<LocalGroupMember> members;
  final List<String> confirmed;
  final Future<void> expired;
  bool get muted => choice == null;

  const LocalGroupReceipt._(
    this.capture,
    this.choice,
    this.members,
    this.confirmed,
    this.expired,
  );

  factory LocalGroupReceipt.parse(
    LocalGroupCapture capture,
    int? choice,
    Map result,
    Future<void> expired,
  ) {
    if (result['status'] != 'verified' ||
        !result.containsKey('choice') ||
        result['choice'] != choice ||
        choice != null && result['choice'] is! int) {
      throw _unconfirmed;
    }
    final after = capture._expected(choice);
    final changed = List<String>.unmodifiable([
      for (var i = 0; i < after.length; i++)
        if (after[i] != capture.members[i]) after[i].key,
    ]);
    _confirm(result, after, changed);
    return LocalGroupReceipt._(
      capture,
      choice,
      List.unmodifiable(after),
      changed,
      expired,
    );
  }

  void verifyRestore(Map result) {
    if (result['status'] != 'restored') throw _unconfirmed;
    _confirm(result, capture.members, confirmed);
  }

  static void _confirm(
    Map result,
    List<LocalGroupMember> expected,
    List<String> keys,
  ) {
    final progress = result['progress'];
    if (keys.isEmpty ||
        progress is! Map ||
        !progress.containsKey('pending') ||
        progress['pending'] != null) {
      throw _unconfirmed;
    }
    for (final id in ['attempted', 'confirmed']) {
      final rows = progress[id];
      if (rows is! List || !listEquals<Object?>(rows, keys)) throw _unconfirmed;
    }
    try {
      final observed = _members(
        result['members'],
        expected.map((m) => m.key).toList(),
      );
      if (!listEquals(expected, observed)) throw _unconfirmed;
    } on LocalGroupException {
      throw _unconfirmed;
    }
  }
}

abstract interface class LocalGroupStore implements Listenable {
  ProcessorGroupStore get processorGroups;
  Future<LocalGroupMenu?> inspectLocalGroups();
  bool localGroupsCurrent(LocalGroupMenu menu);
  bool localMemberAvailable(LocalGroupMenu menu, String key);
  List<MonitorGroup> localGroups(LocalGroupMenu menu);
  Future<void> saveLocalGroups(LocalGroupMenu menu, List<MonitorGroup> groups);

  /// False for a group of all devices without the right to change it.
  bool canEditLocalGroup(LocalGroupMenu menu, MonitorGroup group);

  /// Groups of this device that the host does not have, and that nobody has
  /// decided about yet.
  List<MonitorGroup> groupsToShare(LocalGroupMenu menu);

  /// Whether the host keeps groups and this one is on this device only.
  bool isUnsharedGroup(LocalGroupMenu menu, MonitorGroup group);
  bool get mayShareGroups;

  /// Gives [groups] of this device to the host, or keeps them here without
  /// asking again.
  Future<void> shareGroups(
    LocalGroupMenu menu,
    List<MonitorGroup> groups, {
    required bool share,
  });
  Future<LocalGroupCapture> captureLocalGroup(
    LocalGroupMenu menu,
    MonitorGroup group,
  );
  bool localCaptureCurrent(LocalGroupCapture capture);
  Future<LocalGroupReceipt> moveLocalGroup(
    LocalGroupCapture capture,
    int choice,
  );
  Future<LocalGroupReceipt> muteLocalGroup(LocalGroupCapture capture);
  bool localReceiptCurrent(LocalGroupReceipt receipt);
  Future<void> restoreLocalGroup(LocalGroupReceipt receipt);
  Future<void> keepLocalGroup(LocalGroupReceipt receipt);
  void stopLocalGroup(LocalGroupMenu menu);
  void closeLocalGroups(LocalGroupMenu menu);
}
