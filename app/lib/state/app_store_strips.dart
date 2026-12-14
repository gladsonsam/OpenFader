part of 'app_store.dart';

// Mixer banks, bus selection and stable strip control notifiers.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreStripsContract {
  Map<int, double> get _confirmedFader;
  Map<int, bool> get _confirmedMute;
  String get _bank;
  set _bank(String value);
  String get _busId;
  set _busId(String value);
  void _syncControlNotes({Set<int>? channels});
  Map<String, (int, int)> get _bankRanges;
  List<MixerBank> get banks;
  ValueNotifier<double> faderOf(int ch);
  void setFader(int ch, double v);
  void _syncSendParamNotes();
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

  // --- per-strip control notifiers (stable, updated in place) ---
  // Hot-path writes (fader drags, mute taps, pan drags) update these in
  // place and NEVER call notifyListeners(), so one strip rebuilds instead
  // of the whole shell + all strips. Global notifyListeners() is reserved
  // for structural changes (strips add/remove, bank/bus select, connection).
  // Solo keeps its notifier AND a global notify (infrequent taps; the page
  // solo banner reads hasSolo/soloCount off the store).
  final Map<int, ValueNotifier<String>> _controlGroupNotes = {};
  @override
  ValueListenable<String> controlGroupNoteOf(int ch) =>
      _controlGroupNotes.putIfAbsent(ch, () => ValueNotifier(''));

  final Map<int, ValueNotifier<double>> _faderNotes = {};
  final Map<int, ValueNotifier<bool>> _muteNotes = {};
  final Map<int, ValueNotifier<double>> _panNotes = {};
  final Map<int, ValueNotifier<bool>> _soloNotes = {};
  final Map<int, ValueNotifier<int>> _controlReadyNotes = {};

  // Advertised Solo descriptors carry verified readiness independently of the
  // sparse legacy Solo events. Providers without them still require an echo.
  bool canEditControl(int ch, String field) {
    if (field != 'solo') {
      final canonical = _canonicalParamChannel(ch, field);
      if (canonical == null) return false;
      ch = canonical;
    }
    if (field == 'fader' && !_hasFaderLaw) return false;
    if (field == 'solo') {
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

  int _controlReady(int ch) {
    if (ch >= 0 && _busId.startsWith('bus')) {
      final field = _mixerSendLevel(ch);
      return (field != null && _sendReady(ch, field) ? 1 : 0) |
          (_surfaceMute(ch, field) != null ? 2 : 0) |
          (_surfacePan(ch, field) != null ? 4 : 0) |
          (canEditControl(ch, 'solo') ? 8 : 0);
    }
    return ch < 0
        ? ((masterControlKnown('fader') ? 1 : 0) |
              (masterControlKnown('mute') ? 2 : 0) |
              (_targetSoloReady(-1) ? 8 : 0))
        : (canEditMixerFader(ch) ? 1 : 0) |
              (canEditControl(ch, 'mute') ? 2 : 0) |
              (canEditControl(ch, 'pan') ? 4 : 0) |
              (canEditControl(ch, 'solo') ? 8 : 0);
  }

  ValueNotifier<int> controlReadyNote(int ch) => _controlReadyNotes.putIfAbsent(
    ch,
    () => ValueNotifier(_controlReady(ch)),
  );

  final Map<int, ValueNotifier<double>> _mixerFaderNotes = {};

  // The surface follows the selected destination, while the channel editor
  // retains its independent LR fader and explicit per-send controls.
  static final _levelField = RegExp(r'^send[1-9][0-9]*_level$');

  String? _mixerSendLevel(int ch) {
    if (!_busId.startsWith('bus')) return null;
    final selected = _processingTargetForAccessBus(_busId);
    final target = _canonicalOutput(selected, 'send') ?? selected;
    for (final field in engine.supportedParams) {
      if (!_levelField.hasMatch(field) || !_stripParamApplies(ch, field)) {
        continue;
      }
      final metadata = _surfaceMetadata(ch, field);
      if (metadata?['hidden'] == true || metadata?['available'] == false) {
        continue;
      }
      final destination = metadata?['destination'];
      if (destination is Map && destination['key'] == target) return field;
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
    return context != null &&
        context.target ==
            _canonicalOutput(_processingTargetForAccessBus(_busId), 'send') &&
        (field.endsWith('_on') || parameterRange(metadata) != null);
  }

  bool canEditMixerFader(int ch) {
    if (!_busId.startsWith('bus')) return canEditControl(ch, 'fader');
    final field = _mixerSendLevel(ch);
    return field != null && _sendReady(ch, field);
  }

  // Send controls share one advertised slot. A missing send switch or
  // stereo pan must never fall through to the input's global mute or pan.
  bool? _surfaceMute(int ch, String? level) {
    if (level == null) return null;
    final field = level.replaceFirst('_level', '_on');
    if (!_sendReady(ch, field)) return null;
    final on = ps.optimisticValue(_maps, ch, field);
    return on is bool ? !on : null;
  }

  double? _surfacePan(int ch, String? level) {
    if (level == null) return null;
    final field = level.replaceFirst('_level', '_pan');
    if (!_sendReady(ch, field)) return null;
    final destination = _surfaceMetadata(ch, level)?['destination'];
    if (destination is! Map) return null;
    final key = destination['key'];
    if (key is! String) return null;
    final output = engine.strips.where((s) => s.key == key).firstOrNull;
    if (destination['stereo'] != true &&
        !(output != null &&
            engine.valueKnown(output.ch, 'link') &&
            engine.params[output.ch]?['link'] == true) &&
        _outputRelationship(key)?.state != OutputRelationshipState.linked) {
      return null;
    }
    final range = parameterRange(_surfaceMetadata(ch, field))!;
    final value = ps.optimisticValue(_maps, ch, field);
    if (value is! num || !value.isFinite) return null;
    return (2 * (value - range.first) / (range.last - range.first) - 1).clamp(
      -1.0,
      1.0,
    );
  }

  void _writeSurfaceSend(int ch, String field, Object value) {
    final context = _paramOutputContext(ch, field);
    final source = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    if (context == null || source == null || !_sendReady(ch, field)) return;
    final bus = _busId;
    final level = _mixerSendLevel(ch);
    final access = controlAccessEpoch;
    ps.noteOptimistic(_maps, ch, field, value, _nowMs());
    if (field == level) {
      mixerFaderOf(ch).value = dbToPos((value as num).toDouble());
    } else if (field.endsWith('_on')) {
      muteOf(ch).value = !(value as bool);
    } else {
      panNoteOf(ch).value = _surfacePan(ch, level) ?? 0;
    }
    _syncSendParamNotes();
    // A send edit leaves the master roster and bank membership unchanged.
    _sendsCache = null;
    _coalescer.offer('param:$ch:$field', () {
      if (_maps.pending[ps.pendingKey(ch, field)]?.value != value) return;
      if (_busId != bus ||
          controlAccessEpoch != access ||
          !_outputEditCurrent(context) ||
          !engine.strips.any((s) => s.ch == ch && s.key == source) ||
          level != _mixerSendLevel(ch) ||
          !_sendReady(ch, field) ||
          (field.endsWith('_pan') && _surfacePan(ch, level) == null)) {
        _maps.pending.remove(ps.pendingKey(ch, field));
        _pushStripNote(ch);
        _syncSendParamNotes();
        return;
      }
      _send(Cmds.param(ch, field, value, relationship: context.relationship));
    }, continuous: value is num);
  }

  double _mixerFaderValue(int ch) {
    if (!_busId.startsWith('bus')) return faderOf(ch).value;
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
  void setMixerFader(int ch, double value) {
    if (!_busId.startsWith('bus')) {
      setFader(ch, value);
      return;
    }
    if (!value.isFinite) return;
    final field = _mixerSendLevel(ch);
    if (field == null) return;
    final range = parameterRange(_surfaceMetadata(ch, field));
    if (range == null) return;
    final db = posToDb(value.clamp(0.0, 1.0));
    _writeSurfaceSend(ch, field, db.clamp(range.first, range.last));
  }

  int? get _selectedSubgroup => _busId.startsWith('subgroup')
      ? int.tryParse(_busId.substring('subgroup'.length))
      : null;

  _OutputEditContext? get _masterContext => _busId.startsWith('solo:')
      ? null
      : _captureOutputEdit(_processingTargetForAccessBus(_busId), 'master');

  int? _outputIndex(String target, String family) =>
      target.startsWith('$family/')
      ? (int.tryParse(target.substring(family.length + 1)) ?? 0) - 1
      : null;

  bool masterControlKnown(String field) {
    if (field == 'fader' && !_hasFaderLaw) return false;
    final context = _masterContext;
    if (context == null || !engine.connected || !engine.capsReady) return false;
    final group = _outputIndex(context.target, 'subgroup');
    if (group != null) {
      return field == 'fader'
          ? engine.subgroupFaders.containsKey(group)
          : engine.subgroupMuted.containsKey(group);
    }
    final bus = _outputIndex(context.target, 'bus');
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
  List<Strip> get assignmentStrips => List.unmodifiable(engine.strips);

  @override
  bool isMixerStripVisible(Strip strip) {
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
    return _busId.startsWith('bus')
        ? _mixerSendLevel(strip.ch) != null
        : _stripParamApplies(strip.ch, 'fader');
  }

  @override
  List<Strip> get strips {
    final cached = _stripsCache;
    if (cached != null) return cached;
    final range = _bankRanges[_bank];
    final leaf = _selectedViewLeaf;
    final Iterable<Strip> visible;
    if (leaf != null) {
      visible = _viewMembershipReady(leaf)
          ? _viewCandidates(leaf).where((s) => _viewMember(s.ch, leaf) == true)
          : const <Strip>[];
    } else if (_bank.startsWith('custom:')) {
      final id = _bank.substring(7);
      final view = customMixerViews.where((v) => v.id == id).firstOrNull;
      // App views keep the user's saved order. A desk reorder or channel
      // insertion must not silently reshuffle a view the user arranged.
      final byKey = {for (final s in engine.strips) s.key: s};
      final ordered = <Strip>[];
      for (final key in view?.stripKeys ?? const <String>[]) {
        final strip = byKey[key];
        if (strip != null && !ordered.any((s) => s.key == key)) {
          ordered.add(strip);
        }
      }
      visible = ordered;
    } else if (_bank == 'view:all') {
      visible = engine.topology.isEmpty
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
    } else {
      visible = range == null
          ? engine.strips
          : engine.strips.where((s) => s.ch >= range.$1 && s.ch < range.$2);
    }
    final built = List<Strip>.unmodifiable(
      visible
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

  List<String> get _viewLeaves {
    final pattern = RegExp(r'^view([1-9][0-9]*)_assign$');
    final leaves = engine.supportedParams.where(pattern.hasMatch).toList();
    leaves.sort(
      (a, b) =>
          int.parse(pattern.firstMatch(a)![1]!)
              .compareTo(int.parse(pattern.firstMatch(b)![1]!)),
    );
    return leaves;
  }

  String? get _selectedViewLeaf =>
      _bank.startsWith('view:') && _bank != 'view:all'
      ? _bank.substring(5)
      : null;

  String _viewLabel(String leaf) =>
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

  bool _viewMembershipReady(String leaf) =>
      engine.connected &&
      engine.capsReady &&
      engine.supportedParams.contains(leaf) &&
      engine.strips.isNotEmpty &&
      _viewCandidates(leaf).every((s) => _viewMember(s.ch, leaf) != null);

  @override
  bool get bankLoading {
    final leaf = _selectedViewLeaf;
    return engine.strips.isEmpty ||
        (leaf != null && !_viewMembershipReady(leaf));
  }

  @override
  String get emptyBankMessage {
    final leaf = _selectedViewLeaf;
    if (_bank.startsWith('custom:')) return 'No channels in this view.';
    if (leaf == null) return 'Waiting for channels…';
    final label = _viewLabel(leaf);
    if (!_viewMembershipReady(leaf)) return 'Waiting for $label membership…';
    final scopes = engine.parameterMetadata[leaf]?['scopes'];
    final inputs =
        scopes is List && scopes.isNotEmpty && scopes.every((s) => s == 'in');
    return 'No ${inputs ? 'input channels' : 'channels'} in $label.';
  }

  @override
  Map<String, (int, int)> get _bankRanges {
    final cached = _bankRangesCache;
    if (cached != null) return cached;
    final Map<String, (int, int)> built = {
      for (final f in engine.topology)
        for (var offset = 0; offset < (f['count'] as num).toInt(); offset += 16)
          f['key'] == 'ch'
              ? 'ch${offset ~/ 16 + 1}'
              : "${f['key']}:${(f['first'] as num).toInt() + offset}": (
            (f['first'] as num).toInt() + offset,
            (f['first'] as num).toInt() +
                math.min(offset + 16, (f['count'] as num).toInt()),
          ),
    };
    _bankRangesCache = built;
    return built;
  }

  @override
  double panOf(int ch) {
    if (_busId.startsWith('bus')) {
      return _surfacePan(ch, _mixerSendLevel(ch)) ?? 0;
    }
    final canonical = _canonicalParamChannel(ch, 'pan');
    if (canonical == null) return double.nan;
    final v = ps.optimisticValue(_maps, canonical, 'pan');
    return v is num ? (v.toDouble() / 100).clamp(-1.0, 1.0) : 0.0;
  }

  @override
  bool soloOf(int ch) =>
      _targetSolo(ch) != null ? _hardSoloValue(ch) : engine.solos.contains(ch);

  @override
  bool get hasSolo => _hasAnySolo;
  @override
  int get soloCount => _hardSoloCount;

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
        _busId.startsWith('bus')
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
    if (strip != null && f != null) {
      final s = strip;
      final uiFader = _protocolFaderToUi(_stripFaderValue(ch, s.fader));
      if (f.value != uiFader && !(f.value.isNaN && uiFader.isNaN)) {
        f.value = uiFader;
      }
      final m = _muteNotes[ch]!;
      final muted = _busId.startsWith('bus')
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
    final context = _paramOutputContext(ch, field);
    if (context == null) return null;
    final canonical = _canonicalSendField(field, context);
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
    final context = _masterContext;
    if (context == null) return double.nan;
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
    final value = group != null
        ? engine.subgroupFaders[group]
        : bus != null
        ? engine.busFaders[bus]
        : engine.mainFader;
    return value == null ? double.nan : _protocolFaderToUi(value);
  }

  @override
  bool get masterMuted {
    final context = _masterContext;
    if (context == null) return false;
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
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

  String _busDisplayName(int index) {
    final key = 'bus/${(index + 1).toString().padLeft(2, '0')}';
    final name = engine.strips
        .where((s) => s.key == key)
        .firstOrNull
        ?.name
        .trim();
    if (name != null && name.isNotEmpty) return name;
    // Providers without bus strips expose the desk name on destination controls.
    for (final control in engine.destinationControls) {
      final reported = control.targetName?.trim();
      if (control.target == key && reported != null && reported.isNotEmpty) {
        return reported;
      }
    }
    return 'BUS ${index + 1}';
  }

  String _mainMixName(String target) {
    if (target == 'main') return 'Main LR';
    final family = engine.topology
        .where((item) => item['kind'] == 'main')
        .firstOrNull;
    final label = family?['label'];
    if (family?['count'] == 1 && label is String && label.trim().isNotEmpty) {
      return label.trim();
    }
    final name = engine.strips
        .where((s) => s.key == target)
        .firstOrNull
        ?.name
        .trim();
    return name != null && name.isNotEmpty ? name : 'Main';
  }

  @override
  String get masterName =>
      _outputRelationship(_processingTargetForAccessBus(_busId))?.state ==
          OutputRelationshipState.linked
      ? _outputRelationship(_processingTargetForAccessBus(_busId))!.label
      : _busId.startsWith('solo:')
      ? (_targetSolo(-1)?.targetLabel ?? 'SOLO')
      : _selectedSubgroup != null
      ? 'SUBGROUP ${_selectedSubgroup! + 1}'
      : _busId == 'main'
      ? _mainMixName(_primaryMainTarget)
      : _busDisplayName(int.tryParse(_busId.replaceFirst('bus', '')) ?? 0);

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
      for (final view in customMixerViews)
        MixerBank(
          key: 'custom:${view.id}',
          label: view.name,
          color: const ConsolePalette().accent,
          text: const ConsolePalette().onAccent,
        ),
      for (final entry in _bankRanges.entries)
        MixerBank(
          key: entry.key,
          label: entry.key.startsWith('ch')
              ? 'Ch ${entry.value.$1 + 1}–${entry.value.$2}'
              : engine.topology.firstWhere(
                      (f) =>
                          (f['first'] as num).toInt() <= entry.value.$1 &&
                          (f['first'] as num).toInt() +
                                  (f['count'] as num).toInt() >
                              entry.value.$1,
                    )['label']
                    as String,
          color: const ConsolePalette().accent,
          text: const ConsolePalette().onAccent,
        ),
      if (_viewLeaves.isNotEmpty) ...[
        for (final leaf in _viewLeaves)
          MixerBank(
            key: 'view:$leaf',
            label: _viewLabel(leaf),
            color: const ConsolePalette().accent,
            text: const ConsolePalette().onAccent,
          ),
      ],
    ]);
    _banksCache = built;
    return built;
  }

  String get _mixerViewScope =>
      '${engine.driver}:${engine.model}:${engine.linkIp}';

  @override
  String get mixerScope => _mixerViewScope;

  @override
  String get mixerFaderDestination => _busId;

  @override
  List<CustomMixerView> get customMixerViews =>
      PrefsService.instance.mixerViews(_mixerViewScope);

  @override
  Future<void> saveCustomMixerViews(List<CustomMixerView> views) async {
    final scope = _mixerViewScope;
    await PrefsService.instance.saveMixerViews(scope, views);
    if (scope != _mixerViewScope) return;
    if (_bank.startsWith('custom:') &&
        !views.any((v) => 'custom:${v.id}' == _bank)) {
      _bank = 'view:all';
    }
    _invalidateDerived();
    notifyListeners();
  }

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
      ? 'Awaiting desk values'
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
        ),
      for (final b in engine.busFaders.keys.toList()..sort())
        if (_masterRowVisible('bus$b'))
          MixerBusRow(
            id: 'bus$b',
            name: _masterRowLabel('bus$b', _busDisplayName(b)),
            sub: _masterRowStatus('bus$b', engine.busMuted[b]),
            muted: engine.busMuted[b] ?? false,
            active: _masterRowActive('bus$b'),
            meter: _busMeters.putIfAbsent(
              'bus$b',
              () => ValueNotifier(double.nan),
            ),
            role: MixerBusRole.aux,
          ),
      if (engine.capsReady)
        for (var group = 0; group < engine.subgroupCount; group++)
          if (_masterRowVisible('subgroup$group'))
            MixerBusRow(
              id: 'subgroup$group',
              name: _masterRowLabel('subgroup$group', 'SUBGROUP ${group + 1}'),
              sub: _masterRowStatus(
                'subgroup$group',
                engine.subgroupMuted[group],
              ),
              muted: engine.subgroupMuted[group] ?? false,
              active: _masterRowActive('subgroup$group'),
              meter: _busMeters.putIfAbsent(
                'subgroup$group',
                () => ValueNotifier(double.nan),
              ),
            ),
      ..._soloBusRows,
    ]);
    final allowed = List<MixerBusRow>.unmodifiable(
      built.where(
        (row) => accessTargetAllowed(_processingTargetForAccessBus(row.id)),
      ),
    );
    _busRowsCache = allowed;
    return allowed;
  }

  @override
  void setFader(int ch, double v) {
    if (!canEditControl(ch, 'fader')) return;
    final context = _paramOutputContext(ch, 'fader');
    final canonicalChannel = _canonicalParamChannel(ch, 'fader');
    if (canonicalChannel == null) return;
    ch = canonicalChannel;
    final nv = v.clamp(0.0, 1.0);
    final protocolValue = _uiFaderToProtocol(nv);
    for (final s in engine.strips) {
      if (s.ch == ch) s.fader = protocolValue;
    }
    ps.noteOptimistic(_maps, ch, 'fader', protocolValue, _nowMs());
    _ensureStripNotes(ch);
    final n = _faderNotes[ch]!;
    if (n.value != nv) n.value = nv;
    if (!_busId.startsWith('bus')) _mixerFaderNotes[ch]?.value = nv;
    _coalescer.offer('fader:$ch', () {
      if (context == null || _outputEditCurrent(context)) {
        _send(Cmds.fader(ch, protocolValue, null, context?.relationship));
      }
    }, continuous: true);
    // Hot path: no notifyListeners(). The dragged strip rebuilds from
    // faderOf(ch) alone; shell + siblings stay quiet. Caches invalidated
    // so the next structural rebuild sees fresh values.
    _invalidateDerived();
  }

  @override
  void setMute(int ch, bool muted) {
    if (_busId.startsWith('bus')) {
      final field = _mixerSendLevel(ch);
      if (field != null && _surfaceMute(ch, field) != null) {
        _writeSurfaceSend(ch, field.replaceFirst('_level', '_on'), !muted);
      }
      return;
    }
    if (!canEditControl(ch, 'mute')) return;
    final context = _paramOutputContext(ch, 'mute');
    final canonicalChannel = _canonicalParamChannel(ch, 'mute');
    if (canonicalChannel == null) return;
    ch = canonicalChannel;
    for (final s in engine.strips) {
      if (s.ch == ch) s.muted = muted;
    }
    ps.noteOptimistic(_maps, ch, 'mute', muted, _nowMs());
    _ensureStripNotes(ch);
    final n = _muteNotes[ch]!;
    if (n.value != muted) n.value = muted;
    _coalescer.offer('mute:$ch', () {
      if (context == null || _outputEditCurrent(context)) {
        _send(Cmds.mute(ch, muted, null, context?.relationship));
      }
    });
    // Hot path: no notifyListeners(). The tapped strip rebuilds from
    // muteOf(ch) alone. Caches invalidated for the next structural pass.
    _invalidateDerived();
  }

  @override
  void toggleSolo(int ch) {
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
    _coalescer.offer('solo:$ch', () => _send(Cmds.solo(ch, on)));
    // Solo stays global: the page solo banner reads hasSolo/soloCount.
    _invalidateDerived();
    notifyListeners();
  }

  @override
  bool get canClearSolos =>
      accessFamilyAllowed(AccessFamily.channelSolo) &&
      !blockedAccess.any((key) => key.startsWith('target:')) &&
      (engine.clearSoloScope != 'advertised' || _advertisedSoloClearReady);

  @override
  void clearSolos() {
    if (!canClearSolos) return;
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
    engine.solos.clear();
    for (final n in _soloNotes.values) {
      if (n.value) n.value = false;
    }
    _send(Cmds.clearSolo());
    _invalidateDerived();
    notifyListeners();
  }

  @override
  void setPan(int ch, double v) {
    if (!v.isFinite) return;
    if (_busId.startsWith('bus')) {
      final level = _mixerSendLevel(ch);
      if (level == null || _surfacePan(ch, level) == null) return;
      final field = level.replaceFirst('_level', '_pan');
      final range = parameterRange(_surfaceMetadata(ch, field))!;
      final fraction = (v.clamp(-1.0, 1.0) + 1) / 2;
      _writeSurfaceSend(
        ch,
        field,
        range.first + fraction * (range.last - range.first),
      );
      return;
    }
    if (!canEditControl(ch, 'pan')) return;
    final context = _paramOutputContext(ch, 'pan');
    final canonicalChannel = _canonicalParamChannel(ch, 'pan');
    if (canonicalChannel == null) return;
    ch = canonicalChannel;
    final nv = v.clamp(-1.0, 1.0);
    ps.noteOptimistic(_maps, ch, 'pan', nv * 100, _nowMs());
    _ensureStripNotes(ch);
    final n = _panNotes[ch]!;
    if (n.value != nv) n.value = nv;
    _coalescer.offer('pan:$ch', () {
      if (context == null || _outputEditCurrent(context)) {
        _send(
          Cmds.param(ch, 'pan', nv * 100, relationship: context?.relationship),
        );
      }
    }, continuous: true);
    // Hot path: no notifyListeners(). The dragged strip rebuilds from
    // panNoteOf(ch) alone. Caches invalidated for the next structural pass.
    _invalidateDerived();
  }

  @override
  void setMasterFader(double v) {
    if (!masterControlKnown('fader')) return;
    final context = _masterContext;
    if (context == null) return;
    final nv = v.clamp(0.0, 1.0);
    final protocolValue = _uiFaderToProtocol(nv);
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
    final String command;
    if (group != null) {
      engine.subgroupFaders[group] = protocolValue;
      command = Cmds.subgroupFader(
        group,
        protocolValue,
        relationship: context.relationship,
      );
    } else if (bus != null) {
      engine.busFaders[bus] = protocolValue;
      command = Cmds.busFader(
        bus,
        protocolValue,
        relationship: context.relationship,
      );
    } else {
      engine.mainFader = protocolValue;
      command = Cmds.mainFader(protocolValue);
    }
    _masterFaderNote.value = nv;
    _coalescer.offer('master_fader:${context.target}', () {
      if (_outputEditCurrent(context)) _send(command);
    }, continuous: true);
    _invalidateDerived();
  }

  @override
  void setMasterMuted(bool muted) {
    if (!masterControlKnown('mute')) return;
    final context = _masterContext;
    if (context == null) return;
    final group = _outputIndex(context.target, 'subgroup');
    final bus = _outputIndex(context.target, 'bus');
    final String command;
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

  @override
  void selectBus(String id) {
    if (!accessTargetAllowed(_processingTargetForAccessBus(id))) return;
    if (_busId == id || !busRows.any((row) => row.id == id)) return;
    _busId = id;
    _syncControlNotes();
    _syncMeters(_nowMs());
    _invalidateDerived();
    notifyListeners();
  }

  @override
  void setBank(String key) {
    if (!banks.any((bank) => bank.key == key)) return;
    _bank = key;
    _invalidateDerived();
    notifyListeners();
  }
}
