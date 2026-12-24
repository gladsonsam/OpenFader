import 'dart:typed_data';

import 'package:flutter/foundation.dart'
    show ValueListenable, listEquals, setEquals;

import 'channel_views.dart' show FaderQuantization;
import 'fader_law.dart';
import 'model_names.dart';
import 'plain_error.dart';

part 'mix_draft_rebase.dart';

enum MixDraftField { fader, mute }

enum MixDraftDifferenceStatus {
  proposed,
  matched,
  unchanged,
  conflict,
  blocked,
}

enum MixDraftApplyStatus {
  applied,
  partial,
  cancelled,
  expired,
  rejected,
  unconfirmed,
}

enum MixDraftReceiptStatus { verified, pending, blocked, unconfirmed }

abstract interface class MixDraftStore {
  ValueListenable<MixDraftState> get mixDraft;

  /// Which strip this is, whatever its name, such as "Ch 5".
  String placeOf(String key);
  Future<void> inspectMixDraft();
  Future<void> pullMixDraft({bool replace = false});
  void editMixDraftFader(String key, int tick);
  void editMixDraftMute(String key, bool muted);
  void resetMixDraftInput(String key);
  Future<void> previewMixDraftRebase();
  void acceptMixDraftRebase(MixDraftRebase preview);
  Future<void> compareMixDraft();
  void selectMixDraftInput(String key, bool selected);
  Future<void> applyMixDraft(MixDraftReview review);
  void cancelMixDraft();
  void discardMixDraft();
}

class MixDraftState {
  final MixDraft? draft;
  final MixDraftReview? review;
  final MixDraftRebase? rebase;
  final bool saving, canRebase;
  final String? storageError;
  final MixDraftProgress? progress;
  final Set<String> selected;

  /// Inputs the connected mixer has no connector for.
  final Set<String> noInput;

  /// If no input could be captured, preserve every individual reason.
  final List<MixDraftInput> blockedRows;
  final String? message;
  final bool busy,
      applying,
      canEdit,
      canEditMute,
      canPull,
      canCompare,
      canApply,
      attached;
  const MixDraftState({
    this.draft,
    this.review,
    this.rebase,
    this.saving = false,
    this.canRebase = false,
    this.storageError,
    this.progress,
    this.message,
    this.selected = const {},
    this.noInput = const {},
    this.blockedRows = const [],
    this.busy = false,
    this.applying = false,
    this.canEdit = false,
    this.canEditMute = false,
    this.canPull = false,
    this.canCompare = false,
    this.canApply = false,
    this.attached = false,
  });

  /// Rows to list, each with its position in the draft. An edited row stays
  /// listed so that no edit is hidden.
  List<(int, MixDraftInput)> get listed => [
    for (final (index, row) in (draft?.rows ?? blockedRows).indexed)
      if (row.changed || !noInput.contains(row.key)) (index, row),
  ];
}

String? _reason(Object? value) => switch (_text(value)) {
  final said? => plainMessage(said),
  _ => null,
};

String? _text(Object? value, {bool empty = false}) =>
    value is String &&
        (empty || value.trim().isNotEmpty) &&
        value.length <= 128 &&
        !value.contains(RegExp(r'[\x00-\x1F\x7F]'))
    ? value
    : null;

T? _enum<T extends Enum>(List<T> values, Object? name) =>
    values.where((value) => value.name == name).singleOrNull;

/// An input grid is usable only when its native fader readback and the
/// advertised draft resolution agree. Keep the captured law while offline.
class MixDraftGrid {
  final FaderQuantization _grid;
  final FaderLaw _law;
  final List<String> keys;
  int get intervals => _grid.intervals;
  final String driver, model;
  final bool transferable;
  int get scaleBits => _grid.truncateScaleBits;
  MixDraftGrid._(
    this._grid,
    this._law,
    List<String> keys,
    this.driver,
    this.model,
    this.transferable,
  ) : keys = List.unmodifiable(keys);

  static MixDraftGrid? read(
    Map result,
    String driver,
    Map<String, dynamic>? metadata,
    List<String> inputs,
    String model,
  ) {
    final grid = FaderQuantization.forDrafts(metadata),
        law = lawForDriver(driver);
    final targets = result['targets'];
    if (result['status'] != 'available' ||
        grid == null ||
        law == null ||
        result['fader_intervals'] is! int ||
        result['fader_intervals'] != grid.intervals ||
        targets is! List ||
        inputs.isEmpty ||
        targets.length != inputs.length ||
        targets.length > 256 ||
        targets.toSet().length != targets.length ||
        inputs.toSet().length != inputs.length ||
        targets.any((key) => _text(key) == null || !inputs.contains(key))) {
      return null;
    }
    final portable =
        result['rebase_version'] is int &&
        result['rebase_version'] == 1 &&
        result['truncate_scale_bits'] is int &&
        result['truncate_scale_bits'] == grid.truncateScaleBits &&
        _text(model) != null;
    return MixDraftGrid._(
      grid,
      law,
      targets.cast<String>(),
      driver,
      model,
      portable,
    );
  }

