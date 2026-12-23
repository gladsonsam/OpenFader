import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'plain_key.dart';
import 'send_receipt.dart';

typedef MixCopyFields = ({String level, String? pan});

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

/// Each physical write has one observation. A level may represent a
/// linked pair. An independent pan belongs to exactly one strip.
typedef MixCopyObservation = ({
  List<MixCopyRow> inputs,
  bool pan,
  bool verified,
});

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
  String? tap,
  bool? subgroup,
});

class MixCopyRow {
  final String key, label, name;
  final bool muted, quantized;
  final MixContribution source, before, after;

  /// The first member owns a shared level write. Each pan is independent.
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

  bool get levelChanged => before.db != after.db;
  bool get panChanged => before.pan != after.pan;
  int get changes => (levelChanged ? 1 : 0) + (panChanged ? 1 : 0);
  int get writes =>
      (levelChanged && levelMembers.first == key ? 1 : 0) +
      (panChanged ? 1 : 0);
}

class MixCopyPreview {
  final MixCopyMenu menu;
  final String destination;
  final bool destinationMuted;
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
  bool get needsMute => changes > 0 && !destinationMuted;
  bool get isPreset => from.isEmpty;

  /// The receipt counts physical writes. A level spans every linked input
  /// and output, while a pan only belongs to its own input and control bus.
  bool matchesProgress(Object? progress, {required bool complete}) {
    if (progress is! Map ||
        progress['mute_attempted'] != needsMute ||
        !progress.containsKey('destination_muted') ||
        progress['destination_muted'] != (complete ? true : null)) {
      return false;
    }
    final receipt = SendReceipt();
    final leader = menu.fields[to.first]!;
    for (final row in rows) {
      if (row.levelChanged) {
        final owner = (row.levelMembers.first, leader.level);
        for (final member in to) {
          receipt.expect(
            (row.key, menu.fields[member]!.level),
            owner,
            row.after.db ?? menu.offDb,
          );
        }
      }
      if (row.panChanged) {
        final owner = (row.key, leader.pan!);
        receipt.expect(owner, owner, row.after.pan!);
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
    void add(MixCopyRow row, String field, {required bool pan}) {
      final verified = observed.contains((row.key, field));
      if (!verified &&
          (pending == null ||
              pending.first != row.key ||
              pending.last != field)) {
        return;
      }
      result.add((
        inputs: List.unmodifiable(
          pan ? [row] : row.levelMembers.map((key) => byKey[key]!),
        ),
        pan: pan,
        verified: verified,
      ));
    }

    for (final row in rows) {
      if (row.levelChanged && row.levelMembers.first == row.key) {
        add(row, leader.level, pan: false);
      }
      if (row.panChanged) add(row, leader.pan!, pan: true);
    }
    return List.unmodifiable(result);
  }

  factory MixCopyPreview.parse(
    MixCopyMenu menu,
    String destination,
    Map<String, dynamic> result, {
    required List<String> strips,
    required String Function(String key) label,
    bool? presetStereo,
  }) {
    const invalid = MixCopyException('Incomplete mix preview. Read again.');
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
    if (target is! Map || target['muted'] is! bool) throw invalid;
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
    final panField = menu.fields[to.first]!.pan;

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
          value['subgroup'] is! bool?) {
        throw invalid;
      }
      return (
        db: (db as num?)?.toDouble(),
        pan: (pan as num?)?.toDouble(),
        tap: value['tap'] as String?,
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
      if (before.tap != after.tap ||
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
            peer.before.db != row.before.db ||
            peer.after.db != row.after.db) {
          throw invalid;
        }
      }
    }
    final preview = MixCopyPreview(
      menu: menu,
      destination: destination,
      destinationMuted: target['muted'] as bool,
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
