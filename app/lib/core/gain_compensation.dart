import 'package:flutter/foundation.dart';

import 'plain_error.dart';

enum GainPhase {
  reading,
  preview,
  applying,
  stopping,
  confirmed,
  refused,
  interrupted,
  uncertain,
  stale,
}

/// Provider-specified source dependency. It cannot authorize a setting change.
typedef GainSourceControl = ({
  String target,
  String surface,
  String id,
  double value,
  String reason,
});

GainSourceControl? _sourceControl(Object? raw) {
  if (raw is! Map) return null;
  final target = _text(raw['target']), surface = _text(raw['surface']);
  final id = _text(raw['id']), value = _number(raw['value']);
  final reason = switch (_text(raw['reason'])) {
    final said? => plainMessage(said),
    _ => null,
  };
  if (target == null ||
      surface == null ||
      id == null ||
      value == null ||
      reason == null ||
      reason.length > 56 ||
      reason.contains('\n') ||
      reason.contains('/')) {
    return null;
  }
  return (
    target: target,
    surface: surface,
    id: id,
    value: value,
    reason: reason,
  );
}

/// Candidate inputs only. The desk must still review the complete signal path.
@immutable
final class GainEligibility {
  final String field, sourceField;
  final Set<String> targets, sources;
  final GainSourceControl? sourceControl;
  final bool allMonitors;

  // The original input omits the selector, including on Stop. Additional
  // controls must be requested by the exact field from the descriptor.
  final String? selector;

  const GainEligibility._(
    this.field,
    this.sourceField,
    this.targets,
    this.sources,
    this.sourceControl,
    this.allMonitors,
    this.selector,
  );

  static GainEligibility? parse(Map result) => options(result).firstOrNull;

  static List<GainEligibility> options(Map result) {
    if (result['status'] != 'available') return const [];
    final keys = _keys(result['targets']);
    final extra = result.containsKey('alternatives')
        ? result['alternatives']
        : const [];
    if (keys == null || extra is! List || extra.length >= 512) return const [];
    final targets = Set<String>.unmodifiable(keys);
    final fields = <String>{};
    final sources = <(String, String)>{};
    final options = <GainEligibility>[];
    for (final item in [result['eligibility'], ...extra]) {
      final row = _parse(item, targets, explicit: options.isNotEmpty);
      if (row == null ||
          !fields.add(row.field) ||
          !row.sources.every((s) => sources.add((row.sourceField, s)))) {
        return const [];
      }
      options.add(row);
    }
    return List.unmodifiable(options);
  }

  static GainEligibility? _parse(
    Object? raw,
    Set<String> targets, {
    required bool explicit,
  }) {
    if (raw is! Map) return null;
    final field = _text(raw['field']), source = _text(raw['source_field']);
    // Empty when the mixer has no source of this kind, such as USB audio.
    final listed = raw['sources'];
    final sources = listed is List && listed.isEmpty
        ? const <String>[]
        : _keys(listed);
    final control = _sourceControl(raw['source_control']);
    if ((raw.containsKey('all_monitors') && raw['all_monitors'] is! bool) ||
        (raw.containsKey('source_control') && control == null) ||
        field == null ||
        source == null ||
        field == source ||
        sources == null) {
      return null;
    }
    return GainEligibility._(
      field,
      source,
      targets,
      Set.unmodifiable(sources),
      control,
      raw['all_monitors'] == true,
      explicit ? field : null,
    );
  }
}

String? _text(Object? raw) =>
    raw is String && raw.trim().isNotEmpty && raw.length <= 128 ? raw : null;

List<String>? _keys(Object? raw) {
  if (raw is! List ||
      raw.isEmpty ||
      raw.length > 512 ||
      raw.any((e) => _text(e) == null) ||
      raw.toSet().length != raw.length) {
    return null;
  }
  return List<String>.unmodifiable(raw);
}

double? _number(Object? raw) =>
    raw is num && raw.isFinite ? raw.toDouble() : null;

/// One monitor endpoint. A coupled destination has a single controlling level.
@immutable
final class GainMonitor {
  final String destination, destinationLabel, tap;
  final List<String> members, sendFields;
  final double sendDb;