  bool valid(int tick) =>
      tick >= 0 &&
      tick <= intervals &&
      _grid.readback(tick / intervals) == tick / intervals;

  int? tick(Object? level) {
    if (level is! num || !level.isFinite || level < 0 || level > 1) return null;
    final n = (level * intervals).round();
    final exact = n / intervals;
    // The provider reports native positions as single precision.
    return valid(n) && (exact - level).abs() <= exact * 1.2e-7 ? n : null;
  }

  /// Whether a live level is shown as this step. A level can lie halfway
  /// between two, where the last bit of the number must not decide.
  bool shows(double level, int tick) =>
      level.isFinite && (level * intervals - tick).abs() <= .51;

  /// Whether the steps are the same in dB all the way. Such a scale leaves
  /// the usual levels only a small part of a fader.
  bool get evenDb =>
      (_law.toDb(.5) - (_law.floorDb + _law.topDb) / 2).abs() < .01;

  int tickOf(double db) =>
      (_law.fromDb(db) * intervals).round().clamp(0, intervals);

  double dbAt(int tick) {
    if (!valid(tick)) throw RangeError.value(tick);
    return _law.toDb(tick / intervals);
  }

  String labelAt(int tick) {
    final db = dbAt(tick);
    if (db == double.negativeInfinity) return '−∞ dB';
    return '${db > 0 ? '+' : ''}${db.toStringAsFixed(2)} dB';
  }
}

class MixDraftInput {
  final String key, name, source;
  final String? blocked, sourceWitness;
  final int? originalTick, tick;
  final bool? originalMuted, muted;
  const MixDraftInput._(
    this.key,
    this.name,
    this.source,
    this.blocked,
    this.originalTick,
    this.tick,
    this.originalMuted,
    this.muted, [
    this.sourceWitness,
  ]);
  bool get levelChanged => tick != originalTick;
  bool get muteChanged => muted != originalMuted;
  bool get changed => levelChanged || muteChanged;
}

typedef _Field = (String, MixDraftField);

/// Local edits retain the exact pull. An edit can never supply its own
/// baseline, transfer a capture to another session or write a mixer control.
class MixDraft {
  final MixDraftGrid grid;
  final String captureId;
  final int capturedAt;
  final List<MixDraftInput> rows;
  int get intervals => grid.intervals;
  int get changes => _edits.length;
  String labelAt(int tick) => grid.labelAt(tick);
  double dbAt(int tick) => grid.dbAt(tick);

  MixDraft._(
    this.grid,
    this.captureId,
    List<MixDraftInput> rows,
    this.capturedAt,
  ) : rows = List.unmodifiable(rows);

  String get sourceLabel {
    final when = DateTime.fromMillisecondsSinceEpoch(capturedAt);
    return '${grid.driver == 'sim' ? 'Offline' : ModelNames.of(grid.model)} · ${when.toString().substring(0, 16)}';
  }

  static List<MixDraftInput> unavailable(Map result, MixDraftGrid grid) {
    final rows = result['rows'];
    if (result['status'] != 'unavailable' ||
        result['capture_id'] != null ||
        result['fader_intervals'] is! int ||
        result['fader_intervals'] != grid.intervals ||
        rows is! List ||
        rows.length != grid.keys.length) {
      return const [];
    }
    final blocked = <MixDraftInput>[];
    for (var i = 0; i < rows.length; i++) {
      final row = rows[i], key = grid.keys[i];
      if (row is! Map || row['key'] != key || row.length != 2) return const [];
      final reason = _reason(row['blocked']);
      if (reason == null) return const [];
      blocked.add(MixDraftInput._(key, '', '', reason, null, null, null, null));
    }
    return List.unmodifiable(blocked);
  }

