part of 'local_group.dart';

extension GroupThreshold on DynKind {
  String get thresholdField => '${name}_thr';
  String get thresholdLabel => switch (this) {
    DynKind.comp => 'Compressor',
    DynKind.gate => 'Gate',
  };
}

/// A temporary selection uses the main group editor's exact ordered keys.
/// Neither a saved group nor a draft carries a threshold or write permit.
class ProcessorGroupOptions {
  final LocalGroupMenu menu;
  final List<String> keys;
  final Map<DynKind, ParameterGrid> fields;
  ProcessorGroupOptions(
    this.menu,
    List<String> keys,
    Map<DynKind, ParameterGrid> fields,
  ) : keys = List.unmodifiable(keys),
      fields = Map.unmodifiable(fields);
}

class ProcessorGroupCapture {
  final ProcessorGroupOptions options;
  final DynKind kind;
  final List<double> before, deltas;
  final Future<void> expired;
  const ProcessorGroupCapture._(
    this.options,
    this.kind,
    this.before,
    this.deltas,
    this.expired,
  );

  factory ProcessorGroupCapture.parse(
    ProcessorGroupOptions options,
    DynKind kind,
    Map result,
    Future<void> expired,
  ) {
    const bad = LocalGroupException('Check the input settings');
    final grid = options.fields[kind],
        members = result['members'],
        offsets = result['deltas_db'];
    if (grid == null ||
        result['status'] != 'captured' ||
        result['field'] != kind.thresholdField ||
        members is! List ||
        members.length != options.keys.length ||
        offsets is! List ||
        offsets.isEmpty ||
        offsets.length > grid.intervals) {
      throw bad;
    }
    final before = <double>[], deltas = <double>[];
    for (var i = 0; i < members.length; i++) {
      final row = members[i];
      if (row is! Map || row['key'] != options.keys[i]) throw bad;
      final level = row['before_db'];
      if (level is! num || !grid.includes(level.toDouble())) throw bad;
      before.add(level.toDouble());
    }
    for (final value in offsets) {
      if (value is! num ||
          !value.isFinite ||
          value == 0 ||
          (deltas.isNotEmpty && value <= deltas.last)) {
        throw bad;
      }
      final delta = value.toDouble();
      if (before.any(
        (db) =>
            db + delta == db ||
            db + delta < grid.min ||
            db + delta > grid.max ||
            !grid.includes(db + delta),
      )) {
        throw bad;
      }
      deltas.add(delta);
    }
    return ProcessorGroupCapture._(
      options,
      kind,
      List.unmodifiable(before),
      List.unmodifiable(deltas),
      expired,
    );
  }
}

enum ProcessorGroupOutcome { verified, partial, uncertain, rejected }

/// A prefix of the submitted order is confirmed. A pending member is
/// uncertain, and no later member may be presented as having moved.
class ProcessorGroupReceipt {
  final ProcessorGroupOutcome outcome;
  final int confirmed;
  final String? pending;
  const ProcessorGroupReceipt._(this.outcome, this.confirmed, this.pending);

  factory ProcessorGroupReceipt.parse(
    ProcessorGroupCapture review,
    double delta,
    Map result,
  ) {
    const bad = LocalGroupException('Check the affected inputs');
    final outcome = ProcessorGroupOutcome.values
        .where((v) => v.name == result['status'])
        .singleOrNull;
    final rows = result['receipts'],
        keys = review.options.keys,
        pending = result['pending'];
    if (outcome == null ||
        rows is! List ||
        rows.length > keys.length ||
        (outcome == ProcessorGroupOutcome.verified &&
            rows.length != keys.length) ||
        (outcome == ProcessorGroupOutcome.partial && rows.isEmpty) ||
        (outcome == ProcessorGroupOutcome.rejected && rows.isNotEmpty) ||
        (outcome == ProcessorGroupOutcome.uncertain
            ? rows.length == keys.length || pending != keys[rows.length]
            : pending != null)) {
      throw bad;
    }
    for (var i = 0; i < rows.length; i++) {
      final row = rows[i];
      if (row is! Map ||
          row['key'] != keys[i] ||
          row['field'] != review.kind.thresholdField ||
          row['before_db'] != review.before[i] ||
          row['after_db'] != review.before[i] + delta) {
        throw bad;
      }
    }
    return ProcessorGroupReceipt._(outcome, rows.length, pending as String?);
  }
}

abstract interface class ProcessorGroupStore {
  /// What [unavailable] answers where the mixer has none to move together.
  static const none = 'Thresholds unavailable';

  String? unavailable(LocalGroupMenu menu, List<String> keys);
  Future<ProcessorGroupOptions> inspect(LocalGroupMenu menu, List<String> keys);
  Future<ProcessorGroupCapture> capture(
    ProcessorGroupOptions options,
    DynKind kind,
  );
  bool current(ProcessorGroupCapture review);
  Future<ProcessorGroupReceipt> apply(
    ProcessorGroupCapture review,
    double delta,
  );
  void close(LocalGroupMenu menu);
}
