part of 'app_store.dart';

class _ChannelProcessingCopy {
  final String driver, family, domain, nativeDomain, name;
  final ChannelNameTarget? source;
  final int epoch;
  final Map<String, Object> values;
  _ChannelProcessingCopy(
    this.driver,
    this.family,
    this.domain,
    this.nativeDomain,
    this.name,
    this.source,
    this.epoch,
    Map<String, Object> values,
  ) : values = Map.unmodifiable(values);
}

class _ChannelProcessingPlan {
  final ChannelProcessingTarget target;
  final _ChannelProcessingCopy copy;
  final Map<String, dynamic> snapshot;
  final List<String> changes;
  final _ChannelPresetReview? preset;
  _ChannelProcessingPlan(
      this.target, this.copy, this.snapshot, this.changes, this.preset);
}

/// Composes the existing strict provider lane into one complete DSP block.
/// Named subsets and the live clipboard use the same review and write path.
extension _ChannelClipboard on _AppStorePresets {
  List<String> _channelProcessingFields(ProcessorPresetTarget target) {
    final out = _leftOutProcessors(target);
    return [
      for (final field in engine.supportedParams)
        if (channelProcessingField(field) &&
            _presetFieldApplies(target, field) &&
            !out.any((kind) => _processorHas(kind, field)))
          field,
    ];
  }

  bool _processorHas(ProcessorPresetKind kind, String field) =>
      field.startsWith(switch (kind) {
        ProcessorPresetKind.gate => 'gate_',
        ProcessorPresetKind.compressor => 'comp_',
        _ => 'eq',
      });

  /// Processors of this strip that have another model than the known one.
  List<ProcessorPresetKind> _leftOutProcessors(ProcessorPresetTarget target) =>
      [
        for (final kind in const [
          ProcessorPresetKind.eq,
          ProcessorPresetKind.gate,
          ProcessorPresetKind.compressor,
        ])
          if (_presetModelLoaded(target, kind) == false &&
              engine.supportedParams.any((field) =>
                  _processorHas(kind, field) &&
                  _presetFieldApplies(target, field)))
            kind,
      ];

  String _channelProcessingDomain(ChannelProcessingTarget target) =>
      jsonEncode({
        for (final f in (_channelProcessingFields(target.blocks.first)..sort()))
          f: _presetPresentation(target.blocks.first, f, domain: true),
      });

  ChannelProcessingTarget? _captureChannelProcessingTarget(
    ChannelNameTarget target,
  ) {
    if (!engine.channelProcessingGuard ||
        !_guardedProcessorApplies(target.channel, 'channel_processing')) {
      return null;
    }
    final blocks = <ProcessorPresetTarget>[];
    for (final kind in [
      ProcessorPresetKind.eq,
      ProcessorPresetKind.gate,
      ProcessorPresetKind.compressor,
    ]) {
      final block = captureChannelPresetTarget(
        kind,
        target.channel,
        session: target.session,
        key: target.key,
        accessEpoch: target.accessEpoch,
      );
      if (block != null && _presetFields(block).isNotEmpty) blocks.add(block);
    }
    if (blocks.isEmpty) return null;
    final first = blocks.first;
    if (_presetPairs[first] != null) {
      _processingPairs[first] = _readPresetPair(
        first.channel, first.kind, processing: true,
      );
    }
    return ChannelProcessingTarget(target, blocks);
  }

  String? _channelProcessingError(
    ChannelProcessingTarget target, {
    bool paste = false,
  }) {
    if (!engine.channelProcessingGuard) {
      return 'Channel settings cannot be copied on this mixer.';
    }
    if (target.identity.accessEpoch != controlAccessEpoch) {
      return 'Your access changed. Open the channel again.';
    }
    if (_channelRecall != null ||
        _presetRecalls.values.any(
          (r) => r.tracks(target.identity.channel),
        )) {
      return 'Wait for channel processing to finish.';
    }
    return _channelProcessingReady(target, paste: paste);
  }

