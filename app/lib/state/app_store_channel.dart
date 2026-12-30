part of 'app_store.dart';

// Selected channel processing, assignments and sends.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreChannelContract {
  int get _channel;
  Map<String, Object> _preampExpect(int channel);
  ChannelPreampScopeVm? preampScopeFor(int channel);
  Map<String, dynamic>? _activePreampStateFor(int channel);
  List<double>? preampGainRangeFor(int channel);
  void _selectProcessorStrip(int ch);
  set _focusCh(int? value);
  bool get locked;

  /// Whether an answer of the mixer ended the wait for a sent value.
  bool _observeSent(Map<String, dynamic> frame);
  bool _pollSent(double now);
  void _forgetSent();

  /// Whether an open page follows this value by itself, so that it can move
  /// without the store.
  bool _movesAlone(int ch, String field);
  void _noteValue(int ch, String field);

  /// Whether values that moved alone have come to rest.
  bool _pollValues(double now);
}

/// The assignment that puts a channel in the DCA [ch]. Null for a strip that is
/// not a DCA.
String? _dcaField(EngineState engine, int ch) {
  var before = 0;
  for (final family in engine.topology.where((f) => f['kind'] == 'dca')) {
    final first = (family['first'] as num).toInt();
    final count = (family['count'] as num).toInt();
    if (ch >= first && ch < first + count) {
      return 'dca${before + ch - first + 1}_assign';
    }
    before += count;
  }
  return null;
}

final _sendPanField = RegExp(r'^send([1-9]\d*)_pan$');
final _eqCutField = RegExp(r'^eq([1-9]\d*)_(gain|q)$');
final _eqQField = RegExp(r'^eq([1-9]\d*)_q$');
final _eqRangeField = RegExp(r'^eq[1-9]\d*_(freq|gain|q)$');
final _dynamicsRangeField = RegExp(
  r'^(gate|comp)_(thr|range|att|hold|rel|ratio|knee|makeup|filter_freq|mix)$',
);

class _ValueNote extends ChangeNotifier {
  bool get heard => hasListeners;
  void moved() => notifyListeners();
}

