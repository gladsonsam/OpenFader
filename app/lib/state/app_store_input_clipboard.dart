part of 'app_store.dart';

class _PresetRecall {
  _PresetRecall(this.target, this.generation,
      {this.processing = false, this.pair});
  final _PresetPair? pair;
  bool tracks(int channel) =>
      channel == target.channel || channel == pair?.channel;
  final Map<String, Object> peerObserved = {};
  Map<String, Object> valuesFor(int channel) =>
      channel == target.channel ? observed : peerObserved;
  final bool processing;
  String get processor => processing ? 'channel_processing' : target.kind.name;
  bool contains(String field) => processing
      ? channelProcessingField(field)
      : processorPresetField(target.kind, field) || switch (target.kind) {
          ProcessorPresetKind.eq => field == 'eq_on' || field == 'hpf_on' || RegExp(r'^eq[1-9]\d*_on$').hasMatch(field),
          ProcessorPresetKind.gate => field == 'gate_on' || field == 'gate_filter_on',
          ProcessorPresetKind.compressor => field == 'comp_on' || field == 'comp_filter_on',
          _ => false,
        };
  final ProcessorPresetTarget target;
  final int generation;
  final stopped = Completer<String>();
  final Map<String, Object> observed = {};
  _PresetExpectation? waiting;
  String? error;
  void stop(String message) {
    error ??= message;
    if (!stopped.isCompleted) stopped.complete(error!);
    waiting?.finish(error);
  }
}

class _PresetExpectation {
  _PresetExpectation(this.field, this.value, this.deadline);
  final String field;
  final Object value;
  final double deadline;
  final done = Completer<String?>();
  String? requestId;
  int? epoch;
  Map<String, dynamic>? snapshot;
  void finish(String? error) {
    if (!done.isCompleted) done.complete(error);
  }
}

// Input snapshots retain provider-specific primitive values and use the input
// recall plane. Output descriptor guards and clipboard remain independent.
extension _InputPresetGuards on _AppStorePresets {
  ProcessorPreset _captureInputProcessor(
    ProcessorPresetTarget target,
    String name,
  ) {
    final error =
        _presetReadyError(target) ?? validateProcessorPresetName(name);
    if (error != null) throw StateError(error);
    // Copy synchronously before the first await: neither I/O nor channel
    // navigation can substitute optimistic values or retarget this snapshot.
    final values = <String, Object>{};
    for (final field in _presetFields(target)) {
      final value = _maps.confirmed[target.channel]?[field];
      final invalid =
          _presetValueError(target, field, value, requireVerified: true);
      if (invalid != null) throw StateError(invalid);
      values[field] = value!;
    }
    final now = DateTime.now();
    return ProcessorPreset(
        id: '${now.microsecondsSinceEpoch}-${_presetId++}',
        name: name.trim(),
        driver: target.driver,
        family: target.family,
        kind: target.kind,
        values: values,
        createdAt: now,
        updatedAt: now);
  }

  String _inputFieldDomain(ProcessorPresetTarget target) => jsonEncode({
        for (final f in (_presetFields(target)..sort()))
          f: _presetPresentation(target, f, domain: true),
      });

  String? _inputClipboardReadyError(ProcessorPresetTarget target) {
    final error = _presetReadyError(target);
    if (error != null) return error;
    for (final field in _presetFields(target)) {
      final invalid = _presetValueError(
          target, field, _maps.confirmed[target.channel]?[field],
          requireVerified: true);
      if (invalid != null) return invalid;
    }
    return null;
  }

