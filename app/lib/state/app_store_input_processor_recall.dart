part of 'app_store.dart';

class _InputProcessorPlan {
  final ProcessorPresetTarget target;
  final ProcessorPreset preset;
  final bool clipboard;
  final Map<String, dynamic> snapshot;
  final List<String> changes;
  const _InputProcessorPlan(
    this.target,
    this.preset,
    this.clipboard,
    this.snapshot,
    this.changes,
  );
}

/// The change that was sent last and got no answer, or null.
(String, Object)? _unsureWrite(
  List<String> changes,
  Map<String, Object> values,
  int attempted,
  int answered,
) {
  if (attempted == answered) return null;
  final field = changes[answered];
  return (field, values[field]!);
}

extension _InputProcessorRecall on _AppStorePresets {
  int _presetFieldOrder(String field) {
    if (field.endsWith('_mode') || field == 'comp_auto') return 0;
    if (field.endsWith('_type') || field == 'hpf_slope') return 1;
    if (field.endsWith('_q')) return 3;
    return 2;
  }

  // Hold the local processor only for a read or an approved run. The user
  // can leave a review open without reserving either input indefinitely.
  _PresetRecall _beginInputProcessor(ProcessorPresetTarget target) {
    final unavailable = _presetReadyError(target);
    if (unavailable != null) throw StateError(unavailable);
    final pair = _presetPairs[target];
    final recall = _PresetRecall(target, _presetGeneration, pair: pair);
    _trackInputRecall(recall);
    return recall;
  }

  void _trackInputRecall(_PresetRecall recall) {
    final target = recall.target;
    final pair = recall.pair;
    for (final ch in [target.channel, if (pair != null) pair.channel]) {
      recall.valuesFor(ch).addAll({
        for (final entry in (_maps.confirmed[ch] ?? <String, Object>{}).entries)
          if (entry.key == 'link' || recall.contains(entry.key))
            entry.key: entry.value,
      });
      for (final field in engine.supportedParams) {
        if (recall.contains(field)) _coalescer.cancel('param:$ch:$field');
      }
    }
    _presetRecalls[(target.channel, target.kind)] = recall;
    _notifyPresetRecall();
  }

  void _endInputProcessor(_PresetRecall recall) {
    final slot = (recall.target.channel, recall.target.kind);
    if (identical(_presetRecalls[slot], recall)) _presetRecalls.remove(slot);
    if (!_presetDisposed) {
      _invalidateDerived();
      _notifyPresetRecall();
    }
  }

  Future<void> _checkProcessorSource(
    ProcessorPresetTarget target,
    ProcessorPreset source,
    bool clipboard,
  ) async {
    if (clipboard) {
      if (!identical(source, _inputClipboard) ||
          _inputClipboardDomain != _inputFieldDomain(target)) {
        throw StateError('Clipboard changed. Copy again.');
      }
    } else {
      final saved = await _findProcessorPreset(target, source.id);
      if (saved.updatedAt != source.updatedAt ||
          saved.name != source.name ||
          !mapEquals(saved.values, source.values)) {
        throw StateError('Preset changed. Reopen presets.');
      }
    }
    if (!_presetCompatible(target, source) ||
        _presetFields(target)
            .any((field) => !source.values.containsKey(field))) {
      throw StateError('Preset does not match this processor.');
    }
    // Refuse an incompatible preset before dispatching even its first field.
    for (final entry in source.values.entries) {
      final error = _presetValueError(
        target,
        entry.key,
        entry.value,
        saved: source.values,
      );
      if (error != null) throw StateError(error);
    }
  }

  String _processorDelta(
    int channel,
    String field,
    Map<String, Object> current,
    Map<String, Object> desired,
  ) {
    final change = _describeChange(channel, field, current, desired);
    if (change.before != null && change.after != null) {
      return '${change.label} ${change.before} → ${change.after}';
    }
    return '1 change · ${change.label}';
  }

  ProcessingChange _describeChange(
    int channel,
    String field,
    Map<String, Object> current,
    Map<String, Object> desired,
  ) {
    final label = switch (field) {
      'comp_auto' => 'Auto',
      'eq_on' => 'EQ',
      'hpf_on' => 'High pass',
      'comp_on' => 'Compressor',
      'gate_on' => 'Gate',
      'gate_filter_on' => 'Gate filter',
      'comp_filter_on' => 'Compressor filter',
      _ => _presetSettingLabel(field),
    };
    String? describe(Map<String, Object> values) {
      final value = values[field];
      if (value is bool) return value ? 'On' : 'Off';
      if (value is! num) return null;
      final meta = parameterPresentation(engine.parameterMetadata[field], (id) {
        // The loaded model is not part of the block on every mixer.
        final dependency = values[id] ?? _maps.confirmed[channel]?[id];
        return dependency is num ? dependency.toDouble() : null;
      });
      if (meta == null || meta['available'] == false) return null;
      final steps = parameterChoices(meta);
      final index = parameterStepIndex(steps, value.toDouble());
      if (index >= 0) return steps[index].label;
      final special = parameterValueLabel(meta, value.toDouble());
      if (special != null) return special;
      if (meta['kind'] != 'float' || steps.isNotEmpty) return null;
      final number = value
          .toStringAsFixed(2)
          .replaceFirst(RegExp(r'\.?0+$'), '');
      final unit = meta['unit'];
      return unit is String && unit.isNotEmpty ? '$number $unit' : number;
    }

    final old = describe(current);
    final next = describe(desired);
    if (old != null && next != null && old != next) {
      return (label: label, before: old, after: next);
    }
    return (label: label, before: null, after: null);
  }