mixin _AppStoreChannel on _AppStoreContext {
  // --- channel page state ---
  @override
  int _channel = 0;
  ChannelTab _tab = ChannelTab.input;
  int _eqBand = 1;
  @override
  int? _focusCh;

  // ------------------------------------------------------------------
  // ChannelStore
  // ------------------------------------------------------------------
  @override
  List<DestinationControlVm> get rtaSettings => List.unmodifiable(
      engine.destinationControls.where((row) => row.surface == 'output_rta'));

  @override
  List<DestinationControlVm> get inputInserts => List.unmodifiable(engine
      .destinationControls
      .where((row) =>
          row.surface == 'input_insert' &&
          row.target == stripKey &&
          _destinationOpen(row)));

  @override
  List<DestinationControlVm> get automixSettings =>
      _leafApplies('automix_group') || _leafApplies('automix_weight')
          ? List.unmodifiable(engine.destinationControls
              .where((row) =>
                  row.surface == 'automix_settings' && _destinationOpen(row)))
          : const [];

  @override
  ({String label, DestinationControlVm control})? get automixSwitch {
    final group = mixerProviderPolicy(engine.driver).automixGroup(paramNum);
    if (group == null) return null;
    for (final row in automixSettings) {
      if (row.target == 'automix' && row.id == group.id) {
        return (label: group.label, control: row);
      }
    }
    return null;
  }

  @override
  AutomixGainState get automixGainState {
    final group = paramNum('automix_group');
    final choices = automixGroupChoices(paramMetadata('automix_group'));
    if (!_leafApplies('automix_group') ||
        ps.isPending(_maps, _channel, 'automix_group') ||
        group == null ||
        parameterStepIndex(choices, group) < 0) {
      return AutomixGainState.unavailable;
    }
    return mixerProviderPolicy(engine.driver)
        .automixGainState(group, automixSettings);
  }

  // Current open channel index.

  int get channelIndex => _channel;

  // Select the open channel on shell navigation.

  void openChannel(int ch) {
    _forgetReviewed(settled: true);
    final wasOutput = outputProcessingTarget != null;
    _outputProcessingTarget = null;
    if (!wasOutput && _channel == ch) return;
    _selectProcessorStrip(ch);
    wasOutput ? notifyListeners() : _notifyOpenChannel();
  }

  @override
  void _selectProcessorStrip(int ch) {
    if (_channel == ch) return;
    _releaseLinkedMotions();
    _channel = ch;
    _syncSelectedChannelMeters();
    _observeGain();
    engine.clearAudioSpectrum();
    engine.spectrum.clear();
    _spectrum.value = const [];
    _audioSpectrum.value = null;
    _clearAudioSpectrumPeaks();
    cmdFocus();
    _invalidateDerived(); // sends are channel-scoped (sendN_on)
  }

  @override
  String get stripKey =>
      engine.strips.where((s) => s.ch == _channel).firstOrNull?.key ??
      'ch/${(_channel + 1).toString().padLeft(2, '0')}';
  @override
  int get connectionEpoch => engine.session;

  @override
  String get displayName {
    if (stripKey == 'main') return 'Main LR';
    for (final s in engine.strips) {
      if (s.ch == _channel) return engine.stripName(s);
    }
    return 'CH${(_channel + 1).toString().padLeft(2, '0')}';
  }

  @override
  String get channelNumber => stripKey == 'main' ? 'LR' : '${_channel + 1}';

  @override
  ValueNotifier<double> faderNote() => faderOf(_channel);

  @override
  Object? get channelFaderIdentity => _directFaderIdentity(_channel);

  @override
  void setFaderDb(double db) {
    final position = _typedFaderPosition(db, faderNote().value);
    if (position != null) setFader(_channel, position);
  }

  @override
  List<double>? get faderEntryRange {
    // Simulation explicitly uses the UI law. Unknown native laws stay disabled.
    if (engine.driver == 'sim') return [-90, 10];
    final law = lawForDriver(engine.driver);
    if (law == null) return null;
    final grid = _faderGrid;
    final first = grid == null ? law.floorDb : law.toDb(1 / grid.intervals);
    return [
      first.clamp(-90, 10).toDouble(),
      law.topDb.clamp(-90, 10).toDouble()
    ];
  }

  /// The strip and field that hold a parameter of the open channel.
  (int, String)? _paramSlot(String leaf) {
    var field = _providerLeaf(engine, leaf);
    final ch = _canonicalParamChannel(_channel, field);
    if (ch == null) return null;
    final context = _paramOutputContext(_channel, field);
    if (context != null) {
      final canonical = _canonicalSendField(field, context);
      if (canonical == null) return null;
      field = canonical;
    }
    return (ch, field);
  }

  // What moves with every step of a drag on the Gate, Comp, Input and EQ pages.
  static final _movingField = RegExp(r'^(?:gain|trim|delay_ms|automix_weight|'
      r'(?:gate|comp)_'
      r'(?:thr|range|att|hold|rel|ratio|knee|makeup|mix|filter_freq|filter_q)|'
      r'\w+:(?:width|input_balance|hcf_freq|'
      r'filter_(?:tilt|low|high|ap[12]_freq|ap2_q)))$');

  // One for each value and, without a field, one for the whole channel.
  final Map<(int, String), _ValueNote> _valueNotes = {};
  double? _valueMovedAt;

  /// After this long without a move, everything else reads the values too.
  static const _valueRestMs = 300;

  @override
  Listenable get valueChanges => _valueNote(_channel, '');

  @override
  Listenable valueChangesOf(String leaf) {
    final (ch, field) = _paramSlot(leaf) ?? (_channel, leaf);
    return _valueNote(ch, field);
  }

  _ValueNote _valueNote(int ch, String field) =>
      _valueNotes.putIfAbsent((ch, field), _ValueNote.new);

  @override
  bool _movesAlone(int ch, String field) =>
      _movingField.hasMatch(field) &&
      (_valueNotes[(ch, field)]?.heard == true ||
          _valueNotes[(_channel, '')]?.heard == true) &&
      _paramSlot(field) == (ch, field) &&
      // The first reading and a shared or linked value change what is offered.
      engine.valueKnown(ch, field) &&
      _linkedEditFields(field) == null &&
      (field != 'gain' || preampScope == null);

  @override
  void _noteValue(int ch, String field) {
    _valueMovedAt = _nowMs();
    _valueNotes[(ch, field)]?.moved();
    _valueNotes[(_channel, '')]?.moved();
  }

  @override
  bool _pollValues(double now) {
    final at = _valueMovedAt;
    if (at == null || (now - at).abs() < _valueRestMs) return false;
    _valueMovedAt = null;
    return true;
  }

  Object? _paramValue(String leaf) {
    final slot = _paramSlot(leaf);
    if (slot == null) return null;
    final (ch, field) = slot;
    return _linkedMotionValue(ch, field) ??
        ps.optimisticValue(_maps, ch, field);
  }

  // Guarded values are sent once and never count as the value of the mixer
  // before it says so. Only the control that was moved shows them.
  final _sentValues =
      <(int, String), ({SentParam sent, Object? before, double at})>{};

  @override
  SentParam? sentParam(String leaf) => _sentValues[_paramSlot(leaf)]?.sent;

  void _noteSent(int ch, String field, Object value) {
    if (value is! num) return;
    _sentValues[(ch, field)] = (
      sent: (value: value.toDouble(), metadata: paramMetadata(field)),
      before: _maps.confirmed[ch]?[field],
      at: _nowMs(),
    );
    notifyListeners();
  }

  @override
  bool _observeSent(Map<String, dynamic> frame) {
    if (_sentValues.isEmpty) return false;
    final ch = frame['ch'];
    final waiting = _sentValues.length;
    switch (frame['type']) {
      case 'error':
        _sentValues.removeWhere((slot, _) => ch == null || slot.$1 == ch);
      case 'param' || 'params':
        // An older reading can still arrive first.
        _sentValues.removeWhere((slot, wait) {
          final now = _maps.confirmed[slot.$1]?[slot.$2];
          return slot.$1 == ch && now != null && now != wait.before;
        });
    }
    return _sentValues.length != waiting;
  }

  @override
  bool _pollSent(double now) {
    if (_sentValues.isEmpty) return false;
    final waiting = _sentValues.length;
    _sentValues.removeWhere((_, wait) => now - wait.at >= ps.confirmTimeoutMs);
    return _sentValues.length != waiting;
  }

  @override
  void _forgetSent() => _sentValues.clear();

  @override
  double? paramNum(String leaf) {
    final v = _paramValue(leaf);
    return v is num ? v.toDouble() : null;
  }

  @override
  bool? paramBool(String leaf) {
    final v = _paramValue(leaf);
    return v is bool ? v : null;
  }


  @override
  bool get capabilitiesReady => engine.capsReady;

  @override
  Map<String, dynamic>? paramMetadata(String leaf) {
    final desk = _providerLeaf(engine, leaf);
    final metadata =
        parameterPresentation(engine.parameterMetadata[desk], paramNum,
            stripKind: _presetFamily(_channel)?['kind'] as String?);
    if (desk == _providerLeaf(engine, 'provider:delay_unit') &&
        metadata != null) {
      final choices = metadata['choices'];
      final policy = mixerProviderPolicy(engine.driver);
      if (choices is! List || !policy.supportsDelayCodec) {
        return {...metadata, 'choices': const [], 'available': false};
      }
      final supported = choices.where((choice) {
        if (choice is! Map || choice['value'] is! num) return false;
        final value = choice['value'] as num;
        return value.isFinite &&
            value == value.roundToDouble() &&
            policy.delayUnit(value.toInt()) != null;
      }).toList(growable: false);
      return {
        ...metadata,
        'choices': supported,
        if (supported.isEmpty) 'available': false
      };
    }
    if (desk == 'gain' &&
        mixerProviderPolicy(engine.driver).requiresRoutedPreamp &&
        metadata != null) {
      final range = preampGainRange;
      if (range == null) return {...metadata, 'available': false};
      return {...metadata, 'min': range.first, 'max': range.last};
    }
    return metadata;
  }

  @override
  bool paramApplies(String leaf) =>
      _leafApplies(leaf) &&
      (engine.clientPolicy?.waiting == true ||
          _accessParamAllowed(_channel, _providerLeaf(engine, leaf),
              lasting: true));

  /// Whether the mixer has it here, also where this device may not change it.
  bool _leafApplies(String leaf) {
    final field = _providerLeaf(engine, leaf);
    return _stripParamApplies(_channel, field) &&
        (engine.clientPolicy?.allowsPatching != false || !_choosesInput(field));
  }

  /// Keep a drag across its own level echoes. Text entries and menus also
  /// compare the exact reviewed values through linkedEditContext.
  @override
  Object? sendGestureContext(int slot) {
    final scope = _inputScope(_channel, 'send${slot}_level');
    if (scope == null) return null;
    return (
      engine.syncEpoch,
      scope.members.join(','),
      scope.fields.join(','),
      scope.mode,
      scope.route,
      scope.generation,
      scope.revision,
    );
  }

  @override
  ({Object context, bool paired})? linkedEditContext(String leaf) {
    final field = _providerLeaf(engine, leaf);
    if (field.startsWith('send')) return _sendEditContext(_channel, field);
    final fields = _linkedEditFields(field);
    if (fields == null) return null;
    final edit = _linkedEdit(_channel, field, fields,
        settling: _linkedMotion(_channel, fields) != null);
    if (edit == null) return null;
    // An own edit that arrives does not close the control that is in use.
    final rows = _reviewedRows(edit.rows);
    if (identical(rows, edit.rows)) return edit.identity;
    return (
      context: (edit.scope, jsonEncode(rows)),
      paired: edit.identity.paired,
    );
  }

  @override
  String? localAccessMessage(String leaf) {
    final field = _providerLeaf(engine, leaf);
    final target = _paramOutputTarget(_channel, field);
    if (target != null && _canonicalOutput(target, _paramOutputFamily(field)) == null) {
      return _outputRelationship(target)?.unavailableReason ?? 'This output control is unavailable.';
    }
    final unavailable = _sendUnavailable(field);
    if (unavailable != null) return unavailable;
    return _accessParamAllowed(_channel, field) ? null : 'Limited on this device';
  }

  @override
  bool supports(String leaf) {
    final desk = _providerLeaf(engine, leaf);
    if (!_leafApplies(leaf)) return false;
    final stage = _inputStageLeaf(desk);
    if (stage != null && _inputStage(_channel, desk, stage) == null) {
      return false;
    }
    final fields = _linkedEditFields(desk);
    if (fields != null &&
        _linkedEdit(_channel, desk, fields,
                settling: _linkedMotion(_channel, fields) != null) ==
            null) {
      return false;
    }
    if (outputProcessingTarget != null && desk.startsWith('eq')) {
      final selector = outputEqSelector;
      if (selector == null || selector.active == null ||
          (desk != 'eq_on' && selector.active != OutputEqKind.parametric)) {
        return false;
      }
    }
    if (mixerProviderPolicy(engine.driver).requiresRoutedPreamp &&
        (desk == 'gain' || desk == 'phantom')) {
      if ((desk == 'gain' ? preampGainAvailable : preampPhantomAvailable) !=
          true) {
        return false;
      }
      final scope = preampScope;
      if (scope != null &&
          (!scope.editable ||
              (desk == 'gain' ? scope.gain : scope.phantom) == null)) {
        return false;
      }
    }
    if (!_accessParamAllowed(_channel, desk) ||
        !engine.capsReady ||
        _presetEditingBlocked(_channel, desk)) {
      return false;
    }
    if ((_MixSend.levelPattern.hasMatch(desk) || _sendProfile(_channel, desk) != null) &&
        _nativeInputReady(_channel, desk) == false) {
      return false;
    }
    final presentation = paramMetadata(desk);
    if (presentation?['hidden'] == true ||
        presentation?['available'] == false) {
      return false;
    }
    final sendPan = _sendPanField.firstMatch(desk);
    if (sendPan != null &&
        !_sendDestinationIsStereo(
            paramMetadata('send${sendPan[1]}_level')?['destination'])) {
      return false;
    }
    final cutControl = _eqCutField.firstMatch(desk);
    if (cutControl != null && _eqFixedCut(int.parse(cutControl[1]!))) {
      return false;
    }
    // Fixed-slope shelves retain the bell Q but cannot edit it, including
    // through pinch or a previously focused numeric readout.
    final eqQ = _eqQField.firstMatch(desk);
    if (eqQ != null) {
      final band = int.parse(eqQ[1]!);
      final shape = EqFilterShape.fromValue(_eqPresentationType(band));
      if (!mixerProviderPolicy(engine.driver).eqQEditable(shape) ||
          paramMetadata('eq${band}_type')?['curve'] == 'fixed_shelf' &&
              (shape == EqFilterShape.lowShelf ||
                  shape == EqFilterShape.highShelf)) {
        return false;
      }
    }
    return engine.supportedParams.contains(desk) &&
        (mixerProviderPolicy(engine.driver).offlineValues ||
            (engine.connected && engine.valueKnown(_channel, desk)));
  }

  @override
  Map<String, Object> _preampExpect(int channel) => {
        for (final field in [
          'source_a',
          'source_b',
          'source_select',
          'source',
          'usbreturn',
          if (mixerProviderPolicy(engine.driver).preampStateLeaf != null)
            mixerProviderPolicy(engine.driver).preampStateLeaf!,
        ])
          if (engine.supportedParams.contains(field) &&
              ps.optimisticValue(_maps, channel, field) != null)
            field: ps.optimisticValue(_maps, channel, field)!,
      };

  @override
  void matchPreampGain(ChannelPreampScopeVm reviewed, double value) {
    final policy = mixerProviderPolicy(engine.driver);
    final approval = policy.gainMatchApproval;
    final leaf = policy.preampStateLeaf;
    final scope = preampScope;
    if (scope == null || approval == null || leaf == null ||
        !reviewed.editable || !scope.editable || !supports('gain') ||
        reviewed.context != scope.context || reviewed.gain != scope.gain ||
        scope.gain == null || !value.isFinite ||
        !scope.gainMatch.any((row) => row.gain == value)) {
      return;
    }
    final expected = _preampExpect(_channel);
    if (expected['source'] != scope.source || expected[leaf] is! String) return;
    // The selected input's current gain can still change its partners.
    _send(Cmds.paramGuarded(_channel, 'gain', value, {
      ...expected,
      'gain': scope.gain!,
      approval: true,
    }));
  }

  @override
  void cmdParam(String leaf, Object value) {
    var desk = _providerLeaf(engine, leaf);
    if (desk == 'name') return; // Use the captured-target rename contract.
    if (desk == 'gain' && preampScope?.gainMatch.isNotEmpty == true) return;
    if (!supports(desk)) return;
    if (value is num && !value.isFinite) return;
    final metadata = paramMetadata(desk);
    final requested = metadata?['step'] == null
        ? value
        : value is num
            ? parameterStep(metadata)?.resolve(value.toDouble())
            : null;
    if (requested == null) return;
    final automix = desk == 'automix_group' || desk == 'automix_weight';
    final choices = desk == 'automix_group'
        ? automixGroupChoices(metadata)
        : parameterChoices(metadata);
    if (desk == 'automix_group' && choices.isEmpty) return;
    if (desk == 'automix_weight') {
      final range = parameterRange(metadata);
      if (range == null ||
          requested is! num ||
          requested < range.first ||
          requested > range.last) {
        return;
      }
    }
    if (choices.isNotEmpty &&
        (requested is! num ||
            !choices.any((c) => (c.value - requested).abs() < .0001))) {
      return;
    }
    // DSP edits (including delayed ChannelWrites flushes) use the current
    // driver limits. Hydration remains untouched, even outside these limits.
    final isDspRange =
        desk == 'hpf_freq' ||
        mixerProviderPolicy(engine.driver).isProviderDspRange(desk) ||
        _eqRangeField.hasMatch(desk) ||
        _dynamicsRangeField.hasMatch(desk);
    final range = isDspRange ? _editableRange(desk) : null;
    if (isDspRange && (range == null || requested is! num)) return;
    var coerced = range == null
        ? requested
        : (requested as num).toDouble().clamp(range.first, range.last);
    if (metadata?['grid'] != null) {
      final grid = ParameterGrid.fromMetadata(metadata);
      if (grid == null || coerced is! num) return;
      coerced = grid.snap(coerced.toDouble());
    }
    if (metadata?['detents'] != null) {
      if (coerced is! num) return;
      final detent = parameterDetent(metadata, coerced.toDouble());
      if (detent == null) return;
      coerced = detent;
    }
    coerced =
        mixerProviderPolicy(engine.driver).quantizeParameter(desk, coerced);
    // Capture family authority before the coalescer can outlive this selection.
    final context = _paramOutputContext(_channel, desk);
    final canonicalChannel = _canonicalParamChannel(_channel, desk);
    if (canonicalChannel == null) return;
    final ch = canonicalChannel;
    if (context != null) {
      final canonicalField = _canonicalSendField(desk, context);
      if (canonicalField == null) return;
      desk = canonicalField;
      if (RegExp(r'^sub[1-9]\d*$').hasMatch(desk)) {
        final field = 'sub${int.parse(context.target.split('/').last)}';
        if (!engine.supportedParams.contains(field)) return;
        desk = field;
      }
    }
    if ((_MixSend.levelPattern.hasMatch(desk) || _sendProfile(ch, desk) != null) &&
        _writeNativeInput(ch, desk, coerced)) {
      return;
    }
    if (_queueScopedSend(ch, desk, coerced)) {
      _invalidateDerived();
      if (_AppStorePoll._sendHotField.hasMatch(desk)) {
        _syncSendParamNotes();
      } else {
        notifyListeners();
      }
      return;
    }
    final stage = _inputStageLeaf(desk);
    if (stage != null) {
      final scope = _inputStage(ch, desk, stage);
      if (scope == null || coerced == scope.observed) return;
      _send(Cmds.paramGuarded(
          ch, desk, coerced, {stage: scope.guard, desk: scope.observed}));
      _noteSent(ch, desk, coerced);
      return;
    }
    final fields = _linkedEditFields(desk);
    if (fields != null) {
      // The value where a control was left must arrive, also when an earlier
      // edit of its group is still on its way.
      if (isDspRange || _linkedMotion(ch, fields) != null) {
        _queueLinkedEdit(ch, desk, coerced, fields);
        return;
      }
      final edit = _linkedEdit(ch, desk, fields);
      if (edit == null || coerced == edit.observed) return;
      _send(Cmds.paramGuarded(ch, desk, coerced, edit.expected));
      _noteSent(ch, desk, coerced);
      return;
    }
    final expected = desk == 'gain' || desk == 'phantom'
        ? _preampExpect(ch)
        : <String, Object>{};
    if (desk == 'gain' || desk == 'phantom') {
      final scope = preampScope;
      if (scope != null) {
        final observed = desk == 'gain' ? scope.gain : scope.phantom;
        if (!scope.editable || observed == null || observed == coerced) return;
        // One intentional release or confirmation. Never light 48 V or
        // move another strip's gain based on an optimistic local echo.
        _send(Cmds.paramGuarded(ch, desk, coerced, {...expected, desk: observed}));
        _noteSent(ch, desk, coerced);
        return;
      }
    }
    if (automix && _leafApplies('automix_group')) {
      final group = paramNum('automix_group');
      final options = automixGroupChoices(paramMetadata('automix_group'));
      if (group == null ||
          parameterStepIndex(options, group) < 0 ||
          ps.isPending(_maps, ch, 'automix_group')) {
        return;
      }
      expected['automix_group'] = group;
    }
    Object automixContext() => (
          stripKey,
          controlAccessEpoch,
          jsonEncode(paramMetadata(desk)),
          jsonEncode(paramMetadata('automix_group')),
        );
    final captured = automix ? automixContext() : null;
    final dynamics = dynamicsEditContext(desk, paramNum, paramBool);
    final access = controlAccessEpoch;
    final selectedEq = desk.startsWith('eq')
        ? outputEqSelector?.control : null;
    _maps.confirmed.putIfAbsent(ch, () => {});
    ps.noteOptimistic(_maps, ch, desk, coerced, _nowMs());
    final epoch = engine.session;
    _coalescer.offer('param:$ch:$desk', () {
      if (engine.session != epoch ||
          (context != null && !_outputEditCurrent(context))) {
        return;
      }
      if (_maps.pending[ps.pendingKey(ch, desk)]?.value != coerced) return;
      if (!_accessParamAllowed(ch, desk) ||
          (selectedEq != null && selectedEq != outputEqSelector?.control) ||
          (automix && (captured != automixContext() || !supports(desk))) ||
          (dynamics != null &&
              (_channel != ch ||
                  controlAccessEpoch != access ||
                  !supports(desk) ||
                  dynamics != dynamicsEditContext(desk, paramNum, paramBool))) ||
          expected.entries.any((e) {
            if (e.key == desk) return _maps.confirmed[ch]?[desk] != e.value;
            return ps.optimisticValue(_maps, ch, e.key) != e.value;
          })) {
        if (_maps.pending[ps.pendingKey(ch, desk)]?.value == coerced) {
          _maps.pending.remove(ps.pendingKey(ch, desk));
          if (dynamics != null && _channel == ch) {
            _invalidateDerived();
            notifyListeners();
          }
        }
        return;
      }
      _send(
        expected.isEmpty
            ? Cmds.param(ch, desk, coerced, relationship: context?.relationship)
            : Cmds.paramGuarded(
                ch,
                desk,
                coerced,
                expected,
                relationship: context?.relationship,
              ),
      );
    }, continuous: coerced is num && choices.isEmpty);
    _invalidateDerived(); // optimistic send reads feed sends
    if (_AppStorePoll._sendHotField.hasMatch(desk)) {
      _syncSendParamNotes();
    } else if (_AppStorePoll._eqHotField.hasMatch(desk)) {
      _noteEq(ch, desk);
    } else if (_movesAlone(ch, desk)) {
      _noteValue(ch, desk);
    } else {
      notifyListeners();
    }
  }

  @override
  void cmdFocus() {
    _focusCh = _channel;
    _sendFocus();
  }

  /// Read this effect before the others. Null when none is open.
  void focusEffect(int? slot) {
    if (_api is! LastKnownEngine) _sendFocus(fx: slot ?? 0);
  }

  void _sendFocus({int? fx}) {
    // Processing readiness requires independent link readback for both
    // members, even while unlinked. Use provider identities (Return pairs
    // need not start at an even strip ID), and keep the open channel first.
    final pair =
        engine.stereoPairs.where((p) => p.contains(_channel)).firstOrNull;
    _send(Cmds.focus([
      _channel,
      if (pair != null) ...pair.where((ch) => ch != _channel),
      for (final ch in {..._settingChannels, ..._fixChannels})
        if (ch != _channel && pair?.contains(ch) != true) ch,
    ], fx: fx));
  }

  @override
  void cmdLock() => _send(Cmds.lock(_channel));

  @override
  void cmdUnlock() => _send(Cmds.unlock(_channel));

  double? sendPan(int slot) {
    if (!supports('send${slot}_pan')) return null;
    final value = paramNum('send${slot}_pan');
    return value == null ? null : value.clamp(-100, 100) / 100;
  }

  @override
  void setSendPan(int slot, double pan) =>
      cmdParam('send${slot}_pan', pan.clamp(-1.0, 1.0) * 100);

  @override
  bool? get mainAssigned =>
      supports('lr_assign') ? paramBool('lr_assign') : null;
  @override
  void setMainAssigned(bool on) => cmdParam('lr_assign', on);
  @override
  String? get groupAssignment => _dcaField(engine, _channel);

  @override
  int get dcaCount => _assignmentCount('dca');

  int _assignmentCount(String family) {
    final pattern = RegExp('^$family([1-9][0-9]*)_assign\$');
    return engine.supportedParams
        .map((id) => int.tryParse(pattern.firstMatch(id)?.group(1) ?? ''))
        .whereType<int>()
        .where((n) => _leafApplies('$family${n}_assign'))
        .fold(0, math.max);
  }

  @override
  bool? dcaAssigned(int group) => supports('dca${group + 1}_assign')
      ? paramBool('dca${group + 1}_assign')
      : null;
  @override
  String dcaGroupLabel(int group) {
    for (final family in engine.topology) {
      if (family['kind'] == 'dca' && family['name_prefix'] is String) {
        return '${family['name_prefix']} ${group + 1}';
      }
    }
    final label =
        paramMetadata('dca${group + 1}_assign')?['label'] as String? ??
            'VCA ${group + 1}';
    final match =
        RegExp(r'^dca(\s*\d+)$', caseSensitive: false).firstMatch(label);
    return match == null ? label : 'DCA${match[1]}';
  }

  /// Whether this strip has [field] on the connected mixer, ready or not.
  bool stripOffers(int channel, String field) =>
      _stripParamApplies(channel, _providerLeaf(engine, field)) ||
      field == 'solo' &&
          (_targetSolo(channel) != null ||
              _inputSoloDescriptor(channel) != null ||
              engine.observedSolo(channel) != null);

  bool stripHasProcessor(int channel, ChannelTab tab) {
    final leaf = switch (tab) {
      ChannelTab.eq => _eqLeaf(channel),
      ChannelTab.gate => 'gate_on',
      ChannelTab.comp => 'comp_on',
      ChannelTab.input => null,
    };
    return leaf == null || _stripParamApplies(channel, _providerLeaf(engine, leaf));
  }

  List<double>? eqPreviewFor(int channel) {
    if (channel < 0) return outputEqResponse(masterProcessingTarget);
    final eq = _eqPreviewVm(channel);
    return eq == null ? null : eqResponseDb(eq);
  }

  /// Per-band contributions behind [eqPreviewFor], keyed like the channel EQ
  /// graph (0 = high-pass, then the provider band number). Null when the
  /// preview itself is unavailable; empty while EQ is off.
  List<EqPreviewBand>? eqPreviewBandsFor(int channel) {
    final eq = _eqPreviewVm(channel);
    if (eq == null) return null;
    if (!eq.on) return const [];
    return [
      if (eq.hpfOn && eq.hpfInResponse)
        (
          band: 0,
          response: eqResponseDb(ChannelEqVm(
              hpfOn: true, hpfF: eq.hpfF, hpfSlope: eq.hpfSlope))
        ),
      for (final band in eq.bands.where((b) => b.on))
        (band: band.band, response: eqResponseDb(ChannelEqVm(bands: [band]))),
    ];
  }

  @override
  List<double>? outputEqResponse(String target) =>
      _outputEq(target)?.response;

  ({ChannelEqVm eq, List<double> response})? _outputEq(String target) =>
      outputEq(
          engine.destinationControls.where((c) => c.target == target),
          mixerProviderPolicy(engine.driver));

  ChannelEqVm? _eqPreviewVm(int channel) {
    // -1 stands for a main output that has no strip.
    if (channel < 0) return _outputEq(masterProcessingTarget)?.eq;
    Object? value(String leaf) =>
        ps.optimisticValue(_maps, channel, _providerLeaf(engine, leaf));
    double? number(String leaf) {
      final v = value(leaf);
      return v is num && v.isFinite ? v.toDouble() : null;
    }

    bool applies(String leaf) =>
        _stripParamApplies(channel, _providerLeaf(engine, leaf));
    final on = applies('eq_on') ? value('eq_on') : applies('eq1_gain');
    if (on is! bool) return null;
    if (!on) return const ChannelEqVm(on: false);
    final count = mixerProviderPolicy(engine.driver).eqBandCount(
        mixerProviderPolicy(engine.driver).eqBandCountLeaf == null
            ? null
            : number(mixerProviderPolicy(engine.driver).eqBandCountLeaf!),
        applies('eq6_gain'));
    final cutModel = mixerProviderPolicy(engine.driver).cutModel;
    final bands = <EqBandVm>[];
    for (var b = 1; b <= count; b++) {
      final bandOn = value('eq${b}_on');
      if (applies('eq${b}_on') && bandOn is! bool) return null;
      final native = number('eq${b}_type')?.toInt();
      final type =
          mixerProviderPolicy(engine.driver).eqPresentationType(native);
      final shape = EqFilterShape.fromValue(type);
      final f = number('eq${b}_freq');
      if (shape?.hasResponseModel(
                  cutModel: cutModel, bellModel: _eqBellModel) !=
              true ||
          f == null ||
          f <= 0) {
        return null;
      }
      final fixedCut =
          shape == EqFilterShape.lowCut || shape == EqFilterShape.highCut;
      final g = number('eq${b}_gain');
      final q = number('eq${b}_q');
      if (!fixedCut && (g == null || q == null || q <= 0)) return null;
      final metadata = parameterPresentation(
          engine.parameterMetadata['eq${b}_type'], number);
      bands.add(EqBandVm(
          band: b,
          name: '',
          on: applies('eq${b}_on') && bandOn is bool ? bandOn : true,
          f: f,
          g: g ?? 0,
          q: q ?? 1,
          type: type,
          cutModel: cutModel,
          bellModel: _eqBellModel,
          shelfModel: mixerProviderPolicy(engine.driver).shelfModel,
          shelfUsesQ: mixerProviderPolicy(engine.driver).shelfUsesQ &&
              metadata?['curve'] != 'fixed_shelf'));
    }
    var hpfOn = false;
    var hpfF = 80.0;
    if (mixerProviderPolicy(engine.driver).hpfInResponse &&
        !applies('hpf_on') && applies('hpf_freq')) {
      final f = number('hpf_freq');
      if (f == null || f <= 0) return null;
      hpfOn = _cutsLows(f);
      hpfF = f;
    } else if (mixerProviderPolicy(engine.driver).hpfInResponse &&
        applies('hpf_on')) {
      final enabled = value('hpf_on');
      if (enabled is! bool) return null;
      hpfOn = enabled;
      if (hpfOn) {
        final f = number('hpf_freq');
        if (f == null || f <= 0) return null;
        hpfF = f;
      }
    }
    return ChannelEqVm(
        on: true,
        hpfOn: hpfOn,
        hpfF: hpfF,
        hpfSlope:
            mixerProviderPolicy(engine.driver).hpfSlope(number('hpf_slope')),
        hpfInResponse: mixerProviderPolicy(engine.driver).hpfInResponse,
        bands: bands);
  }

  /// Whether a low cut without a switch works. It is off at its lowest.
  bool _cutsLows(double? frequency) {
    final low = parameterRange(engine.parameterMetadata['hpf_freq'])?.first;
    return frequency != null && low != null && frequency > low * 1.005;
  }

  /// Whether the high cut works. One without a switch is off at its highest.
  bool get _cutsHighs {
    const leaf = 'provider:hcf_freq';
    if (!_leafApplies(leaf)) return false;
    if (_leafApplies('provider:hcf_on')) {
      return paramBool('provider:hcf_on') == true;
    }
    final frequency = paramNum(leaf);
    final high = parameterRange(paramMetadata(leaf))?.last;
    return frequency != null && high != null && frequency < high * .995;
  }

  int? _eqPresentationType(int band) {
    final native = paramNum('eq${band}_type')?.toInt();
    return mixerProviderPolicy(engine.driver).eqPresentationType(native);
  }

  List<ParameterChoice> _eqTypeChoices(int band) {
    if (!paramApplies('eq${band}_type')) return const [];
    final choices = parameterChoices(paramMetadata('eq${band}_type'));
    if (choices.isNotEmpty &&
        mixerProviderPolicy(engine.driver).useNativeEqChoices) {
      return choices;
    }
    if (band == 1 || band == _eqBandCount) {
      return [
        (
          value: (band == 1 ? EqFilterShape.lowShelf : EqFilterShape.highShelf)
              .value
              .toDouble(),
          label: 'Shelf'
        ),
        (value: EqFilterShape.bell.value.toDouble(), label: 'Bell'),
      ];
    }
    return const [];
  }

  EqCutModel get _eqCutModel => mixerProviderPolicy(engine.driver).cutModel;

  EqBellModel get _eqBellModel => mixerProviderPolicy(engine.driver).bellModel;

  bool _eqFixedCut(int band) =>
      _eqCutModel == EqCutModel.xairButterworth96k &&
      const [0, 5].contains(_eqPresentationType(band));

  String? get _eqResponseNote {
    final notes = [
      if (_leafApplies('provider:filter_model'))
        'EQ curve excludes input filters.'
      else if (_cutsHighs)
        'The EQ curve leaves out the high cut.',
      if (List.generate(_eqBandCount, (i) => _eqPresentationType(i + 1)).any(
          (type) =>
              EqFilterShape.fromValue(type)?.hasResponseModel(
                  cutModel: _eqCutModel, bellModel: _eqBellModel) !=
              true))
        'The EQ curve leaves out bands that cannot be drawn.',
    ];
    return notes.isEmpty ? null : notes.join(' ');
  }

  List<double>? _editableRange(String leaf) {
    if (!supports(leaf) || paramNum(leaf)?.isFinite != true) return null;
    return parameterRange(paramMetadata(leaf));
  }

  int get _eqBandCount => mixerProviderPolicy(engine.driver).eqBandCount(
      mixerProviderPolicy(engine.driver).eqBandCountLeaf == null
          ? null
          : paramNum(mixerProviderPolicy(engine.driver).eqBandCountLeaf!),
      _leafApplies('eq6_gain'));

  @override
  bool get hasEq => paramApplies(_eqLeaf(_channel));

  @override
  ValueListenable<int> get eqChanges => eqChangesOf(_channel);

  @override
  ChannelEqVm get eq => ChannelEqVm(
        on: _leafApplies('eq_on') ? paramBool('eq_on') ?? false : hasEq,
        hpfF: paramNum('hpf_freq') ?? 80,
        hpfRange: _editableRange('hpf_freq'),
        hpfOn: paramApplies('hpf_on') || !paramApplies('hpf_freq')
            ? paramBool('hpf_on') ?? false
            : _cutsLows(paramNum('hpf_freq')),
        hpfSlope:
            mixerProviderPolicy(engine.driver).hpfSlope(paramNum('hpf_slope')),
        hpfInResponse: mixerProviderPolicy(engine.driver).hpfInResponse,
        responseNote: _eqResponseNote,
        selectedBand: _eqBand,
        bands: [
          for (var b = 1; b <= _eqBandCount; b++)
            EqBandVm(
              band: b,
              name: _eqBandCount == 8
                  ? (b == 1
                      ? 'Low'
                      : b == 8
                          ? 'High'
                          : 'Mid ${b - 1}')
                  : _eqBandCount == 6
                      ? const [
                          'Low',
                          'Lo-Mid 1',
                          'Lo-Mid 2',
                          'Hi-Mid 1',
                          'Hi-Mid 2',
                          'High'
                        ][b - 1]
                      : const ['Low', 'Lo-Mid', 'Hi-Mid', 'High'][b - 1],
              f: paramNum('eq${b}_freq') ??
                  (_eqBandCount == 8
                      ? [
                          80.0,
                          160.0,
                          320.0,
                          640.0,
                          1250.0,
                          2500.0,
                          5000.0,
                          10000.0
                        ]
                      : _eqBandCount == 6
                          ? [80.0, 250.0, 600.0, 1500.0, 4000.0, 10000.0]
                          : [80.0, 400.0, 1200.0, 6000.0])[b - 1],
              g: paramNum('eq${b}_gain') ?? 0,
              q: paramNum('eq${b}_q') ?? 1,
              cutModel: _eqCutModel,
              bellModel: _eqBellModel,
              shelfModel: mixerProviderPolicy(engine.driver).shelfModel,
              shelfUsesQ: mixerProviderPolicy(engine.driver).shelfUsesQ &&
                  paramMetadata('eq${b}_type')?['curve'] != 'fixed_shelf',
              on: _leafApplies('eq${b}_on')
                  ? paramBool('eq${b}_on') ?? true
                  : true,
              type: _eqPresentationType(b),
              typeControlValue:
                  mixerProviderPolicy(engine.driver).useNativeEqChoices
                      ? paramNum('eq${b}_type')?.toInt()
                      : _eqPresentationType(b),
              typeChoices: _eqTypeChoices(b),
              fRange: _editableRange('eq${b}_freq'),
              gRange: _eqFixedCut(b) ? null : _editableRange('eq${b}_gain'),
              qRange: _eqFixedCut(b) ? null : _editableRange('eq${b}_q'),
            ),
        ],
      );

  ChannelDynVm _dyn(DynKind kind) {
    final p = kind == DynKind.gate ? 'gate' : 'comp';
    // The curve needs these. Without the setting there is none to draw.
    double needed(String prop, double before) =>
        paramNum('${p}_$prop') ??
        (_leafApplies('${p}_$prop') ? before : double.nan);
    return ChannelDynVm(
      kind: kind,
      responseCurve: (paramMetadata('${p}_knee')?['curve'] ??
          paramMetadata('${p}_mode')?['curve']) as String?,
      ranges: {
        for (final prop in [
          'thr',
          'range',
          'att',
          'hold',
          'rel',
          'ratio',
          'knee',
          'makeup',
          'filter_freq',
          'mix'
        ])
          prop: ?_editableRange('${p}_$prop'),
      },
      on: paramBool('${p}_on') ?? false,
      thr: needed('thr', kind == DynKind.gate ? -50 : -20),
      range: needed('range', 40),
      att: paramNum('${p}_att') ?? (kind == DynKind.gate ? 0.5 : 10),
      hold: paramNum('${p}_hold') ?? 50,
      rel: paramNum('${p}_rel') ?? (kind == DynKind.gate ? 150 : 120),
      ratioIsLimit: paramNum('${p}_ratio') != null &&
          paramNum('${p}_ratio') ==
              paramMetadata('${p}_ratio')?['limiter_value'],
      ratio: paramNum('${p}_ratio') ?? 3,
      knee: paramNum('${p}_knee') ?? 3,
      makeup: paramNum('${p}_makeup') ?? 0,
      mode: paramNum('${p}_mode')?.toInt(),
      detector: paramNum('${p}_det')?.toInt(),
      envelope: paramNum('${p}_env')?.toInt(),
      mix: paramNum('${p}_mix'),
      auto: paramBool('${p}_auto'),
    );
  }

  @override
  ChannelDynVm get gate => _dyn(DynKind.gate);

  @override
  ChannelDynVm get comp => _dyn(DynKind.comp);

  List<int> get _sendSlots {
    final slots = <int>[];
    final sourceKey = stripKey;
    for (final id in engine.supportedParams) {
      final match = RegExp(r'^send([1-9][0-9]*)_level$').firstMatch(id);
      if (match == null) continue;
      if (!_leafApplies(id)) continue;
      final destination = paramMetadata(id)?['destination'];
      if (destination is Map &&
          destination['allow_self'] == false &&
          destination['key'] == sourceKey) {
        continue;
      }
      slots.add(int.parse(match[1]!));
    }
    return slots..sort();
  }

  // A provider can report one shared send for both destination buses.
  // Keep both rows if the second would hide an independent control.
  Iterable<(int, String)> get _sendRows sync* {
    final remaining = _sendSlots.toSet();
    while (remaining.isNotEmpty) {
      final slot = remaining.first;
      remaining.remove(slot);
      final field = 'send${slot}_level';
      final scope = _sendProfile(_channel, field) == null
          ? null
          : _inputScope(_channel, field);
      final name = _sendName(slot);
      if (scope?.paired == true && scope!.fields.length == 2) {
        final other = scope.fields.singleWhere((id) => id != field);
        final peer = int.tryParse(_MixSend.levelPattern.firstMatch(other)?[1] ?? '');
        if (peer != null && remaining.contains(peer) &&
            !_leafApplies('send${peer}_pan') &&
            !_leafApplies('send${peer}_on') &&
            !engine.destinationControls.any((row) => row.sendSlot == peer)) {
          remaining.remove(peer);
          final next = _sendName(peer);
          yield (slot, name == next ? '$name $slot–$peer' : '$name / $next');
          continue;
        }
      }
      yield (slot, name);
    }
  }

  @override
  List<ChannelSendVm> get sends {
    final cached = _sendsCache;
    if (cached != null) return cached;
    final built = List<ChannelSendVm>.unmodifiable([
      for (final (slot, name) in _sendRows)
        ChannelSendVm(
          destinationControls: List.unmodifiable(
            engine.destinationControls.where(
              (control) =>
                  control.sendSlot == slot && _destinationOpen(control),
            ),
          ),
          slot: slot,
          destName: name,
          destRgb: switch (_sendStrip(slot)) {
            final strip? => channelColorChoice(strip.ch)?.rgb,
            null => null,
          },
          inactiveMode: _inactiveSendMode(slot),
          level: paramNum('send${slot}_level') == null
              ? double.nan
              : dbToPos(paramNum('send${slot}_level')!),
          muted: _sendMuted(slot),
          canMute: supports(_sendMuteLeaf(slot)),
          pan: sendPan(slot),
          tap: paramNum('send${slot}_tap')?.toInt(),
          tapOptions: _leafApplies('send${slot}_tap')
              ? parameterChoices(paramMetadata('send${slot}_tap'))
              : const [],
          grpon: _sendMembership(slot),
        ),

    ]);
    _sendsCache = built;
    return built;
  }

  // A denied edit can still have a verified group assignment. Retain its
  // readout only when the provider says the membership control is visible.
  bool? _sendMembership(int slot) {
    final field = 'send${slot}_grpon';
    if (supports(field)) return paramBool(field);
    if (_sendProfile(_channel, field) == null ||
        !_leafApplies(field) ||
        !_verifiedForGuard(_channel, field)) {
      return null;
    }
    final row = paramMetadata(field);
    if (row == null || row['hidden'] == true || row['available'] == false) {
      return null;
    }
    return paramBool(field);
  }

  bool _sendMuted(int slot) {
    final leaf = _sendMuteLeaf(slot);
    final value = paramBool(leaf);
    return value != null && (leaf.endsWith('_on') ? !value : value);
  }

  String _sendMuteLeaf(int slot) {
    final own = _sendMuteField('send${slot}_level');
    if (own != null && (supports(own) || !own.endsWith('_on'))) return own;
    final auxCount = mixerProviderPolicy(engine.driver).legacyAuxCount;
    if (auxCount == 0) return '';
    return slot <= auxCount ? 'aux${slot}_mute' : 'fx${slot - auxCount}_mute';
  }

  /// The strip of the bus that send [slot] goes to.
  Strip? _sendStrip(int slot) {
    final destination = paramMetadata('send${slot}_level')?['destination'];
    if (destination is Map && destination['key'] is String) {
      final key = destination['master_key'] ?? destination['key'];
      return engine.strips.where((strip) => strip.key == key).firstOrNull;
    }
    final auxCount = mixerProviderPolicy(engine.driver).legacyAuxCount;
    if (auxCount == 0) return null;
    final kind = slot <= auxCount ? 'bus' : 'fxsnd';
    final index = slot <= auxCount ? slot - 1 : slot - auxCount - 1;
    for (final family in engine.topology) {
      if (family['key'] != kind || index >= (family['count'] as num).toInt()) {
        continue;
      }
      final ch = (family['first'] as num).toInt() + index;
      for (final strip in engine.strips) {
        if (strip.ch == ch) return strip;
      }
    }
    return null;
  }

  String _sendName(int slot) {
    for (final control in engine.destinationControls) {
      final reported = control.targetName?.trim();
      if (control.sendSlot == slot && reported != null && reported.isNotEmpty) {
        final strip = _sendStrip(slot);
        return strip != null && engine.givenName(strip, reported).isEmpty
            ? engine.placeOf(strip)
            : reported;
      }
    }
    final strip = _sendStrip(slot);
    final destination = paramMetadata('send${slot}_level')?['destination'];
    if (destination is Map && destination['key'] is String) {
      if (strip != null && strip.name.isNotEmpty) return engine.stripName(strip);
      if (destination['label'] is String) return destination['label'] as String;
    }

    final auxCount = mixerProviderPolicy(engine.driver).legacyAuxCount;
    if (auxCount == 0) return 'Send $slot';
    if (strip != null && strip.name.isNotEmpty) return engine.stripName(strip);
    return slot <= auxCount ? 'Aux $slot' : 'FX ${slot - auxCount}';
  }

  @override
  int get subgroupCount =>
      engine.subgroupAssign.keys.any((key) => key.startsWith('$_channel:'))
          ? engine.subgroupCount
          : 0;

  @override
  int get muteGroupCount =>
      engine.muteGroupAssign.keys.any((key) => key.startsWith('$_channel:'))
          ? engine.muteGroupCount
          : 0;

  @override
  bool? subgroupAssigned(int g) {
    final context = _captureOutputEdit(
      'subgroup/${(g + 1).toString().padLeft(2, '0')}',
      'assignment',
    );
    if (context == null) return null;
    final canonicalGroup = int.parse(context.target.split('/').last) - 1;
    return engine.subgroupAssign['$_channel:$canonicalGroup'];
  }

  @override
  String muteGroupLabel(int g) => engine.muteGroupLabel(g);

  @override
  bool? muteGroupAssigned(int g) => engine.muteGroupAssign['$_channel:$g'];

  @override
  bool get locked => engine.locks.containsKey(_channel);

  @override
  String? get lockAction => switch (engine.locks[_channel]) {
    null => 'Lock channel',
    final holder when holder == engine.clientId => 'Unlock channel',
    _ => lockTakable ? 'Take over lock' : null,
  };

  /// Whether a device with less access has the lock, and this one may take it.
  bool get lockTakable =>
      engine.limitedLocks.contains(_channel) &&
      engine.locks[_channel] != engine.clientId &&
      engine.clientPolicy?.allowsSharedChanges != false;

  @override
  bool get focused => _focusCh == _channel;

  @override
  ChannelTab get tab => _tab;

  @override
  void setTab(ChannelTab tab) {
    _tab = tab;
    notifyListeners();
  }

  @override
  void selectEqBand(int band) {
    _eqBand = band;
    notifyListeners();
  }

  @override
  void setEqParam(int band, String param, double value) =>
      cmdParam('eq${band}_$param', value);

  @override
  void setEqBandType(int band, int value) {
    if (band < 1 || band > _eqBandCount) return;
    final leaf = 'eq${band}_type';
    if (!supports(leaf) ||
        paramNum(leaf) == null ||
        !_eqTypeChoices(band).any((choice) => choice.value == value)) {
      return;
    }
    final policy = mixerProviderPolicy(engine.driver);
    if (policy.useNativeEqChoices) {
      cmdParam(leaf, value);
      return;
    }
    final shape = EqFilterShape.fromValue(value);
    if (shape != null) cmdParam(leaf, policy.eqNativeType(shape));
  }

  @override
  void setEqOn(bool on) => cmdParam('eq_on', on);

  @override
  void setEqBandOn(int band, bool on) {
    if (band == 0) {
      cmdParam('hpf_on', on);
      return;
    }
    if (band < 1 || band > _eqBandCount) return;
    final leaf = 'eq${band}_on';
    // Never synthesize bypass via gain or type: only a provider-advertised,
    // read-back switch can represent an individual band's actual state.
    if (supports(leaf) && paramBool(leaf) != null) cmdParam(leaf, on);
  }

  @override
  void setDynParam(DynKind kind, String prop, double value) =>
      cmdParam('${kind.name}_$prop', value);

  @override
  void setDynOn(DynKind kind, bool on) => cmdParam('${kind.name}_on', on);

  @override
  void setSendLevel(int slot, double value) {
    if (!_hasFaderLaw || !value.isFinite) return;
    final field = 'send${slot}_level';
    final range = _editableRange(field);
    if (range == null) return;
    final db = posToDb(value.clamp(0.0, 1.0));
    cmdParam(field, db.isFinite ? db.clamp(range.first, range.last) : range.first);
  }

  @override
  void setSendTap(int slot, int tap) => cmdParam('send${slot}_tap', tap);

  @override
  void setSendMute(int slot, bool muted) {
    final leaf = _sendMuteLeaf(slot);
    cmdParam(leaf, leaf.endsWith('_on') ? !muted : muted);
  }

  @override
  void togglePhantom() => cmdParam('phantom', !(paramBool('phantom') ?? false));

  @override
  void toggleInvert() =>
      cmdParam('polarity', !(paramBool('polarity') ?? false));

  @override
  void setPreamp(String leaf, double value) => cmdParam(leaf, value);
}
