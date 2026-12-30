part of 'app_store.dart';

// Per-strip preamp controls follow the strip link policy. Unlike physical
// headamps, they do not follow all channels using the same microphone.
extension _InputStage on _AppStoreContext {
  String? _inputStageLeaf(String field) {
    final provider = mixerProviderPolicy(engine.driver);
    final stage = provider.inputRouteStage(field);
    if (stage != null) return stage.guard;
    final leaf = provider.inputStageLeaf(field);
    return leaf != null && engine.supportedParams.contains(leaf) ? leaf : null;
  }

  ({Object context, String guard, Object observed})? _inputStage(
      int ch, String field, String leaf) {
    if (!engine.connected || !engine.capsReady) return null;
    final observed = _maps.confirmed[ch]?[field];
    final stage = mixerProviderPolicy(engine.driver).inputRouteStage(field);
    if (stage != null) {
      final key = engine.strips.where((s) => s.ch == ch).singleOrNull?.key;
      final route = engine.routing
          .where((r) =>
              r['strip'] == ch && r['key'] == key && r['target'] == stage.target)
          .singleOrNull;
      final guard = route?['guard'];
      if (key == null ||
          guard is! Map ||
          inputRouteMembers(route)?.singleOrNull != ch ||
          observed is! num ||
          !observed.isFinite ||
          guard[stage.observed] != observed ||
          !_stripParamApplies(ch, field) ||
          !_stageMemberReady(ch, field, observed)) {
        return null;
      }
      final encoded = jsonEncode(guard);
      return (
        guard: encoded,
        observed: observed,
        context: (connectionEpoch, controlAccessEpoch, ch, field, encoded, observed),
      );
    }
    final guard = _maps.confirmed[ch]?[leaf];
    if (!_stripParamApplies(ch, leaf) ||
        !engine.valueKnown(ch, leaf) ||
        !_verifiedForGuard(ch, leaf) ||
        guard is! String ||
        observed == null ||
        !(observed is bool || observed is num && observed.isFinite)) {
      return null;
    }
    final policy = _inputScope(ch, field);
    if (policy == null || !policy.native) return null;
    try {
      final state = jsonDecode(guard);
      if (state is! Map ||
          state['generation'] is! int ||
          state['revision'] is! int ||
          state['linked'] is! bool ||
          state['linked'] != engine.params[ch]?['link']) {
        return null;
      }
      final fields = state['fields'];
      final members = state['members'];
      if (fields is! List ||
          !fields.contains(field) ||
          members is! List ||
          members.firstOrNull != ch ||
          members.length != policy.members.length ||
          members.any((member) => member is! int) ||
          !members.toSet().containsAll(policy.members)) {
        return null;
      }
    } on FormatException {
      return null;
    }
    for (final member in policy.members) {
      if (!_stageMemberReady(member, field, observed)) return null;
    }
    return (
      guard: guard,
      observed: observed,
      context: (connectionEpoch, controlAccessEpoch, ch, field, guard, observed,
          policy.generation, policy.revision),
    );
  }

  bool _stageMemberReady(int ch, String field, Object observed) {
    final lock = engine.locks[ch];
    final strip = engine.strips.where((s) => s.ch == ch).singleOrNull;
    return strip != null &&
        accessTargetAllowed(strip.key) &&
        _accessParamAllowed(ch, field) &&
        (lock == null || lock == engine.clientId) &&
        engine.valueKnown(ch, field) &&
        _verifiedForGuard(ch, field) &&
        _maps.confirmed[ch]?[field] == observed &&
        !ps.isPending(_maps, ch, field) &&
        !_presetEditingBlocked(ch, field);
  }
}

