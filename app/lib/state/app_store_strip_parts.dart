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
    final name = strip == null ? '' : engine.givenName(strip);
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

  /// The mix whose sends the faders show, as in [stripSends].
  String? get openSendMix => _mixRoute == null ? null : masterProcessingTarget;

  /// The control behind a level that a button sets: the fader of a channel, or
  /// its send to [mix], whatever mix the faders show.
  String? _stripLevelField(int ch, String? mix) {
    final field = mix == null
        ? 'fader'
        : stripHasSend(ch, mix)
        ? _routes[mix]!.level
        : null;
    return field != null && _stripParamApplies(ch, field) ? field : null;
  }

  bool stripHasLevel(int ch, String? mix) => _stripLevelField(ch, mix) != null;

  /// Whether this client may move it, also while the mixer is not ready.
  bool stripLevelOpen(int ch, String? mix) {
    final field = _stripLevelField(ch, mix);
    if (field == null) return false;
    final policy = engine.clientPolicy;
    return policy?.waiting == true ||
        _levelsAllowed(ch) &&
            (mix == null
                ? policy?.allowMainFaders != false
                : accessTargetAllowed(_routes[mix]!.target)) &&
            _accessParamAllowed(ch, field, lasting: true);
  }

  /// Whether a finger could move it now.
  bool stripLevelReady(int ch, String? mix) {
    final field = _stripLevelField(ch, mix);
    final scope = field == null || !_hasFaderLaw
        ? null
        : _inputScope(ch, field);
    if (scope == null ||
        scope.members.any((member) {
          final holder = engine.locks[member];
          return holder != null && holder != engine.clientId;
        })) {
      return false;
    }
    return {ch, if (!scope.native) ...scope.members}.every(
      (member) => mix == null
          ? canEditControl(member, 'fader')
          : canEditStripSend(member, mix),
    );
  }

  /// Where its fader is. Not finite until the mixer has sent it.
  double stripLevel(int ch, String? mix) {
    final field = _stripLevelField(ch, mix);
    if (field == null ||
        !stripLevelReady(ch, mix) && !engine.valueKnown(ch, field)) {
      return double.nan;
    }
    if (mix == null) return faderOf(ch).value;
    final db = _sendParamValue(ch, field);
    return db == null ? double.nan : dbToPos(db);
  }

  /// False while it is only what was asked for.
  bool stripLevelConfirmed(int ch, String? mix) {
    final field = _stripLevelField(ch, mix);
    return field == null ||
        ![
          ch,
          ?_canonicalParamChannel(ch, field),
          ...?_inputScope(ch, field)?.members,
        ].any((member) => ps.isPending(_maps, member, field));
  }

  /// Fires when [stripLevel] moves.
  Listenable? stripLevelNote(int ch, String? mix) {
    if (mix == null) return faderOf(ch);
    final slot = _routes[mix]?.slot;
    return slot == null ? null : stripSendNote(ch, slot);
  }

  /// The place of the fader for a level in dB, or null when it shows that
  /// level already.
  double? stripLevelPosition(int ch, String? mix, double db) =>
      _typedFaderPosition(db, stripLevel(ch, mix), send: mix != null);

  /// Whether the limit of this device lets the fader of a strip, or of the
  /// main strip for null, go up to [db]. Sends have no such limit.
  bool faderMayReach(int? ch, double db) =>
      engine.clientPolicy?.allowsUnmuteAt(_uiFaderToProtocol(dbToPos(db))) !=
          false ||
      ch == null && _ownMix(masterProcessingTarget);

  /// The same as a finger on the fader does, with its limits.
  void setStripLevel(
    int ch,
    String? mix,
    double position, {
    required bool Function() guard,
  }) {
    final field = _stripLevelField(ch, mix);
    if (field == null || !position.isFinite || !stripLevelReady(ch, mix)) {
      return;
    }
    final scope = _inputScope(ch, field)!;
    // Client-managed pairs require one command per channel.
    for (final member in {ch, if (!scope.native) ...scope.members}) {
      if (mix == null) {
        setFader(member, position, guard: guard);
      } else {
        _setSendDb(
          member,
          field,
          faderDb(position),
          guard: guard,
          reviewedMotion: true,
        );
      }
    }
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

  /// The channels that the DCA [key] moves and that have a fader in the open
  /// mix, as far as the mixer has reported them. Null for a strip that is not
  /// a DCA.
  List<String>? controlGroupMembers(String key) {
    final master = engine.strips.where((s) => s.key == key).firstOrNull;
    if (master == null) return null;
    final field = _dcaField(engine, master.ch);
    if (field == null) return null;
    return [
      for (final strip in engine.strips)
        if (strip.ch != master.ch &&
            isMixerStripVisible(strip) &&
            accessTargetAllowed(strip.key) &&
            _stripParamApplies(strip.ch, field) &&
            ps.optimisticValue(_maps, strip.ch, field) == true)
          strip.key,
    ];
  }

  /// Whether the page of a channel has something for this strip, besides the
  /// fader that stands beside it. Also true while that is not known yet.
  bool stripOpens(int ch) {
    if (!engine.capsReady) return true;
    final patching = engine.clientPolicy?.allowsPatching != false;
    bool has(String leaf) {
      final field = _providerLeaf(engine, leaf);
      return _stripParamApplies(ch, field) &&
          (patching || !_choosesInput(field));
    }

    return _channelPageLeaves.any(has) ||
        mixerProviderPolicy(engine.driver).supportsDelayCodec &&
            has('provider:delay_state') ||
        stripHasGroups(ch) ||
        [for (var g = 0; g < engine.subgroupCount; g++) g]
            .any((g) => engine.subgroupAssign.containsKey('$ch:$g')) ||
        stripSends.any((send) => stripHasSend(ch, send.key)) ||
        patching && _inputDestinationsOf(ch).isNotEmpty ||
        _stripInserts(ch) ||
        _takesChannels(ch);
  }

  /// What the page of a channel shows of the strip itself. Its groups, sends
  /// and patches are apart.
  static const _channelPageLeaves = [
    'eq_on',
    'eq1_gain',
    'comp_on',
    'gate_on',
    'gain',
    'trim',
    'phantom',
    'polarity',
    'source',
    'source_a',
    'source_select',
    'usbreturn',
    'provider:source_auto',
    'provider:source_link',
    'provider:return_trim',
    'provider:input_mode',
    'provider:input_balance',
    'provider:width',
    'lr_assign',
    'insert_on',
    'insert_sel',
    'provider:insert_position',
    'provider:post_insert_on',
    'delay_ms',
    'automix_group',
    'automix_weight',
  ];

  bool _stripInserts(int ch) {
    final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    return engine.destinationControls.any(
      (row) => row.surface == 'input_insert' && row.target == key,
    );
  }

  /// Whether channels can be put in this strip, a DCA.
  bool _takesChannels(int ch) {
    final field = _dcaField(engine, ch);
    return field != null &&
        assignmentStrips.any((strip) {
          if (!accessTargetAllowed(strip.key)) return false;
          final target = captureNameTarget(strip.ch);
          return target != null && _assignmentParamApplies(target, field);
        });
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