  const GainMonitor._(
    this.destination,
    this.destinationLabel,
    this.tap,
    this.members,
    this.sendFields,
    this.sendDb,
  );

  static GainMonitor? _parse(Object? raw, String Function(List<String>) label) {
    if (raw is! Map) return null;
    final destination = _text(raw['destination']), tap = _text(raw['tap']);
    final members = _keys(raw['members']), sends = _keys(raw['send_fields']);
    final send = _number(raw['send_db']);
    if (tap == null ||
        destination == null ||
        members == null ||
        sends == null ||
        send == null ||
        members.first != destination ||
        members.length != sends.length) {
      return null;
    }
    return GainMonitor._(
      destination,
      label(members),
      tap,
      members,
      sends,
      send,
    );
  }

  bool _same(GainMonitor other) =>
      other.destination == destination &&
      other.tap == tap &&
      other.sendDb == sendDb &&
      listEquals(other.members, members) &&
      listEquals(other.sendFields, sendFields);
}

/// The input changes by the selected step. Every monitor moves by its inverse.
@immutable
final class GainPlan {
  final String source, field, inputLabel;
  // The original wire slot is shared by all provider-selected input levels.
  final double trimDb;
  double get inputDb => trimDb;
  final List<GainMonitor> monitors;
  final List<double> deltasDb;

  const GainPlan._(
    this.source,
    this.field,
    this.inputLabel,
    this.trimDb,
    this.monitors,
    this.deltasDb,
  );

  int get total => monitors.length + 1;

  // Single-monitor callers do not opt in to plans with multiple endpoints.
  String get destination => monitors.first.destination;
  String get destinationLabel => monitors.first.destinationLabel;
  String get tap => monitors.first.tap;
  List<String> get members => monitors.first.members;
  List<String> get sendFields => monitors.first.sendFields;
  double get sendDb => monitors.first.sendDb;

  static GainPlan? parse(
    Object? raw,
    String Function(List<String>) label, {
    bool allMonitors = false,
    String inputLabel = 'Input',
  }) {
    if (raw is! Map) return null;
    final source = _text(raw['source']), field = _text(raw['field']);
    final trim = _number(raw['trim_db']), values = raw['deltas_db'];
    final first = GainMonitor._parse(raw, label);
    if (source == null ||
        field == null ||
        trim == null ||
        first == null ||
        values is! List ||
        values.isEmpty ||
        values.length > 512) {
      return null;
    }
    final monitors = [first];
    if (raw.containsKey('additional_monitors')) {
      final extra = raw['additional_monitors'];
      if (!allMonitors ||
          extra is! List ||
          extra.isEmpty ||
          extra.length >= 512) {
        return null;
      }
      const keys = {'destination', 'members', 'send_fields', 'tap', 'send_db'};
      for (final row in extra) {
        if (row is! Map || !row.keys.every(keys.contains)) return null;
        final monitor = GainMonitor._parse(row, label);
        if (monitor == null) return null;
        monitors.add(monitor);
      }
    }
    final members = <String>{}, sends = {field};
    for (final monitor in monitors) {
      if (!monitor.members.every(members.add) ||
          members.length > 512 ||
          !monitor.sendFields.every(sends.add)) {
        return null;
      }
    }
    final steps = <double>[];
    for (final value in values) {
      final delta = _number(value);
      if (delta == null ||
          delta == 0 ||
          (steps.isNotEmpty && delta <= steps.last) ||
          !(trim + delta).isFinite ||
          monitors.any((m) => !(m.sendDb - delta).isFinite)) {
        return null;
      }
      steps.add(delta);
    }
    return GainPlan._(
      source,
      field,
      inputLabel,
      trim,
      List.unmodifiable(monitors),
      List.unmodifiable(steps),
    );
  }

  bool _samePlan(Object? raw) {
    final other = parse(raw, (_) => '', allMonitors: monitors.length > 1);
    return other != null &&
        other.field == field &&
        other.source == source &&
        other.trimDb == trimDb &&
        other.monitors.length == monitors.length &&
        monitors.indexed.every(
          (entry) => entry.$2._same(other.monitors[entry.$1]),
        ) &&
        listEquals(other.deltasDb, deltasDb);
  }
}

