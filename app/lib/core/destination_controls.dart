import 'dart:convert';
import 'dart:typed_data';

import 'strip_name.dart';

/// A provider-owned control shared by all sends feeding one destination.
/// IDs and choices stay opaque to screens; values retain provider units.
class DestinationChoiceVm {
  final double value;
  final String label;
  const DestinationChoiceVm(this.value, this.label);

  @override
  bool operator ==(Object other) =>
      other is DestinationChoiceVm &&
      value == other.value &&
      label == other.label;
  @override
  int get hashCode => Object.hash(value, label);
}

class DestinationControlVm {
  final int epoch;
  final int? revision;
  final int? generation;
  final bool preset;
  final bool readOnly;
  // Preserve unmodeled fields and numeric wire types in the exact guard.
  // A preset caller can edit its own copy without changing the live row.
  final Map<String, dynamic> _descriptor;
  Map<String, dynamic> get descriptor => _copyDescriptor(_descriptor);

  static Map<String, dynamic> _copyDescriptor(Map source) => {
        for (final key in source.keys) key as String: _copyValue(source[key]),
      };

  static Object? _copyValue(Object? value) {
    if (value is Map) return _copyDescriptor(value);
    if (value is List) return value.map(_copyValue).toList();
    return value;
  }

  bool matchesDescriptor(int nextEpoch, Map data) =>
      epoch == nextEpoch && _sameValue(_descriptor, data);

  static bool _sameValue(Object? a, Object? b) {
    if (identical(a, b)) return true;
    if (a is Map && b is Map) {
      if (a.length != b.length) return false;
      for (final key in a.keys) {
        if (!b.containsKey(key) || !_sameValue(a[key], b[key])) return false;
      }
      return true;
    }
    if (a is List && b is List) {
      if (a.length != b.length) return false;
      for (var i = 0; i < a.length; i++) {
        if (!_sameValue(a[i], b[i])) return false;
      }
      return true;
    }
    return a.runtimeType == b.runtimeType && a == b;
  }

  /// Whether [other] is this control at another moment, perhaps with another
  /// value. An effect that was exchanged has other controls.
  bool sameSetting(DestinationControlVm other) =>
      epoch == other.epoch &&
      generation == other.generation &&
      target == other.target &&
      surface == other.surface &&
      id == other.id &&
      label == other.label &&
      min == other.min &&
      max == other.max &&
      unit == other.unit &&
      choices.length == other.choices.length &&
      choices.every((choice) => other.allowsValue(choice.value));

  final String target;
  final List<String> members;
  final String targetLabel;
  final String? targetName;
  final int? sendSlot;
  final String surface;
  final String description;
  final String id;
  final String label;
  final bool tapTempo;

  /// Explicit provider opt-in; IDs/binary choices alone imply no gesture.
  final bool talkbackGesture;
  final List<DestinationChoiceVm> choices;
  /// Exact positions and display labels within a stepped numeric range.
  final List<DestinationChoiceVm> positions;
  final double? min;
  final double? max;
  final String unit;
  final int decimals;
  final double? step;
  final double? value;
  final String? authority;

  const DestinationControlVm._(
      this.epoch,
      this.revision,
      this.generation,
      this.preset,
      this.readOnly,
      this._descriptor,
      this.target,
      this.members,
      this.targetLabel,
      this.targetName,
      this.sendSlot,
      this.surface,
      this.description,
      this.id,
      this.label,
      this.tapTempo,
      this.talkbackGesture,
      this.choices,
      this.positions,
      this.min,
      this.max,
      this.unit,
      this.decimals,
      this.step,
      this.value,
      this.authority);

  String? get dependencyId =>
      (_descriptor['active_when'] as Map?)?['control'] as String?;