// Input source topology, routed preamp context and input delay views.
mixin _AppStoreInput on _AppStoreContext {
  @override
  Object? inputStageContext(String leaf) {
    final field = _providerLeaf(engine, leaf);
    final id = _inputStageLeaf(field);
    return id == null ? null : _inputStage(_channel, field, id)?.context;
  }

  List _routingList(Object? value) => value is List ? value : const [];

  Iterable<({Map destination, String title})> get _inputDestinations =>
      _inputDestinationsOf(_channel, stripKey);

  Iterable<({Map destination, String title})> _inputDestinationsOf(int ch,
      [String? key]) sync* {
    key ??= engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    for (final plane in _routingList(engine.routingCaps['planes'])) {
      if (plane is! Map) continue;
      for (final destination in _routingList(plane['destinations'])) {
        if (destination is Map &&
            plane['label'] is String &&
            destination['id'] is String &&
            destination['key'] == key &&
            destination['strip'] == ch &&
            destination['output'] != true) {
          yield (destination: destination, title: plane['label'] as String);
        }
      }
    }
  }

  Map? _inputRoute(Map destination) {
    final route = engine.routing
        .where((route) =>
            route['destination'] == destination['id'] &&
            route['key'] == destination['key'] &&
            route['strip'] == destination['strip'] &&
            (route['target'] ?? '') == destination['target'])
        .firstOrNull;
    if (route == null ||
        route['group'] is! String ||
        route['index'] is! int ||
        route['label'] is! String ||
        route['authority'] != 'provider_display') {
      return null;
    }
    final group = route['group'] as String;
    final index = route['index'] as int;
    if (destination['clearable'] == true &&
        group.isEmpty && index == 0 && route['label'] == '-') {
      return route;
    }
    final allowed = _routingList(destination['source_groups'])
        .whereType<Map>()
        .any((descriptor) =>
            descriptor['key'] == group &&
            descriptor['count'] is int &&
            // A desk can select an input this model has no connector for.
            index > 0);
    final parts = (route['label'] as String).split(' ');
    return allowed &&
            parts.length == 2 &&
            parts.first == group &&
            int.tryParse(parts.last) == index
        ? route
        : null;
  }

  String _inputSourceLabel(Map group, int index) {
    final options = _routingList(group['options']);
    final label = group['label'] as String;
    final name = index > 0 &&
            index <= options.length && options[index - 1] is String
        ? options[index - 1] as String
        : group['count'] == 1 ? label : '$label $index';
    return engine.withSocket(name, group['key'] as String, index);
  }

  /// The source in use where one routing row chooses between a fixed source
  /// and a second row. The provider marks that second row as active or not.
  String? _routedSourceName() {
    String? mode;
    var dormant = false;
    for (final row in _inputDestinations) {
      final route = _inputRoute(row.destination);
      final group = _routingList(row.destination['source_groups'])
          .whereType<Map>()
          .where((group) => group['key'] == route?['group'])
          .firstOrNull;
      final index = route?['index'];
      if (group == null || group['label'] is! String || index is! int) continue;
      final guard = route?['guard'];
      final active = guard is Map ? guard['active'] : null;
      if (active == true) return _inputSourceLabel(group, index);
      if (active == false) dormant = true;
      if (group['mode'] == true) mode = _inputSourceLabel(group, index);
    }
    return dormant ? mode : null;
  }

  @override
  ChannelInputSourceVm? get inputSource => inputSourcePatches.firstOrNull;

  @override
  List<ChannelInputSourceVm> get inputSourcePatches {
    // Only shown to whom the host lets choose.
    if (engine.clientPolicy?.allowsPatching == false) return const [];
    final rows = _inputDestinations.toList();
    return List.unmodifiable([
      for (final row in rows)
        _inputSourcePatch(
          row.destination,
          row.title,
          bankLabel: rows.length > 1 ? row.title : null,
        ),
    ]);
  }

  ChannelInputSourceVm _inputSourcePatch(
    Map destination,
    String title, {
    String? bankLabel,
  }) {
    final route = _inputRoute(destination);
    final groups = [
      for (final group in _routingList(destination['source_groups']))
        if (group is Map &&
            group['key'] is String &&
            group['label'] is String &&
            group['count'] is int &&
            group['count'] > 0 &&
            group['count'] <= 255)
          group,
    ];
    final routeGroup = route == null
        ? null
        : groups.where((group) => group['key'] == route['group']).firstOrNull;
    final clearable = destination['clearable'] == true;
    final cleared = route != null &&
        route['group'] == '' && route['index'] == 0 && route['label'] == '-';
    final review = inputRouteMembers(route);
    final guard = route?['guard'];
    final pair =
        engine.stereoPairs.where((pair) => pair.contains(_channel)).firstOrNull;
    final members = pair == null ||
            pair.every((member) => engine.params[member]?['link'] == false)
        ? [_channel]
        : pair;
    final allowed = reviewedInputAllowed(route) ??
        (accessFamilyAllowed(AccessFamily.inputRouting) &&
            members.every((member) {
              final key = engine.strips.where((strip) => strip.ch == member).firstOrNull?.key;
              return key != null &&
                  accessTargetAllowed(key) &&
                  !engine.locks.containsKey(member);
            }));
    final reason = !engine.connected
        ? 'Not connected'
        : engine.routingCaps['supported'] != true
            ? 'This mixer does not offer input routing'
            : route == null
                ? 'Wait until the mixer has been read'
                : groups.isEmpty || (routeGroup == null && !cleared)
                    ? 'This mixer lists no sources'
                    : !allowed
                        ? 'Limited on this device'
                        : null;
    final context = (
      engine.session,
      controlAccessEpoch,
      engine.driver,
      engine.routingCaps['epoch'],
      destination['id'],
      destination['key'],
      destination['strip'],
      destination['target'],
      jsonEncode(destination['source_groups']),
      route?['group'],
      route?['index'],
      route?['label'],
      // Equivalent readback frames may allocate a new guard collection.
      // Compare its value so an unchanged bank remains editable.
      route?['guard'] == null ? null : jsonEncode(route!['guard']),
    );
    return ChannelInputSourceVm(
        context: context,
        destinationId: destination['id'] as String,
        title: title,
        bankLabel: bankLabel,
        active: review != null && guard is Map && guard['active'] is bool
            ? guard['active'] as bool
            : null,
        paired: review != null && review.length > 1,
        label: cleared
            ? 'None'
            : route == null || routeGroup == null
                ? source.srcName
                : _inputSourceLabel(routeGroup, route['index'] as int),
        choices: List.unmodifiable([
          if (clearable)
            ChannelInputSourceChoice(
                group: '', index: 0, label: 'None', selected: cleared),
          for (final group in groups)
            for (var index = 1; index <= (group['count'] as int); index++)
              ChannelInputSourceChoice(
                  group: group['key'] as String,
                  index: index,
                  label: _inputSourceLabel(group, index),
                  selected: route?['group'] == group['key'] &&
                      route?['index'] == index),
        ]),
        editable: reason == null,
        unavailableReason: reason);
  }

  @override
  void setInputSource(
      ChannelInputSourceVm snapshot, ChannelInputSourceChoice choice) {
    // Resolve the exact bank captured by this editor, never the first bank.
    final row = _inputDestinations
        .where((row) => row.destination['id'] == snapshot.destinationId)
        .firstOrNull;
    if (row == null) return;
    final destination = row.destination;
    final current = _inputSourcePatch(destination, row.title);
    final route = _inputRoute(destination);
    if (!current.editable ||
        current.context != snapshot.context ||
        route == null ||
        choice.selected ||
        !current.choices.any((candidate) =>
            candidate.group == choice.group &&
            candidate.index == choice.index &&
            !candidate.selected)) {
      return;
    }
    _send(jsonEncode({
      'cmd': 'route_patch',
      'driver': engine.driver,
      'epoch': engine.routingCaps['epoch'],
      'destination': destination['id'],
      'expected': route['label'],
      if (route['guard'] != null) 'guard': route['guard'],
      'source': choice.group.isEmpty && choice.index == 0
          ? null
          : {'group': choice.group, 'index': choice.index},
    }));
  }

  @override
  Map<String, dynamic>? _activePreampStateFor(int channel) =>
      _readPreamp(channel)?.state;

  ({Map<String, dynamic> state, List<PreampGainVm> choices})? _readPreamp(
      int channel) {
    final policy = mixerProviderPolicy(engine.driver);
    final leaf = policy.preampStateLeaf;
    if (leaf == null) return null;
    final active = ps.optimisticValue(_maps, channel, 'source');
    final raw = ps.optimisticValue(_maps, channel, leaf);
    if (!engine.valueKnown(channel, 'source') ||
        !engine.valueKnown(channel, leaf) ||
        active is! String ||
        raw is! String) {
      return null;
    }
    try {
      final state = jsonDecode(raw);
      if (state is! Map<String, dynamic> ||
          state['source'] != active ||
          state['gain_available'] is! bool ||
          state['phantom_available'] is! bool) {
        return null;
      }
      if (state['gain_available'] == true &&
          (state['gain_min'] is! num ||
              state['gain_max'] is! num ||
              !(state['gain_min'] as num).isFinite ||
              !(state['gain_max'] as num).isFinite ||
              (state['gain_min'] as num) >= (state['gain_max'] as num))) {
        return null;
      }
      if (state.containsKey('guard_value')) {
        final members = state['members'];
        final consumers = state['consumers'];
        final known = {for (final strip in engine.strips) strip.ch};
        if (state['guard_value'] != true ||
            state['channel'] != channel ||
            state['generation'] is! int ||
            state['phantom_present'] is! bool ||
            members is! List ||
            consumers is! List ||
            members.length > known.length ||
            members.toSet().length != members.length ||
            consumers.length > members.length ||
            consumers.toSet().length != consumers.length ||
            !consumers.contains(channel) ||
            members.any((ch) => ch is! int || !known.contains(ch)) ||
            consumers.any((ch) => ch is! int || !members.contains(ch)) ||
            state['gain_pair'] != null && state['gain_pair'] is! String ||
            state['preamp_link'] != null && state['preamp_link'] is! bool) {
          return null;
        }
      }
      final choices = policy.gainMatchChoices(state);
      if (choices == null) return null;
      return (state: state, choices: choices);
    } catch (_) {
      return null;
    }
  }

  Map<String, dynamic>? get _activePreampState =>
      _activePreampStateFor(_channel);

  @override
  ChannelPreampScopeVm? get preampScope => preampScopeFor(_channel);

  @override
  ChannelPreampScopeVm? preampScopeFor(int channel) {
    final read = _readPreamp(channel);
    if (read == null || read.state['guard_value'] != true) return null;
    final state = read.state;
    final leaf = mixerProviderPolicy(engine.driver).preampStateLeaf!;
    final raw = _maps.confirmed[channel]?[leaf];
    final strips = {for (final strip in engine.strips) strip.ch: strip};
    final members = (state['members'] as List).cast<int>();
    bool verified(List<String> fields) =>
        fields.every((field) => _verifiedForGuard(channel, field));
    final gain = _maps.confirmed[channel]?['gain'];
    final phantom = _maps.confirmed[channel]?['phantom'];
    final editable = engine.connected &&
        raw is String &&
        raw == ps.optimisticValue(_maps, channel, leaf) &&
        (read.choices.isEmpty ||
            read.choices.any((r) => r.source == state['source'] && r.gain == gain)) &&
        verified(['source', leaf]) &&
        members.every((ch) =>
            accessTargetAllowed(strips[ch]!.key) &&
            !engine.locks.containsKey(ch) &&
            !ps.isPending(_maps, ch, 'link') &&
            !ps.isPending(_maps, ch, 'gain') &&
            !ps.isPending(_maps, ch, 'phantom'));
    final independent = state['gain_independent'] == true &&
        state['gain_available'] == true &&
        state['revision'] is int && (state['revision'] as int) >= 0 &&
        members.length == 1 &&
        (state['consumers'] as List).length == 1 &&
        state['gain_pair'] == null &&
        state['preamp_link'] == null &&
        read.choices.isEmpty &&
        verified(['source', leaf, 'gain']) &&
        gain is num && gain.isFinite;
    return ChannelPreampScopeVm(
        gainIndependent: independent,
        context: (connectionEpoch, controlAccessEpoch, channel, raw),
        source: state['source'] as String,
        gainPair: state['gain_pair'] as String?,
        gainMatch: read.choices,
        consumers: List.unmodifiable([
          for (final ch in (state['consumers'] as List).cast<int>())
            engine.placeOf(strips[ch]!),
        ]),
        linked: state['preamp_link'] != null,
        editable: editable,
        gain: verified(['gain']) && gain is num && gain.isFinite
            ? gain.toDouble()
            : null,
        phantom: state['phantom_present'] == true &&
                verified(['phantom']) &&
                phantom is bool
            ? phantom
            : null);
  }

  /// The mixer has a routed preamp for this strip, but its values are being
  /// read again. A lost connection is not a reading.
  bool preampReading(int channel) {
    if (!engine.connected ||
        !engine.capsReady ||
        !mixerProviderPolicy(engine.driver).requiresRoutedPreamp ||
        !_stripParamApplies(channel, 'gain')) {
      return false;
    }
    final state = _activePreampStateFor(channel);
    return state == null ||
        state['gain_available'] == true && !engine.valueKnown(channel, 'gain') ||
        state['phantom_available'] == true &&
            !engine.valueKnown(channel, 'phantom');
  }

  bool? preampPhantomAvailableFor(int channel) =>
      _activePreampStateFor(channel)?['phantom_available'] as bool?;

  @override
  List<double>? preampGainRangeFor(int channel) {
    final state = _activePreampStateFor(channel);
    if (state == null || state['gain_available'] != true) return null;
    return [
      (state['gain_min'] as num).toDouble(),
      (state['gain_max'] as num).toDouble()
    ];
  }

  @override
  bool? get preampGainAvailable =>
      _activePreampState?['gain_available'] as bool?;
  @override
  bool? get preampPhantomAvailable =>
      _activePreampState?['phantom_available'] as bool?;
  @override
  String? get preampPhantomReason => _preampReason('phantom_reason');

  String? _preampReason(String key) {
    final reason = _activePreampState?[key];
    return reason is String && reason.isNotEmpty ? reason : null;
  }

  @override
  List<double>? get preampGainRange {
    return preampGainRangeFor(_channel);
  }

  @override
  ChannelSourceModeVm? get sourceMode {
    final raw = ps.optimisticValue(
        _maps, _channel, _providerLeaf(engine, 'provider:source_mode'));
    final decoded = mixerProviderPolicy(engine.driver).decodeSourceMode(raw);
    if (decoded == null ||
        source.srcName != '${decoded.group} ${decoded.port}') {
      return null;
    }
    final label = _socketLabel(decoded.group, decoded.port);
    final choices = mixerProviderPolicy(engine.driver).sourceModeChoices;
    if (!choices.any((choice) => choice.value == decoded.mode)) return null;
    final editable = choices.isNotEmpty &&
        supports('provider:source_mode') &&
        paramBool('provider:source_mode_writable') == true &&
        supports('provider:source_mode_writable');
    return ChannelSourceModeVm(
        context: (
          engine.session,
          controlAccessEpoch,
          _channel,
          source.sourceA,
          source.sourceB,
          source.selected,
          raw,
          editable
        ),
        target: decoded.target,
        sourceLabel: label,
        mode: decoded.mode,
        choices: choices,
        editable: editable);
  }

  String _socketLabel(String key, String port) {
    final groups = engine.routingCaps['groups'];
    if (groups is List) {
      for (final group in groups) {
        if (group is Map && group['key'] == key && group['label'] is String) {
          return '${group['label']} $port';
        }
      }
    }
    return '$key $port';
  }

  @override
  ChannelSourceSettingsVm? get sourceSettings {
    if (engine.clientPolicy?.allowsPatching == false) return null;
    final policy = mixerProviderPolicy(engine.driver);
    ProviderSourceSetting? read(String leaf) {
      final setting = policy.decodeSourceSetting(ps.optimisticValue(
          _maps, _channel, _providerLeaf(engine, 'provider:source_$leaf')));
      return setting != null &&
              source.srcName == '${setting.group} ${setting.port}'
          ? setting
          : null;
    }

    final name = read('name'), color = read('color'), mute = read('mute');
    final any = name ?? color ?? mute;
    if (any == null) return null;
    return ChannelSourceSettingsVm(
        context: (engine.session, controlAccessEpoch, _channel, any.target),
        target: any.target,
        sourceLabel: _socketLabel(any.group, any.port),
        name: name?.value,
        color: double.tryParse(color?.value ?? ''),
        muted: switch (mute?.value) { '0' => false, '1' => true, _ => null },
        colors: [
          for (final choice
              in channelColorChoices(engine.parameterMetadata['color']))
            (choice.value, choice.label)
        ],
        editable: supports('provider:source_name'));
  }

  void _setSourceSetting(
      ChannelSourceSettingsVm snapshot, String leaf, String value) {
    final current = sourceSettings;
    if (current == null ||
        !current.editable ||
        current.context != snapshot.context) {
      return;
    }
    final encoded = mixerProviderPolicy(engine.driver)
        .encodeSourceSetting(snapshot.target, value);
    if (encoded != null) cmdParam('provider:source_$leaf', encoded);
  }

  @override
  void setSourceName(ChannelSourceSettingsVm snapshot, String name) =>
      _setSourceSetting(snapshot, 'name', name);
  @override
  void setSourceColor(ChannelSourceSettingsVm snapshot, double color) =>
      _setSourceSetting(snapshot, 'color', '${color.toInt()}');
  @override
  void setSourceMuted(ChannelSourceSettingsVm snapshot, bool muted) =>
      _setSourceSetting(snapshot, 'mute', muted ? '1' : '0');

  @override
  void setSourceMode(ChannelSourceModeVm snapshot, int mode) {
    final current = sourceMode;
    if (current == null ||
        !current.editable ||
        current.context != snapshot.context ||
        current.mode == mode ||
        !current.choices.any((choice) => choice.value == mode)) {
      return;
    }
    final encoded =
        mixerProviderPolicy(engine.driver).encodeSourceMode(snapshot, mode);
    if (encoded != null) cmdParam('provider:source_mode', encoded);
  }

  @override
  bool get hasDelay {
    if (!mixerProviderPolicy(engine.driver).supportsDelayCodec) return false;
    final scopes =
        engine.parameterMetadata[_providerLeaf(engine, 'provider:delay_state')]
            ?['scopes'];
    final family = _presetFamily(_channel);
    final tags = family?['params_scope'];
    final kinds = tags is List ? tags : [family?['kind']];
    return engine.supportedParams
            .contains(_providerLeaf(engine, 'provider:delay_state')) &&
        scopes is List &&
        scopes.any(kinds.contains);
  }

  @override
  ChannelDelayVm? get delay {
    final raw = ps.optimisticValue(
        _maps, _channel, _providerLeaf(engine, 'provider:delay_state'));
    final report = mixerProviderPolicy(engine.driver)
        .decodeDelay(raw, paramNum('provider:delay_unit'));
    if (report == null) return null;
    final unit = mixerProviderPolicy(engine.driver).delayUnit(report.unit);
    if (unit == null) return null;
    return ChannelDelayVm(
        context: (
          engine.session,
          controlAccessEpoch,
          _channel,
          report.unit,
          report.min,
          report.max,
          report.steps
        ),
        unit: report.unit,
        unitLabel: unit.label,
        precision: unit.precision,
        steps: report.steps,
        value: report.value.toDouble(),
        min: report.min.toDouble(),
        max: report.max.toDouble(),
        on: report.on,
        editable: report.editable && supports('provider:delay_value'));
  }

  @override
  void setDelay(ChannelDelayVm snapshot, double value) {
    final live = delay;
    if (live == null ||
        !live.editable ||
        live.context != snapshot.context ||
        !value.isFinite ||
        value < live.min ||
        value > live.max) {
      return;
    }
    final encoded = mixerProviderPolicy(engine.driver).encodeDelay(live, value);
    if (encoded != null) cmdParam('provider:delay_value', encoded);
  }

  @override
  ChannelPreampVm get preamp => ChannelPreampVm(
        gain: paramNum('gain') ?? 0,
        trim: paramNum('trim') ?? 0,
        phantom: paramBool('phantom') ?? false,
        invert: paramBool('polarity') ?? false,
      );


  /// The source of any channel, as far as the mixer names it.
  String? _sourceLabelOf(int ch) {
    Object? value(String field) =>
        ps.optimisticValue(_maps, ch, _providerLeaf(engine, field));
    final raw = value('source');
    if (raw is String && raw.trim().isNotEmpty) return raw;
    final selected = value('source_select');
    if (selected is! num) return null;
    final leaf = switch (mixerProviderPolicy(engine.driver)
        .sourceSelection(selected.toInt())) {
      0 => 'source_a',
      1 => 'source_b',
      _ => null,
    };
    final active = leaf == null ? null : value(leaf);
    if (leaf == null || active is! num) return null;
    return parameterChoices(parameterPresentation(
            engine.parameterMetadata[_providerLeaf(engine, leaf)],
            (field) {
              final live = value(field);
              return live is num ? live.toDouble() : null;
            },
            stripKind: _presetFamily(ch)?['kind'] as String?))
        .where((choice) => choice.value == active)
        .firstOrNull
        ?.label;
  }

  @override
  ChannelSourceVm get source {
    final raw = ps.optimisticValue(_maps, _channel, 'source');
    final selected = paramNum('source_select')?.toInt();
    final reportedIndex = selected == null
        ? null
        : mixerProviderPolicy(engine.driver).sourceSelection(selected);
    final index = reportedIndex == 0 || reportedIndex == 1 ? reportedIndex : null;
    final activeLeaf = switch (index) {
      0 => 'source_a',
      1 => 'source_b',
      _ => null,
    };
    final activeValue = activeLeaf == null ? null : paramNum(activeLeaf);
    // Name only an observed active slot with an explicitly advertised choice.
    // A patch in a dormant bank is not evidence of the active source.
    final activeLabel = activeLeaf == null || activeValue == null
        ? null
        : parameterChoices(paramMetadata(activeLeaf))
            .where((choice) => choice.value == activeValue)
            .firstOrNull
            ?.label;
    final routed = activeLabel ?? _routedSourceName();
    return ChannelSourceVm(
      // Some providers expose a source field without a descriptive value.
      // Do not infer a physical route from the strip number or seed defaults.
      srcName:
          raw is String && raw.trim().isNotEmpty
              ? raw
              : routed ?? 'Source unavailable',
      named: routed != null || raw is String && raw.trim().isNotEmpty,
      sourceA: paramNum('source_a')?.toInt(),
      sourceB: paramNum('source_b')?.toInt(),
      // The provider converts its selector into the displayed A/B index.
      selected: index,
      usbReturn: paramNum('usbreturn')?.toInt(),
      levelDb: _levelDb.value,
    );
  }

  // A/B selects the active slot; the Routing page edits each slot separately.

  @override
  void setSourceSelected(int selected) {
    if (selected == 0 || selected == 1) {
      cmdParam('source_select',
          mixerProviderPolicy(engine.driver).sourceSelection(selected));
    }
  }
}