/// Only observed values appear in [trimDb] and [sendDb]. An accepted send,
/// a Stop acknowledgement and a lost connection are never confirmations.
@immutable
final class GainReview {
  final String key;
  final GainPhase phase;
  final GainPlan? plan;
  final String? message, pending;
  final double? deltaDb, trimDb, sendDb;
  double? get inputDb => trimDb;
  final int attempted, confirmed;
  final Map<String, double> _levels;

  double? sendDbFor(GainMonitor monitor) {
    final reviewed = plan;
    if (reviewed == null || !reviewed.monitors.contains(monitor)) return null;
    return reviewed.monitors.length == 1
        ? sendDb
        : _levels[monitor.destination];
  }

  const GainReview(
    this.key,
    this.phase, {
    this.message,
    this.plan,
    this.deltaDb,
    this.trimDb,
    this.sendDb,
    this.pending,
    this.attempted = 0,
    this.confirmed = 0,
    this._levels = const {},
  });

  bool get canApply => phase == GainPhase.preview && plan != null;
  bool get inFlight =>
      phase == GainPhase.applying || phase == GainPhase.stopping;

  /// All attenuations precede boosts. Partial progress only counts
  /// when it matches the original review, including the exact selected step.
  GainReview? receipt(Map result, String reason) {
    final before = plan, delta = deltaDb;
    final progress = result['progress'];
    if (!inFlight ||
        before == null ||
        delta == null ||
        !before.deltasDb.contains(delta) ||
        progress is! Map ||
        !progress.containsKey('trim_db') ||
        !progress.containsKey('send_db') ||
        !progress.containsKey('pending') ||
        result['delta_db'] != delta) {
      return null;
    }
    final attempts = progress['attempted'], read = progress['confirmed'];
    final unresolved = progress['pending'];
    if (attempts is! int ||
        read is! int ||
        attempts < 0 ||
        attempts > before.total ||
        read < 0 ||
        read > attempts ||
        attempts - read > 1) {
      return null;
    }
    final phase = switch (result['status']) {
      'confirmed' when read == before.total => GainPhase.confirmed,
      'interrupted' when attempts > 0 && read == attempts =>
        GainPhase.interrupted,
      'uncertain' when attempts == read + 1 => GainPhase.uncertain,
      'refused' when attempts == 0 => GainPhase.refused,
      _ => null,
    };
    if (phase == null ||
        ((attempts > 0 || result['preview'] != null) &&
            !before._samePlan(result['preview']))) {
      return null;
    }
    final inputPosition = delta < 0 ? 0 : before.monitors.length;
    final inputRead = read > inputPosition;
    final count = read - (inputRead ? 1 : 0);
    final missing = read == attempts
        ? null
        : read == inputPosition
        ? before.field
        : before.monitors[count].sendFields.first;
    final input = inputRead ? before.trimDb + delta : null;
    final send = count > 0 ? before.sendDb - delta : null;
    if (unresolved != missing ||
        progress['trim_db'] != input ||
        progress['send_db'] != send) {
      return null;
    }
    final levels = <String, double>{};
    if (before.monitors.length > 1 && count > 0) {
      final observed = progress['monitor_levels'];
      if (observed is! Map || observed.length != count) return null;
      for (final monitor in before.monitors.take(count)) {
        final level = _number(observed[monitor.destination]);
        if (level == null || level != monitor.sendDb - delta) return null;
        levels[monitor.destination] = level;
      }
    } else if (progress.containsKey('monitor_levels')) {
      return null;
    }
    return GainReview(
      key,
      phase,
      plan: before,
      deltaDb: delta,
      pending: missing,
      trimDb: input,
      sendDb: send,
      attempted: attempts,
      confirmed: read,
      levels: Map.unmodifiable(levels),
      message: phase == GainPhase.confirmed ? null : reason,
    );
  }
}

abstract interface class GainCompensationStore {
  String? get gainInputField;
  ValueListenable<GainReview?> get gainReview;
  bool openGainReview({bool allMonitors = false});
  void refreshGainReview(GainReview view);
  void applyGainReview(GainReview view, double deltaDb);
  void stopGainReview(GainReview view);
  void closeGainReview();
}
