part of 'mix_draft.dart';

Map<String, Object?> _origin(MixDraftInput row) => {
  'key': row.key,
  if (row.blocked case final blocked?)
    'blocked': blocked
  else ...{
    'name': row.name,
    'source': row.source,
    'source_witness': row.sourceWitness,
    'original_tick': row.originalTick,
    'original_mute': row.originalMuted,
    'tick': row.tick,
    'mute': row.muted,
  },
};

/// Persistence contains values only. No capture, permission, selection,
/// request, endpoint, receipt or live revision survives a restart.
extension MixDraftDocument on MixDraft {
  bool compatibleWith(MixDraftGrid next) =>
      grid.transferable &&
      next.transferable &&
      grid.driver == next.driver &&
      grid.model == next.model &&
      grid._law.id == next._law.id &&
      grid.scaleBits == next.scaleBits &&
      grid.intervals == next.intervals &&
      listEquals(grid.keys, next.keys);

  Map<String, Object> _format() => {
    'version': 1,
    'driver': grid.driver,
    'fader_intervals': grid.intervals,
    'truncate_scale_bits': grid.scaleBits,
  };

  Map<String, Object> rebaseReference() => {
    ..._format(),
    'targets': grid.keys,
    'rows': [
      for (final row in rows)
        if (row.changed) _origin(row),
    ],
  };

  Map<String, Object> detachedDocument() {
    if (!grid.transferable) throw StateError('This draft has no confirmed source.');
    return {
      ..._format(),
      'law': grid._law.id,
      'model': grid.model,
      'captured_at': capturedAt,
      'rows': rows.map(_origin).toList(growable: false),
    };
  }

  static MixDraft? restore(Object? raw) {
    if (raw is! Map ||
        raw.length != 8 ||
        raw['version'] is! int ||
        raw['version'] != 1) {
      return null;
    }
    final driver = _text(raw['driver']), model = _text(raw['model']);
    final law = lawForDriver(driver);
    final bits = raw['truncate_scale_bits'], when = raw['captured_at'];
    final items = raw['rows'];
    if (driver == null ||
        model == null ||
        law == null ||
        raw['law'] != law.id ||
        bits is! int ||
        bits < 0 ||
        bits > 0xffffffff ||
        when is! int ||
        when <= 0 ||
        when > 253402214400000 ||
        items is! List ||
        items.isEmpty ||
        items.length > 256) {
      return null;
    }
    final quantization = FaderQuantization.fromRule({
      'intervals': raw['fader_intervals'],
      if (bits == 0)
        'nearest': true
      else
        'truncate_scale': (Uint32List(
          1,
        )..[0] = bits).buffer.asFloat32List().single,
    });
    if (quantization == null || quantization.truncateScaleBits != bits) {
      return null;
    }
    final keys = <String>[];
    for (final item in items) {
      final key = item is Map ? _text(item['key']) : null;
      if (key == null || keys.contains(key)) return null;
      keys.add(key);
    }
    final grid = MixDraftGrid._(quantization, law, keys, driver, model, true);
    final rows = <MixDraftInput>[];
    for (var i = 0; i < items.length; i++) {
      final row = items[i] as Map, key = keys[i];
      if (row.containsKey('blocked')) {
        final reason = _reason(row['blocked']);
        if (reason == null || row.length != 2) return null;
        rows.add(MixDraftInput._(key, '', '', reason, null, null, null, null));
        continue;
      }
      final name = _text(row['name'], empty: true);
      final source = _text(row['source']),
          witness = _text(row['source_witness']);
      final original = row['original_tick'], tick = row['tick'];
      final originalMute = row['original_mute'], mute = row['mute'];
      if (row.length != 8 ||
          !row.containsKey('source_witness') ||
          row['source_witness'] != null && witness == null ||
          name == null ||
          source == null ||
          original is! int ||
          !grid.valid(original) ||
          tick is! int ||
          !grid.valid(tick) ||
          originalMute is! bool ||
          mute is! bool) {
        return null;
      }
      rows.add(
        MixDraftInput._(
          key,
          name,
          source,
          null,
          original,
          tick,
          originalMute,
          mute,
          witness,
        ),
      );
    }
    return rows.every((row) => row.blocked != null)
        ? null
        : MixDraft._(grid, '', rows, when);
  }
}