  String? _inputPresetProtection(ProcessorPresetTarget target) {
    final pair =
        engine.stereoPairs.where((p) => p.contains(target.channel)).firstOrNull;
    final reviewed = _presetPairs[target];
    for (final ch in pair ?? [target.channel]) {
      if (engine.locks.containsKey(ch)) {
        return 'This channel or its stereo partner is locked.';
      }
      if (_maps.pending.containsKey(ps.pendingKey(ch, 'link'))) {
        return 'Wait for stereo link changes to be confirmed.';
      }
      if (_presetFields(target).any((f) => !_accessParamAllowed(ch, f))) {
        return 'This processor or its stereo partner is limited on this device.';
      }
      if (pair != null) {
        final linked = engine.params[ch]?['link'];
        if (linked is! bool ||
            _presetVerifiedFields[ch]?.contains('link') != true) {
          return 'Checking stereo link…';
        }
        if (linked != (reviewed != null)) {
          return linked
              ? 'Linked presets unavailable. Check the pair.'
              : 'Input pair changed. Reopen presets.';
        }
      }
    }
    final key = engine.strips
        .where((s) => s.ch == target.channel)
        .firstOrNull
        ?.key;
    if (engine.destinationControls.any(
      (row) =>
          row.surface == 'bus_link' &&
          row.value == 1 &&
          row.members.contains(key),
    )) {
      return 'Unlink the bus pair before using presets.';
    }
    if (reviewed != null) {
      final current = _readPresetPair(target.channel, target.kind);
      if (current == null ||
          current.context != reviewed.context ||
          !setEquals(current.shared, reviewed.shared)) {
        return 'Input pair changed. Reopen presets.';
      }
    }
    return null;
  }

  void _observeInputPresetEvent(
    Map<String, dynamic> event,
    int channel,
    String field,
  ) {
    final value = event['type'] == 'param'
        ? event['value']
        : (event['values'] as Map?)?[field];
    for (final recall in _presetRecalls.values) {
      if (!recall.tracks(channel) ||
          !(field == 'link' || recall.contains(field))) {
        continue;
      }
      final observed = recall.valuesFor(channel);
      final previous = observed[field];
      if (previous != null && !ps.valuesEqual(previous, value)) {
        final waiting = recall.waiting;
        if (waiting == null ||
            waiting.field != field ||
            (channel != recall.target.channel &&
                recall.pair?.shared.contains(field) != true) ||
            !ps.valuesEqual(waiting.value, value)) {
          recall.stop(
            'Processor changed during recall. No further settings were sent; result uncertain.',
          );
        }
      }
      if (value != null) observed[field] = value;
    }
  }
}

extension _InputPresetLabels on _AppStoreContext {
  String _presetSettingLabel(String field) {
    final band = RegExp(r'^eq([1-9]\d*)_(freq|gain|q|type)$').firstMatch(field);
    if (band != null) {
      final parameter = switch (band[2]) {
        'freq' => 'frequency',
        'gain' => 'gain',
        'q' => 'Q',
        _ => 'shape',
      };
      return 'EQ band ${band[1]} $parameter';
    }
    if (field == 'eq_mode') return 'EQ mode';
    if (field == 'hpf_freq') return 'high-pass frequency';
    if (field == 'hpf_slope') return 'high-pass slope';
    final dynamics = RegExp(r'^(gate|comp)_(.+)$').firstMatch(field);
    if (dynamics != null) {
      final processor = dynamics[1] == 'gate' ? 'gate' : 'compressor';
      final setting = switch (dynamics[2]) {
        'thr' => 'threshold',
        'att' => 'attack',
        'rel' => 'release',
        'det' => 'detector',
        'env' => 'envelope',
        'key_src' => 'key source',
        'key_tap' => 'key tap',
        'filter_type' => 'filter shape',
        'filter_freq' => 'filter frequency',
        'filter_q' => 'filter Q',
        'auto' => 'automatic timing',
        _ => dynamics[2]!,
      };
      return '$processor $setting';
    }
    final label = engine.parameterMetadata[field]?['label'];
    if (label is String && label.isNotEmpty) return label;
    if (RegExp(r'^send(\d+)_(\w+)$').firstMatch(field) case final send?) {
      final slot = int.parse(send[1]!);
      final to = _sendDestination(slot);
      final strip = engine.strips
          .where((s) => s.key == (to?.$2 ?? to?.$1))
          .firstOrNull;
      final mix = strip?.shownName ?? 'mix $slot';
      return switch (send[2]) {
        'level' => 'send to $mix',
        'on' => 'mute to $mix',
        'tap' => 'send position to $mix',
        final other => '$other to $mix',
      };
    }
    return field.replaceAll('_', ' ');
  }
}
