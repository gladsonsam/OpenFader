import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'plain_key.dart';
import 'send_receipt.dart';

/// The settings of the sends to one mix. What is null, its sends do not have.
typedef MixCopyFields = ({String level, String? on, String? pan, String? tap});

/// One setting of a send.
enum MixCopyLeaf {
  level,
  on,
  tap,
  pan;

  String? of(MixCopyFields fields) => switch (this) {
    level => fields.level,
    on => fields.on,
    tap => fields.tap,
    pan => fields.pan,
  };

  /// Whether linked inputs have it together.
  bool get shared => this != pan;
}

/// The provider supplies the complete roster and dB range. The selected mix
/// and participant identities stay fixed while a preview is being reviewed.
abstract interface class MixCopyStore implements Listenable {
  Future<MixCopyMenu?> inspectMixCopy();
  bool mixCopyCurrent(MixCopyMenu menu);
  bool mixPreviewCurrent(MixCopyPreview preview);
  Future<MixCopyPreview> previewMixCopy(
    MixCopyMenu menu,
    String destination, {
    Set<String>? strips,
  });
  void clearMixPreview(MixCopyMenu menu);
  Future<void> applyMixCopy(MixCopyPreview preview);
  void stopMixCopy(MixCopyPreview preview);
  void closeMixCopy(MixCopyMenu menu);
}

/// Each physical write has one observation. Level, switch and tap may stand
/// for a linked pair. An independent pan belongs to exactly one strip.
typedef MixCopyObservation = ({
  List<MixCopyRow> inputs,
  MixCopyLeaf leaf,
  bool verified,
});

typedef MixCopyUndo = ({String key, String field, Object before, Object after});

class MixCopyException implements Exception {
  final String message;
  final List<MixCopyObservation> observations;
  const MixCopyException(this.message, {this.observations = const []});
}

class MixCopyMenu {
  final String source;
  final Map<String, String> labels;
  final Map<String, String> uniqueNames;
  final Map<String, List<String>> mixes;
  final List<String> destinations;
  final List<String> participants;
  final double minDb, maxDb, offDb;
  final Map<String, MixCopyFields> fields;
  final (double, double)? panRange;

  /// The destination stays open. Its sends are switched off first and on last.
  final bool live;
  final String? presetLayout;
  final bool? presetStereo;
  const MixCopyMenu({
    required this.source,
    required this.labels,
    this.uniqueNames = const {},
    required this.mixes,
    required this.destinations,
    required this.participants,
    required this.minDb,
    required this.maxDb,
    required this.offDb,
    required this.fields,
    required this.panRange,
    this.live = false,
    this.presetLayout,
    this.presetStereo,
  });

  String title(List<String> members) =>
      members.map((key) => labels[key] ?? plainKey(key)).join(' + ');

  String shortTitle(List<String> members) {
    if (!members.every(uniqueNames.containsKey)) return title(members);
    // Prefer a break between the two names over orphaning a side label.
    return members
        .map((key) {
          final name = uniqueNames[key]!;
          return members.length > 1 && name.length <= 12
              ? name.replaceAll(' ', '\u00a0')
              : name;
        })
        .join(' + ');
  }
}

typedef MixContribution = ({
  double? db,
  double? pan,
  bool? on,
  String? tap,
  int? tapValue,
  bool? subgroup,
});

class MixCopyRow {
  final String key, label, name;
  final bool muted, quantized;
  final MixContribution source, before, after;

  /// The first member owns a shared write. Each pan is independent.
  final List<String> levelMembers;
  final List<String> omissions;
  const MixCopyRow({
    required this.key,
    required this.label,
    required this.name,
    required this.muted,
    required this.quantized,
    required this.source,
    required this.before,
    required this.after,
    required this.levelMembers,
    required this.omissions,
  });

  static bool _silent(MixContribution send) =>
      send.db == null || send.on == false;

  /// Whether a send that is off comes on.
  bool get comesOn => _silent(before) && !_silent(after);