  /// Null means an invalid or unknown dependency, never an inactive field.
  /// Proposals must name the dependency explicitly to discard legacy values.
  bool? activeIn(
    Iterable<DestinationControlVm> controls, {
    Map<String, double>? proposal,
  }) {
    final condition = _descriptor['active_when'];
    if (condition == null) return true;
    final parents = controls
        .where(
          (c) =>
              c.target == target &&
              c.surface == surface &&
              c.id == dependencyId,
        )
        .toList();
    if (parents.length != 1) return null;
    final parent = parents.single;
    final values = (condition['values'] as List).cast<num>();
    if (parent.id == id ||
        parent.dependencyId != null ||
        parent.readOnly ||
        parent.choices.isEmpty ||
        values.any((v) => !parent.allowsValue(v.toDouble()))) {
      return null;
    }
    final current = proposal == null ? parent.value : proposal[parent.id];
    if (current == null ||
        !parent.allowsValue(current) ||
        (proposal == null && parent.authority != 'verified')) {
      return null;
    }
    return values.contains(current);
  }

  bool get guardedMuteGroup =>
      surface == 'mute_group' &&
      (id == 'mute' || id == 'member_mute') &&
      generation != null &&
      revision != null &&
      !preset &&
      choices.length == 2 &&
      allowsValue(0) &&
      allowsValue(1);
  bool get targetSolo => surface == 'solo';
  // The engine turns it off when the client that turned it on is gone.
  bool get endsWithApp => _descriptor['gesture'] == 'signal';
  // Writing 1 does it. There is no state to show.
  bool get isPress => _descriptor['gesture'] == 'press' && allowsValue(1);
  // Activation and source assignment are independent. Neither the option
  // text nor the size of a choice list can opt into a switch or a pair.
  bool get insertPower =>
      _descriptor['gesture'] == 'insert_power' &&
      generation != null &&
      revision != null &&
      choices.length == 2 &&
      allowsValue(0) &&
      allowsValue(1);
  bool get insertSource =>
      _descriptor['gesture'] == 'insert_source' ||
      _descriptor['gesture'] == 'insert_source_pairs';
  bool get pairedSourceChoices =>
      _descriptor['gesture'] == 'insert_source_pairs' &&
      choices.length > 2 &&
      choices.length.isOdd;
  bool get pairedTapChoices =>
      _descriptor['gesture'] == 'tap_mute_pairs' &&
      min == null &&
      choices.length >= 2 &&
      choices.any((choice) => choice.value == value);

  bool get guardedSolo =>
      (switch ((surface, id)) {
        ('manual_solo', 'solo') || ('solo_release', 'release_solo') =>
          members.contains(target),
        ('solo_clear', 'clear_solos') => true,
        _ => false,
      }) &&
      generation != null &&
      revision != null &&
      !preset &&
      members.isNotEmpty &&
      choices.isNotEmpty &&
      choices.every((choice) => choice.value == 0 || choice.value == 1) &&
      min == null;
  bool get exclusiveSolo =>
      surface == 'exclusive_solo' &&
      id == 'exclusive_solo' &&
      generation != null &&
      revision != null &&
      !preset &&
      members.contains(target) &&
      choices.length == 2 &&
      allowsValue(0) &&
      allowsValue(1);
  bool get keyListen =>
      surface == 'key_listen' &&
      (id == 'gate_key_listen' || id == 'comp_key_listen') &&
      generation != null && revision != null &&
      !preset && members.contains(target) &&
      choices.length == 2 && allowsValue(0) && allowsValue(1);

  /// Native VCA and FX-return identities also respect existing strip aliases.
  bool soloScopeAllowed(
          bool familyAllowed, bool Function(String) targetAllowed) =>
      targetSolo &&
      familyAllowed &&
      members.isNotEmpty &&
      members.every((target) =>
          targetAllowed(target) &&
          (!target.startsWith('return/') ||
              targetAllowed(target.replaceFirst('return/', 'ret/'))) &&
          (!target.startsWith('vca/') ||
              targetAllowed(target.replaceFirst('vca/', 'dca/'))) &&
          (id != 'return_solo' ||
              targetAllowed(target.replaceFirst('fx/', 'fxret/'))));

