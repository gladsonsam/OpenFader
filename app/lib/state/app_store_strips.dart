part of 'app_store.dart';

/// The strip names of one mixer from an earlier connection, by strip key.
typedef KnownNames = ({
  String addr,
  String driver,
  String model,
  String console,
  Map<String, String> names,
});

// Mixer banks, bus selection and stable strip control notifiers.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreStripsContract {
  bool controlLocked(int ch, String field);
  bool get exclusiveSoloEnabled;
  void _soloStateChanged();
  bool _pollSolos(double now);
  bool _takeBackSolos(int? ch);
  Map<String, DestinationControlVm> get _ownedManualSolos;
  Map<String, double> get _soloWanted;
  DestinationControlVm? get _ownedSolo;
  set _ownedSolo(DestinationControlVm? row);
  Map<int, double> get _confirmedFader;
  Map<int, bool> get _confirmedMute;
  Map<int, _StripPanMotion> get _panMotions;
  String get _bank;
  set _bank(String value);
  String get _busId;
  int get mixerLayerRevision;
  set _busId(String value);
  void _syncControlNotes({Set<int>? channels});
  Map<String, _MixSend> get _routes;
  Map<String, (int, int)> get _bankRanges;
  List<MixerBank> get banks;
  ValueNotifier<double> faderOf(int ch);
  Object? _directFaderIdentity(int ch);
  void setFader(int ch, double v);
  bool? _nativeInputReady(int ch, String field);
  int? _outputIndex(String target, String family);
  bool _writeNativeInput(int ch, String field, Object value);
  void _syncSendParamNotes();
  void _noteEq(int ch, String field);
  void _noteMainEq();
  void _noteAllEq();
  String _mainMixName(String target);
}

class _MixSend {
  static final levelPattern = RegExp(r'^send([1-9][0-9]*)_level$');
  final int slot;
  final Map<dynamic, dynamic> destination;
  const _MixSend(this.slot, this.destination);

  String get target => destination['key'] as String;
  String? get master => destination['master_key'] as String?;
  String get label => destination['label'] as String? ?? plainKey(target);
  bool get reviewed => destination.containsKey('mode_control');
  bool active(DestinationControlVm row) {
    final mode = destination['mode_control'];
    return mode is Map && mode['id'] == row.id &&
        mode['active'] is num && mode['active'] == row.value;
  }

  String get level => 'send${slot}_level';
  String get pan => 'send${slot}_pan';
}