  bool get levelChanged => changed(MixCopyLeaf.level);
  bool get panChanged => changed(MixCopyLeaf.pan);
  bool changed(MixCopyLeaf leaf) => switch (leaf) {
    MixCopyLeaf.level => before.db != after.db,
    MixCopyLeaf.on => before.on != after.on,
    MixCopyLeaf.tap => before.tapValue != after.tapValue,
    MixCopyLeaf.pan => before.pan != after.pan,
  };

  /// Whether this strip is the one that writes the change.
  bool _writes(MixCopyLeaf leaf) =>
      changed(leaf) && (!leaf.shared || levelMembers.first == key);
  int get changes => MixCopyLeaf.values.where(changed).length;
  int get writes => MixCopyLeaf.values.where(_writes).length;
}

class MixCopyPreview {
  final MixCopyMenu menu;
  final String destination;

  /// Null for a mix that stays open.
  final bool? destinationMuted;
  final List<String> from, to;
  final List<MixCopyRow> rows;
  const MixCopyPreview({
    required this.menu,
    required this.destination,
    required this.destinationMuted,
    required this.from,
    required this.to,
    required this.rows,
  });
  int get changes => rows.fold(0, (n, row) => n + row.writes);
  bool get needsMute => changes > 0 && destinationMuted == false;
  bool get isPreset => from.isEmpty;

  /// Before and after the copy, as the mixer has them. A send that is off has
  /// the lowest level.
  (Object, Object) values(MixCopyRow row, MixCopyLeaf leaf) => switch (leaf) {
    MixCopyLeaf.level => (
      row.before.db ?? menu.offDb,
      row.after.db ?? menu.offDb,
    ),
    MixCopyLeaf.on => (row.before.on!, row.after.on!),
    MixCopyLeaf.tap => (row.before.tapValue!, row.after.tapValue!),
    MixCopyLeaf.pan => (row.before.pan!, row.after.pan!),
  };

  /// Both sides of a stereo mix can share a setting.
  Set<String> _fields(MixCopyLeaf leaf) => {
    for (final member in leaf.shared ? to : [to.first])
      leaf.of(menu.fields[member]!)!,
  };

  /// What was changed, in the order that takes it back. What goes off is first
  /// and what goes on is last, so that nothing is loud in between.
  List<MixCopyUndo> get undoSends {
    final goesOff = <MixCopyUndo>[], goesOn = <MixCopyUndo>[];
    final rest = <MixCopyUndo>[];
    for (final row in rows) {
      final softer =
          (row.before.db ?? menu.offDb) < (row.after.db ?? menu.offDb);
      for (final leaf in [
        if (softer) MixCopyLeaf.level,
        MixCopyLeaf.on,
        MixCopyLeaf.tap,
        MixCopyLeaf.pan,
        if (!softer) MixCopyLeaf.level,
      ]) {
        if (!row._writes(leaf)) continue;
        final (before, after) = values(row, leaf);
        final list = switch (before) {
          true => goesOn,
          false => goesOff,
          _ => rest,
        };
        for (final field in _fields(leaf)) {
          list.add((key: row.key, field: field, before: before, after: after));
        }
      }
    }
    return [...goesOff, ...rest, ...goesOn];
  }

  /// The receipt counts physical writes. All but the pan span every linked
  /// input and output, while a pan belongs to its own input and control bus.
  bool matchesProgress(Object? progress, {required bool complete}) {
    if (progress is! Map ||
        progress['mute_attempted'] != needsMute ||
        !progress.containsKey('destination_muted') ||
        progress['destination_muted'] !=
            (complete && !menu.live ? true : null)) {
      return false;
    }
    final receipt = SendReceipt();
    final leader = menu.fields[to.first]!;
    for (final row in rows) {
      for (final leaf in MixCopyLeaf.values.where(row.changed)) {
        final owner = (
          leaf.shared ? row.levelMembers.first : row.key,
          leaf.of(leader)!,
        );
        final after = switch (values(row, leaf).$2) {
          final num value => value.toDouble(),
          final value => value == true ? 1.0 : 0.0,
        };
        for (final field in _fields(leaf)) {
          receipt.expect((row.key, field), owner, after);
        }
      }
    }
    return receipt.matches(progress, complete: complete, changes: changes);
  }