  String get destinationName => targetName == null ||
          targetName!.isEmpty ||
          sameStripName(targetName!, targetLabel)
      ? targetLabel
      : '$targetLabel, $targetName';
  String? get valueLabel {
    if (positions.isNotEmpty) {
      return positions.where((p) => p.value == value).singleOrNull?.label;
    }
    for (final choice in choices) {
      if (choice.value == value) return choice.label;
    }
    if (value != null && numeric && allowsValue(value!)) {
      return '${value!.toStringAsFixed(decimals)}${unit.isEmpty ? '' : ' $unit'}';
    }
    return null;
  }

  bool get numeric => min != null && max != null;

  /// Off is 0 and on is 1. A choice between two values is not a switch.
  bool get isSwitch =>
      !numeric &&
      const {'mute', 'on'}.contains(_descriptor['switch']) &&
      choices.length == 2 &&
      choices.first.value == 0 &&
      choices.last.value == 1;

  /// Off and on by its own words, also where the mixer does not call it a
  /// switch.
  bool get isOffOn =>
      isSwitch ||
      !numeric &&
          choices.length == 2 &&
          choices.first.value == 0 &&
          choices.first.label.toLowerCase() == 'off' &&
          choices.last.value == 1 &&
          choices.last.label.toLowerCase() == 'on';

  /// On silences something.
  bool get isMute => isSwitch && _descriptor['switch'] == 'mute';

  bool get canTapTempo =>
      !readOnly &&
      tapTempo &&
      numeric &&
      const ['ms', 's', 'bpm'].contains(unit.toLowerCase());

  double? valueForTapPeriod(int microseconds) {
    if (!canTapTempo || microseconds <= 0) return null;
    final value = switch (unit.toLowerCase()) {
      'ms' => microseconds / 1000,
      's' => microseconds / 1000000,
      'bpm' => 60000000 / microseconds,
      _ => double.nan,
    };
// Native FX tap intervals pause above 1.5 times the maximum, then clamp.
    if (surface == 'fx') {
      if (value > max! * 1.5) return null;
      return wireValue(value.clamp(min!, max!));
    }
    return wireValue(value);
  }

  /// Exact value sent to the engine and expected back in its f32 receipt.
  /// Validate enum identity before rounding: a nearby number is not a choice.
  /// Numeric bounds are provider f32 values, so their displayed decimal
  /// endpoints (e.g. 115.850 m) remain enterable at the same wire precision.
  double? wireValue(double candidate) {
    if (!candidate.isFinite) return null;
    if (choices.isNotEmpty) {
      for (final choice in choices) {
        if (choice.value == candidate) return choice.value;
      }
      return null;
    }
    if (!numeric) return null;
    if (positions.isNotEmpty) {
      if (candidate < min! || candidate > max!) return null;
      final i = ((candidate - min!) / step!).round();
      return i < positions.length ? positions[i].value : null;
    }
    final candidateWire = Float32List.fromList([candidate]).first;
    if (!candidateWire.isFinite ||
        candidateWire < min! ||
        candidateWire > max!) {
      return null;
    }
    final quantized = step == null
        ? candidateWire
        : min! + ((candidateWire - min!) / step!).round() * step!;
    final wireValue = Float32List.fromList([quantized]).first;
    return wireValue.isFinite && wireValue >= min! && wireValue <= max!
        ? wireValue
        : null;
  }

  bool allowsValue(double candidate) {
    final normalized = wireValue(candidate);
    return normalized != null &&
        (step == null || (normalized - candidate).abs() < 1e-4);
  }

  bool get available => valueLabel != null && authority != null;

