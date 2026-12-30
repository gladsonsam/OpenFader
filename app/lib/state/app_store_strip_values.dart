part of 'app_store.dart';

typedef _InputScope = ({
  List<int> members,
  bool native,
  List<String> fields,
  List<String> witnesses,
  bool? paired,
  String? mode,
  _SendRoute? route,
  int? generation,
  int? revision,
});

extension _StripValues on _AppStoreContext {
  /// A structural stereo pair is not necessarily coupled on every control.
  /// Resolve the provider's policy again when a queued gesture dispatches.
  _InputScope? _inputScope(int ch, String field,
      {List<int>? outputPair, bool? outputLinked}) {
    final source = _sourceScope(ch, field,
        outputPair: outputPair, outputLinked: outputLinked);
    if (source == null || !field.startsWith('send')) return source;
    final key = _explicitStripScope(ch, field);
    if (key != null) return _returnScope(key, field, source);
    final profile = _sendProfile(ch, field);
    return profile == null ? source : _sendScope(ch, field, source, profile);
  }

  _InputScope? _sourceScope(int ch, String field,
      {List<int>? outputPair, bool? outputLinked}) {
    final pair = outputPair ??
        engine.stereoPairs.where((p) => p.contains(ch)).firstOrNull;
    _InputScope scope(List<int> members,
            {bool native = false, DestinationControlVm? policy, String? mode}) =>
        (
          members: members,
          native: native,
          fields: [field],
          witnesses: const [],
          paired: null,
          mode: mode,
          route: null,
          generation: policy?.generation,
          revision: policy?.revision,
        );
    if (field == 'fader' || field == 'mute') {
      final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
      final route = key == null ? null : _routes[key];
      if (route != null && route.master == key && route.reviewed) {
        final row = _sendMode(route.slot, route);
        if (row == null || !route.active(row) || !accessTargetAllowed(route.target)) {
          return null;
        }
        return scope([ch], native: true, policy: row, mode: row.target);
      }
    }
    if (pair == null) return scope([ch]);
    final presentations = engine.parameterMetadata[field]?['presentations'];
    final rows = presentations is List
        ? presentations.whereType<Map>()
        : const <Map>[];
    final descriptors = rows.where((p) => p.containsKey('linked_control'));
    if (descriptors.isEmpty) {
      // Preserve existing client-managed pairs on other providers.
      return scope(engine.valueKnown(pair.first, 'link') &&
              engine.params[pair.first]?['link'] == true
          ? pair
          : [ch]);
    }
    final descriptor = descriptors.singleOrNull?['linked_control'];
    if (outputPair != null && outputLinked == null) return null;
    final linked = outputLinked ?? engine.params[pair.first]?['link'];
    if (descriptor is! Map ||
        linked is! bool ||
        outputPair == null &&
            pair.any((member) =>
                !engine.valueKnown(member, 'link') ||
                engine.params[member]?['link'] != linked ||
                ps.isPending(_maps, member, 'link'))) {
      return null;
    }
    if (descriptor['mode'] == 'independent') {
      return scope([ch], native: true);
    }
    if (descriptor['mode'] == 'shared') {
      final destination = rows
          .map((p) => p['destination'])
          .whereType<Map>()
          .singleOrNull;
      final target = destination?['key'];
      final output = target == null ? null : engine.destinationControls
          .where((row) =>
              (row.surface == 'bus_link' || row.surface == 'bus_link_state') &&
                  row.members.contains(target) ||
              row.surface == 'fx' && row.id == 'insert_mode' &&
                  row.target == target)
          .firstOrNull;
      if (output != null &&
          (!output.available || output.authority != 'verified' ||
              _destinationHasPending(output.target))) {
        return null;
      }
      return scope(linked ? pair : [ch], native: true, policy: output);
    }
    final target = descriptor['target'], control = descriptor['control'];
    if (descriptor['mode'] != 'policy' ||
        target is! String || target.isEmpty ||
        control is! String || control.isEmpty ||
        descriptor['shared'] is! num || descriptor['independent'] is! num ||
        descriptor['shared'] == descriptor['independent']) {
      return null;
    }
    if (!linked) return scope([ch], native: true);
    if (_destinationHasPending(target)) return null;
    final policy = engine.destinationControls
        .where((row) => row.target == target && row.id == control)
        .singleOrNull;
    if (policy == null || !policy.available || policy.authority != 'verified' ||
        policy.generation == null || policy.revision == null) {
      return null;
    }
    final shared = policy.value == descriptor['shared'];
    if (!shared && policy.value != descriptor['independent']) return null;
    return scope(shared ? pair : [ch], native: true, policy: policy);
  }