  /// A stopped operation may have confirmed writes without a final
  /// destination check. Show only validated owners and the in-flight one.
  List<MixCopyObservation> interrupted(Object? progress) {
    if (progress is! Map || !matchesProgress(progress, complete: false)) {
      return const [];
    }
    final observed = {
      for (final read in progress['readbacks'] as List)
        (read['key'], read['field']),
    };
    final pending = progress['pending'] as List?;
    final leader = menu.fields[to.first]!;
    final byKey = {for (final row in rows) row.key: row};
    final result = <MixCopyObservation>[];
    void add(MixCopyRow row, MixCopyLeaf leaf) {
      final field = leaf.of(leader)!;
      final verified = observed.contains((row.key, field));
      if (!verified &&
          (pending == null ||
              pending.first != row.key ||
              pending.last != field)) {
        return;
      }
      result.add((
        inputs: List.unmodifiable(
          leaf.shared ? row.levelMembers.map((key) => byKey[key]!) : [row],
        ),
        leaf: leaf,
        verified: verified,
      ));
    }

    for (final row in rows) {
      for (final leaf in MixCopyLeaf.values.where(row._writes)) {
        add(row, leaf);
      }
    }
    return List.unmodifiable(result);
  }

  static bool _sameLeaf(MixCopyRow a, MixCopyRow b, MixCopyLeaf leaf) {
    bool same(MixContribution a, MixContribution b) => switch (leaf) {
      MixCopyLeaf.level => a.db == b.db,
      MixCopyLeaf.on => a.on == b.on,
      MixCopyLeaf.tap => a.tapValue == b.tapValue,
      MixCopyLeaf.pan => a.pan == b.pan,
    };
    return same(a.before, b.before) && same(a.after, b.after);
  }