  static MixDraft? read(Map result, MixDraftGrid grid) {
    final id = _text(result['capture_id']), rows = result['rows'];
    if (id == null ||
        grid.transferable &&
            (result['rebase_version'] is! int ||
                result['rebase_version'] != 1 ||
                result['truncate_scale_bits'] is! int ||
                result['truncate_scale_bits'] != grid.scaleBits) ||
        result['status'] != 'captured' ||
        result['fader_intervals'] is! int ||
        result['fader_intervals'] != grid.intervals ||
        rows is! List ||
        rows.length != grid.keys.length) {
      return null;
    }
    final inputs = <MixDraftInput>[];
    for (var i = 0; i < rows.length; i++) {
      final row = rows[i], key = grid.keys[i];
      if (row is! Map || row['key'] != key) return null;
      if (row.containsKey('blocked')) {
        final blocked = _reason(row['blocked']);
        if (blocked == null || row.length != 2) return null;
        inputs.add(
          MixDraftInput._(key, '', '', blocked, null, null, null, null),
        );
        continue;
      }
      final name = _text(row['name'], empty: true),
          source = _text(row['source']),
          level = row['fader'],
          muted = row['mute'];
      if (name == null ||
          source == null ||
          muted is! bool ||
          level is! Map ||
          _text(level['label']) == null) {
        return null;
      }
      final tick = grid.tick(level['value']);
      if (tick == null) return null;
      inputs.add(
        MixDraftInput._(
          key,
          name,
          source,
          null,
          tick,
          tick,
          muted,
          muted,
          _text(row['source_witness']),
        ),
      );
    }
    return inputs.every((r) => r.blocked != null)
        ? null
        : MixDraft._(grid, id, inputs, DateTime.now().millisecondsSinceEpoch);
  }

  MixDraft edit(String key, {int? tick, bool? muted, bool reset = false}) {
    final i = rows.indexWhere((row) => row.key == key);
    if (i < 0 || tick != null && !grid.valid(tick)) return this;
    final row = rows[i];
    final nextTick = reset ? row.originalTick : tick ?? row.tick;
    final nextMute = reset ? row.originalMuted : muted ?? row.muted;
    if (row.blocked != null || nextTick == row.tick && nextMute == row.muted) {
      return this;
    }
    final copy = rows.toList();
    copy[i] = MixDraftInput._(
      key,
      row.name,
      row.source,
      null,
      row.originalTick,
      nextTick,
      row.originalMuted,
      nextMute,
      row.sourceWitness,
    );
    return MixDraft._(grid, captureId, copy, capturedAt);
  }

  late final Map<_Field, (Object, Object)> _edits = Map.unmodifiable({
    for (final r in rows) ...{
      if (r.levelChanged)
        (r.key, MixDraftField.fader): (r.originalTick!, r.tick!),
      if (r.muteChanged)
        (r.key, MixDraftField.mute): (r.originalMuted!, r.muted!),
    },
  });

  List<Map<String, Object>> edits() => [
    for (final e in _edits.entries)
      {
        'key': e.key.$1,
        'field': e.key.$2.name,
        'value': e.key.$2 == MixDraftField.fader
            ? (e.value.$2 as int) / intervals
            : e.value.$2,
      },
  ];
}

class MixDraftDifference {
  final String key;
  final MixDraftField field;
  final MixDraftDifferenceStatus status;
  final String? baseline, live, reason;
  final String desired;
  const MixDraftDifference._(
    this.key,
    this.field,
    this.status,
    this.baseline,
    this.live,
    this.desired,
    this.reason,
  );
}

class MixDraftReview {
  final MixDraft draft;
  final String? reviewId;
  final int validForMs;
  final List<MixDraftDifference> rows;
  final Set<String> selectable;
  MixDraftReview._(
    this.draft,
    this.reviewId,
    this.validForMs,
    List<MixDraftDifference> rows,
    Set<String> selectable,
  ) : rows = List.unmodifiable(rows),
      selectable = Set.unmodifiable(selectable);