  // A provider can grant one source without widening a whole family.
  String? _explicitStripScope(int ch, String field) {
    final scopes = engine.parameterMetadata[field]?['scopes'];
    if (scopes is! List ||
        !scopes.any((tag) => tag is String && tag.startsWith('strip:'))) {
      return null;
    }
    final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    return key != null && key.isNotEmpty && scopes.contains('strip:$key')
        ? key
        : null;
  }

  bool _stripParamApplies(int ch, String field) {
    if (!engine.supportedParams.contains(field)) return false;
    // Each of them is replaced when it changes.
    if (!identical(_stripParamStrips, engine.strips) ||
        !identical(_stripParamMetadata, engine.parameterMetadata) ||
        !identical(_stripParamTopology, engine.topology)) {
      _stripParams.clear();
      _stripParamStrips = engine.strips;
      _stripParamMetadata = engine.parameterMetadata;
      _stripParamTopology = engine.topology;
    }
    return _stripParams[(ch, field)] ??= _readStripParam(ch, field);
  }

  /// The setting that every EQ of this strip has. Some have no switch.
  String _eqLeaf(int ch) =>
      _stripParamApplies(ch, 'eq_on') ? 'eq_on' : 'eq1_gain';

  bool _readStripParam(int ch, String field) {
    final metadata = engine.parameterMetadata[field];
    final rows = metadata?['presentations'];
    if (metadata?.containsKey('presentations') == true && rows is! List) return false;
    if (rows is List) {
      final explicit = rows.whereType<Map>()
          .where((row) => row.containsKey('applicable_strip_keys')).toList();
      if (explicit.length > 1) return false;
      if (explicit.isNotEmpty) {
        final keys = explicit.single['applicable_strip_keys'];
        final key = engine.strips.where((strip) => strip.ch == ch).firstOrNull?.key;
        final knownKeys = engine.strips.map((strip) => strip.key).toSet();
        if (keys is! List || keys.any((key) => key is! String || key.isEmpty || !knownKeys.contains(key)) ||
            keys.toSet().length != keys.length || key == null || !keys.contains(key)) {
          return false;
        }
      }
    }
    final scopes = metadata?['scopes'];
    final family = _presetFamily(ch);
    final tags = family?['params_scope'];
    final kinds = tags is List ? tags : [family?['kind']];
    return scopes is List &&
        (scopes.any(kinds.contains) || _explicitStripScope(ch, field) != null);
  }

  // Providers may declare a fixed stereo destination; other desks need a live link value.
  bool _sendDestinationIsStereo(Object? destination) =>
      _sendStereoMode(destination) == true;

  // A missing link reading cannot establish compatibility with a mono
  // preset. Fixed stereo and verified live modes are distinct from width.
  bool? _sendStereoMode(Object? destination) {
    if (destination is! Map) return null;
    if (destination['stereo'] == true) return true;
    final key = destination['key'];
    if (key is! String || key.isEmpty) return null;
    final relationship = _outputRelationship(key);
    if (relationship != null) {
      return switch (relationship.state) {
        OutputRelationshipState.linked => true,
        OutputRelationshipState.unlinked => false,
        OutputRelationshipState.unknown => null,
      };
    }

    final controls = engine.destinationControls.where((control) =>
        (control.surface == 'bus_link' || control.surface == 'bus_link_state') &&
        control.members.contains(key));
    if (controls.isNotEmpty) {
      final control = controls.singleOrNull;
      if (control == null || control.members.length != 2 ||
          control.members.toSet().length != control.members.length ||
          _destinationHasPending(control.target) ||
          control.authority != 'verified' || !control.available ||
          control.epoch != engine.syncEpoch) {
        return null;
      }
      if (control.value == 0) return false;
      return control.value == 1 && control.members.every(accessTargetAllowed)
          ? true
          : null;
    }
    final strip = engine.strips.where((s) => s.key == key).singleOrNull;
    if (strip == null || !engine.valueKnown(strip.ch, 'link') ||
        ps.isPending(_maps, strip.ch, 'link')) {
      return null;
    }
    final link = engine.params[strip.ch]?['link'];
    return link is bool ? link : null;
  }