  static DestinationControlVm? fromJson(int epoch, Map data) {
    final target = data['target'];
    final targetLabel = data['target_label'];
    final id = data['id'];
    final label = data['label'];
    final rawChoices = data['choices'];
    final tapTempo = data['tap_tempo'];
    final condition = data['active_when'];
    if (condition != null) {
      if (condition is! Map ||
          condition.length != 2 ||
          condition['control'] is! String ||
          (condition['control'] as String).isEmpty ||
          condition['control'] == id ||
          condition['values'] is! List) {
        return null;
      }
      final values = condition['values'] as List;
      if (values.isEmpty ||
          values.any((v) => v is! num || !v.isFinite) ||
          values.toSet().length != values.length) {
        return null;
      }
    }
    final rawMembers = data['members'];
    if (data['surface'] == 'mute_group' &&
        (rawMembers is! List ||
            rawMembers.toSet().length != rawMembers.length ||
            rawMembers.any((m) => m is! String || m.isEmpty) ||
            data['preset'] != false)) {
      return null;
    }
    if (const {'manual_solo', 'solo_release', 'solo_clear'}
            .contains(data['surface']) &&
        (rawMembers is! List ||
            rawMembers.isEmpty ||
            rawMembers.toSet().length != rawMembers.length ||
            rawMembers.any((m) => m is! String || m.isEmpty) ||
            data['preset'] != false)) {
      return null;
    }
    if (data['surface'] == 'exclusive_solo' &&
        (rawMembers is! List ||
            rawMembers.isEmpty ||
            rawMembers.length > 2 ||
            rawMembers.toSet().length != rawMembers.length ||
            rawMembers.any((m) => m is! String || m.isEmpty) ||
            !rawMembers.contains(target) ||
            data['preset'] != false)) {
      return null;
    }
    if (data['scope'] != 'destination' ||
        target is! String ||
        target.isEmpty ||
        targetLabel is! String ||
        targetLabel.isEmpty ||
        id is! String ||
        id.isEmpty ||
        label is! String ||
        label.isEmpty ||
        rawChoices is! List ||
        (tapTempo != null && tapTempo is! bool) ||
        (data['read_only'] != null && data['read_only'] is! bool)) {
      return null;
    }
    final choices = <DestinationChoiceVm>[];
    for (final raw in rawChoices) {
      if (raw is! Map) return null;
      final value = raw['value'];
      final name = raw['label'];
      if (value is! num ||
          !value.isFinite ||
          name is! String ||
          name.isEmpty ||
          choices.any((choice) => choice.value == value)) {
        return null;
      }
      choices.add(DestinationChoiceVm(value.toDouble(), name));
    }
    final rawRange = data['range'];
    final positions = <DestinationChoiceVm>[];
    double? min;
    double? max;
    var unit = '';
    var decimals = 0;
    double? step;
    if (rawRange != null) {
      if (rawRange is! Map) return null;
      final low = rawRange['min'];
      final high = rawRange['max'];
      final digits = rawRange['decimals'];
      final rawStep = rawRange['step'];
      if (low is! num ||
          high is! num ||
          !low.isFinite ||
          !high.isFinite ||
          low >= high ||
          rawRange['unit'] is! String ||
          digits is! int ||
          digits < 0 ||
          digits > 6 ||
          choices.isNotEmpty ||
          (rawStep != null &&
              (rawStep is! num || !rawStep.isFinite || rawStep <= 0))) {
        return null;
      }
      min = low.toDouble();
      max = high.toDouble();
      unit = rawRange['unit'] as String;
      decimals = digits;
      step = rawStep is num ? rawStep.toDouble() : null;
      final stops = rawRange['positions'];
      if (stops != null) {
        if (step == null || stops is! List || stops.length < 2) return null;
        for (final stop in stops) {
          if (stop is! Map) return null;
          final value = stop['value'];
          final label = stop['label'];
          if (value is! num || !value.isFinite ||
              label is! String || label.isEmpty ||
              ((value - min) / step - positions.length).abs() > .0001) {
            return null;
          }
          positions.add(DestinationChoiceVm(value.toDouble(), label));
        }
        if (positions.first.value != min || positions.last.value != max) {
          return null;
        }
      }
    }
    if (choices.isEmpty && min == null) return null;
    final rawValue = data['value'];
    final rawAuthority = data['authority'];
    final authority = rawAuthority == 'verified' || rawAuthority == 'accepted'
        ? rawAuthority as String
        : null;
    final value = rawValue is num && rawValue.isFinite && authority != null
        ? rawValue.toDouble()
        : null;
    final send = data['send_slot'];
    return DestinationControlVm._(
        epoch,
        data['revision'] is int ? data['revision'] as int : null,
        data['generation'] is int ? data['generation'] as int : null,
        data['preset'] == true && data['read_only'] != true,
        data['read_only'] == true,
        _copyDescriptor(data),
        target,
        rawMembers is List
            ? List.unmodifiable(rawMembers.whereType<String>())
            : const [],
        targetLabel,
        data['target_name'] is String ? data['target_name'] as String : null,
        send is int && send > 0 ? send : null,
        data['surface'] is String ? data['surface'] as String : 'send',
        data['description'] is String
            ? data['description'] as String
            : 'Applies to every input feeding $targetLabel. Changing this can alter that mix.',
        id,
        label,
        tapTempo == true,
        data['gesture'] == 'talkback',
        List.unmodifiable(choices),
        List.unmodifiable(positions),
        min,
        max,
        unit,
        decimals,
        step,
        value,
        authority);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is DestinationControlVm &&
      epoch == other.epoch &&
      revision == other.revision &&
      generation == other.generation &&
      preset == other.preset &&
      readOnly == other.readOnly &&
      jsonEncode(_descriptor['active_when']) ==
          jsonEncode(other._descriptor['active_when']) &&
      target == other.target &&
      members.length == other.members.length &&
      Iterable.generate(members.length).every((i) => members[i] == other.members[i]) &&
      targetLabel == other.targetLabel &&
      targetName == other.targetName &&
      sendSlot == other.sendSlot &&
      surface == other.surface &&
      description == other.description &&
      id == other.id &&
      label == other.label &&
      tapTempo == other.tapTempo &&
      _descriptor['gesture'] == other._descriptor['gesture'] &&
      value == other.value &&
      authority == other.authority &&
      min == other.min &&
      max == other.max &&
      unit == other.unit &&
      decimals == other.decimals &&
      step == other.step &&
      positions.length == other.positions.length &&
      Iterable.generate(positions.length)
          .every((i) => positions[i] == other.positions[i]) &&
      choices.length == other.choices.length &&
      Iterable.generate(choices.length)
          .every((i) => choices[i] == other.choices[i]);
  @override
  int get hashCode => Object.hash(
      epoch,
      revision,
      generation,
      Object.hash(preset, readOnly, jsonEncode(_descriptor['active_when'])),
      target,
      targetLabel,
      targetName,
      sendSlot,
      surface,
      description,
      id,
      label,
      Object.hash(tapTempo, _descriptor['gesture']),
      value,
      authority,
      min,
      max,
      unit,
      Object.hash(decimals, step, Object.hashAll(positions)),
      Object.hash(Object.hashAll(choices), Object.hashAll(members)));
}

/// Receipt comes from a provider-held write lane after independent readback.
/// A later matching cache value cannot be substituted to infer ownership.
class DestinationEditResult {
  final String? error;
  final DestinationControlVm? applied;
  const DestinationEditResult(this.error, [this.applied]);
}

/// One audition can be active on the mixer. Only the exact independently
/// observed activation may be released, even when the page goes away.
abstract interface class KeyListenStore {
  DestinationControlVm? keyListenFor(String target, {required bool gate});
  bool destinationControlIsCurrent(DestinationControlVm control);
  Future<DestinationEditResult> setDestinationControlWithReceipt(
      DestinationControlVm control, double value);

  /// Tells when [control] stays on, after it was let go without an answer.
  /// With [again] it is held again.
  void followSwitch(DestinationControlVm control, {bool Function()? again});
}