mixin _AppStoreStrips on _AppStoreContext {
  // --- mixer control state ---
  @override
  final Map<int, double> _confirmedFader = {};
  @override
  final Map<int, bool> _confirmedMute = {};
  @override
  String _bank = 'view:all';
  @override
  String _busId = 'main';
  int _mixLayerRevision = 0;
  @override
  int get mixerLayerRevision => _mixLayerRevision;
  final _modeOffers = <String, ({
    ps.PendingEdit edit, int ch, String field, _InputScope scope, int layer,
  })>{};

  // --- per-strip control notifiers (stable, updated in place) ---
  // Hot-path writes (fader drags, mute taps, pan drags) update these in
  // place and NEVER call notifyListeners(), so one strip rebuilds instead
  // of the whole shell + all strips. Global notifyListeners() is reserved
  // for structural changes (strips add/remove, bank/bus select, connection).
  // Solo keeps its notifier AND a global notify (infrequent taps; the page
  // solo banner reads hasSolo off the store).
  final Map<int, ValueNotifier<MixerGroupNote>> _controlGroupNotes = {};
  @override
  ValueListenable<MixerGroupNote> controlGroupNoteOf(int ch) =>
      _controlGroupNotes.putIfAbsent(
          ch, () => ValueNotifier(_controlGroupInfluence(ch)));

  final Map<int, ValueNotifier<double>> _faderNotes = {};
  final Map<int, ValueNotifier<bool>> _muteNotes = {};
  final Map<int, ValueNotifier<bool>> _channelMuteNotes = {};
  final Map<int, ValueNotifier<double>> _panNotes = {};
  @override
  final Map<int, _StripPanMotion> _panMotions = {};
  final Map<int, ValueNotifier<bool>> _soloNotes = {};
  final Map<int, ValueNotifier<int>> _controlReadyNotes = {};

  // Counts the EQ band edits of a strip, for the parts that draw its curve.
  // Band 0 is the high-pass filter.
  final Map<int, ValueNotifier<int>> _eqNotes = {};
  final Map<(int, int), int> _eqRevisions = {};
  @override
  ValueListenable<int> eqChangesOf(int ch) =>
      _eqNotes.putIfAbsent(ch, () => ValueNotifier(0));
  Object? _mainEqSeen;

  @override
  void _noteAllEq() {
    for (final note in _eqNotes.values) {
      note.value++;
    }
  }

  /// The EQ of a main output without a strip has no edits of its own to count.
  @override
  void _noteMainEq() {
    if (identical(_mainEqSeen, engine.destinationControls)) return;
    _mainEqSeen = engine.destinationControls;
    _eqNotes[-1]?.value++;
  }

  @override
  int eqBandRevision(int band) => _eqRevisions[(_channel, band)] ?? 0;
  @override
  void _noteEq(int ch, String field) {
    final band = field.startsWith('eq')
        ? int.parse(field.substring(2, field.indexOf('_')))
        : 0;
    final key = engine.outputRelationships.isEmpty
        ? null
        : engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    final peers =
        key == null ? null : _outputRelationship(key)?.members;
    // An edit of the open strip also depends on its linked partner's values.
    for (final target in {
      ch,
      _channel,
      if (peers != null)
        for (final strip in engine.strips)
          if (peers.contains(strip.key)) strip.ch,
    }) {
      _eqRevisions.update((target, band), (n) => n + 1, ifAbsent: () => 1);
      _eqNotes[target]?.value++;
    }
  }

  // Persist the opt-in against this mixer. If a supported desk loses its
  // catalogue, stay blocked until the operator explicitly leaves this mode.
  @override
  bool get exclusiveSoloEnabled =>
      PrefsService.instance.exclusiveSolo(_mixerViewScope);

  String? get exclusiveSoloScope =>
      engine.connected &&
              engine.capsReady &&
              engine.model.isNotEmpty &&
              engine.linkIp.isNotEmpty &&
              (exclusiveSoloEnabled ||
                  engine.destinationControls.any((row) => row.exclusiveSolo))
          ? _mixerViewScope
          : null;

  @override
  final Map<String, DestinationControlVm> _ownedManualSolos = {};

  /// What the last tap asked for while the mixer still switched that solo.
  @override
  final Map<String, double> _soloWanted = {};

  /// Until when a solo may show as pressed before the mixer has answered.
  final _soloAsked = <int, double>{};
  @override
  DestinationControlVm? _ownedSolo;
  bool _lastSoloMode = false;
  void _soloPrefsChanged() {
    if (_lastSoloMode == exclusiveSoloEnabled) return;
    for (final strip in engine.strips) {
      _coalescer.cancel('solo:${strip.ch}');
    }
    _soloStateChanged();
  }

  @override
  void _soloStateChanged() {
    _syncControlNotes();
    notifyListeners();
  }

  bool canEditControl(int ch, String field) =>
      (field != 'fader' ||
          engine.clientPolicy?.allowMainFaders != false) &&
      _controlReadable(ch, field);

  /// The control is known and not held elsewhere, even if this client has no
  /// right to move main faders.
  bool _controlReadable(int ch, String field) {
    if (field == 'fader' || field == 'mute') {
      return _nativeInputReady(ch, field) ?? _canEditOne(ch, field);
    }
    return _canEditOne(ch, field);
  }

  // Advertised Solo descriptors carry verified readiness independently of the
  // sparse legacy Solo events. Providers without them still require an echo.
  bool _canEditOne(int ch, String field) {
    if (field != 'solo') {
      final canonical = _canonicalParamChannel(ch, field);
      if (canonical == null) return false;
      ch = canonical;
    }
    if (field == 'fader' && !_hasFaderLaw) return false;
    if (field == 'solo') {
      if (_soloUnderWay(ch) != null) return true;
      if (_allSolosWait) return false;
      if (exclusiveSoloEnabled) {
        final row = _exclusiveSoloRow(ch);
        return row != null && _exclusiveSoloReady(row);
      }
      if (_guardedSolo) return _manualAction(ch) != null;
      final input = _inputSoloDescriptor(ch);
      if (input != null) {
        return _accessParamAllowed(ch, field) &&
            destinationControlIsCurrent(input) &&
            engine.locks.isEmpty;
      }
      if (ch < 0 || engine.strips.any((s) => s.ch == ch && s.key == 'main')) {
        return _targetSoloReady(ch);
      }
      if (_targetSolo(ch) != null) return _targetSoloReady(ch);
    }
    if (field != 'solo' && !_stripParamApplies(ch, field)) return false;
    return _accessParamAllowed(ch, field) &&
        (engine.driver == 'sim' ||
            (engine.connected &&
                engine.capsReady &&
                (engine.supportedParams.contains(field) || field == 'solo') &&
                engine.valueKnown(ch, field)));
  }

  /// Whether the mix on the faders has its own mute. Some mixers have only a
  /// level for each send, and a mix can also follow the mute of the channel.
  bool surfaceMuteOffered(int ch) {
    if (!sendsOnFaders) return true;
    final level = _mixerSendLevel(ch);
    return level == null || _sendMuteField(level) != null;
  }

  /// Whether Mute on the strip acts on the send. In a mix without its own mute
  /// it is the one of the channel.
  bool _mutesSend(int ch) => sendsOnFaders && surfaceMuteOffered(ch);

  /// Whether this client may use the mute on the strip.
  bool muteOpen(int ch) =>
      !controlLocked(ch, 'mute');

  int _controlReady(int ch) => ch < 0
      ? ((masterControlKnown('fader') ? 1 : 0) |
          (masterControlKnown('mute') ? 2 : 0) |
          (_masterSoloReady ? 8 : 0) |
          (_masterFaderReadable ? 16 : 0))
      : (canEditMixerFader(ch) ? 1 : 0) |
          ((_mutesSend(ch)
                  ? _surfaceMute(ch, _mixerSendLevel(ch)) != null
                  : canEditControl(ch, 'mute'))
              ? 2
              : 0) |
          (_canEditMixerPan(ch) ? 4 : 0) |
          (canEditControl(ch, 'solo') ? 8 : 0) |
          (mixerFaderKnown(ch) ? 16 : 0);

  ValueNotifier<int> controlReadyNote(int ch) => _controlReadyNotes.putIfAbsent(
    ch,
    () => ValueNotifier(_controlReady(ch)),
  );

  final Map<int, ValueNotifier<double>> _mixerFaderNotes = {};

  // Driver-owned destinations are stable for the life of one capability
  // frame. Resolve them once, independently of the open channel and its bank.
  Map<String, Map<String, dynamic>>? _mixMetadata;
  final Map<String, _MixSend> _mixRoutes = {};

  @override
  Map<String, _MixSend> get _routes {
    final metadata = engine.parameterMetadata;
    if (!identical(metadata, _mixMetadata)) {
      _mixMetadata = metadata;
      _mixRoutes.clear();
      final routes = <_MixSend>[];
      for (final field in engine.supportedParams) {
        final match = _MixSend.levelPattern.firstMatch(field);
        if (match == null) continue;
        final row = parameterPresentation(metadata[field], (_) => null);
        final dest = row?['destination'];
        if (dest is! Map || dest['key'] is! String) continue;
        final key = dest['key'] as String;
        final master = dest['master_key'];
        if (key.isEmpty ||
            master != null && (master is! String || master.isEmpty)) {
          continue;
        }
        routes.add(_MixSend(int.parse(match[1]!), dest));
      }
      routes.sort((a, b) => a.slot.compareTo(b.slot));
      for (final route in routes) {
        _mixRoutes[route.master ?? route.target] = route;
      }
    }
    return _mixRoutes;
  }

  @override
  bool get sendsOnFaders => _busId.startsWith('bus') || _stripMix;

  bool get _stripMix => _busId.startsWith('send:');

  bool get stripSendMaster => _stripMix;

  bool _insertMode(_MixSend route) =>
      engine.destinationControls.any((control) =>
          control.target == route.target &&
          control.surface == 'fx' &&
          control.id == 'insert_mode' &&
          control.authority == 'verified' &&
          control.available &&
          control.value == 1);

  String get mixModeLabel {
    final route = _mixRoute;
    if (route == null) return '–';
    if (route.reviewed) return _sendMode(route.slot, route)?.valueLabel ?? '–';
    return _insertMode(route) ? 'Insert' : 'Send';
  }

  bool get mixPathInactive {
    final route = _mixRoute;
    if (route == null || !route.reviewed) return false;
    final mode = _sendMode(route.slot, route);
    return mode != null && !route.active(mode);
  }

  _MixSend? get _mixRoute {
    if (!sendsOnFaders || !engine.capsReady) return null;
    final route = _routes[masterProcessingTarget];
    if (route == null || (route.master != null) != _stripMix) return null;
    return route;
  }

  Strip? get _mixMaster {
    if (!_stripMix) return null;
    final key = _mixRoute?.master;
    return engine.strips.where((strip) => strip.key == key).firstOrNull;
  }

  /// The mixer has this name or color, but has not sent it yet.
  bool identityPending(int ch, String field) =>
      !mixerProviderPolicy(engine.driver).offlineValues &&
      !engine.valueKnown(ch, field) &&
      _stripParamApplies(ch, field);

  static final _eqValue = RegExp(
    r'^(eq\d*_(on|type|freq|gain|q)|hpf_(on|freq|slope))$',
  );

  /// Everything that the previews of this strip are drawn from and that the
  /// mixer has to send. [preampReading] knows about a head amp that is routed.
  Iterable<String> previewValues(int ch) {
    final policy = mixerProviderPolicy(engine.driver);
    if (policy.offlineValues) return const [];
    final others = {
      if (!policy.requiresRoutedPreamp) ...['gain', 'phantom'],
      ?policy.eqBandCountLeaf,
      for (final leaf in const ['eq_on', 'gate_on', 'comp_on'])
        _providerLeaf(engine, leaf),
    };
    return engine.supportedParams.where(
      (id) =>
          (others.contains(id) || _eqValue.hasMatch(id)) &&
          _stripParamApplies(ch, id),
    );
  }

  /// The name a person gave it. Until it is read, a strip carries one made
  /// from its number.
  String _readName(Strip strip) =>
      identityPending(strip.ch, 'name') ? '' : engine.givenName(strip);

  KnownNames? _knownNames;

  /// The names this mixer had when it was last here. Null once it has sent
  /// everything, so a name that never came is not made up.
  void rememberNames(KnownNames? names) {
    if (names == null && _knownNames == null) return;
    bool shown() => engine.strips.any((s) => rememberedName(s) != null);
    final before = shown();
    _knownNames = names;
    _busRowsCache = null;
    if (before || shown()) notifyListeners();
  }

  /// Only to look at, and only dimmed, until the mixer has sent the name.
  /// Dialogs, saved buttons and everything else use the live name.
  @override
  String? rememberedName(Strip strip) {
    final known = _knownNames;
    if (known == null ||
        !identityPending(strip.ch, 'name') ||
        known.addr != engine.linkIp ||
        known.driver != engine.driver ||
        known.model != engine.model ||
        known.console != engine.consoleName) {
      return null;
    }
    final name = known.names[strip.key]?.trim() ?? '';
    return name.isEmpty ? null : name;
  }

  /// Only where [_busDisplayName] has nothing better than the number.
  String? _rememberedBusName(int index) {
    if (_busDisplayName(index) != _busPlace(index)) return null;
    final key = 'bus/${(index + 1).toString().padLeft(2, '0')}';
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    return strip == null ? null : rememberedName(strip);
  }

  @override
  String? get rememberedMasterName {
    if (_stripMix) {
      final master = _mixMaster;
      return master == null ? null : rememberedName(master);
    }
    final bus = _busId.startsWith('bus')
        ? int.tryParse(_busId.substring(3))
        : null;
    // Linked outputs have a name of their own.
    return bus == null || masterName != _busDisplayName(bus)
        ? null
        : _rememberedBusName(bus);
  }

  String _mixName(_MixSend route, Strip strip) {
    final name = _readName(strip);
    return name.isEmpty ? route.label : name;
  }

  Iterable<MixerBusRow> get _stripMixRows sync* {
    if (!engine.capsReady) return;
    for (final route in _routes.values) {
      final key = route.master;
      if (key == null || !accessTargetAllowed(route.target)) continue;
      final strip = engine.strips.where((s) => s.key == key).firstOrNull;
      if (strip == null || !_stripParamApplies(strip.ch, 'fader') ||
          !_accessParamAllowed(strip.ch, 'fader')) {
        continue;
      }
      final id = 'send:$key';
      final muted = _stripMuteValue(strip.ch, strip.muted);
      yield MixerBusRow(
        id: id,
        name: _mixName(route, strip),
        remembered: rememberedName(strip),
        insert: _insertMode(route),
        sub: !engine.valueKnown(strip.ch, 'mute')
            ? 'Send master'
            : muted ? 'Send master · muted' : 'Send master · open',
        muted: muted,
        active: _busId == id,
        kind: MixKind.of(_presetFamily(strip.ch)?['kind']),
        meter: _busMeters.putIfAbsent(id, () => MeterNote(double.nan)),
      );
    }
  }

  String? _mixerSendLevel(int ch) {
    final route = _mixRoute;
    if (route == null || !_stripParamApplies(ch, route.level)) return null;
    if (route.destination['allow_self'] == false) {
      final source = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
      if (route.target == source || route.master == source) return null;
    }
    return route.level;
  }

  // A stereo pair may expose pan only on one member. Follow the provider's
  // verified pair membership. A mono send must never edit the LR pan.
  String? _mixerSendPan(int ch) {
    final route = _mixRoute;
    if (route == null || !_sendDestinationIsStereo(route.destination) ||
        _mixerSendLevel(ch) == null) {
      return null;
    }
    if (_stripParamApplies(ch, route.pan)) return route.pan;
    if (route.destination['stereo'] == true) return null;
    for (final control in engine.destinationControls) {
      if ((control.surface == 'bus_link' ||
              control.surface == 'bus_link_state') &&
          control.members.contains(route.target)) {
        for (final member in control.members) {
          final peer = _routes[member];
          if (peer != null && _stripParamApplies(ch, peer.pan)) return peer.pan;
        }
      }
    }
    return null;
  }

  Map<String, dynamic>? _surfaceMetadata(int ch, String field) =>
      parameterPresentation(engine.parameterMetadata[field], (leaf) {
        final raw = ps.optimisticValue(_maps, ch, leaf);
        return raw is num ? raw.toDouble() : null;
      }, stripKind: _presetFamily(ch)?['kind'] as String?);

  bool _sendReady(int ch, String field) {
    if (!engine.connected ||
        !engine.capsReady ||
        engine.locks.containsKey(ch) ||
        !engine.valueKnown(ch, field) ||
        !_stripParamApplies(ch, field) ||
        !_accessParamAllowed(ch, field)) {
      return false;
    }
    final metadata = _surfaceMetadata(ch, field);
    if (metadata == null ||
        metadata['hidden'] == true ||
        metadata['available'] == false) {
      return false;
    }
    final context = _paramOutputContext(ch, field);
    final route = _mixRoute;
    return context != null &&
        route != null &&
        context.target == _canonicalOutput(route.target, 'send') &&
        (field.endsWith('_on') ||
            field.endsWith('_mute') ||
            parameterRange(metadata) != null);
  }

  Map<String, dynamic>? _editableMixParam(int ch, String? field) {
    if (field == null || !engine.connected || !engine.capsReady ||
        !_accessParamAllowed(ch, field) || !engine.valueKnown(ch, field) ||
        _presetEditingBlocked(ch, field)) {
      return null;
    }
    final row = parameterPresentation(
        engine.parameterMetadata[field], (leaf) => _sendParamValue(ch, leaf));
    if (row == null || row['hidden'] == true || row['read_only'] == true ||
        row['available'] == false) {
      return null;
    }
    return row;
  }

  List<double>? _mixRange(int ch, String? field) =>
      parameterRange(_editableMixParam(ch, field));

  ({List<int> members, bool native})? mixerFaderScope(int ch) {
    final field = sendsOnFaders ? _mixerSendLevel(ch) : 'fader';
    final scope = field == null ? null : _inputScope(ch, field);
    if (scope == null) return null;
    return (members: scope.members, native: scope.native);
  }

  bool canEditMixerFader(int ch) {
    if (!sendsOnFaders) return canEditControl(ch, 'fader');
    final field = _mixerSendLevel(ch);
    return _hasFaderLaw && field != null &&
        (_nativeInputReady(ch, field) ?? _mixRange(ch, field) != null);
  }

  /// The level on this fader was read, so it can be shown even while it may
  /// not be moved.
  bool mixerFaderKnown(int ch) {
    final field = sendsOnFaders ? _mixerSendLevel(ch) : 'fader';
    return field != null &&
        engine.capsReady &&
        engine.valueKnown(ch, field) &&
        (_accessParamAllowed(ch, field) || faderLockedReason(ch) != null);
  }

  /// The mixer has not sent all it takes to move this fader. One that is
  /// locked or that the mixer does not have waits for nothing.
  bool mixerFaderPending(int ch) {
    final field = sendsOnFaders ? _mixerSendLevel(ch) : 'fader';
    return field != null &&
        !mixerProviderPolicy(engine.driver).offlineValues &&
        _stripParamApplies(ch, field) &&
        _accessParamAllowed(ch, field) &&
        !engine.locks.containsKey(ch) &&
        faderLockedReason(ch) == null &&
        !canEditMixerFader(ch);
  }

  bool _scopeReady(_InputScope scope, String field) {
    if (scope.witnesses.isNotEmpty) return _sendSnapshot(scope) != null;
    for (final member in scope.members) {
      final holder = engine.locks[member];
      if (holder != null && holder != engine.clientId) return false;
      if (field == 'fader' || field == 'mute') {
        if (!_canEditOne(member, field)) return false;
      } else if (scope.fields.any((leaf) => _mixRange(member, leaf) == null)) {
        return false;
      }
    }
    return true;
  }

  // Null delegates to a provider's existing single-control path.
  @override
  bool? _nativeInputReady(int ch, String field) {
    final scope = _inputScope(ch, field);
    if (scope == null) return false;
    return scope.native ? _scopeReady(scope, field) : null;
  }

  List<double>? mixerEntryRange(int? ch) => ch != null && sendsOnFaders
      ? _mixRange(ch, _mixerSendLevel(ch))
      : faderEntryRange;

  double? mixerEntryPosition(int? ch, double db) => _typedFaderPosition(
      db, ch == null ? masterFaderNote.value : mixerFaderOf(ch).value,
      send: ch != null && sendsOnFaders);

  @override
  Object? _directFaderIdentity(int ch) {
    final scope = _inputScope(ch, 'fader');
    if (scope == null || !canEditControl(ch, 'fader')) return null;
    return (
      ch,
      scope.native,
      scope.members.join(','),
      scope.generation,
      scope.revision,
    );
  }

  // A gesture stays bound to one mixer destination and the actual linked
  // controls, including changes of policy that leave the same strip visible.
  Object? mixerFaderIdentity(int? ch) {
    bool locked(int member) {
      final holder = engine.locks[member];
      return holder != null && holder != engine.clientId;
    }
    final strip = ch ?? (_stripMix ? _mixMaster?.ch : null);
    if (strip == null) {
      final key = masterProcessingTarget;
      return _stripMix || engine.strips.any((s) => s.key == key && locked(s.ch))
          ? null
          : _busId;
    }
    final field = ch != null && sendsOnFaders ? _mixerSendLevel(ch) : 'fader';
    final scope = field == null ? null : _inputScope(strip, field);
    if (scope == null || scope.members.any(locked)) return null;
    return (
      _busId,
      strip,
      field,
      scope.native,
      scope.members.join(','),
      scope.fields.join(','),
      scope.route,
      scope.generation,
      scope.revision,
    );
  }

  /// Resolve detents in the same engineering units as ordinary send writes.
  /// Retain sub-detent travel in the gesture, never as a pending desk edit.
  ({double value, double? db})? fineFaderTarget(
      int? ch, double value, {bool? nudge}) {
    if (!value.isFinite || !_hasFaderLaw) return null;
    if (ch == null || !sendsOnFaders) {
      final grid = _faderGrid;
      if (grid == null) return (value: value, db: null);
      final current = ch == null ? masterFaderNote : mixerFaderOf(ch);
      final wire = _uiFaderToProtocol(nudge == null ? value : current.value);
      if (!wire.isFinite) return null;
      var actual = grid.readback(wire);
      if (nudge != null) {
        actual = (actual + (nudge ? 1 : -1) / grid.intervals).clamp(0.0, 1.0);
      }
      return (value: _protocolFaderToUi(actual), db: null);
    }
    final field = _mixerSendLevel(ch);
    final meta = _editableMixParam(ch, field);
    final range = parameterRange(meta);
    if (range == null || field == null || meta == null) return null;
    final current = _sendParamValue(ch, field);
    if (current == null || !current.isFinite) return null;
    final db = posToDb(value);
    final target = nudge != null && meta.containsKey('detents')
        ? adjacentParameterDetent(meta, current, nudge)
        : parameterDetent(meta,
            db.isFinite ? db.clamp(range.first, range.last) : range.first);
    if (target == null) return null;
    return (value: dbToPos(target), db: target);
  }

  /// A typed edit can stay open across peer updates. Preserve the precise
  /// displayed position, active send and linked scope until submission.
  bool Function() captureMixerEntry(int? ch, {required bool pan}) {
    final note = ch == null
        ? masterFaderNote
        : pan
            ? panNoteOf(ch)
            : mixerFaderOf(ch);
    final initial = note.value;
    final access = controlAccessEpoch;
    final mix = _busId;
    final layer = _mixLayerRevision;
    final scope = ch != null && !pan ? mixerFaderScope(ch) : null;
    Object? directLevel() {
      if (pan) return null;
      final target = ch == null
          ? (_stripMix ? _mixMaster?.ch : null)
          : sendsOnFaders ? null : ch;
      return target == null ? null : _directFaderIdentity(target);
    }
    final level = directLevel();
    Object? directPan() {
      if (!pan || ch == null || sendsOnFaders) return null;
      final fields = _linkedEditFields('pan');
      return fields == null ? null : _linkedEdit(ch, 'pan', fields)?.identity;
    }
    final capture = directPan();
    final catalogue = engine.parameterMetadata;
    String? sendField() => ch == null || !sendsOnFaders
        ? null
        : pan
            ? _mixerSendPan(ch)
            : _mixerSendLevel(ch);
    final field = sendField();
    final confirmed = field == null ? null : engine.params[ch]?[field];
    final edit = field == null || ch == null ? null : _sendEditContext(ch, field);
    return () {
      final current = ch != null && !pan ? mixerFaderScope(ch) : null;
      if (access == controlAccessEpoch &&
          mix == _busId && layer == _mixLayerRevision &&
          initial.isFinite &&
          note.value == initial &&
          directLevel() == level &&
          current?.native == scope?.native &&
          (!pan || identical(engine.parameterMetadata, catalogue)) &&
          capture == directPan() &&
          listEquals(current?.members, scope?.members) &&
          sendField() == field &&
          (field == null || ch == null || _sendEditContext(ch, field) == edit) &&
          (field == null || engine.params[ch]?[field] == confirmed)) {
        return true;
      }
      _reportControlNotice(
          pan
              ? 'That pan was changed elsewhere. This is its value now.'
              : 'That level was changed elsewhere. This is its value now.');
      return false;
    };
  }

  bool hasStripEq(int ch) => _stripParamApplies(ch, _eqLeaf(ch));

  bool _canEditMixerPan(int ch) {
    if (mixerPanScale(ch) == null) return false;
    if (!sendsOnFaders) {
      if (!canEditControl(ch, 'pan')) return false;
      final fields = _linkedEditFields('pan');
      return fields == null || _linkedEdit(ch, 'pan', fields) != null;
    }
    final field = _mixerSendPan(ch);
    return field != null && (_nativeInputReady(ch, field) ?? _mixRange(ch, field) != null);
  }

  /// Whether the mix on the faders has a pan for this strip, ready or not.
  bool surfacePanOffered(int ch) {
    final field = sendsOnFaders ? _mixerSendPan(ch) : 'pan';
    return field != null && _stripParamApplies(ch, field);
  }

  MixerPanScale? mixerPanScale(int ch) {
    final field = sendsOnFaders ? _mixerSendPan(ch) : 'pan';
    if (field == null || !_stripParamApplies(ch, field)) return null;
    final scale = MixerPanScale.from(_editableMixParam(ch, field));
    final value = _sendParamValue(ch, field);
    if (scale == null || value == null || !value.isFinite ||
        value < scale.range.first || value > scale.range.last) {
      return null;
    }
    return scale;
  }

  MixerPanDrag? beginMixerPan(int ch) {
    final scale = mixerPanScale(ch);
    if (scale == null || !_canEditMixerPan(ch)) return null;
    final fields = sendsOnFaders ? null : _linkedEditFields('pan');
    if (fields != null) {
      final capture = _linkedEdit(ch, 'pan', fields);
      final strip = engine.strips.where((s) => s.ch == ch).singleOrNull;
      if (capture == null || strip == null) return null;
      final motion = _panMotions.putIfAbsent(ch,
          () => _StripPanMotion(this, ch, strip.key, scale, fields, capture));
      return motion.begin();
    }
    final mix = _busId;
    final layer = _mixLayerRevision;
    final access = controlAccessEpoch;
    final session = engine.session;
    final send = sendsOnFaders ? _mixerSendPan(ch) : null;
    return (
      move: (value) {
        if (engine.session == session && controlAccessEpoch == access &&
            _mixLayerRevision == layer && _busId == mix &&
            (!sendsOnFaders || _mixerSendPan(ch) == send)) {
          setPan(ch, value);
        }
      },
      finish: (_) {},
    );
  }

  // A send has its own switch. A missing switch must never fall through to
  // the input's global mute.
  bool? _surfaceMute(int ch, String? level) {
    final field = _sendMuteField(level);
    if (field == null || !_sendReady(ch, field)) return null;
    final value = ps.optimisticValue(_maps, ch, field);
    return value is bool ? value != field.endsWith('_on') : null;
  }

  void _writeSurfaceMute(int ch, bool muted, {bool Function()? guard}) {
    final level = _mixerSendLevel(ch);
    final field = _sendMuteField(level);
    if (field == null || _surfaceMute(ch, level) == null) return;
    final context = _paramOutputContext(ch, field);
    final source = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    if (context == null || source == null) return;
    final bus = _busId;
    final layer = _mixLayerRevision;
    final access = controlAccessEpoch;
    final value = muted != field.endsWith('_on');
    ps.noteOptimistic(_maps, ch, field, value, _nowMs());
    muteOf(ch).value = muted;
    _syncSendParamNotes();
    // A send edit leaves the master roster and bank membership unchanged.
    _sendsCache = null;
    _coalescer.offer('param:$ch:$field', () {
      final key = ps.pendingKey(ch, field);
      if (_maps.pending[key]?.value != value) return;
      if (_busId != bus ||
          layer != _mixLayerRevision ||
          controlAccessEpoch != access ||
          guard?.call() == false ||
          !_outputEditCurrent(context) ||
          !engine.strips.any((s) => s.ch == ch && s.key == source) ||
          level != _mixerSendLevel(ch) ||
          !_sendReady(ch, field)) {
        _maps.pending.remove(key);
        _pushStripNote(ch);
        _syncSendParamNotes();
        return;
      }
      _send(Cmds.param(ch, field, value, relationship: context.relationship));
    });
  }

  double _mixerFaderValue(int ch) {
    if (!sendsOnFaders) return faderOf(ch).value;
    final field = _mixerSendLevel(ch);
    final raw = field == null || _paramOutputContext(ch, field) == null
        ? null
        : ps.optimisticValue(_maps, ch, field);
    return raw is num ? dbToPos(raw.toDouble()) : double.nan;
  }

  @override
  ValueNotifier<double> mixerFaderOf(int ch) => _mixerFaderNotes.putIfAbsent(
    ch,
    () => ValueNotifier(_mixerFaderValue(ch)),
  );

  @override
  void setMixerFader(int ch, double value,
      {bool Function()? guard, bool reviewedMotion = false}) {
    if (guard?.call() == false) return;
    if (!sendsOnFaders) {
      setFader(ch, value, guard: guard);
      return;
    }
    if (!value.isFinite) return;
    setMixerSendDb(ch, posToDb(value.clamp(0.0, 1.0)),
        guard: guard, reviewedMotion: reviewedMotion);
  }

  void setMixerSendDb(int ch, double db,
      {bool Function()? guard, bool reviewedMotion = false}) {
    if (!sendsOnFaders || !_hasFaderLaw ||
        (!db.isFinite && db != double.negativeInfinity)) {
      return;
    }
    final field = _mixerSendLevel(ch);
    if (field != null) {
      _setSendDb(ch, field, db, guard: guard, reviewedMotion: reviewedMotion);
    }
  }

  /// [field] is the level of a send to any mix.
  void _setSendDb(int ch, String field, double db,
      {bool Function()? guard, bool reviewedMotion = false}) {
    final metadata = _editableMixParam(ch, field);
    final range = parameterRange(metadata);
    if (range == null) return;
    final level = parameterDetent(
        metadata, db.isFinite ? db.clamp(range.first, range.last) : range.first);
    if (level == null) return;
    if (_writeNativeInput(ch, field, level, guard: guard)) return;
    _writeMixParam(ch, field, level, guard: guard, reviewedMotion: reviewedMotion);
    _sendParamNotes[(ch, field)]?.value = _sendParamValue(ch, field);
    mixerFaderOf(ch).value = _mixerFaderValue(ch);
  }

  // Use one coalescer lane for both ends of a hardware-linked control.
  // Only the addressed channel goes on the wire. Optimistic values belong
  // to the gesture and never stand in for the desk's per-member readback.
  @override
  bool _writeNativeInput(int ch, String field, Object value,
      {bool Function()? guard}) {
    final scope = _inputScope(ch, field);
    if (scope == null) return true;
    if (!scope.native) return false;
    if (scope.witnesses.isNotEmpty) {
      final snapshot = _sendSnapshot(scope);
      final epoch = engine.syncEpoch;
      if (snapshot == null || epoch == null ||
          _maps.confirmed[ch]?[field] == value) {
        return true;
      }
      _send(Cmds.paramGuarded(ch, field, value, {
        'epoch': epoch.toString(),
        if (scope.mode != null) 'mode': _modeIdentity(scope),
        'members': snapshot,
      }));
      return true;
    }
    if (guard?.call() == false || !_scopeReady(scope, field)) return true;
    final session = engine.session;
    final epoch = engine.syncEpoch;
    int accessNow() => field == 'fader' || _MixSend.levelPattern.hasMatch(field)
        ? levelAccessEpoch
        : controlAccessEpoch;
    final access = accessNow();
    final layer = _mixLayerRevision;
    final now = _nowMs();
    final offered = <String, ps.PendingEdit>{};
    final expected = field == 'fader' && value is num
        ? _faderGrid?.readback(value.toDouble())
        : null;
    for (final member in scope.members) {
      for (final leaf in scope.fields) {
        // An earlier echo may arrive while this offer is still queued.
        // Only an edit handed to the transport can be acknowledged.
        final key = ps.noteOptimistic(_maps, member, leaf, value, now,
            held: true, expectedPosition: expected);
        final edit = _maps.pending[key]!;
        offered[key] = edit;
        if (scope.mode != null) {
          _modeOffers[key] = (edit: edit, ch: ch, field: field, scope: scope, layer: layer);
        }
      }
    }
    _invalidateDerived();
    for (final member in scope.members) {
      if (field == 'fader') {
        faderOf(member).value = _protocolFaderToUi((value as num).toDouble());
      } else if (field == 'mute') {
        muteOf(member).value = value as bool;
      } else {
        for (final leaf in scope.fields) {
          _sendParamNotes[(member, leaf)]?.value = _sendParamValue(member, leaf);
        }
        if (field.endsWith('_pan')) _panNotes[member]?.value = panOf(member);
      }
      _mixerFaderNotes[member]?.value = _mixerFaderValue(member);
    }
    final first = scope.members.first;
    final lane = field == 'mute' || field == 'fader'
        ? '$field:$first'
        : 'param:$first:${scope.fields.first}';
    _coalescer.offer(lane, () {
      if (engine.session != session) return;
      final current = _inputScope(ch, field);
      if (epoch != engine.syncEpoch || access != accessNow() ||
          current == null || !current.native ||
          !listEquals(current.members, scope.members) ||
          !listEquals(current.fields, scope.fields) ||
          current.paired != scope.paired ||
          current.mode != scope.mode ||
          scope.mode != null && layer != _mixLayerRevision ||
          current.generation != scope.generation ||
          current.revision != scope.revision ||
          guard?.call() == false || !_scopeReady(current, field) ||
          offered.entries.any((e) => !identical(_maps.pending[e.key], e.value))) {
        for (final member in scope.members) {
          for (final leaf in scope.fields) {
            final key = ps.pendingKey(member, leaf);
            if (!identical(_maps.pending[key], offered[key])) continue;
            _maps.pending.remove(key);
            _sendParamNotes[(member, leaf)]?.value = _sendParamValue(member, leaf);
          }
          _pushStripNote(member);
        }
        if (scope.mode != null && _stripMix && _mixMaster?.ch == ch) {
          _pushMasterNotes();
        }
        _invalidateDerived();
        return;
      }
      for (final edit in offered.values) {
        edit.markDispatched();
      }
      _send(switch (field) {
        'fader' || 'mute' when scope.mode != null => Cmds.paramGuarded(ch, field, value, {
            'epoch': epoch.toString(),
            'mode': _modeIdentity(scope),
          }),
        'fader' => Cmds.fader(ch, (value as num).toDouble()),
        'mute' => Cmds.mute(ch, value as bool),
        _ when scope.paired != null => Cmds.paramGuarded(ch, field, value, {
            'epoch': epoch.toString(),
            if (scope.mode != null) 'mode': _modeIdentity(scope),
            'linked': scope.members.length > 1,
            'paired': scope.paired!,
          }),
        _ => Cmds.param(ch, field, value),
      });
    });
    return true;
  }

  void _writeMixParam(int ch, String field, double value,
      {bool Function()? guard, bool reviewedMotion = false}) {
    if (guard?.call() == false) return;
    final layer = _mixLayerRevision;
    if (_explicitStripScope(ch, field) != null) {
      // Only a reviewed fader edit can carry a deferred gesture guard to
      // a cross send. External controller actions remain unavailable here.
      if (guard != null &&
          (!reviewedMotion || _inputScope(ch, field)?.route == null)) {
        return;
      }
      _queueScopedSend(ch, field, value,
          guard: () => layer == _mixLayerRevision && guard?.call() != false);
      _invalidateDerived();
      return;
    }
    final context = _paramOutputContext(ch, field);
    ps.noteOptimistic(_maps, ch, field, value, _nowMs());
    final epoch = engine.session;
    _coalescer.offer('param:$ch:$field', () {
      final key = ps.pendingKey(ch, field);
      if (engine.session != epoch || _maps.pending[key]?.value != value) return;
      if (guard?.call() == false ||
          _mixRange(ch, field) == null ||
          (context != null && !_outputEditCurrent(context))) {
        _maps.pending.remove(key);
        _sendParamNotes[(ch, field)]?.value = _sendParamValue(ch, field);
        _pushStripNote(ch);
        _invalidateDerived();
        return;
      }
      _send(Cmds.param(ch, field, value, relationship: context?.relationship));
    }, continuous: true);
    _invalidateDerived();
  }

  int? get _selectedSubgroup => _busId.startsWith('subgroup')
      ? int.tryParse(_busId.substring('subgroup'.length))
      : null;

  _OutputEditContext? get _masterContext => _busId.startsWith('solo:')
      ? null
      : _captureOutputEdit(_processingTargetForAccessBus(_busId), 'master');

  /// The output whose level the master shows, whoever may change it.
  String? get _masterOutput => _busId.startsWith('solo:')
      ? null
      : _canonicalOutput(_processingTargetForAccessBus(_busId), 'master');

  @override
  int? _outputIndex(String target, String family) =>
      target.startsWith('$family/')
      ? (int.tryParse(target.substring(family.length + 1)) ?? 0) - 1
      : null;

  bool masterControlKnown(String field) {
    if (engine.clientPolicy?.allowMain == false &&
        !_ownMix(masterProcessingTarget)) {
      return false;
    }
    if (field == 'fader' && !_hasFaderLaw) return false;
    if (_busId.startsWith('solo:')) return false;
    if (!accessTargetAllowed(masterProcessingTarget)) return false;
    if (_stripMix) {
      final master = _mixMaster;
      return master != null &&
          accessTargetAllowed(_mixRoute!.target) &&
          canEditControl(master.ch, field);
    }
    return _masterContext != null && _masterValueKnown(field);
  }

  /// The level of the master was read, whoever may move it.
  bool get _masterFaderReadable {
    if (!_hasFaderLaw || _busId.startsWith('solo:')) return false;
    final own = _stripMix ? _mixMaster?.ch : null;
    return _stripMix
        ? own != null && engine.capsReady && engine.valueKnown(own, 'fader')
        : _masterValueKnown('fader');
  }

  bool _masterValueKnown(String field) {
    final output = _masterOutput;
    if (output == null || !engine.connected || !engine.capsReady) return false;
    final group = _outputIndex(output, 'subgroup');
    if (group != null) {
      return field == 'fader'
          ? engine.subgroupFaders.containsKey(group)
          : engine.subgroupMuted.containsKey(group);
    }
    final bus = _outputIndex(output, 'bus');
    if (bus != null) {
      return field == 'fader'
          ? engine.busFaders.containsKey(bus)
          : engine.busMuted.containsKey(bus);
    }
    return _busId == 'main' &&
        (field == 'fader'
            ? engine.mainFader != null
            : engine.mainMuted != null);
  }

  final ValueNotifier<double> _masterFaderNote = ValueNotifier(0.75);
  final ValueNotifier<bool> _masterMutedNote = ValueNotifier(false);

  // Raw engineering values, keyed by channel + canonical send field.
  final Map<(int, String), ValueNotifier<double?>> _sendParamNotes = {};

  // ------------------------------------------------------------------
  // MixerStore
  // ------------------------------------------------------------------
  @override
  List<Strip> get assignmentStrips => List.unmodifiable(
    engine.strips.where((s) => engine.hasConnector(s.ch)),
  );

  @override
  bool isMixerStripVisible(Strip strip) {
    if (!engine.hasConnector(strip.ch)) return false;
    // A stale saved layer or legacy state snapshot cannot extend the current
    // provider's declared geometry. Never derive channel existence from an
    // unhydrated control value (or a permission/lock readiness bit).
    if (engine.topology.isNotEmpty &&
        !engine.topology.any((family) {
          final first = (family['first'] as num).toInt();
          final count = (family['count'] as num).toInt();
          return strip.ch >= first && strip.ch < first + count;
        })) {
      return false;
    }
    if (!engine.capsReady) return true;
    // Sends-on-faders is a surface of source/destination routes, not every
    // strip in the bank. A source without this route has no fader to render.
    return sendsOnFaders
        ? _mixerSendLevel(strip.ch) != null
        : _stripParamApplies(strip.ch, 'fader');
  }

  @override
  List<Strip> get strips {
    final cached = _stripsCache;
    if (cached != null) return cached;
    final built = List<Strip>.unmodifiable(
      _bankStrips(_bank)
          .where(isMixerStripVisible)
          .map(
            (s) => Strip(
              ch: s.ch,
              key: s.key,
              name: s.name,
              fader: _stripFaderValue(s.ch, s.fader),
              muted: _stripMuteValue(s.ch, s.muted),
            ),
          ),
    );
    _stripsCache = built;
    return built;
  }

  @override
  List<String> bankKeys(String bank) => [
    for (final strip in _bankStrips(bank))
      if (strip.key != 'main' && engine.hasConnector(strip.ch)) strip.key,
  ];

  Iterable<Strip> _bankStrips(String bank) {
    if (bank == 'view:all') {
      return engine.topology.isEmpty
          ? engine.strips
          : engine.strips.where(
              (strip) => engine.topology.any((family) {
                final first = (family['first'] as num).toInt();
                final count = (family['count'] as num).toInt();
                return strip.ch >= first &&
                    strip.ch < first + count &&
                    (family['kind'] == 'in' || family['kind'] == 'ret');
              }),
            );
    }
    final range = _bankRanges[bank];
    return range == null
        ? engine.strips
        : engine.strips.where((s) => s.ch >= range.$1 && s.ch < range.$2);
  }

  /// Earlier versions could show a view stored in the mixer. Its channels
  /// become a page. Null while the mixer has not reported all of them.
  List<Strip>? savedMixerView(String leaf) {
    if (!engine.supportedParams.contains(leaf)) return const [];
    final strips = _viewCandidates(leaf).toList();
    if (!strips.every((s) => _viewMember(s.ch, leaf) != null)) return null;
    return strips.where((s) => _viewMember(s.ch, leaf) == true).toList();
  }

  String mixerViewLabel(String leaf) =>
      engine.parameterMetadata[leaf]?['label'] as String? ??
      'View ${RegExp(r'\d+').firstMatch(leaf)?.group(0) ?? ''}';

  // A provider may expose View memberships on only some strip families.
  // Hydration/readiness must not wait for unsupported leaves on other families.
  Iterable<Strip> _viewCandidates(String leaf) {
    final scopes = engine.parameterMetadata[leaf]?['scopes'];
    return engine.strips.where((strip) {
      if (strip.key == 'main') return false;
      if (scopes is! List || scopes.isEmpty) return true;
      for (final family in engine.topology) {
        final first = (family['first'] as num?)?.toInt() ?? 0;
        final count = (family['count'] as num?)?.toInt() ?? 0;
        if (strip.ch < first || strip.ch >= first + count) continue;
        final tags = family['params_scope'];
        return tags is List
            ? tags.any(scopes.contains)
            : scopes.contains(family['kind']);
      }
      return false;
    });
  }

  bool? _viewMember(int ch, String leaf) {
    if (!engine.valueKnown(ch, leaf)) return null;
    final value = ps.optimisticValue(_maps, ch, leaf);
    return value is bool ? value : null;
  }

  @override
  bool get bankLoading => engine.strips.isEmpty;

  @override
  String get emptyBankMessage => sendsOnFaders && engine.strips.isNotEmpty
      ? 'No sends to $masterName here'
      : 'Waiting for channels…';

  @override
  Map<String, (int, int)> get _bankRanges {
    final cached = _bankRangesCache;
    if (cached != null) return cached;
    final Map<String, (int, int)> built = {
      for (final f in engine.topology)
        for (
          var offset = 0;
          offset < EngineState.connectedCount(f);
          offset += 16
        )
          f['key'] == 'ch'
              ? 'ch${offset ~/ 16 + 1}'
              : "${f['key']}:${(f['first'] as num).toInt() + offset}": (
            (f['first'] as num).toInt() + offset,
            (f['first'] as num).toInt() +
                math.min(offset + 16, EngineState.connectedCount(f)),
          ),
    };
    _bankRangesCache = built;
    return built;
  }

  @override
  double panOf(int ch) {
    final scale = mixerPanScale(ch);
    if (scale == null) return 0;
    final value = sendsOnFaders
        ? _sendParamValue(ch, _mixerSendPan(ch)!)
        : _panMotions[ch]?.desired ?? _sendParamValue(ch, 'pan');
    return value != null && value.isFinite ? scale.position(value) : 0;
  }

  // A dedicated destination takes precedence. Some drivers expose solo on
  // the master strip instead, using the same command as the strip bank.
  int? get _masterSoloChannel {
    if (_busId.startsWith('solo:') || _targetSolo(-1) != null) return null;
    final key = masterProcessingTarget;
    return engine.strips.where((s) => s.key == key).firstOrNull?.ch;
  }

  bool get _masterSoloReady {
    if (exclusiveSoloEnabled) return false;
    if (_guardedSolo && _soloUnderWay(-1) != null) return true;
    if (_allSolosWait) return false;
    if (_guardedSolo) return _manualAction(-1) != null;
    final ch = _masterSoloChannel;
    return ch == null ? _targetSoloReady(-1) : canEditControl(ch, 'solo');
  }

  // Include non-strip destinations when detecting ambiguous solo changes.
  Map<({String key, String? peer, int? generation}), bool?> get observedSoloBank {
    if (_guardedSolo) {
      // A stereo switch is one observation. Both rows must identify the
      // same affected pair in the same verified bank. A split transition
      // is neither a new activation nor evidence of a release.
      final rows = {
        for (final row in engine.destinationControls)
          if (row.surface == 'manual_solo' &&
              row.guardedSolo &&
              row.epoch == engine.syncEpoch &&
              row.authority == 'verified' &&
              row.available)
            row.target: row,
      };
      final bank = <({String key, String? peer, int? generation}), bool?>{};
      for (final row in rows.values) {
        if (row.members.length != 2) {
          bank[(key: row.target, peer: null, generation: row.generation)] =
              row.value == 1;
          continue;
        }
        final key = row.members.first;
        final peer = row.members.last;
        final other = rows[row.target == key ? peer : key];
        if (other == null ||
            other.generation != row.generation ||
            other.revision != row.revision ||
            !listEquals(other.members, row.members)) {
          return const {};
        }
        if (row.target != key) continue;
        bank[(key: key, peer: peer, generation: row.generation)] =
            row.value == other.value ? row.value == 1 : null;
      }
      return bank;
    }
    final states = <String, bool>{};
    final remaining = _targetSoloRows.toSet();
    for (final strip in engine.strips) {
      final row = _targetSolo(strip.ch) ?? _inputSoloDescriptor(strip.ch);
      if (row != null) {
        remaining.remove(row);
        if (row.authority == 'verified' && row.available) {
          states[strip.key] = row.value == 1;
        }
      } else {
        final observed = engine.observedSolo(strip.ch);
        if (observed != null) states[strip.key] = observed;
      }
    }
    for (final row in remaining) {
      if (row.authority == 'verified' && row.available) {
        states['solo:${row.target}:${row.id}'] = row.value == 1;
      }
    }
    return {
      for (final entry in states.entries)
        (key: entry.key, peer: null, generation: null): entry.value,
    };
  }

  /// Whether access is what keeps this device from [field]. [ch] below zero is
  /// the master.
  @override
  bool controlLocked(int ch, String field) {
    if (engine.clientPolicy?.waiting == true) return false;
    if (ch < 0) {
      return field == 'solo' && engine.clientPolicy?.allowMain == false ||
          faderLockedReason(ch) != null;
    }
    // The mute on the strip is the one of the mix, where it has its own.
    final send = field == 'mute' && _mutesSend(ch)
        ? _sendMuteField(_mixerSendLevel(ch))
        : null;
    return !_levelsAllowed(ch) ||
        send != null && !_stripParamApplies(ch, send) ||
        !_accessParamAllowed(ch, send ?? field, lasting: true);
  }

  /// Why this fader cannot be moved, when access is the reason and not the
  /// mixer. [ch] below zero is the master.
  String? faderLockedReason(int ch) {
    final policy = engine.clientPolicy;
    if (policy?.waiting == true) return null;
    if (ch < 0) {
      final own = _stripMix ? _mixMaster?.ch : null;
      return policy?.allowMain == false && !_ownMix(masterProcessingTarget) ||
              !accessTargetAllowed(masterProcessingTarget) ||
              _masterOutput != null && _masterContext == null ||
              own != null &&
                  (policy?.allowMainFaders == false ||
                      !_directEditAllowed(own))
          ? 'Level locked'
          : null;
    }
    final field = sendsOnFaders ? _mixerSendLevel(ch) : 'fader';
    if (field == null) return null;
    final route = sendsOnFaders ? _mixRoute?.target : null;
    final denied =
        !_levelsAllowed(ch) ||
        !sendsOnFaders && policy?.allowMainFaders == false ||
        route != null && !accessTargetAllowed(route) ||
        blockedAccess.isNotEmpty &&
            engine.outputRelationshipsValid &&
            !_accessParamAllowed(ch, field);
    return denied ? 'Level locked' : null;
  }

  String soloUnavailableReason(int ch) {
    if (controlLocked(ch, 'solo')) return 'Solo is not open to you';
    final guarded = _manualSoloRow(ch);
    if (_allSolosWait || guarded != null && _soloPendingFor(guarded)) {
      return 'Solo change pending';
    }
    if (!exclusiveSoloEnabled) {
      if (_guardedSolo &&
          engine.destinationControls.any((r) => r.keyListen && r.value == 1)) {
        return 'Key listen active';
      }
      return 'Solo unavailable';
    }
    final row = _exclusiveSoloRow(ch);
    if (row == null) return 'Exclusive solo is not possible here';
    if (engine.stereoPairs.any((p) =>
        p.contains(ch) && engine.params[p.first]?['link'] == true)) {
      return 'Exclusive solo needs an unlinked input';
    }
    return 'Exclusive solo is not possible now';
  }

  @override
  bool soloOf(int ch) {
    if (exclusiveSoloEnabled && ch >= 0) {
      final row = _exclusiveSoloRow(ch);
      if (row != null && row.authority == 'verified' && row.available) {
        return row.value == 1;
      }
    }
    if (_guardedSolo) {
      final row = _manualSoloRow(ch);
      if (row?.authority == 'verified') return row?.value == 1;
    }
    if (ch < 0) {
      final strip = _masterSoloChannel;
      if (strip != null) return soloOf(strip);
    }
    return _targetSolo(ch) != null ? _hardSoloValue(ch) : engine.solos.contains(ch);
  }

  @override
  bool get hasSolo => _hasAnySolo;

  void _ensureStripNotes(int ch) {
    _faderNotes.putIfAbsent(ch, () {
      double v = 0;
      for (final s in engine.strips) {
        if (s.ch == ch) v = s.fader;
      }
      return ValueNotifier(_protocolFaderToUi(_stripFaderValue(ch, v)));
    });
    _muteNotes.putIfAbsent(ch, () {
      bool m = false;
      for (final s in engine.strips) {
        if (s.ch == ch) m = s.muted;
      }
      return ValueNotifier(
        _mutesSend(ch)
            ? _surfaceMute(ch, _mixerSendLevel(ch)) ?? false
            : _stripMuteValue(ch, m),
      );
    });
    _panNotes.putIfAbsent(ch, () => ValueNotifier(panOf(ch)));
    _soloNotes.putIfAbsent(ch, () => ValueNotifier(soloOf(ch)));
  }

  @override
  ValueNotifier<double> faderOf(int ch) {
    _ensureStripNotes(ch);
    return _faderNotes[ch]!;
  }

  @override
  ValueNotifier<bool> muteOf(int ch) {
    _ensureStripNotes(ch);
    return _muteNotes[ch]!;
  }

  @override
  bool muteConfirmed(int ch) {
    final field =
        (_mutesSend(ch) ? _sendMuteField(_mixerSendLevel(ch)) : null) ??
            'mute';
    return ![
      ch,
      ?_canonicalParamChannel(ch, field),
      ...?mixerFaderScope(ch)?.members,
    ].any((member) => ps.isPending(_maps, member, field));
  }

  @override
  ValueNotifier<bool> channelMuteOf(int ch) =>
      _channelMuteNotes.putIfAbsent(ch, () {
        final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
        return ValueNotifier(_stripMuteValue(ch, strip?.muted ?? false));
      });

  @override
  ValueNotifier<double> panNoteOf(int ch) {
    _ensureStripNotes(ch);
    return _panNotes[ch]!;
  }

  @override
  ValueNotifier<bool> soloNoteOf(int ch) {
    _ensureStripNotes(ch);
    return _soloNotes[ch]!;
  }

  @override
  ValueNotifier<double> get masterFaderNote => _masterFaderNote;

  @override
  ValueNotifier<bool> get masterMutedNote => _masterMutedNote;

  void _pushStripNote(int ch, {Strip? strip}) {
    // Getters initialize from current state. A control refresh should never
    // create notifiers for strips that no view or edit has requested.
    _controlReadyNotes[ch]?.value = _controlReady(ch);
    final f = _faderNotes[ch];
    if (f != null) {
      strip ??= engine.strips.where((s) => s.ch == ch).firstOrNull;
    }
    final own = _channelMuteNotes[ch];
    if (own != null) {
      strip ??= engine.strips.where((s) => s.ch == ch).firstOrNull;
      if (strip != null) own.value = _stripMuteValue(ch, strip.muted);
    }
    if (strip != null && f != null) {
      final s = strip;
      final uiFader = _protocolFaderToUi(_stripFaderValue(ch, s.fader));
      if (f.value != uiFader && !(f.value.isNaN && uiFader.isNaN)) {
        f.value = uiFader;
      }
      final m = _muteNotes[ch]!;
      final muted = _mutesSend(ch)
          ? _surfaceMute(ch, _mixerSendLevel(ch)) ?? false
          : _stripMuteValue(ch, s.muted);
      if (m.value != muted) m.value = muted;
    }
    final surface = _mixerFaderNotes[ch];
    if (surface != null) {
      final value = _mixerFaderValue(ch);
      if (!(surface.value.isNaN && value.isNaN)) surface.value = value;
    }
    final p = _panNotes[ch];
    if (p != null) {
      final pv = panOf(ch);
      if (!(p.value.isNaN && pv.isNaN)) p.value = pv;
    }
    _soloNotes[ch]?.value = soloOf(ch);
  }

  double? _sendParamValue(int ch, String field) {
    // An input or return has no output to resolve for its own controls. A send
    // always has one, so a send without it stays unknown.
    String? canonical = field;
    if (field.startsWith('send') || _paramOutputTarget(ch, field) != null) {
      final context = _paramOutputContext(ch, field);
      if (context == null) return null;
      canonical = _canonicalSendField(field, context);
    }
    if (canonical == null) return null;
    final value = ps.optimisticValue(_maps, ch, canonical);
    return value is num ? value.toDouble() : null;
  }

  @override
  ValueNotifier<double?> sendParamNote(int slot, String param) {
    assert(param == 'pan' || param == 'level');
    final key = (_channel, 'send${slot}_$param');
    return _sendParamNotes.putIfAbsent(
      key,
      () => ValueNotifier(_sendParamValue(key.$1, key.$2)),
    );
  }

  @override
  void _syncSendParamNotes() {
    for (final entry in _sendParamNotes.entries) {
      entry.value.value = _sendParamValue(entry.key.$1, entry.key.$2);
    }
  }

  @override
  void _syncControlNotes({Set<int>? channels}) {
    _musicianTargets.sync();
    // A rack revision can invalidate the display even when a send has
    // already left the coalescer. Remove only the exact offer it supersedes.
    _modeOffers.removeWhere((key, offer) {
      if (!identical(_maps.pending[key], offer.edit)) return true;
      final row = _inputScope(offer.ch, offer.field);
      if (row != null && row.mode == offer.scope.mode &&
          row.generation == offer.scope.generation &&
          row.revision == offer.scope.revision &&
          offer.layer == _mixLayerRevision) {
        return false;
      }
      _maps.pending.remove(key);
      _invalidateDerived();
      return true;
    });
    _lastSoloMode = exclusiveSoloEnabled;
    // A canonical output echo also moves its linked peers. DCA influence
    // and the master can change independently of the addressed strip.
    final related = <String>{
      if (channels != null && engine.outputRelationships.isNotEmpty)
        for (final strip in engine.strips)
          if (channels.contains(strip.ch))
            ...?_outputRelationship(strip.key)?.members,
    };
    _syncSendParamNotes();
    for (final entry in _controlGroupNotes.entries) {
      entry.value.value = _controlGroupInfluence(entry.key);
    }
    for (final entry in _controlReadyNotes.entries) {
      // _pushStripNote handles readiness for every refreshed strip.
      if (entry.key < 0 ||
          (channels == null && !engine.strips.any((s) => s.ch == entry.key))) {
        entry.value.value = _controlReady(entry.key);
      }
    }
    for (final s in engine.strips) {
      if (channels == null || channels.contains(s.ch) || related.contains(s.key)) {
        _pushStripNote(s.ch, strip: s);
      }
    }
    final masterSolo = _soloNotes[-1];
    if (masterSolo != null) masterSolo.value = soloOf(-1);
    _pushMasterNotes();
  }

  void _pushMasterNotes() {
    final mf = masterFader;
    if (_masterFaderNote.value != mf &&
        !(_masterFaderNote.value.isNaN && mf.isNaN)) {
      _masterFaderNote.value = mf;
    }
    final mm = masterMuted;
    if (_masterMutedNote.value != mm) _masterMutedNote.value = mm;
  }

  @override
  double get masterFader {
    if (_stripMix) {
      final master = _mixMaster;
      return master == null
          ? double.nan
          : _protocolFaderToUi(_stripFaderValue(master.ch, master.fader));
    }
    final output = _masterOutput;
    if (output == null) return double.nan;
    final group = _outputIndex(output, 'subgroup');
    final bus = _outputIndex(output, 'bus');
    final value = group != null
        ? engine.subgroupFaders[group]
        : bus != null
        ? engine.busFaders[bus]
        : engine.mainFader;
    return value == null ? double.nan : _protocolFaderToUi(value);
  }

  @override
  bool get masterMuted {
    if (_stripMix) {
      final master = _mixMaster;
      return master != null && _stripMuteValue(master.ch, master.muted);
    }
    final output = _masterOutput;
    if (output == null) return false;
    final group = _outputIndex(output, 'subgroup');
    final bus = _outputIndex(output, 'bus');
    return (group != null
            ? engine.subgroupMuted[group]
            : bus != null
            ? engine.busMuted[bus]
            : engine.mainMuted) ??
        false;
  }

  // An advertised control can be temporarily disabled while its readback
  // is outstanding. The layout only omits Solo on Main when it is absent.
  @override
  bool get showMasterSolo => _busId != 'main' || _targetSolo(-1) != null;

  @override
  bool get showMasterMute =>
      _busId != 'main' ||
      engine.mainMuted != null ||
      (engine.functions?.contains('main_mute') ?? true);

  String _busPlace(int index) {
    final key = 'bus/${(index + 1).toString().padLeft(2, '0')}';
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip != null) return engine.placeOf(strip);
    // Without a strip, the route has the word of the mixer, such as "Aux 1".
    return _routes[key]?.label ?? 'Bus ${index + 1}';
  }

  String _busDisplayName(int index) {
    final key = 'bus/${(index + 1).toString().padLeft(2, '0')}';
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    final name = strip == null ? '' : _readName(strip);
    if (name.isNotEmpty) return name;
    // Providers without bus strips expose the desk name on destination controls.
    for (final control in engine.destinationControls) {
      final reported = control.targetName?.trim();
      if (control.target == key &&
          reported != null &&
          reported.isNotEmpty &&
          !sameStripName(reported, _busPlace(index)) &&
          (strip == null || engine.givenName(strip, reported).isNotEmpty)) {
        return reported;
      }
    }
    return _busPlace(index);
  }

  @override
  String _mainMixName(String target) {
    if (target == 'main') return 'Main LR';
    final family = engine.topology
        .where((item) => item['kind'] == 'main')
        .firstOrNull;
    final label = family?['label'];
    if (family?['count'] == 1 && label is String && label.trim().isNotEmpty) {
      return label.trim();
    }
    final strip = engine.strips.where((s) => s.key == target).firstOrNull;
    final name = strip == null ? '' : _readName(strip);
    return name.isNotEmpty ? name : 'Main';
  }

  @override
  String get masterName {
    if (_stripMix) {
      final master = _mixMaster;
      return master == null ? 'Unavailable' : _mixName(_mixRoute!, master);
    }
    final target = _processingTargetForAccessBus(_busId);
    final relationship = _outputRelationship(target);
    if (relationship?.state == OutputRelationshipState.linked) {
      return relationship!.label;
    }
    if (_busId.startsWith('solo:')) return _targetSolo(-1)?.targetLabel ?? 'SOLO';
    final group = _selectedSubgroup;
    if (group != null) return 'Subgroup ${group + 1}';
    if (_busId == 'main') return _mainMixName(_primaryMainTarget);
    final bus = int.tryParse(_busId.replaceFirst('bus', ''));
    return bus == null ? 'Unavailable' : _busDisplayName(bus);
  }

  @override
  List<MixerBank> get banks {
    final cached = _banksCache;
    if (cached != null) return cached;
    final built = List<MixerBank>.unmodifiable([
      MixerBank(
        key: 'view:all',
        label: 'All',
        color: const ConsolePalette().accent,
        text: const ConsolePalette().onAccent,
      ),
      for (final entry in _bankRanges.entries)
        MixerBank(
          key: entry.key,
          label: entry.key.startsWith('ch')
              ? 'Ch ${entry.value.$1 + 1}–${entry.value.$2}'
              : (engine.topology.firstWhere(
                      (f) =>
                          (f['first'] as num).toInt() <= entry.value.$1 &&
                          (f['first'] as num).toInt() +
                                  (f['count'] as num).toInt() >
                              entry.value.$1,
                    )['label']
                    as String)
                    .replaceAllMapped(
                      RegExp(r'(\d)-(\d)'),
                      (m) => '${m[1]}–${m[2]}',
                    ),
          color: const ConsolePalette().accent,
          text: const ConsolePalette().onAccent,
        ),
    ]);
    _banksCache = built;
    return built;
  }

  String get _mixerViewScope {
    final identity =
        (engine.driver, engine.model, engine.consoleName, engine.linkIp);
    if (identity == _scopeIdentity) return _scope;
    final prefs = PrefsService.instance;
    if (!mixerIdentified) {
      return '${engine.driver}:${engine.model}:';
    }
    _scopeIdentity = identity;
    _scope = prefs.mixerScope(
      driver: engine.driver,
      model: engine.model,
      name: engine.consoleName,
      address: engine.linkIp,
      offline:
          engine.prepared || mixerProviderPolicy(engine.driver).offlineValues,
    );
    prefs.keepLastMixerScope(_scope);
    return _scope;
  }

  /// False while a connection is new and has not said which mixer it is.
  @override
  bool get mixerIdentified =>
      PrefsService.instance.loaded &&
      engine.model.isNotEmpty &&
      (engine.linkIp.isNotEmpty ||
          engine.prepared ||
          mixerProviderPolicy(engine.driver).offlineValues);

  Object? _scopeIdentity;
  String _scope = '';

  @override
  String get mixerScope => _mixerViewScope;

  @override
  String get mixerFaderDestination => _busId;

  @override
  final beforeMixChange = <void Function()>{};

  @override
  void showControlNotice(String message) => _reportControlNotice(message);

  @override
  String get bank => _bank;

  bool _masterRowVisible(String id) {
    final target = _processingTargetForAccessBus(id);
    final canonical = _canonicalOutput(target, 'master');
    return canonical == null || canonical == target;
  }

  bool _masterRowActive(String id) {
    final target = _canonicalOutput(
      _processingTargetForAccessBus(id),
      'master',
    );
    return target == null
        ? _busId == id
        : target ==
              _canonicalOutput(_processingTargetForAccessBus(_busId), 'master');
  }

  String _masterRowLabel(String id, String fallback) {
    final target = _processingTargetForAccessBus(id);
    final relationship = _outputRelationship(target);
    return relationship != null &&
            relationship.state == OutputRelationshipState.linked &&
            _canonicalOutput(target, 'master') != null
        ? relationship.label
        : fallback;
  }

  String _masterRowStatus(String id, bool? muted) =>
      _canonicalOutput(_processingTargetForAccessBus(id), 'master') == null
      ? 'Unavailable'
      : muted == null
      ? 'Reading the mixer'
      : muted
      ? 'muted'
      : 'open';

  @override
  List<MixerBusRow> get busRows {
    final cached = _busRowsCache;
    if (cached != null) return cached;
    final mainTarget = _primaryMainTarget;
    final built = List<MixerBusRow>.unmodifiable([
      if (mainTarget.isNotEmpty)
        MixerBusRow(
          id: 'main',
          name: _mainMixName(mainTarget),
          sub: 'Master output',
          muted: engine.mainMuted ?? false,
          active: _busId == 'main',
          meter: _masterMeter,
          role: MixerBusRole.main,
          kind: MixKind.main,
        ),
      for (final b in engine.busFaders.keys.toList()..sort())
        if (_masterRowVisible('bus$b'))
          MixerBusRow(
            id: 'bus$b',
            name: _masterRowLabel('bus$b', _busDisplayName(b)),
            remembered:
                _masterRowLabel('bus$b', _busDisplayName(b)) ==
                    _busDisplayName(b)
                ? _rememberedBusName(b)
                : null,
            sub: _masterRowStatus('bus$b', engine.busMuted[b]),
            muted: engine.busMuted[b] ?? false,
            active: _masterRowActive('bus$b'),
            meter: _busMeters.putIfAbsent(
              'bus$b',
              () => MeterNote(double.nan),
            ),
            role: MixerBusRole.aux,
            kind: MixKind.bus,
          ),
      ..._stripMixRows,
      if (engine.capsReady)
        for (var group = 0; group < engine.subgroupCount; group++)
          if (_masterRowVisible('subgroup$group'))
            MixerBusRow(
              id: 'subgroup$group',
              name: _masterRowLabel('subgroup$group', 'Subgroup ${group + 1}'),
              sub: _masterRowStatus(
                'subgroup$group',
                engine.subgroupMuted[group],
              ),
              muted: engine.subgroupMuted[group] ?? false,
              active: _masterRowActive('subgroup$group'),
              kind: MixKind.group,
              meter: _busMeters.putIfAbsent(
                'subgroup$group',
                () => MeterNote(double.nan),
              ),
            ),
      ..._soloBusRows,
    ]);
    final allowed = List<MixerBusRow>.unmodifiable(
      built.where(
        (row) => _mixViewAllowed(row.id),
      ),
    );
    _busRowsCache = allowed;
    return allowed;
  }

  @override
  void setFader(int ch, double v, {bool Function()? guard}) {
    if (!v.isFinite || guard?.call() == false || !canEditControl(ch, 'fader')) {
      return;
    }
    final context = _paramOutputContext(ch, 'fader');
    final canonicalChannel = _canonicalParamChannel(ch, 'fader');
    if (canonicalChannel == null) return;
    ch = canonicalChannel;
    var nv = v.clamp(0.0, 1.0);
    var protocolValue = _uiFaderToProtocol(nv);
    final policy = engine.clientPolicy;
    if (policy != null && !policy.allowsFader(protocolValue)) {
      // Stop at the limit. A level already above it must not drop to it.
      final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
      final level = _stripFaderValue(ch, strip?.fader ?? double.nan);
      if (!policy.allowsFader(level)) return;
      protocolValue = policy.maxFader;
      nv = _protocolFaderToUi(protocolValue);
    }
    if (_writeNativeInput(ch, 'fader', protocolValue, guard: guard)) return;
    // Keep the preview in the pending overlay until the coalescer accepts
    // this exact offer. A cancelled drag must leave the desk value intact.
    final key = ps.noteOptimistic(_maps, ch, 'fader', protocolValue, _nowMs(),
        held: true, expectedPosition: _faderGrid?.readback(protocolValue));
    final offered = _maps.pending[key];
    _ensureStripNotes(ch);
    final n = _faderNotes[ch]!;
    if (n.value != nv) n.value = nv;
    if (!sendsOnFaders) _mixerFaderNotes[ch]?.value = nv;
    _coalescer.offer('fader:$ch', () {
      if (guard?.call() == false ||
          (context != null && !_outputEditCurrent(context))) {
        if (offered != null && identical(_maps.pending[key], offered)) {
          _maps.pending.remove(key);
          _pushStripNote(ch);
          if (_stripMix && _mixMaster?.ch == ch) _pushMasterNotes();
          _invalidateDerived();
        }
        return;
      }
      if (offered == null || !identical(_maps.pending[key], offered)) return;
      offered.markDispatched();
      for (final s in engine.strips) {
        if (s.ch == ch) s.fader = protocolValue;
      }
      _send(Cmds.fader(ch, protocolValue, null, context?.relationship));
    }, continuous: true);
    // Hot path: no notifyListeners(). The dragged strip rebuilds from
    // faderOf(ch) alone; shell + siblings stay quiet. Caches invalidated
    // so the next structural rebuild sees fresh values.
    _invalidateDerived();
  }

  @override
  void setMute(int ch, bool muted, {bool Function()? guard}) {
    if (guard?.call() == false) return;
    if (_mutesSend(ch)) {
      _writeSurfaceMute(ch, muted, guard: guard);
      return;
    }
    if (!canEditControl(ch, 'mute')) return;
    final context = _paramOutputContext(ch, 'mute');
    final canonicalChannel = _canonicalParamChannel(ch, 'mute');
    if (canonicalChannel == null) return;
    ch = canonicalChannel;
    if (_writeNativeInput(ch, 'mute', muted, guard: guard)) return;
    for (final s in engine.strips) {
      if (s.ch == ch) s.muted = muted;
    }
    ps.noteOptimistic(_maps, ch, 'mute', muted, _nowMs());
    _ensureStripNotes(ch);
    final n = _muteNotes[ch]!;
    if (n.value != muted) n.value = muted;
    _coalescer.offer('mute:$ch', () {
      if (guard?.call() != false &&
          (context == null || _outputEditCurrent(context))) {
        _send(Cmds.mute(ch, muted, null, context?.relationship));
      }
    });
    // Hot path: no notifyListeners(). The tapped strip rebuilds from
    // muteOf(ch) alone. Caches invalidated for the next structural pass.
    _invalidateDerived();
  }

  @override
  void toggleSolo(int ch) {
    final underWay = _soloUnderWay(ch);
    if (underWay != null) {
      final key = underWay.target.target;
      _soloWanted[key] = 1 - (_soloWanted[key] ?? underWay.recalledValue!);
      return;
    }
    if (_allSolosWait) return;
    if (exclusiveSoloEnabled) {
      _toggleExclusiveSolo(ch);
      return;
    }
    if (_guardedSolo) {
      _toggleManualSolo(ch);
      return;
    }
    if (ch < 0) {
      final strip = _masterSoloChannel;
      if (strip != null) {
        toggleSolo(strip);
        _soloNotes[-1]?.value = soloOf(strip);
        return;
      }
    }
    if (_targetSolo(ch) != null) {
      _writeTargetSolo(ch);
      return;
    }
    if (!canEditControl(ch, 'solo')) return;
    final on = !engine.solos.contains(ch);
    if (on) {
      engine.solos.add(ch);
    } else {
      engine.solos.remove(ch);
    }
    _ensureStripNotes(ch);
    final n = _soloNotes[ch]!;
    if (n.value != on) n.value = on;
    _soloAsked[ch] = _nowMs() + ps.confirmTimeoutMs;
    final session = engine.session;
    _coalescer.offer('solo:$ch', () {
      if (session == engine.session &&
          !exclusiveSoloEnabled &&
          canEditControl(ch, 'solo')) {
        _send(Cmds.solo(ch, on));
      }
    });
    // Solo stays global: the page solo banner reads hasSolo.
    _invalidateDerived();
    notifyListeners();
  }

  /// Shows what the mixer has where it did not take a solo.
  @override
  bool _pollSolos(double now) {
    final overdue = [
      for (final MapEntry(key: ch, value: until) in _soloAsked.entries)
        if (now >= until) ch,
    ];
    var changed = false;
    for (final ch in overdue) {
      if (_takeBackSolos(ch)) changed = true;
    }
    if (changed && engine.connected) {
      _reportControlNotice('The mixer did not confirm that solo.');
    }
    return changed;
  }

  /// All that wait, without a channel.
  @override
  bool _takeBackSolos(int? ch) {
    var changed = false;
    for (final at in ch == null ? _soloAsked.keys.toList() : [ch]) {
      if (_soloAsked.remove(at) == null) continue;
      final on = engine.observedSolo(at) == true;
      if (engine.solos.contains(at) == on) continue;
      on ? engine.solos.add(at) : engine.solos.remove(at);
      changed = true;
    }
    return changed;
  }

  @override
  MixerSoloReview? soloReview(int? ch) => _reviewManualSolo(ch);

  @override
  MixerMuteGroup muteGroup(int index) => _muteGroup(index);

  @override
  bool get canClearSolos {
    if (_allSolosWait) return false;
    if (exclusiveSoloEnabled) {
      final held = _ownedSolo;
      return held != null && _exclusiveSoloReady(held);
    }
    if (_guardedSolo) return _manualAction(null) != null;
    return accessFamilyAllowed(AccessFamily.channelSolo) &&
        !blockedAccess.any((key) => key.startsWith('target:')) &&
        (engine.clearSoloScope != 'advertised' || _advertisedSoloClearReady);
  }

  /// Tells the devices that follow what is selected here.
  void shareSelection(String key) {
    if (engine.connected && engine.canLeadSelection) {
      _send(Cmds.selectStrip(key));
    }
  }

  @override
  void clearSolos() {
    if (!canClearSolos) return;
    if (exclusiveSoloEnabled) {
      final key = _ownedSolo?.target;
      final strip = engine.strips.where((s) => s.key == key).singleOrNull;
      if (strip != null) _toggleExclusiveSolo(strip.ch);
      return;
    }
    // A guarded bank can only be cleared from its captured review.
    if (_guardedSolo) return;
    if (engine.clearSoloScope == 'advertised') {
      if (_advertisedSoloClearReady) _send(Cmds.clearSolo());
      return;
    }
    if (engine.driver != 'sim' &&
        (!engine.connected ||
            !engine.knownValues.keys.any(
              (ch) => engine.valueKnown(ch, 'solo'),
            ))) {
      return;
    }
    // Each solo goes off here when the engine says that it is off.
    _send(Cmds.clearSolo());
  }

  @override
  void setPan(int ch, double v) {
    if (!v.isFinite || !_canEditMixerPan(ch)) return;
    final scale = mixerPanScale(ch);
    if (scale == null) return;
    final value = scale.value(v);
    final access = controlAccessEpoch;
    final mix = _busId;
    final layer = _mixLayerRevision;
    bool current() => access == controlAccessEpoch &&
        mix == _busId && layer == _mixLayerRevision && _canEditMixerPan(ch);
    if (sendsOnFaders) {
      final field = _mixerSendPan(ch);
      if (field == null || _writeNativeInput(ch, field, value, guard: current)) return;
      _writeMixParam(ch, field, value, guard: current);
      panNoteOf(ch).value = scale.position(value);
      return;
    }
    if (_linkedEditFields('pan') != null) {
      final drag = beginMixerPan(ch);
      drag?.move(v);
      drag?.finish(false);
      return;
    }
    final canonical = _canonicalParamChannel(ch, 'pan');
    if (canonical == null) return;
    _writeMixParam(canonical, 'pan', value, guard: current);
    panNoteOf(canonical).value = scale.position(value);
  }

  @override
  void setMasterFader(double v, {bool Function()? guard}) {
    if (!v.isFinite || guard?.call() == false || !masterControlKnown('fader')) {
      return;
    }
    var nv = v.clamp(0.0, 1.0);
    // Check the provider's normalized wire position before optimistic edits.
    var protocolValue = _uiFaderToProtocol(nv);
    final policy = engine.clientPolicy;
    if (policy != null &&
        !policy.allowsFader(protocolValue) &&
        !_ownMix(masterProcessingTarget)) {
      // Stop at the limit. A level already above it must not drop to it.
      if (!policy.allowsFader(_uiFaderToProtocol(_masterFaderNote.value))) {
        return;
      }
      protocolValue = policy.maxFader;
      nv = _protocolFaderToUi(protocolValue);
    }
    if (_stripMix) {
      setFader(_mixMaster!.ch, nv, guard: guard);
      _masterFaderNote.value = nv;
      return;
    }
    final context = _masterContext;
    if (context == null) return;
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
    final String command;
    final double? previous;
    if (group != null) {
      previous = engine.subgroupFaders[group];
      engine.subgroupFaders[group] = protocolValue;
      command = Cmds.subgroupFader(
        group,
        protocolValue,
        relationship: context.relationship,
      );
    } else if (bus != null) {
      previous = engine.busFaders[bus];
      engine.busFaders[bus] = protocolValue;
      command = Cmds.busFader(
        bus,
        protocolValue,
        relationship: context.relationship,
      );
    } else {
      previous = engine.mainFader;
      engine.mainFader = protocolValue;
      command = Cmds.mainFader(protocolValue);
    }
    _noteUndoMaster(context.target, 'fader', previous);
    _masterFaderNote.value = nv;
    _coalescer.offer('master_fader:${context.target}', () {
      if (guard?.call() == false) {
        // A cancelled preview must not become the saved level.
        void restore(Map<int, double> values, int index) {
          if (values[index] != protocolValue) return;
          if (previous == null) {
            values.remove(index);
          } else {
            values[index] = previous;
          }
        }

        if (group != null) {
          restore(engine.subgroupFaders, group);
        } else if (bus != null) {
          restore(engine.busFaders, bus);
        } else if (engine.mainFader == protocolValue) {
          engine.mainFader = previous;
        }
        _pushMasterNotes();
        return;
      }
      if (_outputEditCurrent(context)) _send(command);
    }, continuous: true);
    _invalidateDerived();
  }

  @override
  void setMasterMuted(bool muted) {
    if (!masterControlKnown('mute')) return;
    if (_stripMix) {
      setMute(_mixMaster!.ch, muted);
      _masterMutedNote.value = muted;
      return;
    }
    final context = _masterContext;
    if (context == null) return;
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
    final String command;
    _noteUndoMaster(
      context.target,
      'mute',
      group != null
          ? engine.subgroupMuted[group]
          : bus != null
          ? engine.busMuted[bus]
          : engine.mainMuted,
    );
    if (group != null) {
      engine.subgroupMuted[group] = muted;
      command = Cmds.subgroupMute(
        group,
        muted,
        relationship: context.relationship,
      );
    } else if (bus != null) {
      engine.busMuted[bus] = muted;
      command = Cmds.busMute(bus, muted, relationship: context.relationship);
    } else {
      engine.mainMuted = muted;
      command = Cmds.mainMute(muted);
    }
    _masterMutedNote.value = muted;
    _coalescer.offer('master_mute:${context.target}', () {
      if (_outputEditCurrent(context)) _send(command);
    });
    _invalidateDerived();
  }

  /// The strips that the page showed last.
  List<int> stripsOnScreen = const [];

  @override
  void showStrips(List<int> channels) {
    stripsOnScreen = channels;
    // Every mixer loads them first. Later only some need to know.
    final loading =
        _api is! RemoteClientEngine && engine.loadProgress?.finished != true;
    if (!engine.shownFirst && !loading || _api is LastKnownEngine) return;
    final shown = '${engine.clientId}:${channels.join(',')}';
    if (shown == engine.shownStrips) return;
    engine.shownStrips = shown;
    _send(Cmds.shown(channels));
  }

  /// The next connection reads the faders of this mix before anything else
  /// of a send. A host reads for many devices and keeps its own order.
  void _readMixFirst() {
    if (_api is RemoteClientEngine || _api is LastKnownEngine) return;
    final route = _mixRoute;
    final targets = {
      ?route?.target,
      if (route != null)
        for (final control in engine.destinationControls)
          if (control.surface.startsWith('bus_link') &&
              control.members.contains(route.target))
            ...control.members,
    };
    _send(Cmds.readFirst([
      for (final send in _routes.values)
        if (targets.contains(send.target))
          for (final field in [
            send.level,
            send.pan,
            'send${send.slot}_on',
            'send${send.slot}_mute',
          ])
            if (engine.supportedParams.contains(field)) field,
    ]));
  }

  /// Before another mix or page is shown. What was moved until now still goes
  /// to where it was moved.
  void _leaveLevels() {
    _coalescer.flushAll();
    for (final motion in _panMotions.values.toList()) {
      motion.leave();
    }
  }

  @override
  void selectBus(String id) {
    if (!_mixViewAllowed(id)) return;
    if (_busId == id || !busRows.any((row) => row.id == id)) return;
    if (beforeMixChange.isNotEmpty) {
      for (final finish in beforeMixChange.toList()) {
        finish();
      }
    }
    _leaveLevels();
    _mixLayerRevision++;
    _busId = id;
    _readMixFirst();
    _syncControlNotes();
    _syncMeters(_nowMs());
    _invalidateDerived();
    notifyListeners();
  }

  @override
  void setBank(String key) {
    if (!banks.any((bank) => bank.key == key)) return;
    if (_bank != key) {
      _leaveLevels();
      _mixLayerRevision++;
    }
    _bank = key;
    _invalidateDerived();
    notifyListeners();
  }
}