  String? _channelProcessingReady(
    ChannelProcessingTarget target, {
    bool paste = false,
  }) {
    if (!engine.channelProcessingGuard ||
        target.identity.accessEpoch != controlAccessEpoch) {
      return 'The mixer or your access changed. Open the channel again.';
    }
    for (final block in target.blocks) {
      final error = _presetTargetProblem(block, channel: true);
      if (error != null) return error;
    }
    final anchor = target.blocks.first;
    final fields = _channelProcessingFields(anchor);
    if (fields.isEmpty) return 'This mixer sends no channel processing settings.';
    final reviewed = _processingPairs[anchor];
    if (target.blocks.any((block) => _presetPairs[block] != null)) {
      if (reviewed == null ||
          !setEquals(reviewed.fields, fields.toSet()) ||
          target.blocks.any((b) => _presetPairs[b]?.key != reviewed.key)) {
        return 'Use individual presets for this linked pair.';
      }
      final current = _readPresetPair(anchor.channel, anchor.kind, processing: true);
      if (current == null ||
          current.context != reviewed.context ||
          !setEquals(current.shared, reviewed.shared) ||
          !setEquals(current.fields, reviewed.fields)) {
        return 'Input pair changed. Reopen the channel.';
      }
    }
    final pair =
        engine.stereoPairs.where((p) => p.contains(anchor.channel)).firstOrNull;
    for (final field in fields) {
      for (final ch in pair ?? [anchor.channel]) {
        if (!_accessParamAllowed(ch, field)) {
          return 'EQ and dynamics of this channel are limited on this device.';
        }
      }
      for (final ch in [anchor.channel, if (reviewed != null) reviewed.channel]) {
        if (ps.isPending(_maps, ch, field)) {
          return 'Waiting for processing changes.';
        }
        if (ch == anchor.channel &&
            (_presetVerifiedFields[ch]?.contains(field) != true ||
                !ps.confirmedKnown(_maps, ch, field))) {
          return 'Waiting for ${_presetSettingLabel(field)}. Open channel processing first.';
        }
      }
    }
    if (paste) {
      final copy = _channelClipboard;
      if (copy == null) return 'Copy channel processing first.';
      if (copy.driver == anchor.driver &&
          copy.family == anchor.family &&
          !setEquals(copy.values.keys.toSet(), fields.toSet())) {
        return 'Different models. Copy EQ, gate or compressor alone.';
      }
      if (copy.driver != anchor.driver ||
          copy.family != anchor.family ||
          copy.domain != _channelProcessingDomain(target)) {
        return 'This copy does not fit this channel. Copy it again.';
      }
    }
    return null;
  }

  _PresetRecall _beginChannelProcessing(ChannelProcessingTarget target) {
    final error = _channelProcessingError(target);
    if (error != null) throw StateError(error);
    final recall = _PresetRecall(
      target.blocks.first,
      _presetGeneration,
      processing: true,
      pair: _processingPairs[target.blocks.first],
    );
    _channelRecall = recall;
    _trackInputRecall(recall);
    return recall;
  }

  void _endChannelProcessing(_PresetRecall recall) {
    if (identical(_channelRecall, recall)) _channelRecall = null;
    _endInputProcessor(recall);
  }

  Future<String?> _copyChannelProcessing(ChannelProcessingTarget target) async {
    _PresetRecall? recall;
    try {
      recall = _beginChannelProcessing(target);
      final snapshot = await _inputProcessorStep(recall);
      final error = _channelProcessingReady(target);
      if (error != null) throw StateError(error);
      _validateInputSnapshot(recall.target, snapshot, processing: true);
      final values = <String, Object>{
        for (final row in snapshot['rows'] as List)
          row['id'] as String: row['value'] as Object,
      };
      _validateChannelProcessingValues(target, values);
      _channelClipboard = _ChannelProcessingCopy(
        recall.target.driver,
        recall.target.family,
        _channelProcessingDomain(target),
        jsonEncode(snapshot['domain']),
        recall.target.name,
        target.identity,
        engine.syncEpoch!,
        values,
      );
      return null;
    } catch (error) {
      return failed('Channel processing was not copied.', error);
    } finally {
      if (recall != null) _endChannelProcessing(recall);
    }
  }