  static MixDraftReview? read(Map result, MixDraft draft) {
    final rows = result['rows'],
        id = result['review_id'],
        duration = result['valid_for_ms'];
    if (result['status'] != 'compared' ||
        result['capture_id'] != draft.captureId ||
        result['fader_intervals'] is! int ||
        result['fader_intervals'] != draft.intervals ||
        rows is! List ||
        rows.isEmpty ||
        rows.length != draft.changes ||
        (id != null &&
            (_text(id) == null ||
                duration is! int ||
                duration <= 0 ||
                duration > 30000)) ||
        id == null && duration != null) {
      return null;
    }
    final changes = <MixDraftDifference>[],
        seen = <_Field>{},
        selectable = <String>{};
    for (final raw in rows) {
      if (raw is! Map) return null;
      final key = _text(raw['key']),
          field = _enum(MixDraftField.values, raw['field']),
          status = _enum(MixDraftDifferenceStatus.values, raw['status']);
      if (key == null ||
          field == null ||
          status == null ||
          !seen.add((key, field))) {
        return null;
      }
      final edit = draft._edits[(key, field)];
      if (edit == null) return null;
      (Object, String)? read(Object? v) {
        if (field == MixDraftField.mute) {
          return v is bool ? (v, v ? 'Muted' : 'Open') : null;
        }
        if (v is! Map) return null;
        final tick = draft.grid.tick(v['value']), label = _text(v['label']);
        return tick == null || label == null ? null : (tick, label);
      }

      final base = read(raw['baseline']),
          live = read(raw['live']),
          desired = read(raw['desired']);
      if (base == null ||
          desired == null ||
          base.$1 != edit.$1 ||
          desired.$1 != edit.$2) {
        return null;
      }
      final blocked = status == MixDraftDifferenceStatus.blocked;
      final reason = _reason(raw['reason']);
      if (blocked
          ? (id != null || reason == null || raw['live'] != null)
          : live == null) {
        return null;
      }
      switch (status) {
        case MixDraftDifferenceStatus.proposed:
          if (live?.$1 != base.$1) return null;
          if (id != null) selectable.add(key);
        case MixDraftDifferenceStatus.matched:
          if (live?.$1 != desired.$1) return null;
        case MixDraftDifferenceStatus.conflict:
          if (id != null || live?.$1 == desired.$1) return null;
        case MixDraftDifferenceStatus.unchanged:
          return null; // Local commands contain only changed controls.
        case MixDraftDifferenceStatus.blocked:
          break;
      }
      changes.add(
        MixDraftDifference._(
          key,
          field,
          status,
          base.$2,
          live?.$2,
          desired.$2,
          reason,
        ),
      );
    }
    if (id != null && selectable.isEmpty) return null;
    return MixDraftReview._(
      draft,
      id as String?,
      duration as int? ?? 0,
      changes,
      selectable,
    );
  }

  List<Map<String, String>> selection(Set<String> keys) => [
    for (final row in rows)
      if (row.status == MixDraftDifferenceStatus.proposed &&
          keys.contains(row.key))
        {'key': row.key, 'field': row.field.name},
  ];
}

class MixDraftReceipt {
  final String key;
  final MixDraftField field;
  final MixDraftReceiptStatus status;
  final String? reason;
  const MixDraftReceipt._(this.key, this.field, this.status, this.reason);
}

class MixDraftProgress {
  final MixDraftApplyStatus status;
  final int verified;
  final List<MixDraftReceipt> rows;
  const MixDraftProgress._(this.status, this.verified, this.rows);
  static const uncertain = MixDraftProgress._(
    MixDraftApplyStatus.unconfirmed,
    0,
    [],
  );

  static MixDraftProgress read(
    Map result,
    MixDraftReview review,
    Set<String> keys,
  ) {
    final status = _enum(MixDraftApplyStatus.values, result['status']);
    if (review.reviewId == null ||
        keys.isEmpty ||
        !review.selectable.containsAll(keys) ||
        result['capture_id'] != review.draft.captureId ||
        result['review_id'] != review.reviewId ||
        status == null) {
      return uncertain;
    }
    final expected = <_Field>{
      for (final r in review.rows)
        if (keys.contains(r.key) &&
            r.status == MixDraftDifferenceStatus.proposed)
          (r.key, r.field),
    };
    final rows = result['rows'], count = result['verified'];
    if (rows == null &&
        count == null &&
        (status == MixDraftApplyStatus.expired ||
            status == MixDraftApplyStatus.rejected)) {
      return MixDraftProgress._(status, 0, const []);
    }
    if (rows is! List || rows.length != expected.length || count is! int) {
      return uncertain;
    }
    final receipts = <MixDraftReceipt>[], seen = <_Field>{};
    var verified = 0, uncertainRows = 0;
    for (final row in rows) {
      if (row is! Map) return uncertain;
      final key = _text(row['key']),
          field = _enum(MixDraftField.values, row['field']),
          receipt = _enum(MixDraftReceiptStatus.values, row['status']);
      if (key == null ||
          field == null ||
          receipt == null ||
          !seen.add((key, field))) {
        return uncertain;
      }
      if (receipt == MixDraftReceiptStatus.verified) verified++;
      if (receipt == MixDraftReceiptStatus.unconfirmed) uncertainRows++;
      receipts.add(
        MixDraftReceipt._(key, field, receipt, _reason(row['reason'])),
      );
    }
    if (!setEquals(expected, seen) ||
        verified != count ||
        (status == MixDraftApplyStatus.applied) !=
            (verified == expected.length) ||
        (status == MixDraftApplyStatus.unconfirmed) != (uncertainRows > 0) ||
        status == MixDraftApplyStatus.partial && count == 0 ||
        (status == MixDraftApplyStatus.expired ||
                status == MixDraftApplyStatus.rejected) &&
            count != 0) {
      return uncertain;
    }
    return MixDraftProgress._(status, verified, List.unmodifiable(receipts));
  }
}