  factory MixCopyPreview.parse(
    MixCopyMenu menu,
    String destination,
    Map<String, dynamic> result, {
    required List<String> strips,
    required String Function(String key) label,
    bool? presetStereo,
  }) {
    const invalid = MixCopyException('The mix was not read completely. Review again.');
    final plan = result['plan'];
    if (plan is! Map || plan['rows'] is! List) throw invalid;
    final rows = plan['rows'] as List;
    if (rows.length != strips.length) throw invalid;
    List<String> members(Object? endpoint, String selected) {
      if (endpoint is! Map ||
          endpoint['key'] != selected ||
          endpoint['members'] is! List ||
          endpoint['stereo'] is! bool) {
        throw invalid;
      }
      final values = endpoint['members'] as List;
      if (!values.contains(selected) ||
          !listEquals<Object?>(values, menu.mixes[selected]) ||
          values.toSet().length != values.length ||
          !values.every(menu.labels.containsKey)) {
        throw invalid;
      }
      return List<String>.unmodifiable(values);
    }

    final target = plan['destination'];
    if (target is! Map ||
        (menu.live ? target['muted'] != null : target['muted'] is! bool)) {
      throw invalid;
    }
    final List<String> from;
    if (presetStereo == null) {
      from = members(plan['source'], menu.source);
    } else {
      if (!plan.containsKey('source') ||
          plan['source'] != null ||
          menu.presetLayout == null ||
          menu.presetStereo != presetStereo ||
          destination != menu.source ||
          target['stereo'] != presetStereo ||
          !listEquals(strips, menu.participants)) {
        throw invalid;
      }
      from = const [];
    }
    final to = members(target, destination);
    final ids = <String>{};
    if (to.any(from.contains) || SendReceipt.number(menu.offDb) == null) {
      throw invalid;
    }
    for (final member in to) {
      final fields = menu.fields[member];
      if (fields == null || fields.level.isEmpty || !ids.add(fields.level)) {
        throw invalid;
      }
    }
    final lead = menu.fields[to.first]!;
    final panField = lead.pan, onField = lead.on, tapField = lead.tap;
    if (to.any((key) {
      final fields = menu.fields[key]!;
      return (fields.on == null) != (onField == null) ||
          (fields.tap == null) != (tapField == null);
    })) {
      throw invalid;
    }

    MixContribution contribution(Object? value) {
      if (value is! Map ||
          !value.containsKey('level_db') ||
          !value.containsKey('pan') ||
          !value.containsKey('tap') ||
          !value.containsKey('subgroup')) {
        throw invalid;
      }
      final db = value['level_db'];
      final pan = value['pan'];
      final range = menu.panRange;
      if (db != null && (db is! num || SendReceipt.number(db) == null) ||
          pan != null &&
              (pan is! num ||
                  SendReceipt.number(pan) == null ||
                  range == null ||
                  pan < range.$1 ||
                  pan > range.$2) ||
          value['tap'] is! String? ||
          value['on'] is! bool? ||
          value['tap_value'] is! int? ||
          value['subgroup'] is! bool?) {
        throw invalid;
      }
      return (
        db: (db as num?)?.toDouble(),
        pan: (pan as num?)?.toDouble(),
        on: value['on'] as bool?,
        tap: value['tap'] as String?,
        tapValue: value['tap_value'] as int?,
        subgroup: value['subgroup'] as bool?,
      );
    }

    final parsed = <MixCopyRow>[];
    for (var i = 0; i < rows.length; i++) {
      final row = rows[i];
      final key = strips[i];
      if (row is! Map ||
          row['key'] != key ||
          row['name'] is! String ||
          row['muted'] is! bool ||
          row['quantized'] is! bool ||
          row['omissions'] is! List ||
          !(row['omissions'] as List).every(
            (v) => v is String && v.isNotEmpty,
          )) {
        throw invalid;
      }
      final before = contribution(row['before']);
      final after = contribution(row['after']);
      final group = row['level_members'];
      if (row.containsKey('level_members') &&
          (group is! List ||
              group.length < 2 ||
              !group.contains(key) ||
              group.toSet().length != group.length ||
              !group.every(strips.contains))) {
        throw invalid;
      }
      final tapChanged = before.tapValue != after.tapValue;
      final onChanged = before.on != after.on;
      if ((before.tap != after.tap) != tapChanged ||
          tapChanged &&
              (presetStereo != null && !menu.live ||
                  tapField == null ||
                  before.tapValue == null ||
                  after.tapValue == null) ||
          onChanged &&
              (presetStereo != null && !menu.live ||
                  onField == null ||
                  before.on == null ||
                  after.on == null) ||
          before.subgroup != after.subgroup ||
          after.db != null &&
              (after.db! < menu.minDb || after.db! > menu.maxDb) ||
          before.pan != after.pan &&
              (before.pan == null ||
                  after.pan == null ||
                  (presetStereo ?? plan['source']['stereo']) != true ||
                  target['stereo'] != true ||
                  panField == null ||
                  panField.isEmpty ||
                  ids.contains(panField))) {
        throw invalid;
      }
      parsed.add(
        MixCopyRow(
          key: key,
          label: label(key),
          name: row['name'] as String,
          muted: row['muted'] as bool,
          quantized: row['quantized'] as bool,
          source: contribution(row['source']),
          before: before,
          after: after,
          levelMembers: List<String>.unmodifiable(group as List? ?? [key]),
          omissions: List<String>.unmodifiable(row['omissions'] as List),
        ),
      );
    }
    final byKey = {for (final row in parsed) row.key: row};
    for (final row in parsed) {
      for (final member in row.levelMembers) {
        final peer = byKey[member];
        if (peer == null ||
            !listEquals(peer.levelMembers, row.levelMembers) ||
            MixCopyLeaf.values.any(
              (leaf) => leaf.shared && !_sameLeaf(peer, row, leaf),
            )) {
          throw invalid;
        }
      }
    }
    final preview = MixCopyPreview(
      menu: menu,
      destination: destination,
      destinationMuted: target['muted'] as bool?,
      from: from,
      to: to,
      rows: List.unmodifiable(parsed),
    );
    if (result['changes'] is! int || result['changes'] != preview.changes) {
      throw invalid;
    }
    return preview;
  }
}