  /// The switch beside the send level [level]: an on, or a mute on mixers that
  /// have that instead. Null where the mix has no mute of its own.
  String? _sendMuteField(String? level) {
    if (level == null) return null;
    for (final leaf in const ['_on', '_mute']) {
      final field = level.replaceFirst('_level', leaf);
      if (engine.supportedParams.contains(field)) {
        return _sendUnavailable(field) == null ? field : null;
      }
    }
    return null;
  }

  /// Why this send setting has no value of its own now.
  String? _sendUnavailable(String field) {
    if (engine.outputRelationships.isEmpty || !field.startsWith('send')) {
      return null;
    }
    final target = _paramOutputTarget(-1, field);
    return target == null
        ? null
        : _outputRelationship(target)?.unavailableSends[field];
  }

  // Unknown laws cannot safely be converted to or from UI dB positions.
  bool get _hasFaderLaw =>
      engine.driver == 'sim' || lawForDriver(engine.driver) != null;

  FaderQuantization? get _faderGrid =>
      FaderQuantization.fromMetadata(engine.parameterMetadata['fader']);

  double _protocolFaderToUi(double value) {
    if (engine.driver == 'sim') return value;
    final law = lawForDriver(engine.driver);
    return law == null ? double.nan : dbToPos(law.toDb(value));
  }

  double _uiFaderToProtocol(double value) {
    if (engine.driver == 'sim') return value;
    final law = lawForDriver(engine.driver);
    return law == null ? double.nan : law.fromDb(faderDb(value));
  }

  // A displayed tenth can be shared by several positions. Re-submitting
  // the readout must preserve the exact one, even on paired strips.
  double? _typedFaderPosition(double db, double current, {bool send = false}) {
    if (!current.isFinite || !db.isFinite && db != double.negativeInfinity) {
      return null;
    }
    bool displays(double value) {
      final level = faderDb(value);
      return level == db ||
          level.isFinite && double.parse(level.toStringAsFixed(1)) == db;
    }
    if (displays(current)) return null;
    final requested = dbToPos(db);
    final grid = send ? null : _faderGrid;
    if (grid == null || !db.isFinite) return requested;
    final wire = _uiFaderToProtocol(requested);
    if (!wire.isFinite) return null;
    // Preserve the normal wire command whenever it displays the typed
    // level. Near the floor a rounded label may address the next detent.
    if (displays(_protocolFaderToUi(grid.readback(wire)))) return requested;
    final nearest = (wire * grid.intervals).round() / grid.intervals;
    final alternative = _protocolFaderToUi(nearest);
    return displays(alternative) ? alternative : requested;
  }

  // Presentation resolves pending edits before confirmed values, even when an
  // older echo has already replaced the engine strip. Keep protocol units here.
  double _stripFaderValue(int ch, double fallback) {
    final canonical = _canonicalParamChannel(ch, 'fader');
    if (canonical == null) return double.nan;
    if (canonical != ch) {
      fallback =
          engine.strips.where((s) => s.ch == canonical).firstOrNull?.fader ??
          double.nan;
    }
    ch = canonical;
    final value = ps.optimisticValue(_maps, ch, 'fader');
    return value is num ? value.toDouble().clamp(0.0, 1.0) : fallback;
  }

  bool _stripMuteValue(int ch, bool fallback) {
    final canonical = _canonicalParamChannel(ch, 'mute');
    if (canonical == null) return false;
    if (canonical != ch) {
      fallback =
          engine.strips.where((s) => s.ch == canonical).firstOrNull?.muted ??
          false;
    }
    ch = canonical;
    final value = ps.optimisticValue(_maps, ch, 'mute');
    return value is bool ? value : fallback;
  }
}
