part of 'app_store.dart';

/// A mix a strip can show its send level for. [key] is the provider's own.
/// [short] is what the mixer calls the mix, for where [name] does not fit.
typedef StripSend = ({String key, int slot, String name, String short});

/// A control group or mute group a strip belongs to. [number] counts from 1.
typedef StripGroup = ({int number, String name, bool mutes});

/// [weight] is null where the mixer has none or has not reported it.
typedef StripAutomix = ({String group, bool on, String? weight});

/// What the optional rows of a strip show, for any channel. Changes open the
/// channel first and then go through the same setters as its own page.
extension StripParts on AppStore {
  List<StripSend> get stripSends => [
    if (engine.capsReady)
      for (final entry in _routes.entries)
        if (accessTargetAllowed(entry.value.target))
          (
            key: entry.key,
            slot: entry.value.slot,
            name: _stripSendName(entry.key, entry.value),
            short: entry.value.label,
          ),
  ];

  String _stripSendName(String key, _MixSend route) {
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    final name = strip?.name.trim() ?? '';
    return name.isEmpty ? route.label : name;
  }

  bool stripHasSend(int ch, String key) {
    final route = _routes[key];
    if (route == null || !_stripParamApplies(ch, route.level)) return false;
    if (route.destination['allow_self'] != false) return true;
    final source = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    return route.target != source && route.master != source;
  }

  /// Level in dB, or null while it is unknown.
  ValueListenable<double?> stripSendNote(int ch, int slot) =>
      _sendParamNotes.putIfAbsent((
        ch,
        'send${slot}_level',
      ), () => ValueNotifier(_sendParamValue(ch, 'send${slot}_level')));

  bool canEditStripSend(int ch, String key) {
    final field = _routes[key]?.level;
    if (field == null || !_hasFaderLaw) return false;
    return _nativeInputReady(ch, field) ?? _mixRange(ch, field) != null;
  }

  /// Follows one drag of a send. Returns null when it cannot be moved, and
  /// the drag ends with false once the channel or the connection changed.
  bool Function(double position)? beginStripSend(int ch, String key) {
    final slot = _routes[key]?.slot;
    if (slot == null || !canEditStripSend(ch, key)) return null;
    openChannel(ch);
    Object? identity() => channelIndex != ch
        ? null
        : (engine.session, controlAccessEpoch, stripKey, _routes[key]?.slot);
    final begun = identity(), scope = sendGestureContext(slot);
    if (begun == null || scope == null) return null;
    return (position) {
      if (!position.isFinite ||
          begun != identity() ||
          scope != sendGestureContext(slot)) {
        return false;
      }
      setSendLevel(slot, position);
      return true;
    };
  }

  static final _controlGroupField = RegExp(r'^dca([1-9]\d*)_assign$');

  Iterable<(int, String)> _controlGroupsOf(int ch) sync* {
    for (final field in engine.supportedParams) {
      final match = _controlGroupField.firstMatch(field);
      if (match != null && _stripParamApplies(ch, field)) {
        yield (int.parse(match[1]!), field);
      }
    }
  }

  bool stripHasGroups(int ch) =>
      _controlGroupsOf(ch).isNotEmpty ||
      [for (var g = 0; g < engine.muteGroupCount; g++) g]
          .any((g) => engine.muteGroupAssign.containsKey('$ch:$g'));

  /// The channels that the DCA [key] moves, as far as the mixer has reported
  /// them. Null for a strip that is not a DCA.
  List<String>? controlGroupMembers(String key) {
    final master = engine.strips.where((s) => s.key == key).firstOrNull;
    if (master == null) return null;
    var before = 0;
    for (final family in engine.topology.where((f) => f['kind'] == 'dca')) {
      final first = (family['first'] as num).toInt();
      final count = (family['count'] as num).toInt();
      if (master.ch >= first && master.ch < first + count) {
        final field = 'dca${before + master.ch - first + 1}_assign';
        return [
          for (final strip in engine.strips)
            if (strip.ch != master.ch &&
                engine.hasConnector(strip.ch) &&
                accessTargetAllowed(strip.key) &&
                _stripParamApplies(strip.ch, field) &&
                ps.optimisticValue(_maps, strip.ch, field) == true)
              strip.key,
        ];
      }
      before += count;
    }
    return null;
  }

  /// The groups [ch] is in. Null until the mixer has reported them.
  List<StripGroup>? stripGroups(int ch) {
    final fields = _controlGroupsOf(ch).toList()
      ..sort((a, b) => a.$1.compareTo(b.$1));
    if (fields.any((field) => !engine.valueKnown(ch, field.$2))) return null;
    return [
      for (final (number, field) in fields)
        if (ps.optimisticValue(_maps, ch, field) == true)
          (number: number, name: dcaGroupLabel(number - 1), mutes: false),
      for (var g = 0; g < engine.muteGroupCount; g++)
        if (engine.muteGroupAssign['$ch:$g'] == true)
          (
            number: g + 1,
            name: 'Mute group ${engine.muteGroupLabel(g)}',
            mutes: true,
          ),
    ];
  }

  bool stripHasSource(int ch) =>
      const ['source', 'source_a'].any((field) => stripOffers(ch, field)) ||
      _inputDestinationsOf(ch).isNotEmpty;

  /// The input a channel listens to, in the mixer's words.
  String? stripSource(int ch) {
    for (final row in _inputDestinationsOf(ch)) {
      final route = _inputRoute(row.destination);
      if (route == null) continue;
      if (route['group'] == '') return 'None';
      for (final group in _routingList(row.destination['source_groups'])) {
        if (group is Map &&
            group['key'] == route['group'] &&
            group['label'] is String) {
          return _inputSourceLabel(group, route['index'] as int);
        }
      }
    }
    return _sourceLabelOf(ch);
  }

  bool stripHasAutomix(int ch) => stripOffers(ch, 'automix_group');

  StripAutomix? stripAutomix(int ch) {
    num? value(String field) {
      if (!engine.valueKnown(ch, field)) return null;
      final raw = ps.optimisticValue(_maps, ch, field);
      return raw is num ? raw : null;
    }

    final group = value('automix_group');
    if (group == null) return null;
    final choice = automixGroupChoices(_surfaceMetadata(ch, 'automix_group'))
        .where((choice) => (choice.value - group).abs() < .0001)
        .firstOrNull;
    if (choice == null) return null;
    final weight = value('automix_weight')?.toDouble();
    final metadata = _surfaceMetadata(ch, 'automix_weight');
    final display = ParameterNumericDisplay.fromMetadata(metadata);
    final unit = display?.unit ?? metadata?['unit'] as String? ?? '';
    final shown = weight == null
        ? null
        : (display?.toDisplay(weight) ?? weight).toStringAsFixed(1);
    return (
      group: choice.label,
      on:
          mixerProviderPolicy(engine.driver)
              .automixGainState(group.toDouble(), [
                for (final row in engine.destinationControls)
                  if (row.surface == 'automix_settings') row,
              ]) !=
          AutomixGainState.off,
      weight: shown == null
          ? null
          : unit.isEmpty
          ? shown
          : '$shown $unit',
    );
  }

  /// Gain the automix gives a channel now, in dB. Null without a fresh value.
  ValueListenable<double?> stripAutomixGain(int ch) => _stripAutomixGains
      .putIfAbsent(ch, () => MeterNote(engine.freshAutomixGain(ch)));
}
