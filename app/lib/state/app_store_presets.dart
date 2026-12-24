part of 'app_store.dart';

// Local processor preset storage, verified readback and ordered recalls.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStorePresetsContract {
  Map<String, dynamic>? _presetFamily(int channel);
  void _receiveInputProcessorResult(Map<String, dynamic> frame);
  bool _presetEditingBlocked(int channel, String field);
  void _invalidatePresetOperations(String message);
  void _stopPresetRecalls(String message);
  Map<int, Set<String>> get _presetVerifiedFields;
  set _verifiedBefore(Map<int, Set<String>> value);
  bool _verifiedForGuard(int ch, String field);
  void _pollPresetRecalls(double now);
  void _observeInputPresetCatalogue();
  bool _recordParameterAuthority(
      Map<String, dynamic> event, int channel, String field);
  void _confirmPresetValue(int channel, String field, Object value,
      {required bool verified});
  bool get _presetDisposed;
  int get _presetGeneration;
  ProcessorPresetLibrary get _processorPresets;
}

mixin _AppStorePresets on _AppStoreContext {
  // --- local user processor presets ---
  @override
  final ProcessorPresetLibrary _processorPresets = ProcessorPresetLibrary();
  // Display/optimistic state is intentionally separate from values that can
  // substantiate a stored preset or complete a recall. Legacy events without
  // provenance are unknown, never independent readback proof.
  @override
  final Map<int, Set<String>> _presetVerifiedFields = {};

  /// What was verified when a console setting changed.
  @override
  Map<int, Set<String>> _verifiedBefore = const {};

  /// Good enough for an edit that names the value it replaces: the engine
  /// compares that one with its own reading, and refuses what is out of date.
  @override
  bool _verifiedForGuard(int ch, String field) =>
      _presetVerifiedFields[ch]?.contains(field) == true ||
      engine.valueKept(ch, field) &&
          _verifiedBefore[ch]?.contains(field) == true;

  @override
  bool _recordParameterAuthority(
      Map<String, dynamic> event, int channel, String field) {
    _observeInputPresetEvent(event, channel, field);
    final authority = event['authority'];
    final verified = event['type'] == 'param'
        ? authority == 'verified'
        : authority is Map && authority[field] == 'verified';
    bool editReceived(Object? provenance) {
      if (_linkedEditFields(field) == null) {
        return provenance == 'accepted' || provenance == 'verified';
      }
      final writer = engine.clientId.isEmpty ? _clientId : engine.clientId;
      return event['type'] == 'param' && verified && event['by'] == writer;
    }
    if (field == 'color' || field == 'icon' || field == 'link') {
      final key = ps.pendingKey(channel, field);
      final edit = _appearanceEdits[key];
      final value = event['type'] == 'param'
          ? event['value']
          : (event['values'] as Map?)?[field];
      final provenance = event['type'] == 'param'
          ? authority
          : (authority is Map ? authority[field] : null);
      if (edit != null &&
          _nowMs() < edit.deadline &&
          editReceived(provenance) &&
          (edit.value == value ||
              (edit.value is num &&
                  value is num &&
                  ((edit.value as num) - value).abs() < .0001))) {
        _finishAppearanceEdit(
            key, _appearanceEditError(edit.target, edit.field));
      }
    }
    if (field == 'name') {
      final key = ps.pendingKey(channel, field);
      final value = event['type'] == 'param'
          ? event['value']
          : (event['values'] as Map?)?[field];
      final provenance = event['type'] == 'param'
          ? authority
          : (authority is Map ? authority[field] : null);
      if (_nameEditValues[key] == value &&
          editReceived(provenance) &&
          _nowMs() < (_nameEditDeadlines[key] ?? double.negativeInfinity)) {
        _finishNameEdit(key, null);
      }
    }
    final fields = _presetVerifiedFields.putIfAbsent(channel, () => {});
    // A saved view shows every value it has. It can send nothing.
    if (verified || _api is LastKnownEngine) {
      fields.add(field);
    } else {
      fields.remove(field);
    }
    return verified;
  }

  final Map<(int, ProcessorPresetKind), _PresetRecall> _presetRecalls = {};
  final Expando<int> _presetTargets = Expando<int>();
  final Expando<int> _presetDomains = Expando<int>();
  final Expando<_PresetPair> _presetPairs = Expando<_PresetPair>();
  final Expando<_PresetPair> _processingPairs = Expando<_PresetPair>();
  final Expando<_InputProcessorPlan> _processorReviews =
      Expando<_InputProcessorPlan>();
  String? _inputCatalogue;
  int _inputCatalogueRevision = 0;
  int _channelPresetTicket = 0;
  _ChannelProcessingCopy? _channelClipboard;
  _PresetRecall? _channelRecall;
  final Expando<_ChannelProcessingPlan> _channelPlans =
      Expando<_ChannelProcessingPlan>();

  @override
  ChannelProcessingTarget? captureChannelProcessingTarget(
          ChannelNameTarget target) =>
      _captureChannelProcessingTarget(target);
  @override
  String? channelProcessingError(ChannelProcessingTarget target,
          {bool paste = false}) =>
      _channelProcessingError(target, paste: paste);
  @override
  bool channelProcessingCopied(ChannelProcessingTarget target) =>
      _channelClipboard?.driver == target.blocks.first.driver &&
      _channelClipboard?.family == target.blocks.first.family;
  @override
  Future<String?> copyChannelProcessing(ChannelProcessingTarget target) =>
      _copyChannelProcessing(target);
  @override
  Future<ChannelProcessingPaste> prepareChannelProcessingPaste(
          ChannelProcessingTarget target) =>
      _prepareChannelProcessingPaste(target);
  @override
  Future<ProcessorPresetResult> pasteChannelProcessing(
          ChannelProcessingPaste proposal) =>
      _pasteChannelProcessing(proposal);
  @override
  void cancelChannelProcessing() => _cancelChannelProcessing();

  ProcessorPreset? _inputClipboard;
  String? _inputClipboardDomain;
  @override
  int _presetGeneration = 0;
  int _presetId = 0;
  @override
  bool _presetDisposed = false;

  @override
  Map<String, dynamic>? _presetFamily(int channel) {
    for (final family in engine.topology) {
      final first = family['first'];
      final count = family['count'];
      if (first is num &&
          count is num &&
          channel >= first &&
          channel < first + count) {
        return family;
      }
    }
    return null;
  }

  bool _guardedProcessorApplies(int channel, String processor) {
    final targets = engine.guardedProcessorTargets;
    if (targets != null) {
      final key = engine.strips.where((strip) => strip.ch == channel).firstOrNull?.key;
      return key != null && targets.any(
        (target) => target.processor == processor && target.stripKeys.contains(key),
      );
    }
    // Legacy providers only advertised the input-family guarded contract.
    return const {'in', 'ret', 'fxret', 'return'}.contains(_presetFamily(channel)?['kind']);
  }

  bool _presetFieldApplies(ProcessorPresetTarget target, String field) =>
      _stripParamApplies(target.channel, field) &&
      !mixerProviderPolicy(target.driver).presetFieldFixed(
          field, _presetFamily(target.channel)?['kind'] as String?);

  /// Whether the processor has the model that presets are for. Null until the
  /// mixer has told. A strip that cannot tell has another, fixed one.
  bool? _presetModelLoaded(
      ProcessorPresetTarget target, ProcessorPresetKind kind) {
    final fields = mixerProviderPolicy(target.driver).presetModelFields(kind);
    if (fields.isEmpty) return true;
    final field =
        fields.where((f) => _presetFieldApplies(target, f)).firstOrNull;
    if (field == null) return false;
    final value = _maps.confirmed[target.channel]?[field];
    if (value is! num ||
        !engine.valueKnown(target.channel, field) ||
        _presetVerifiedFields[target.channel]?.contains(field) != true) {
      return null;
    }
    return value == 0;
  }

  String? _presetCatalogueError(ProcessorPresetTarget target) {
    final family = _presetFamily(target.channel);
    final familyScopes = family?['params_scope'];
    final kinds = familyScopes is List ? familyScopes : [family?['kind']];
    if (kinds.isEmpty || kinds.any((kind) => kind is! String || kind.isEmpty)) {
      return 'The mixer has not provided this channel’s processor information.';
    }
    // Missing scope metadata must not silently remove a field from a save.
    // Properly scoped rows for other families (for example bands 5/6 on an
    // input) are excluded by _presetFields instead.
    for (final field in engine.supportedParams) {
      if (!processorPresetField(target.kind, field)) continue;
      final scopes = engine.parameterMetadata[field]?['scopes'];
      if (scopes is! List ||
          scopes.isEmpty ||
          scopes.any((scope) => scope is! String || scope.isEmpty)) {
        return 'The mixer has not provided complete ${target.kind.label} information.';
      }
    }
    return null;
  }

  List<String> _presetFields(ProcessorPresetTarget target) => [
        for (final field in engine.supportedParams)
          if (processorPresetField(target.kind, field) &&
              _presetFieldApplies(target, field))
            field,
      ];

  @override
  void _observeInputPresetCatalogue() {
    final catalogue = jsonEncode([
      engine.driver,
      engine.factoryProcessorPresets,
      engine.topology,
      engine.stereoPairs,
      engine.guardedProcessorTargets?.map((target) => target.toJson()).toList(),
      engine.supportedParams.toList()..sort(),
      engine.parameterMetadata
    ]);
    if (_inputCatalogue != catalogue) {
      _inputCatalogue = catalogue;
      _inputCatalogueRevision++;
      for (final recall in _presetRecalls.values) {
        recall.stop('Processor capabilities changed. Reopen presets.');
      }
    }
  }

  @override
  ProcessorPresetTarget? capturePresetTarget(ProcessorPresetKind kind) {
    return captureChannelPresetTarget(kind, _channel);
  }

  @override
  ProcessorPresetTarget? captureChannelPresetTarget(
    ProcessorPresetKind kind,
    int channel, {
    int? session,
    String? key,
    int? accessEpoch,
  }) {
    if ((session != null && session != engine.session) ||
        (accessEpoch != null && accessEpoch != controlAccessEpoch) ||
        (key != null &&
            !engine.strips.any((s) => s.ch == channel && s.key == key))) {
      return null;
    }
    if (kind.index > ProcessorPresetKind.compressor.index) return null;
    final family = _presetFamily(channel)?['key'];
    if (family is! String || family.isEmpty) return null;
    for (final strip in engine.strips) {
      if (strip.ch != channel) continue;
      final pair = _readPresetPair(channel, kind);
      final target = ProcessorPresetTarget(
          pairCue: pair?.cue,
          session: engine.session,
          channel: strip.ch,
          key: strip.key,
          driver: engine.driver,
          family: family,
          name: strip.shownName,
          kind: kind);
      if (engine.clientPolicy?.waiting != true &&
          _presetFields(target)
              .any((field) =>
                  !_accessParamAllowed(channel, field, lasting: true))) {
        return null;
      }
      _presetTargets[target] = _presetGeneration;
      if (pair != null) _presetPairs[target] = pair;
      _observeInputPresetCatalogue();
      _presetDomains[target] = _inputCatalogueRevision;
      // A structurally valid target keeps the library reachable while guard
      // and value hydration report their specific readiness errors inside it.
      return target;
    }
    return null;
  }

  @override
  String? presetTargetError(ProcessorPresetTarget target) =>
      _presetTargetProblem(target);

  /// A copy of the whole channel leaves out a processor with another model.
  String? _presetTargetProblem(ProcessorPresetTarget target,
      {bool channel = false}) {
    if (_presetFields(target)
        .any((field) => !_accessParamAllowed(target.channel, field))) {
      return 'This processor is limited on this device.';
    }
    if (engine.locks.containsKey(target.channel) ||
        _presetDisposed ||
        _presetTargets[target] != _presetGeneration ||
        !engine.connected ||
        engine.session != target.session ||
        engine.driver != target.driver) {
      return 'Connection changed or lost. Reopen presets.';
    }
    if (!engine.capsReady ||
        _presetFamily(target.channel)?['key'] != target.family ||
        !engine.strips
            .any((s) => s.ch == target.channel && s.key == target.key)) {
      return 'The channel changed or is unavailable. Reopen presets.';
    }
    // Catalogue revisions advance on every changed capabilities frame.
    if (_presetDomains[target] != _inputCatalogueRevision) {
      return 'Processor capabilities changed. Reopen presets.';
    }
    if (!engine.inputProcessorGuard || !_guardedProcessorApplies(target.channel, target.kind.name)) {
      return 'Guarded processor recall and paste are unavailable for this target.';
    }
    if (engine.syncEpoch == null) {
      return 'Waiting for mixer connection state. Reopen presets after the connection finishes.';
    }
    final catalogueError = _presetCatalogueError(target);
    if (catalogueError != null) return catalogueError;
    if (_presetFields(target).isEmpty) {
      return '${target.kind.label} presets are unavailable for this channel.';
    }
    final protection = _inputPresetProtection(target);
    if (protection != null) return protection;
    final loaded = _presetModelLoaded(target, target.kind);
    if (loaded == null) {
      return 'Waiting for the ${target.kind.label} model of this channel.';
    }
    if (!loaded) {
      return channel
          ? null
          : 'Only the standard ${target.kind.label} model has presets. '
              'This channel has another one.';
    }
    for (final field in _presetFields(target)) {
      if (!engine.valueKnown(target.channel, field) ||
          !ps.confirmedKnown(_maps, target.channel, field) ||
          _presetVerifiedFields[target.channel]?.contains(field) != true) {
        return 'Waiting for verified mixer readback of ${_presetSettingLabel(field)}. '
            'Open channel processing, then reopen presets.';
      }
    }
    return null;
  }

  String? _presetReadyError(ProcessorPresetTarget target) {
    final unavailable = presetTargetError(target);
    if (unavailable != null) return unavailable;
    if (_presetRecalls.values.any((r) =>
        r.tracks(target.channel) &&
        (r.processing || r.target.kind == target.kind))) {
      return 'Wait for the current ${target.kind.label} recall to finish.';
    }
    // Pending processor edits include bypass flags, even though they are never
    // stored. Reject before starting; held coalescer entries remain pending
    // until an echo or timeout and cannot race this recall.
    for (final key in _maps.pending.keys) {
      final edit = ps.splitKey(key);
      if (edit != null &&
          (edit.ch == target.channel || edit.ch == _presetPairs[target]?.channel) &&
          _presetProcessorField(target.kind, edit.id)) {
        return 'Wait for the current ${target.kind.label} changes to be confirmed.';
      }
    }
    return null;
  }

  bool _presetProcessorField(ProcessorPresetKind kind, String field) =>
      processorPresetField(kind, field) ||
      switch (kind) {
        ProcessorPresetKind.eq => field == 'eq_on' ||
            field == 'hpf_on' ||
            RegExp(r'^eq[1-9]\d*_on$').hasMatch(field),
        ProcessorPresetKind.gate =>
          field == 'gate_on' || field == 'gate_filter_on',
        ProcessorPresetKind.compressor =>
          field == 'comp_on' || field == 'comp_filter_on',
        _ => false,
      };

  @override
  bool _presetEditingBlocked(int channel, String field) =>
      _presetRecalls.values.any(
        (recall) =>
            recall.tracks(channel) &&
            (field == 'link' || recall.contains(field)),
      );

  /// What the mixer offers for [field] on this strip. A choice can depend on
  /// the setting itself, so a value of [saved] counts as the one in use. A
  /// [domain] is compared between channels and leaves the value in use out.
  Map<String, dynamic>? _presetPresentation(
          ProcessorPresetTarget target, String field,
          {Map<String, Object>? saved, bool domain = false}) =>
      parameterPresentation(engine.parameterMetadata[field], (id) {
        if (id == field && domain) return null;
        if (id == field && saved?[id] is num) {
          return (saved![id] as num).toDouble();
        }
        final value = _maps.confirmed[target.channel]?[id];
        if (!engine.valueKnown(target.channel, id) ||
            _presetVerifiedFields[target.channel]?.contains(id) != true) {
          return null;
        }
        return value is num && value.isFinite ? value.toDouble() : null;
      }, stripKind: _presetFamily(target.channel)?['kind'] as String?);

  String? _presetValueError(
      ProcessorPresetTarget target, String field, Object? value,
      {bool requireVerified = false, Map<String, Object>? saved}) {
    if (!processorPresetField(target.kind, field) ||
        !engine.supportedParams.contains(field) ||
        !_presetFieldApplies(target, field)) {
      return 'The saved setting ${_presetSettingLabel(field)} is unavailable on this channel.';
    }
    if (!engine.valueKnown(target.channel, field) ||
        !ps.confirmedKnown(_maps, target.channel, field) ||
        (requireVerified &&
            !(_presetVerifiedFields[target.channel]?.contains(field) ??
                false))) {
      return 'Waiting for the mixer to provide ${_presetSettingLabel(field)}. Try again when it is ready.';
    }
    final metadata = _presetPresentation(target, field, saved: saved);
    if (metadata?['available'] == false || metadata?['hidden'] == true) {
      return 'Waiting for the mixer’s supported ${_presetSettingLabel(field)} options.';
    }
    final kind = metadata?['kind'];
    if (kind == 'bool') {
      return value is bool
          ? null
          : 'The saved setting ${_presetSettingLabel(field)} has an invalid value.';
    }
    if ((kind != 'float' && kind != 'enum') ||
        value is! num ||
        !value.isFinite) {
      return 'The saved setting ${_presetSettingLabel(field)} has an invalid type.';
    }
    var native = value.toDouble();
    final grid = parameterPresentation(metadata, (_) => null);
    if (grid?['grid'] != null &&
        ParameterGrid.fromMetadata(grid)?.includes(native) != true) {
      return '${_presetSettingLabel(field)} falls between mixer steps.';
    }
    if (field == 'comp_ratio' || field == 'comp_knee') {
      // A recall may change compressor model first. Resolve its choices
      // against the saved processor, even when a different strip is selected.
      final values = saved ?? _maps.confirmed[target.channel];
      final presentation = parameterPresentation(metadata, (id) {
        final dependency = values?[id];
        return dependency is num ? dependency.toDouble() : null;
      });
      final steps = parameterChoices(presentation);
      if (presentation?['available'] == false) {
        return 'The mixer has not provided the compressor model information.';
      }
      if (steps.isNotEmpty) {
        final index = parameterStepIndex(steps, native);
        if (index < 0) {
          return 'The saved ${_presetSettingLabel(field)} is not a supported step.';
        }
        native = steps[index].value;
      }
    }
    final min = metadata?['min'];
    final max = metadata?['max'];
    if (min is! num ||
        max is! num ||
        !min.isFinite ||
        !max.isFinite ||
        min > max ||
        native < min ||
        native > max ||
        ((kind == 'enum' ||
                field.endsWith('_type') ||
                field.endsWith('_mode')) &&
            value != value.roundToDouble())) {
      return 'The saved setting ${_presetSettingLabel(field)} is outside the mixer’s supported range.';
    }
    final choices = parameterChoices(metadata);
    if (choices.isNotEmpty && !choices.any((choice) => choice.value == value)) {
      return 'The saved setting ${_presetSettingLabel(field)} is not an option on this target.';
    }
    if (!mixerProviderPolicy(target.driver)
        .validRawPreset(field, value.toDouble())) {
      return 'The saved setting ${_presetSettingLabel(field)} must be 0 or 1 for this mixer.';
    }
    return null;
  }

  bool _presetCompatible(
          ProcessorPresetTarget target, ProcessorPreset preset) =>
      preset.driver == target.driver &&
      preset.family == target.family &&
      preset.kind == target.kind;

  @override
  Future<PresetList<ProcessorPreset>> loadProcessorPresets(
      ProcessorPresetTarget target) async {
    final error = presetTargetError(target);
    if (error != null) throw StateError(error);
    final presets = await _processorPresets.load();
    final changed = presetTargetError(target);
    if (changed != null) throw StateError(changed);
    final factory = <ProcessorPreset>[];
    for (final row in engine.factoryProcessorPresets) {
      // Use the strict shared codec, then separately mark the immutable origin.
      final parsed = ProcessorPreset.fromJson({
        ...row,
        'createdAt': '1970-01-01T00:00:00.000Z',
        'updatedAt': '1970-01-01T00:00:00.000Z',
      });
      if (!_presetCompatible(target, parsed)) continue;
      final fields = _presetFields(target);
      if (fields.any((field) => !parsed.values.containsKey(field)) ||
          parsed.values.keys.any((field) => !fields.contains(field))) {
        continue;
      }
      factory.add(
        ProcessorPreset(
          id: parsed.id,
          name: parsed.name,
          driver: parsed.driver,
          family: parsed.family,
          kind: parsed.kind,
          values: parsed.values,
          createdAt: parsed.createdAt,
          updatedAt: parsed.updatedAt,
          isFactory: true,
        ),
      );
    }
    final own = presetsThatFit(
      presets.where((preset) => preset.kind == target.kind),
      fits: (preset) => _presetCompatible(target, preset),
      sameMixer: (preset) => preset.driver == target.driver,
    );
    return (
      fit: List<ProcessorPreset>.unmodifiable([...factory, ...own.fit]),
      others: own.others,
    );
  }

  @override
  Future<String?> saveProcessorPreset(
      ProcessorPresetTarget target, String name) async {
    final error =
        _presetReadyError(target) ?? validateProcessorPresetName(name);
    if (error != null) return error;
    final ProcessorPreset preset;
    try {
      preset = _captureInputProcessor(target, name);
    } catch (error) {
      return plainError(error);
    }
    try {
      await _processorPresets.save(preset);
      final changed = presetTargetError(target);
      if (changed != null) return 'Preset saved on this device. $changed';
      notifyListeners();
      return null;
    } catch (error) {
      return 'Could not save preset. ${plainError(error)}';
    }
  }

  @override
  Future<String?> copyFactoryProcessorPreset(
    ProcessorPresetTarget target,
    String id,
    String name,
  ) async {
    try {
      final preset = await _findProcessorPreset(target, id);
      final error =
          presetTargetError(target) ?? validateProcessorPresetName(name);
      if (error != null) return error;
      if (!preset.isFactory) return 'Choose a factory preset to copy.';
      final now = DateTime.now();
      await _processorPresets.save(
        ProcessorPreset(
          id: 'user:${now.microsecondsSinceEpoch}-${_presetId++}',
          name: name.trim(),
          driver: preset.driver,
          family: preset.family,
          kind: preset.kind,
          values: preset.values,
          createdAt: now,
          updatedAt: now,
        ),
      );
      if (!_presetDisposed) notifyListeners();
      return null;
    } catch (error) {
      return 'Could not copy preset. ${plainError(error)}';
    }
  }

  @override
  String? processorPasteError(ProcessorPresetTarget target) =>
      _inputClipboardReadyError(target) ??
      (_inputClipboard == null || !_presetCompatible(target, _inputClipboard!)
          ? 'Copy a compatible input processor first.'
          : _inputClipboardDomain != _inputFieldDomain(target)
              ? 'The copied processor has different field domains. Copy it again.'
              : null);

  @override
  bool inputProcessorCopied(ProcessorPresetTarget target) =>
      _inputClipboard != null && _presetCompatible(target, _inputClipboard!);

  @override
  String? copyInputProcessor(ProcessorPresetTarget target) {
    try {
      final error = _inputClipboardReadyError(target);
      if (error != null) return error;
      final snapshot = _captureInputProcessor(target, 'Copied processor');
      _inputClipboardDomain = _inputFieldDomain(target);
      _inputClipboard = snapshot;
      notifyListeners();
      return null;
    } catch (error) {
      return 'Could not copy processor. ${plainError(error)}';
    }
  }

  @override
  Future<ProcessorPresetReview> prepareInputPaste(
    ProcessorPresetTarget target,
  ) async {
    final error = processorPasteError(target);
    if (error != null) throw StateError(error);
    return _reviewInputProcessor(target, _inputClipboard!, clipboard: true);
  }

  Future<ProcessorPreset> _findProcessorPreset(
      ProcessorPresetTarget target, String id) async {
    final presets = (await loadProcessorPresets(target)).fit;
    for (final preset in presets) {
      if (preset.id == id) return preset;
    }
    throw StateError('This preset is no longer in the library.');
  }

  @override
  Future<String?> renameProcessorPreset(
      ProcessorPresetTarget target, String id, String name) async {
    try {
      final preset = await _findProcessorPreset(target, id);
      if (preset.isFactory) {
        return 'Factory presets are read-only. Copy this preset first.';
      }
      final error =
          presetTargetError(target) ?? validateProcessorPresetName(name);
      if (error != null) return error;
      await _processorPresets.rename(id, name);
      if (!_presetDisposed) notifyListeners();
      return null;
    } catch (error) {
      return 'Could not rename preset. ${plainError(error)}';
    }
  }

  @override
  Future<String?> deleteProcessorPreset(
      ProcessorPresetTarget target, String id) async {
    try {
      final preset = await _findProcessorPreset(target, id);
      if (preset.isFactory) {
        return 'Factory presets are read-only. Copy this preset first.';
      }
      final error = presetTargetError(target);
      if (error != null) return error;
      await _processorPresets.delete(id);
      if (!_presetDisposed) notifyListeners();
      return null;
    } catch (error) {
      return 'Could not delete preset. ${plainError(error)}';
    }
  }

  @override
  void _stopPresetRecalls(String message) {
    cancelOutputPresetRecall();
    for (final recall in _presetRecalls.values) {
      recall.stop(message);
    }
  }

  @override
  void _invalidatePresetOperations(String message) {
    _presetGeneration++;
    _stopPresetRecalls(message);
  }

  Future<void> clearProcessorPresets() async {
    _invalidatePresetOperations(
        'The preset library was cleared. Reopen presets.');
    await _processorPresets.clear();
    await _channelPresets.clear();
    if (!_presetDisposed) notifyListeners();
  }

  /// Everything that can be read, and in words what cannot.
  Future<({BackupPresets presets, List<String> damaged})> readPresets() =>
      BackupPresets.read(_processorPresets);

  /// Adds presets of a backup beside the present ones. With [check] it only
  /// finds out whether there is room.
  Future<void> addPresets(BackupPresets presets, {bool check = false}) async {
    await presets.addTo(_processorPresets, check: check);
    if (!check && !_presetDisposed) notifyListeners();
  }

  String? _presetRecallError(_PresetRecall recall) =>
      recall.error ??
      (recall.generation != _presetGeneration
          ? 'The preset operation was cancelled.'
          : _presetTargetProblem(recall.target, channel: recall.processing));

  @override
  void _pollPresetRecalls(double now) {
    for (final recall in _presetRecalls.values) {
      final error = _presetRecallError(recall);
      if (error != null) {
        recall.stop(error);
      } else if (recall.waiting case final waiting?) {
        if (!waiting.done.isCompleted && now >= waiting.deadline) {
          recall.stop(
              'The mixer did not confirm ${_presetSettingLabel(waiting.field)}. '
              'That setting may have changed; its result is uncertain.');
        }
      }
    }
  }

  @override
  void _confirmPresetValue(int channel, String field, Object value,
      {required bool verified}) {
    // Parameter echoes never complete a processor command. Only the matching
    // provider result, carrying its independently verified block, can do so.
    _pollPresetRecalls(_nowMs());
  }

  @override
  void _receiveInputProcessorResult(Map<String, dynamic> frame) {
    _pollPresetRecalls(_nowMs());
    for (final recall in _presetRecalls.values) {
      final waiting = recall.waiting;
      if (waiting == null ||
          waiting.requestId != frame['request_id'] ||
          waiting.epoch != frame['epoch'] ||
          recall.error != null ||
          waiting.done.isCompleted) {
        continue;
      }
      final snapshot = frame['snapshot'];
      final message = frame['message'];
      if (message is String || snapshot is! Map<String, dynamic>) {
        recall.stop(message is String
            ? plainMessage(message)
            : 'No verified processor result arrived; result uncertain.');
      } else {
        try {
          _validateInputSnapshot(recall.target, snapshot,
              processing: recall.processing);
        } catch (error) {
          recall.stop(plainError(error));
          continue;
        }
        // Keep our own observed values aligned with the correlated result.
        // Regular parameter frames still supply the screen's read model.
        for (final row in snapshot['rows'] as List) {
          recall.observed[row['id'] as String] = row['value'] as Object;
        }
        if (recall.pair != null) {
          for (final row in snapshot['pair']['rows'] as List) {
            recall.peerObserved[row['id'] as String] = row['value'] as Object;
          }
        }
        waiting.snapshot = Map<String, dynamic>.from(snapshot);
        waiting.finish(null);
      }
    }
  }

  void _notifyPresetRecall() => notifyListeners();

  @override
  Future<ProcessorPresetReview> prepareProcessorPreset(
          ProcessorPresetTarget target, ProcessorPreset preset) =>
      _reviewInputProcessor(target, preset, clipboard: false);

  @override
  Future<ProcessorPresetResult> applyProcessorPreset(
          ProcessorPresetReview review) =>
      _applyInputProcessor(review);
}