  void _validateChannelProcessingValues(
    ChannelProcessingTarget target,
    Map<String, Object> values,
  ) {
    final fields = _channelProcessingFields(target.blocks.first);
    if (values.length != fields.length ||
        fields.any((f) => !values.containsKey(f))) {
      throw StateError(
        'The clipboard must hold all settings of a channel.',
      );
    }
    for (final entry in values.entries) {
      final block = target.blocks
          .where((b) => processorPresetField(b.kind, entry.key))
          .firstOrNull;
      if (block != null) {
        final error =
            _presetValueError(block, entry.key, entry.value, saved: values);
        if (error != null) throw StateError(error);
      } else if (!channelProcessingField(entry.key) ||
          engine.parameterMetadata[entry.key]?['kind'] != 'bool' ||
          entry.value is! bool) {
        throw StateError(
          'This copy holds a setting this channel does not have.',
        );
      }
    }
  }

  Future<ChannelProcessingPaste> _prepareChannelProcessingPaste(
    ChannelProcessingTarget target, {
    _ChannelPresetReview? preset,
  }) async {
    final error = _channelProcessingError(target, paste: preset == null);
    if (error != null) throw StateError(error);
    final clipboard = preset == null ? _channelClipboard! : null;
    if (clipboard != null) _validateChannelProcessingValues(target, clipboard.values);
    final recall = _beginChannelProcessing(target);
    try {
      preset?.check();
      final snapshot = await _inputProcessorStep(recall);
      _validateInputSnapshot(recall.target, snapshot, processing: true);
      final copy = clipboard ?? preset!.materialize(snapshot);
      if (preset != null) _validateChannelProcessingValues(target, copy.values);
      if (copy.nativeDomain != jsonEncode(snapshot['domain'])) {
        throw StateError('The two channels have different settings.');
      }
      final stale = _channelProcessingReady(target);
      if (stale != null) throw StateError(stale);
      if (preset == null && !identical(copy, _channelClipboard)) {
        throw StateError('Clipboard changed. Copy again.');
      }
      final current = {
        for (final row in snapshot['rows'] as List)
          row['id'] as String: row['value'] as Object,
      };
      // Compare the native values exactly. Slider echo tolerances can hide
      // a real step, especially when a time control is near its lower end.
      final changes = <String>[];
      final policy = mixerProviderPolicy(copy.driver);
      var inactive = false;
      for (final entry in copy.values.entries) {
        if (current[entry.key] == entry.value) continue;
        if (policy.skipRecalledField(entry.key, copy.values)) {
          inactive = true;
        } else {
          changes.add(entry.key);
        }
      }
      int order(String f) => f.endsWith('_on') ? 4 : _presetFieldOrder(f);
      changes.sort((a, b) {
        final cmp = order(a).compareTo(order(b));
        return cmp == 0 ? a.compareTo(b) : cmp;
      });
      String channel(String name, String key) {
        final tag = engine.placeOfKey(key);
        return name.isEmpty || name == tag ? tag : '$tag · $name';
      }
      final pair = recall.pair;
      final destination = engine.placeOfKey(recall.target.key);
      final groups = <ProcessingChanges>[];
      for (final shared in [true, false]) {
        final rows = [
          for (final field in changes)
            if ((pair?.shared.contains(field) ?? false) == shared)
              _describeChange(
                recall.target.channel,
                field,
                current,
                copy.values,
              ),
        ];
        if (rows.isEmpty) continue;
        groups.add((
          target: shared
              ? '$destination + ${engine.placeOfKey(pair!.key)}'
              : pair == null
                  ? destination
                  : '$destination only',
          shared: shared,
          rows: List<ProcessingChange>.unmodifiable(rows),
        ));
      }
      final proposal = ChannelProcessingPaste(
        copy.source == null ? copy.name : channel(copy.name, copy.source!.key),
        channel(recall.target.name, recall.target.key),
        groups: groups,
        inactive: inactive,
        leftOut: [
          for (final kind in _leftOutProcessors(recall.target)) kind.label,
        ],
      );
      if (changes.isNotEmpty) {
        _channelPlans[proposal] = _ChannelProcessingPlan(
          target,
          copy,
          jsonDecode(jsonEncode(snapshot)) as Map<String, dynamic>,
          List.unmodifiable(changes),
          preset,
        );
      }
      return proposal;
    } finally {
      _endChannelProcessing(recall);
    }
  }