class MixDraftRebaseRow {
  final String key, name, baseline, desired;
  final String? live, reason;
  final MixDraftDifferenceStatus status;
  const MixDraftRebaseRow._(
    this.key,
    this.name,
    this.status,
    this.baseline,
    this.live,
    this.desired,
    this.reason,
  );
}

/// A read-only comparison. Acceptance keeps only a fresh capture and local
/// changes. The operator must still compare, select and apply separately.
class MixDraftRebase {
  final String sourceLabel, destinationLabel;
  final List<MixDraftRebaseRow> rows;
  final MixDraft _original;
  final MixDraft? _candidate;
  bool get canAccept => _candidate != null;
  MixDraftRebase._(
    this._original,
    this._candidate,
    this.destinationLabel,
    List<MixDraftRebaseRow> changes,
  ) : sourceLabel = _original.sourceLabel,
      rows = List.unmodifiable(changes);

  MixDraft? accept(MixDraft current) =>
      identical(current, _original) ? _candidate : null;

  static MixDraftRebase? read(
    Map result,
    MixDraft old,
    MixDraftGrid grid,
    String destination,
  ) {
    final entries = result['rebase'];
    final edited = old.rows.where((r) => r.changed).toList(growable: false);
    final clean = result['status'] == 'captured';
    if (!old.compatibleWith(grid) ||
        edited.isEmpty ||
        result['review_id'] != null ||
        entries is! List ||
        entries.length != edited.length ||
        !clean &&
            (result['status'] != 'conflicts' || result['capture_id'] != null)) {
      return null;
    }
    var candidate = clean ? MixDraft.read(result, grid) : null;
    if (clean && (candidate == null || candidate.captureId == old.captureId)) {
      return null;
    }
    final changes = <MixDraftRebaseRow>[];
    var blocked = false;
    String pair(int tick, bool mute) =>
        '${grid.labelAt(tick)} · ${mute ? "Mute" : "On"}';
    for (var i = 0; i < edited.length; i++) {
      final row = edited[i], value = entries[i];
      if (value is! Map || value['key'] != row.key) return null;
      final status = _enum(MixDraftDifferenceStatus.values, value['status']);
      final original = (row.originalTick!, row.originalMuted!);
      final desired = (row.tick!, row.muted!);
      final reason = _reason(value['reason']);
      String? label;
      if (status == null) return null;
      if (status == MixDraftDifferenceStatus.blocked) {
        if (reason == null || value['live'] != null) return null;
        blocked = true;
      } else {
        final live = value['live'];
        if (live is! Map ||
            row.sourceWitness == null ||
            value['reason'] != null) {
          return null;
        }
        final tick = grid.tick(live['fader']), muted = live['mute'];
        if (tick == null || muted is! bool) return null;
        final expected = (tick, muted) == original
            ? MixDraftDifferenceStatus.proposed
            : (tick, muted) == desired
            ? MixDraftDifferenceStatus.matched
            : MixDraftDifferenceStatus.conflict;
        if (status != expected) return null;
        if (status == MixDraftDifferenceStatus.conflict) blocked = true;
        label = pair(tick, muted);
        if (candidate != null) {
          final fresh = candidate.rows.firstWhere((r) => r.key == row.key);
          if (fresh.blocked != null ||
              fresh.name != row.name ||
              fresh.source != row.source ||
              fresh.sourceWitness != row.sourceWitness ||
              fresh.originalTick != tick ||
              fresh.originalMuted != muted) {
            return null;
          }
          candidate = candidate.edit(row.key, tick: row.tick, muted: row.muted);
        }
      }
      changes.add(
        MixDraftRebaseRow._(
          row.key,
          row.name,
          status,
          pair(original.$1, original.$2),
          label,
          pair(desired.$1, desired.$2),
          reason,
        ),
      );
    }
    return blocked == clean
        ? null
        : MixDraftRebase._(old, candidate, destination, changes);
  }
}