  Future<ProcessorPresetReview> _reviewInputProcessor(
    ProcessorPresetTarget target,
    ProcessorPreset source, {
    required bool clipboard,
  }) async {
    await _checkProcessorSource(target, source, clipboard);
    final recall = _beginInputProcessor(target);
    try {
      final snapshot = await _inputProcessorStep(recall);
      _validateInputSnapshot(target, snapshot);
      final current = {
        for (final row in snapshot['rows'] as List)
          row['id'] as String: row['value'] as Object,
      };
      final changed = <String>[];
      var inactive = false;
      final provider = mixerProviderPolicy(target.driver);
      for (final entry in source.values.entries) {
        if (ps.valuesEqual(current[entry.key], entry.value)) continue;
        if (provider.skipRecalledField(entry.key, source.values)) {
          inactive = true;
        } else {
          changed.add(entry.key);
        }
      }
      changed.sort((a, b) {
        final order = _presetFieldOrder(a).compareTo(_presetFieldOrder(b));
        return order == 0 ? a.compareTo(b) : order;
      });
      final count = changed.length;
      final single = changed.singleOrNull;
      final shared = recall.pair?.shared;
      final partner = shared != null && changed.any(shared.contains);
      final review = ProcessorPresetReview(
        destination: partner ? target.recallDestination : target.name,
        summary: single == null
            ? '$count changes'
            : _processorDelta(target.channel, single, current, source.values),
        changes: count,
        inactive: inactive,
      );
      if (count != 0) {
        _processorReviews[review] = _InputProcessorPlan(
          target,
          source,
          clipboard,
          snapshot,
          List.unmodifiable(changed),
        );
      }
      return review;
    } finally {
      _endInputProcessor(recall);
    }
  }

  Future<ProcessorPresetResult> _applyInputProcessor(
    ProcessorPresetReview review,
  ) async {
    final plan = _processorReviews[review];
    _processorReviews[review] = null;
    _PresetRecall? recall;
    var confirmed = 0;
    var attempted = 0, answered = 0;
    final undoRun = _undoRun;
    var before = const <String, Object?>{};
    try {
      if (plan == null) throw StateError('Review the changes again.');
      final target = plan.target;
      final source = plan.preset;
      await _checkProcessorSource(target, source, plan.clipboard);
      recall = _beginInputProcessor(target);
      // Compare both complete records, revisions and actor before sending
      // anything. Never substitute a newer destination after confirmation.
      var snapshot = await _inputProcessorStep(recall, snapshot: plan.snapshot);
      if (jsonEncode(snapshot) != jsonEncode(plan.snapshot)) {
        throw StateError('Processor changed. Review again.');
      }
      before = {
        for (final field in plan.changes)
          field: settingOf(target.channel, field),
      };
      for (final field in plan.changes) {
        if (plan.clipboard && !identical(_inputClipboard, source)) {
          throw StateError('Clipboard changed. Copy again.');
        }
        final value = source.values[field]!;
        final error =
            _presetRecallError(recall) ??
            _presetValueError(target, field, value, saved: source.values);
        if (error != null) throw StateError(error);
        attempted++;
        snapshot = await _inputProcessorStep(
          recall,
          snapshot: snapshot,
          field: field,
          value: value,
        );
        answered++;
        _validateInputSnapshot(target, snapshot);
        final row = (snapshot['rows'] as List).singleWhere(
          (r) => r['id'] == field,
        );
        if (!ps.valuesEqual(row['value'], value)) {
          throw StateError('The mixer did not confirm that change.');
        }
        confirmed++;
      }
      return ProcessorPresetResult(
        error: null,
        confirmed: confirmed,
        total: review.changes,
      );
    } catch (error) {
      final reason = plainError(error);
      final count = review.changes;
      return ProcessorPresetResult(
        error: attempted == 0
            ? reason
            : partlyConfirmed(confirmed, count),
        confirmed: confirmed,
        total: count,
      );
    } finally {
      if (plan != null &&
          attempted > 0 &&
          plan.target.session == engine.session) {
        _noteUndoPaste(
          plan.clipboard ? 'paste on' : 'preset on',
          plan.target.channel,
          {
            for (final field in plan.changes.take(attempted))
              field: before[field],
          },
          run: undoRun,
          unsure: _unsureWrite(
            plan.changes,
            plan.preset.values,
            attempted,
            answered,
          ),
        );
      }
      if (recall != null) _endInputProcessor(recall);
    }
  }
}
