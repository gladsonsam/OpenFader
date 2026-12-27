part of 'app_store.dart';

// Selected destination processing is independent of input channel indices.
abstract interface class _AppStoreOutputsContract {
  set _outputProcessingTarget(String? value);
  String get masterProcessingTarget;
  String get _primaryMainTarget;
  int get _outputContextRevision;
  int get _outputRelationshipRevision;
  int get _outputLockRevision;
  void _observeOutputProcessingContext();
  OutputEqSelector? _outputEqFor(String target);

  /// Whether this strip has sends or groups.
  bool _stripRoutes(int ch);
}

mixin _AppStoreOutputs on _AppStoreContext {
  int _outputContextRevisionBase = 0;
  @override
  int _outputRelationshipRevision = 0;
  @override
  int get _outputContextRevision =>
      _outputContextRevisionBase + engine.nativeProofRevision;
  bool? _outputLastLocked;
  @override
  int _outputLockRevision = 0;
  List<OutputRelationship> _lastOutputRelationships = const [];
  bool? _lastOutputRelationshipsValid;

  // Observe every engine frame, including lock/unlock within one poll batch.
  @override
  void _observeOutputProcessingContext() {
    if (!listEquals(_lastOutputRelationships, engine.outputRelationships) ||
        _lastOutputRelationshipsValid != engine.outputRelationshipsValid) {
      _outputRelationshipRevision++;
      _lastOutputRelationships = List.of(engine.outputRelationships);
      _lastOutputRelationshipsValid = engine.outputRelationshipsValid;
      _outputContextRevisionBase++;
      _invalidateDerived();
      final selected = _selectedOutputTarget;
      if (selected != null) {
        _selectedOutputTarget =
            _canonicalOutput(selected, 'processing') ?? selected;
      }
    }
    final eq = engine.locks.isNotEmpty && _outputProcessingTarget != null
        ? engine.destinationControls
              .where(
                (control) =>
                    control.target == _outputProcessingTarget &&
                    control.surface == 'output_geq',
              )
              .firstOrNull
        : null;
    final unavailable =
        locked || (eq != null && !_accessDestinationAllowed(eq));
    if (_outputLastLocked != unavailable) {
      _outputLastLocked = unavailable;
      _outputLockRevision++;
      _outputContextRevisionBase++;
    }
  }

  String? _selectedOutputTarget;
  String? get _outputProcessingTarget => _selectedOutputTarget;
  @override
  set _outputProcessingTarget(String? value) {
    if (_selectedOutputTarget == value) return;
    _outputContextRevisionBase++;
    _selectedOutputTarget = value;
  }

  @override
  Map<String, String> get outputTargets {
    final names = <String, String>{};
    // Without controls of its own, the main output still has its sends here.
    final main = engine.strips
        .where((strip) => strip.key == _primaryMainTarget)
        .firstOrNull;
    if (main != null &&
        accessTargetAllowed(main.key) &&
        _stripRoutes(main.ch) &&
        !outputProcessingControls.any((c) => c.target == main.key)) {
      names[main.key] = engine.stripName(main);
    }
    for (final control in outputProcessingControls) {
      if (!accessTargetAllowed(control.target)) continue;
      names.putIfAbsent(control.target, () {
        final label = control.destinationName;
        if (control.targetName?.isNotEmpty == true) return label;
        final strip = engine.strips
            .where((strip) => strip.key == control.target)
            .firstOrNull;
        final name = strip == null ? '' : engine.givenName(strip);
        return name.isEmpty ? label : '$label · $name';
      });
    }
    return Map.unmodifiable(names);
  }

  @override
  String? get outputProcessingTarget => _outputProcessingTarget == null
      ? null
      : _canonicalOutput(_outputProcessingTarget!, 'processing');
  @override
  List<DestinationControlVm> get outputProcessingControls => List.unmodifiable(
    engine.destinationControls.where(
      (control) =>
          control.surface.startsWith('output_') &&
          control.surface != 'output_link' &&
          control.surface != 'output_rta' &&
          _canonicalOutput(control.target, 'processing') == control.target,
    ),
  );

  @override
  String get masterProcessingTarget =>
      _canonicalOutput(_processingTargetForAccessBus(_busId), 'processing') ??
      '';

  @override
  int? mixChannel(String id) {
    final target = _canonicalOutput(
      _processingTargetForAccessBus(id),
      'processing',
    );
    return engine.strips.where((s) => s.key == target).firstOrNull?.ch;
  }

  @override
  String get _primaryMainTarget {
    for (final family in engine.topology) {
      if (family['kind'] != 'main' ||
          family['first'] is! num ||
          family['count'] is! num ||
          (family['count'] as num) < 1) {
        continue;
      }
      final first = (family['first'] as num).toInt();
      final strip = engine.strips.where((s) => s.ch == first).firstOrNull;
      if (strip != null) return strip.key;
      return '';
    }
    // Some providers expose a separate main master without a strip family.
    // Only use its legacy target once a real master value has arrived.
    if (engine.connected &&
        (engine.mainFader != null || engine.mainMuted != null)) {
      return 'main';
    }
    return '';
  }

  // Only opt into strip editors for a matching output and topology. A
  // destination ID alone must never fall back to the previous input strip.
  @override
  OutputEqSelector? _outputEqFor(String target) {
    final policy = mixerProviderPolicy(engine.driver);
    if (!policy.masterChannelProcessing ||
        !accessFamilyAllowed(AccessFamily.masterDsp) ||
        !accessTargetAllowed(target)) {
      return null;
    }
    return policy.outputEqSelector(engine.destinationControls
        .where((control) => control.target == target));
  }

  @override
  OutputEqSelector? get outputEqSelector {
    final target = _outputProcessingTarget;
    if (target == null ||
        !engine.capsReady ||
        !engine.strips.any((s) => s.key == target && s.ch == _channel) ||
        !_stripParamApplies(_channel, 'eq_on')) {
      return null;
    }
    return _outputEqFor(target);
  }


  /// Whether the output page shows the strip of the main output.
  bool get mainOutputOpen =>
      _outputProcessingTarget == stripKey && _isMain(_channel);

  bool _isMain(int ch) => _presetFamily(ch)?['kind'] == 'main';

  @override
  void openOutputProcessing(String target) {
    final canonical = _canonicalOutput(target, 'processing');
    if (canonical == null) return;
    target = canonical;
    if (!accessTargetAllowed(target) ||
        !accessFamilyAllowed(AccessFamily.masterDsp) ||
        !outputTargets.containsKey(target)) {
      return;
    }
    _forgetReviewed(settled: true);
    final strip = engine.strips.where((s) => s.key == target).singleOrNull;
    final needsStrip = strip != null &&
        (_isMain(strip.ch) ||
            _stripParamApplies(strip.ch, 'eq_on') &&
                _outputEqFor(target) != null);
    if (_outputProcessingTarget == target &&
        (!needsStrip || strip.ch == _channel)) {
      return;
    }
    if (needsStrip) _selectProcessorStrip(strip.ch);
    _outputProcessingTarget = target;
    for (final row in busRows) {
      if (_processingTargetForAccessBus(row.id) == target) {
        selectBus(row.id);
        break;
      }
    }
    notifyListeners();
  }
}