  void _cancelChannelProcessing() {
    _channelPresetTicket++;
    _channelRecall?.stop(
      'Stopped. Check the last setting.',
    );
  }

  Future<ProcessorPresetResult> _pasteChannelProcessing(
    ChannelProcessingPaste proposal,
  ) async {
    final plan = _channelPlans[proposal];
    _channelPlans[proposal] = null;
    var confirmed = 0, attempted = 0, answered = 0;
    final undoRun = _undoRun;
    var before = const <String, Object?>{};
    final total = proposal.settings;
    _PresetRecall? recall;
    try {
      if (plan == null) {
        throw StateError(
            'This review is out of date or was used already. Open it again.');
      }
      final target = plan.target;
      final copy = plan.copy;
      final preset = plan.preset;
      preset?.check();
      final ready = _channelProcessingError(target);
      if (ready != null) throw StateError(ready);
      if ((preset == null && !identical(_channelClipboard, copy)) ||
          copy.driver != engine.driver ||
          copy.family != target.blocks.first.family ||
          copy.domain != _channelProcessingDomain(target)) {
        throw StateError('The settings of the channel changed. Copy again.');
      }
      _validateChannelProcessingValues(target, copy.values);
      recall = _beginChannelProcessing(target);
      if (preset != null) {
        await preset.recheckSaved();
        preset.check();
      }
      // Validate the exact destination captured BEFORE confirmation, including
      // every sibling/bypass revision and both link words, before any write.
      var snapshot = await _inputProcessorStep(recall, snapshot: plan.snapshot);
      if (jsonEncode(snapshot) != jsonEncode(plan.snapshot)) {
        throw StateError('Processing changed. Review again.');
      }
      before = {
        for (final field in plan.changes)
          field: settingOf(target.identity.channel, field),
      };
      for (final field in plan.changes) {
        preset?.check();
        if (preset == null && !identical(_channelClipboard, copy)) {
          throw StateError('Clipboard changed. Copy again.');
        }
        final error =
            _channelProcessingReady(target) ?? _presetRecallError(recall);
        if (error != null) throw StateError(error);
        final value = copy.values[field]!;
        final previous = snapshot;
        attempted++;
        snapshot = await _inputProcessorStep(
          recall,
          snapshot: snapshot,
          field: field,
          value: value,
        );
        answered++;
        _validateInputSnapshot(recall.target, snapshot, processing: true);
        preset?.verifyStep(previous, snapshot, field, value);
        final row = (snapshot['rows'] as List).singleWhere((r) => r['id'] == field);
        if (row['value'] != value) {
          throw StateError('The mixer kept its own value.');
        }
        confirmed++;
      }
      preset?.check();
      final finalError =
          _channelProcessingReady(target) ?? _presetRecallError(recall);
      if (finalError != null) throw StateError(finalError);
      return ProcessorPresetResult(error: null, confirmed: confirmed, total: total);
    } catch (error) {
      final reason = plainError(error, fallback: 'That did not work. Try again.');
      return ProcessorPresetResult(
        error: attempted == 0
            ? reason
            : partlyConfirmed(confirmed, total),
        confirmed: confirmed,
        total: total,
      );
    } finally {
      if (plan != null &&
          attempted > 0 &&
          recall != null &&
          recall.target.session == engine.session) {
        _noteUndoPaste(
          plan.preset == null ? 'paste on' : 'preset on',
          recall.target.channel,
          {
            for (final field in plan.changes.take(attempted))
              field: before[field],
          },
          run: undoRun,
          unsure: _unsureWrite(
            plan.changes,
            plan.copy.values,
            attempted,
            answered,
          ),
        );
      }
      if (recall != null) _endChannelProcessing(recall);
    }
  }
}
