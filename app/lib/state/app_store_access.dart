part of 'app_store.dart';

abstract interface class _AppStoreAccessContract implements AccessLimitsStore {
  String _processingTargetForAccessBus(String id);
  int get levelAccessEpoch;
  bool accessFamilyAllowed(AccessFamily family);
  bool accessTargetAllowed(String target);
  bool _mixViewAllowed(String id);
  bool _mixTargetAllowed(String target);
  bool? reviewedInputAllowed(Map? route);
  (String, String?)? _sendDestination(int slot);
  bool _accessParamAllowed(int ch, String field,
      {Map? command, bool lasting = false});
  bool _accessDestinationAllowed(DestinationControlVm control,
      {bool lasting = false});
  bool _destinationOpen(DestinationControlVm control);
  bool _directEditAllowed(int ch);
  bool _choosesInput(String field);
  bool _levelsAllowed(int ch);
  bool _ownMix(String target);
  void _expireOpenControls();
  void _invalidateAccess();
  void _restoreStrips();
  Future<void> _command(String clientId, String json);
}

/// Where the sends of a mix go, comparable between two connections.
typedef PersonalMixRoute = ({String target, String? link, String field});

final _accessDca = RegExp(r'^dca([1-9]\d*)_assign$');
final _accessBus = RegExp(r'^(subgroup|bus)(\d+)$');

/// Local policy is intersected with existing readiness/locks, never substituted
/// for them. This module owns all classifications and the final send boundary.
mixin _AppStoreAccess on _AppStoreContext {
  Set<String> _blockedAccess = const {};
  int _controlAccessEpoch = 0;
  @override
  int get controlAccessEpoch =>
      levelAccessEpoch + engine.nativeProofRevision;

  /// For a level that is being moved. It goes on after a console setting
  /// changed, as long as it still is the same control.
  @override
  int get levelAccessEpoch =>
      _controlAccessEpoch + _outputRelationshipRevision;

  // A recovered driver can retain the same epoch and identical descriptors.
  // Editors opened before loss of control must stay stale after recovery.
  @override
  void _expireOpenControls() {
    _controlAccessEpoch++;
  }

  // Existing provider input fields. Trim, polarity, balance, width and
  // sidechain sources remain independent processing controls.
  static const _inputRoutingFields = {
    'source',
    'source_a',
    'source_b',
    'source_select',
    'usbreturn',
  };
  /// Whether [field] decides which input a channel gets.
  @override
  bool _choosesInput(String field) =>
      _inputRoutingFields.contains(field) ||
      mixerProviderPolicy(engine.driver).isInputRoutingField(field);
  static const _micPreampFields = {'gain', 'phantom'};

  /// What belongs to a channel itself and is heard in every mix.
  static const _channelFamilies = {
    AccessFamily.inputRouting,
    AccessFamily.micPreamps,
    AccessFamily.inputDsp,
    AccessFamily.channelMute,
    AccessFamily.channelSolo,
    AccessFamily.channelId,
  };
  @override
  Set<String> get blockedAccess => _blockedAccess;

  @override
  String? get serverAccessSummary {
    final api = _api;
    final role = engine.clientPolicy?.summary((fader) {
      final db = lawForDriver(engine.driver)?.toDb(fader);
      return db == null
          ? '${(fader * 100).toStringAsFixed(1)}%'
          : db.isFinite
          ? '${db.toStringAsFixed(1)} dB'
          : '-∞ dB';
    });
    if (api is! RemoteClientEngine) return role;
    return [
      'Device ${api.publicSessionCode}',
      ?role,
    ].join(' · ');
  }

  @override
  bool accessFamilyAllowed(AccessFamily family) =>
      !_blockedAccess.contains(family.key) &&
      (engine.clientPolicy?.allowsChannels != false ||
          !_channelFamilies.contains(family)) &&
      (engine.clientPolicy?.allowsPatching != false ||
          family != AccessFamily.inputRouting) &&
      (engine.clientPolicy?.allowMain != false ||
          family != AccessFamily.outputRouting &&
              family != AccessFamily.masterDsp);

  // Match the engine's direct-edit rule. A permitted bus feed doesn't
  // imply permission to move that bus's master.
  @override
  bool _directEditAllowed(int ch) =>
      engine.clientPolicy?.allowsChannels != false && _levelsAllowed(ch);

  /// The rule for the sends and the fader of a strip.
  @override
  bool _levelsAllowed(int ch) {
    final policy = engine.clientPolicy;
    if (policy == null) return true;
    return policy.allowsStrip(ch) &&
        (policy.allowMain ||
            const {'in', 'ret'}.contains(_presetFamily(ch)?['kind']));
  }

  /// Whether [target], with all that is linked to it, is a mix whose level and
  /// mute are open although masters are not.
  @override
  bool _ownMix(String target) {
    final policy = engine.clientPolicy;
    if (policy == null ||
        !policy.hasOwnMix ||
        !accessTargetAllowed(target)) {
      return false;
    }
    final linked = _outputRelationship(_targetKey(target));
    return _targetMembers(target)
        .followedBy([
          if (linked != null &&
              linked.state != OutputRelationshipState.unlinked)
            ...linked.members,
        ])
        .every(
          (member) =>
              policy.ownDestinations.contains(_targetKey(member)) ||
              engine.strips.any(
                (s) =>
                    _targetKey(s.key) == _targetKey(member) &&
                    policy.ownMixes.contains(s.ch),
              ),
        );
  }

  /// Whether [key] is a mix or an effect that has no strip on this mixer. The
  /// host says by its key whether it may be fed.
  bool _withoutStrip(String key) =>
      (key.startsWith('bus/') || key.startsWith('fx/')) &&
      engine.strips.isNotEmpty &&
      !engine.strips.any((s) => _targetKey(s.key) == key);

  static String _targetKey(String target) {
    final parts = target.trim().split('/');
    if (parts.length != 2) return target.trim();
    final index = int.tryParse(parts[1].trim());
    if (index == null || index < 1) return target.trim();
    final family = switch (parts[0].trim()) {
      'mix' => 'bus',
      'dca' => 'vca',
      // Strip topology calls FX send masters fxsnd; send metadata and global
      // controls call the same destination fx. Returns use fxret, separately.
      'fxsnd' => 'fx',
      final family => family,
    };
    if (family == 'main' && index == 1) return 'main';
    return '$family/${index.toString().padLeft(2, '0')}';
  }

  bool _targetBlocked(String target) => _blockedAccess.any(
        (key) =>
            key.startsWith('target:') && _targetKey(key.substring(7)) == target,
      );

  String? _channelTarget(int ch) {
    final kind = _presetFamily(ch)?['kind'];
    if (!const [
      'bus',
      'main',
      'dca',
      'mtx',
      'subgroup',
      'fxsnd',
    ].contains(kind)) {
      return null; // FX return strips are deliberately independent of FX globals.
    }
    return engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
  }

  @override
  bool accessTargetAllowed(String target) {
    final policy = engine.clientPolicy;
    if (_blockedAccess.isEmpty && policy?.allowedStrips == null) return true;
    final members = {..._targetMembers(target)};
    final relationship = _outputRelationship(_targetKey(target));
    if (relationship != null &&
        relationship.state != OutputRelationshipState.unlinked) {
      members.addAll(relationship.members.map(_targetKey));
    }
    for (final member in members) {
      if (_targetBlocked(member)) return false;
      if (policy?.allowedStrips != null &&
          engine.strips.any((s) =>
              _targetKey(s.key) == member && !policy!.allowsStrip(s.ch))) {
        return false;
      }
      if (policy != null &&
          !policy.allowMain &&
          policy.destinations?.contains(member) == false &&
          _withoutStrip(member)) {
        return false;
      }
    }
    return true;
  }

  /// Whether a mix can be shown on the faders. A client limited to some strips
  /// can view Main to move or mute them there. Its master stays locked.
  @override
  bool _mixViewAllowed(String id) {
    final target = _processingTargetForAccessBus(id);
    if (accessTargetAllowed(target)) return true;
    final policy = engine.clientPolicy;
    return id == 'main' &&
        policy != null &&
        !_targetMembers(target).any(_targetBlocked) &&
        engine.strips.any(
          (s) =>
              engine.hasConnector(s.ch) &&
              _levelsAllowed(s.ch) &&
              (policy.allowMainFaders || _accessParamAllowed(s.ch, 'mute')),
        );
  }

  /// Whether channels can be changed in the mix [target]. Main is open for
  /// them where only its master is locked.
  @override
  bool _mixTargetAllowed(String target) =>
      target == 'main' ? _mixViewAllowed(target) : accessTargetAllowed(target);

  @override
  bool? reviewedInputAllowed(Map? route) {
    final members = inputRouteMembers(route);
    if (members == null) return null;
    if (members.isEmpty || !accessFamilyAllowed(AccessFamily.inputRouting)) {
      return false;
    }
    return members.every((member) {
      final strip = engine.strips.where((s) => s.ch == member).singleOrNull;
      final owner = engine.locks[member];
      return strip != null &&
          _directEditAllowed(member) &&
          !_targetBlocked(_targetKey(strip.key)) &&
          (owner == null || owner == engine.clientId) &&
          !ps.isPending(_maps, member, 'link');
    });
  }

  Iterable<int> _linkedStrips(int ch) sync* {
    yield ch;
    final pair = engine.stereoPairs.where((p) => p.contains(ch)).firstOrNull;
    if (pair != null &&
        !pair.every(
          (member) =>
              engine.valueKnown(member, 'link') &&
              engine.params[member]?['link'] == false &&
              !ps.isPending(_maps, member, 'link'),
        )) {
      yield* pair.where((member) => member != ch);
    }
  }

  Iterable<String> _targetMembers(String name) sync* {
    final target = _targetKey(name);
    yield target;
    // Output links can be reported separately from strip stereo pairs.
    // Only a confirmed, settled OFF releases the other member.
    for (final control in engine.destinationControls) {
      if ((control.surface != 'bus_link' &&
              control.surface != 'bus_link_state') ||
          !control.members.contains(target)) {
        continue;
      }
      if (!control.available ||
          control.authority != 'verified' ||
          control.value != 0 ||
          _destinationHasPending(control.target)) {
        yield* control.members.map(_targetKey);
      }
      return;
    }
    final strip = engine.strips
        .where((s) => _targetKey(s.key) == target)
        .firstOrNull;
    if (strip == null) return;
    for (final ch in _linkedStrips(strip.ch)) {
      if (ch == strip.ch) continue;
      final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
      if (key != null) yield _targetKey(key);
    }
  }

  static final _sendField = RegExp(r'^send(\+?\d+)_(.+)$');
  static final _dspField = RegExp(
    r'^(eq\d*_|gate_|comp_|hpf_|lpf_|geq|peq|delay_|automix_)',
  );
  static final _presetDspFields = {
    for (final kind in ProcessorPresetKind.values)
      ...processorPresetFields(kind),
  };
  static final _legacySendField = RegExp(
    r'^(aux|fx)(\+?\d+)_(level|mute|pan)$',
  );

  bool _isDsp(String field) =>
      _dspField.hasMatch(field) ||
      _presetDspFields.contains(field) ||
      mixerProviderPolicy(engine.driver).isDspField(field);

  @override
  (String, String?)? _sendDestination(int slot) {
    final metadata = engine.parameterMetadata['send${slot}_level'];
    final presentation = parameterPresentation(metadata, (field) => null);
    final destination = presentation?['destination'];
    if (destination is Map && destination['key'] is String) {
      final master = destination['master_key'];
      if (master != null && (master is! String || master.isEmpty)) return null;
      return (destination['key'] as String, master as String?);
    }
    final target = engine.destinationControls
        .where((c) => c.sendSlot == slot)
        .firstOrNull
        ?.target;
    return target == null ? null : (target, null);
  }

  String? _sendTarget(int slot) => _sendDestination(slot)?.$1;

  bool _sendAllowed(
    int ch,
    String field,
    String target,
    String? master, {
    required bool active,
    required bool lasting,
    Map? command,
  }) {
    final fx = target.startsWith('fx/');
    if (!accessTargetAllowed(target) ||
        (master != null && !accessTargetAllowed(master)) ||
        (fx && !accessFamilyAllowed(AccessFamily.fx))) {
      return false;
    }
    final profile = _sendProfile(ch, field);
    final mode = profile?['linked_control'];
    final sources = active && mode is Map && mode['mode'] == 'independent'
        ? [ch]
        : _linkedStrips(ch);
    if (engine.clientPolicy != null && !sources.every(_levelsAllowed)) {
      return false;
    }
    if (_blockedAccess.isNotEmpty && profile != null) {
      for (final member in sources) {
        final key = engine.strips.where((s) => s.ch == member).singleOrNull?.key;
        if (key == null || _targetBlocked(_targetKey(key))) return false;
      }
    }
    if (lasting) return true;
    if (engine.locks.isNotEmpty) {
      bool locked(int member) {
        final owner = engine.locks[member];
        return owner != null && owner != engine.clientId;
      }

      if (sources.any(locked)) return false;
      final destinations = {
        ..._targetMembers(target),
        if (master != null) ..._targetMembers(master),
        if (_channelTarget(ch) case final source?) ..._targetMembers(source),
      };
      if (engine.strips.any(
        (s) => locked(s.ch) && destinations.contains(_targetKey(s.key)),
      )) {
        return false;
      }
    }
    // A link can copy dormant values. Check their permissions and locks
    // without requiring each control to be individually editable.
    if (!active) return true;
    if (field.endsWith('_level') && !_hasFaderLaw) return false;
    if (field.startsWith('send') && !_stripParamApplies(ch, field)) {
      return false;
    }
    if (fx) {
      final source = _explicitStripScope(ch, field);
      var sourceReady = source == null;
      var targetReady = source == null;
      for (final control in engine.destinationControls) {
        if (control.surface != 'fx' || control.id != 'insert_mode') continue;
        final isSource = source != null && control.members.contains(source);
        if (control.target != target && !isSource) continue;
        if (!control.available ||
            control.authority != 'verified' ||
            _destinationHasPending(control.target)) {
          return false;
        }
        if (control.value != 0) {
          // A peer recall can strand a live send on an inserted effect.
          // Only a guarded reduction can release it. Ordinary sends, taps,
          // missing readback and all permission checks stay unchanged.
          final current = engine.params[ch]?[field];
          final range = parameterRange(engine.parameterMetadata[field]);
          if (source == null ||
              control.value != 1 ||
              !_MixSend.levelPattern.hasMatch(field) ||
              _presetVerifiedFields[ch]?.contains(field) != true ||
              current is! num ||
              !current.isFinite ||
              range == null ||
              current <= range.first ||
              current > range.last) {
            return false;
          }
          if (command != null) {
            final value = command['value'];
            final expect = command['expect'];
            if (command['cmd'] != 'param_guarded' ||
                command['field'] != field ||
                expect is! Map ||
                expect[field] != current ||
                value is! num ||
                !value.isFinite ||
                value < range.first ||
                value >= current) {
              return false;
            }
          }
        }
        if (isSource) sourceReady = true;
        if (control.target == target) targetReady = true;
      }
      if (!sourceReady || !targetReady) return false;
    }
    final row = parameterPresentation(engine.parameterMetadata[field], (leaf) {
      if (!engine.valueKnown(ch, leaf) || ps.isPending(_maps, ch, leaf)) {
        return null;
      }
      final value = engine.params[ch]?[leaf];
      return value is num ? value.toDouble() : null;
    });
    return row?['hidden'] != true &&
        row?['available'] != false &&
        row?['read_only'] != true;
  }

  /// With [lasting] only the rights of this device count, and not what can pass
  /// in a moment: a lock of another device, a value that is not confirmed or a
  /// link that is not read yet. What is hidden is decided by that.
  @override
  bool _accessParamAllowed(int ch, String field,
      {bool active = true, Map? command, bool lasting = false}) {
    if (!lasting &&
        field.startsWith('send') &&
        !engine.outputRelationshipsValid) {
      return false;
    }
    final output = _paramOutputTarget(ch, field);
    if (!lasting &&
        field.startsWith('send') &&
        output == null &&
        engine.outputRelationships.isNotEmpty) {
      return false;
    }
    if (!lasting && _sendUnavailable(field) != null) return false;
    if (output != null &&
        field == 'link' &&
        _outputRelationship(output) != null) {
      return false;
    }
    if (output != null &&
        !(lasting
            ? _outputOpen(output, _paramOutputFamily(field))
            : _captureOutputEdit(output, _paramOutputFamily(field)) != null)) {
      return false;
    }
    final assignsTo = parameterAssignsTo(engine.parameterMetadata[field]);
    final policy = engine.clientPolicy;
    if (policy != null) {
      final level = field == 'fader' ||
          _sendField.hasMatch(field) ||
          _legacySendField.hasMatch(field);
      if (!(level ? _levelsAllowed(ch) : _directEditAllowed(ch)) ||
          field == 'name' && !policy.allowRename ||
          field == 'fader' && command != null &&
              !policy.allowsFader(command['value']) ||
          !policy.allowMain &&
              (field == 'lr_assign' || assignsTo != null ||
                  field.startsWith('dca') ||
                  field.endsWith('_grpon')) ||
          field == 'link' &&
              (!policy.allowMain || !policy.allowRename || policy.maxFader < 1)) {
        return false;
      }
    }
    if (_blockedAccess.isEmpty && field != 'link' &&
        !field.startsWith('send') &&
        !field.startsWith('aux') &&
        !field.startsWith('fx')) {
      return true;
    }
    final send = _sendField.firstMatch(field);
    final legacy = _legacySendField.firstMatch(field);
    if (send != null || legacy != null) {
      final number = send?[1] ?? legacy![2]!;
      final slot = int.tryParse(number);
      if (slot == null || slot < 1 || slot.toString() != number) return false;
      final legacyTarget = legacy == null
          ? null
          : '${legacy[1] == 'aux' ? 'bus' : 'fx'}/${number.padLeft(2, '0')}';
      var destination = legacyTarget == null
          ? _sendDestination(slot)
          : (legacyTarget, null);
      var control = field;
      // V1 level aliases obey the same tap/insert rules as the canonical id.
      if (legacyTarget != null && legacy?[3] == 'level') {
        for (final id in engine.supportedParams) {
          final match = _MixSend.levelPattern.firstMatch(id);
          if (match == null) continue;
          final route = _sendDestination(int.parse(match[1]!));
          if (route == null || _targetKey(route.$1) != legacyTarget) continue;
          control = id;
          destination = route;
          break;
        }
      }
      if (destination == null ||
          !_sendAllowed(
            ch,
            control,
            destination.$1,
            destination.$2,
            active: active,
            lasting: lasting,
            command: command,
          )) {
        return false;
      }
    }
    if (_blockedAccess.isEmpty && (policy == null || field != 'link')) {
      return true;
    }
    if (_choosesInput(field) &&
        !accessFamilyAllowed(AccessFamily.inputRouting)) {
      return false;
    }
    if (_micPreampFields.contains(field) &&
        !accessFamilyAllowed(AccessFamily.micPreamps)) {
      return false;
    }
    if (field == 'link') {
      final pair = engine.stereoPairs.where((p) => p.contains(ch)).firstOrNull;
      // Linking copies processing, identity, sends and levels to the peer and
      // resets pan. Check both members even while the pair is still unlinked.
      final copiedFields = {
        ...engine.supportedParams,
        'name',
        'mute',
        'pan',
        'fader',
      }..removeAll(['link', 'solo']);
      if ((pair ?? [ch]).any(
        (member) => copiedFields.any(
          (field) => !_accessParamAllowed(member, field,
              active: false, lasting: lasting),
        ),
      )) {
        return false;
      }
    }
    final target = _channelTarget(ch);
    if (target != null && !accessTargetAllowed(target)) return false;
    if (_presetFamily(ch)?['kind'] == 'fxsnd' &&
        !accessFamilyAllowed(AccessFamily.fx)) {
      return false;
    }
    if (field == 'mute' &&
        target == null &&
        !accessFamilyAllowed(AccessFamily.channelMute)) {
      return false;
    }
    if (field == 'solo') {
      // Raw legacy solo commands must respect the same canonical scope and
      // aliases as target buttons (notably VCA/DCA and FX returns).
      final solo = _targetSolo(ch) ?? _inputSoloDescriptor(ch);
      if (solo != null && !_accessDestinationAllowed(solo, lasting: lasting)) {
        return false;
      }
    }
    if (field == 'solo' && !accessFamilyAllowed(AccessFamily.channelSolo)) {
      return false;
    }
    if (const ['name', 'color', 'icon'].contains(field) &&
        !accessFamilyAllowed(AccessFamily.channelId)) {
      return false;
    }
    if (field == 'lr_assign' && !accessTargetAllowed('main')) return false;
    if (assignsTo != null && !accessTargetAllowed(assignsTo)) return false;
    final dca = _accessDca.firstMatch(field);
    if (dca != null && !accessTargetAllowed('dca/${dca[1]!.padLeft(2, '0')}')) {
      return false;
    }
    if ((field == 'pan' || send?[2] == 'pan' || legacy?[3] == 'pan') &&
        !accessFamilyAllowed(AccessFamily.pan)) {
      return false;
    }
    if (_isDsp(field) &&
        !accessFamilyAllowed(
          target == null ? AccessFamily.inputDsp : AccessFamily.masterDsp,
        )) {
      return false;
    }
    return true;
  }

  @override
  bool _accessDestinationAllowed(DestinationControlVm control,
      {bool lasting = false}) {
    bool free(int ch) =>
        lasting ||
        engine.locks[ch] == null ||
        engine.locks[ch] == engine.clientId;
    if (control.surface == 'mute_group') {
      if (!control.guardedMuteGroup ||
          engine.clientPolicy?.allowMain == false ||
          !accessTargetAllowed(control.target)) {
        return false;
      }
      for (final key in control.members) {
        final strip = engine.strips.where((s) => s.key == key).singleOrNull;
        if (strip == null ||
            !_directEditAllowed(strip.ch) ||
            !accessTargetAllowed(key) ||
            !_accessParamAllowed(strip.ch, 'mute', lasting: lasting) ||
            !free(strip.ch)) {
          return false;
        }
      }
      return true;
    }
    if (control.guardedSolo) {
      if (!accessFamilyAllowed(AccessFamily.channelSolo)) return false;
      final global = control.surface == 'solo_clear';
      if (global &&
          (control.members.length != engine.strips.length ||
              engine.clientPolicy?.allowMain == false)) {
        return false;
      }
      for (final key in control.members) {
        final strip = engine.strips.where((s) => s.key == key).singleOrNull;
        if (strip == null ||
            !_directEditAllowed(strip.ch) ||
            !accessTargetAllowed(key) ||
            !free(strip.ch)) {
          return false;
        }
        final kind = _presetFamily(strip.ch)?['kind'];
        if (kind == null ||
            (engine.clientPolicy?.allowMain == false && kind != 'in') ||
            (kind == 'fxsnd' && !accessFamilyAllowed(AccessFamily.fx))) {
          return false;
        }
      }
      return true;
    }
    if (engine.clientPolicy?.allowMain == false) {
      if (control.surface == 'solo' || control.surface == 'exclusive_solo') {
        if (control.members.isEmpty ||
            !control.members.every((key) => engine.strips.any((strip) =>
                strip.key == key && _presetFamily(strip.ch)?['kind'] == 'in' &&
                _directEditAllowed(strip.ch)))) {
          return false;
        }
      } else if (control.surface != 'input_insert') {
        return false;
      }
    }
    if (control.surface == 'output_geq') {
      return accessFamilyAllowed(AccessFamily.masterDsp) &&
          accessTargetAllowed(control.target) &&
          control.members.every(accessTargetAllowed) &&
          !engine.strips.any((strip) =>
              control.members.contains(strip.key) && !free(strip.ch));
    }
    if (control.surface == 'exclusive_solo') {
      return control.exclusiveSolo &&
          accessFamilyAllowed(AccessFamily.channelSolo) &&
          control.members.every(accessTargetAllowed);
    }
    if (control.surface == 'key_listen') {
      return control.keyListen &&
          accessFamilyAllowed(AccessFamily.channelSolo) &&
          accessFamilyAllowed(outputTargets.containsKey(control.target)
              ? AccessFamily.masterDsp : AccessFamily.inputDsp) &&
          control.members.every(accessTargetAllowed);
    }
    if (control.targetSolo) {
      return control.soloScopeAllowed(
        accessFamilyAllowed(AccessFamily.channelSolo),
        accessTargetAllowed,
      );
    }
    if (control.surface == 'bus_link_state' ||
        control.surface == 'link_policy_state') {
      return false;
    }
    if (control.surface == 'link_policy' ||
        control.surface == 'usb_interface' ||
        control.surface == 'safe_levels' ||
        control.surface == 'clock_rate' ||
        control.surface == 'midi_setup' ||
        control.surface == 'mute_behavior') {
      return blockedAccess.isEmpty &&
          control.members.isNotEmpty &&
          AccessFamily.values.every(accessFamilyAllowed) &&
          control.members.every(accessTargetAllowed);
    }
    if (control.surface == 'bus_link' || control.surface == 'output_link') {
      return engine.outputRelationshipsValid &&
          accessFamilyAllowed(AccessFamily.masterDsp) &&
          accessFamilyAllowed(AccessFamily.channelId) &&
          accessFamilyAllowed(AccessFamily.pan) &&
          control.members.length == 2 &&
          control.members.every(accessTargetAllowed);
    }
    if (control.surface == 'automix_settings') {
      return accessFamilyAllowed(AccessFamily.masterDsp);
    }
    if (control.surface == 'input_insert' ||
        control.surface == 'output_controls' &&
            const {'insert_on', 'insert_sel'}.contains(control.id)) {
      final family = control.surface == 'input_insert'
          ? AccessFamily.inputDsp
          : AccessFamily.masterDsp;
      return accessFamilyAllowed(family) &&
          (lasting || control.authority == 'verified') &&
          control.members.contains(control.target) &&
          control.members.every((key) {
            final strip = engine.strips.where((s) => s.key == key).singleOrNull;
            return strip != null &&
                _directEditAllowed(strip.ch) &&
                accessTargetAllowed(key) &&
                free(strip.ch);
          });
    }
    // The key of an effect only switches the inserts of the strips that hold it.
    if (control.surface == 'fx_insert') {
      return accessFamilyAllowed(AccessFamily.fx) &&
          (lasting || control.authority == 'verified') &&
          control.members.isNotEmpty &&
          control.members.every((key) {
            final strip = engine.strips.where((s) => s.key == key).singleOrNull;
            return strip != null &&
                _directEditAllowed(strip.ch) &&
                accessTargetAllowed(key) &&
                free(strip.ch);
          });
    }
    // Provider descriptor identifies main_return separately from FX globals.
    if (control.surface == 'fx' && control.id == 'main_return') {
      return accessTargetAllowed('main');
    }
    if (control.surface == 'fx' && !control.members.every(accessTargetAllowed)) {
      return false;
    }
    return accessTargetAllowed(control.target) &&
        (control.surface != 'routing' ||
            accessFamilyAllowed(AccessFamily.outputRouting)) &&
        (!control.surface.startsWith('output_') ||
            accessFamilyAllowed(AccessFamily.masterDsp)) &&
        (control.surface != 'fx' || accessFamilyAllowed(AccessFamily.fx));
  }

  @override
  List<AccessLimitOption> get accessOptions {
    final fields = engine.supportedParams;
    final routeDestinations = [
      for (final plane in (engine.routingCaps['planes'] as List? ?? const []))
        if (plane is Map)
          for (final destination
              in (plane['destinations'] as List? ?? const []))
            if (destination is Map) destination,
    ];
    final targets = <String, String>{
      for (final d in routeDestinations)
        if (d['output'] == true && d['key'] is String && d['label'] is String)
          d['key'] as String: d['label'] as String,
      for (final control in engine.destinationControls)
        if (control.surface != 'fx_insert')
          _targetKey(control.target): control.targetLabel,
      if (engine.mainFader != null || engine.mainMuted != null)
        'main': 'Main LR',
      for (final bus in {...engine.busFaders.keys, ...engine.busMuted.keys})
        'bus/${(bus + 1).toString().padLeft(2, '0')}': 'Bus ${bus + 1}',
      for (var group = 0; group < engine.subgroupCount; group++)
        'subgroup/${(group + 1).toString().padLeft(2, '0')}':
            'Subgroup ${group + 1}',
      for (final strip in engine.strips)
        if (_channelTarget(strip.ch) != null &&
            (engine.hasConnector(strip.ch) || !accessTargetAllowed(strip.key)))
          _targetKey(strip.key): engine.stripName(strip),
      for (final field in fields)
        if (RegExp(r'^(aux|fx)([1-9]\d*)_level$').firstMatch(field)
            case final legacy?)
          '${legacy[1] == 'aux' ? 'bus' : 'fx'}/${legacy[2]!.padLeft(2, '0')}':
              '${legacy[1] == 'aux' ? 'Aux' : 'FX'} ${legacy[2]}',
      for (final field in fields)
        if (_sendField.firstMatch(field) case final match?)
          if (_sendTarget(int.parse(match[1]!)) case final target?)
            _targetKey(target): parameterPresentation(
                  engine.parameterMetadata['send${match[1]}_level'],
                  (field) => null,
                )?['destination']?['label'] as String? ??
                target,
    };
    final available = <AccessFamily>{
      if (routeDestinations.any((d) => d['output'] == true))
        AccessFamily.outputRouting,
      if (engine.routingCaps['supported'] == true ||
          fields.any((f) => f != 'source' && _inputRoutingFields.contains(f)))
        AccessFamily.inputRouting,
      if (fields.any(_micPreampFields.contains)) AccessFamily.micPreamps,
      if (fields.any(_isDsp)) AccessFamily.inputDsp,
      if (engine.destinationControls.any(
            (c) => c.surface.startsWith('output_'),
          ) ||
          engine.strips.any((s) => _channelTarget(s.ch) != null) &&
              fields.any(_isDsp))
        AccessFamily.masterDsp,
      if (fields.contains('mute')) AccessFamily.channelMute,
      if (engine.destinationControls.any((r) => r.targetSolo || r.guardedSolo) ||
          engine.solos.isNotEmpty ||
          engine.knownValues.keys.any((ch) => engine.valueKnown(ch, 'solo')))
        AccessFamily.channelSolo,
      if (fields.any((f) => f == 'pan' || f.endsWith('_pan'))) AccessFamily.pan,
      if (fields.any((f) => const ['name', 'color', 'icon'].contains(f)))
        AccessFamily.channelId,
      if (engine.fx.isNotEmpty ||
          engine.destinationControls.any((c) => c.surface == 'fx'))
        AccessFamily.fx,
    };
    final options = <AccessLimitOption>[
      for (final family in AccessFamily.values)
        if (!const {
              AccessFamily.inputRouting,
              AccessFamily.micPreamps,
            }.contains(family) ||
            available.contains(family) ||
            _blockedAccess.contains(family.key))
          AccessLimitOption(
            family.key,
            family.label,
            family.coverage,
            available: available.contains(family),
          ),
      for (final entry in targets.entries)
        AccessLimitOption(
          'target:${entry.key}',
          entry.value,
          'Faders, sends and choosing the mix',
        ),
    ];
    // Keep restrictions editable even when another mixer lacks these identities.
    for (final key in _blockedAccess) {
      if (!options.any((o) => o.key == key)) {
        options.add(
          AccessLimitOption(
            key,
            key.replaceFirst('target:', ''),
            'Saved limit. This mixer does not offer it.',
            available: false,
          ),
        );
      }
    }
    return List.unmodifiable(options);
  }

  /// Local monitor selection carries the exact send authority, not just
  /// the displayed bus name. A linked pair can have distinct master and
  /// send targets. Do not offer an output with no advertised send level.
  Object? personalMixAuthority(String id) =>
      switch (personalMixRoute(id)) {
        final route? => (
          engine.session,
          route,
          _outputRelationship(route.target),
        ),
        null => null,
      };

  /// Whether [target] is a mix that a musician can open.
  bool isPersonalMix(String target) =>
      busRows.any((row) => personalMixRoute(row.id)?.target == target);

  /// The keys that [target] stands for: itself, and the other side of a
  /// stereo mix. A link that is not read yet does not count.
  Set<String> mixMembers(String target) {
    final key = _targetKey(target);
    final link = engine.destinationControls
        .where(
          (control) =>
              (control.surface == 'bus_link' ||
                  control.surface == 'bus_link_state') &&
              control.members.contains(key),
        )
        .firstOrNull;
    final read =
        link == null || link.available && link.authority == 'verified';
    final related = _outputRelationship(key);
    final keys = {
      key,
      if (read) ..._targetMembers(key),
      if (related?.state == OutputRelationshipState.linked)
        ...related!.members.map(_targetKey),
    };
    return {
      for (final strip in engine.strips)
        if (keys.contains(_targetKey(strip.key))) strip.key,
      ...keys.where(_withoutStrip),
    };
  }

  /// Every mix that is this device's own, by its key.
  Set<String> get _ownMixKeys {
    final policy = engine.clientPolicy;
    if (policy == null) return const {};
    return {
      if (policy.ownMixes.isNotEmpty)
        for (final strip in engine.strips)
          if (policy.ownMixes.contains(strip.ch)) strip.key,
      ...policy.ownDestinations,
    };
  }

  /// Whether only one side of a stereo mix is this device's own: [target], or
  /// any of its mixes.
  bool halfMix([String? target]) {
    final sides = _ownMixKeys;
    return sides.any(
      (key) =>
          (target == null || _targetKey(key) == _targetKey(target)) &&
          !sides.containsAll(mixMembers(key)),
    );
  }

  /// Whether each mix that is this device's own can be opened by now.
  bool get ownMixesRead {
    final policy = engine.clientPolicy;
    if (policy == null || !policy.hasOwnMix) return false;
    final open = {
      for (final row in busRows)
        if (personalMixRoute(row.id) case final route?)
          ...mixMembers(route.target),
    };
    return open.containsAll(policy.ownDestinations) &&
        policy.ownMixes.every(
          (ch) => engine.strips.any((s) => s.ch == ch && open.contains(s.key)),
        );
  }

  /// What a mix is called, also where it has no strip.
  String? mixName(String key) => busRows
      .where((row) => personalMixRoute(row.id)?.target == key)
      .firstOrNull
      ?.name;

  /// Where the sends of this mix go. The same route in another connection to
  /// the same mixer is the same mix.
  PersonalMixRoute? personalMixRoute(String id) {
    if (!engine.connected || !engine.capsReady || _transportError.isNotEmpty ||
        !busRows.any((row) => row.id == id && row.role == MixerBusRole.aux)) {
      return null;
    }
    final context = _captureOutputEdit(_processingTargetForAccessBus(id), 'send');
    if (context == null) return null;
    for (final field in engine.supportedParams) {
      if (!field.startsWith('send') || !field.endsWith('_level')) continue;
      final metadata = parameterPresentation(
        engine.parameterMetadata[field],
        (_) => null,
      );
      final destination = metadata?['destination'];
      if (destination is Map && destination['key'] == context.target) {
        return (
          target: context.target,
          link: context.relationship?.link,
          field: field,
        );
      }
    }
    return null;
  }

  @override
  String _processingTargetForAccessBus(String id) {
    if (id == 'main') return _primaryMainTarget;
    if (id.startsWith('send:')) return id.substring('send:'.length);
    if (id.startsWith('solo:')) return id.split(':')[1];
    final match = _accessBus.firstMatch(id);
    if (match == null) return '';
    final index = int.tryParse(match[2]!);
    if (index == null) return '';
    return '${match[1]}/${(index + 1).toString().padLeft(2, '0')}';
  }

  @override
  Future<void> setAccessBlocked(String key, bool blocked) async {
    if (!accessOptions.any((o) => o.key == key && (o.available || !blocked))) {
      throw StateError('This limit is not available on the current mixer.');
    }
    final next = {...blockedAccess};
    if (blocked) {
      next.add(key);
    } else {
      next.remove(key);
    }
    await PrefsService.instance.setBlockedAccess(next);
  }

  @override
  int get accessRevision => PrefsService.instance.accessRevision;
  @override
  bool get accessLocked => PrefsService.instance.accessPolicy.locked;
  @override
  bool get accessHasPasscode => PrefsService.instance.accessPolicy.hasPasscode;
  @override
  Future<void> setAccessPasscode(String passcode, String confirmation) =>
      PrefsService.instance.setAccessPasscode(passcode, confirmation);
  @override
  Future<void> lockAccess() => PrefsService.instance.lockAccess();
  @override
  Future<void> unlockAccess(String passcode) =>
      PrefsService.instance.unlockAccess(passcode);
  @override
  Future<void> changeAccessPasscode(
    String current,
    String next,
    String confirmation,
  ) =>
      PrefsService.instance.changeAccessPasscode(current, next, confirmation);
  @override
  Future<void> removeAccessPasscode(String current) =>
      PrefsService.instance.removeAccessPasscode(current);
  @override
  Future<void> setAllAccessBlocked(bool blocked) async {
    final keys = accessOptions
        .where((o) => o.available)
        .map((o) => o.key.startsWith('target:')
            ? 'target:${_targetKey(o.key.substring(7))}'
            : o.key)
        .toSet();
    final next = {...blockedAccess};
    if (blocked) {
      next.addAll(keys);
    } else {
      next.removeWhere((key) => keys.contains(key.startsWith('target:')
          ? 'target:${_targetKey(key.substring(7))}'
          : key));
    }
    await PrefsService.instance.setBlockedAccess(next);
  }

  int _accessRevision = -1;
  void _accessChanged() {
    final prefs = PrefsService.instance;
    final next = prefs.blockedAccess;
    if (setEquals(next, _blockedAccess) &&
        _accessRevision == prefs.accessRevision) {
      return;
    }
    _accessRevision = prefs.accessRevision;
    _blockedAccess = next;
    _invalidateAccess();
  }

  @override
  void _invalidateAccess() {
    _expireOpenControls();
    _releaseSpectrumAccess();
    _panMotions.clear();
    _interruptFeedbackEq();
    _interruptGain();
    _interruptScopedSends();
    _interruptMixDraft();
    _interruptMixCopy();
    _interruptGainFaders();
    _interruptLayerAction();
    _interruptLocalGroups();
    _interruptMonitorGroup();
    _interruptSendTaps();
    _interruptLevelFades(
      'Access limits changed. Check the level',
      stop: true,
    );
    closeMixerName();
    closeStoredLan();
    closeSetup();
    _stopNativeLibrary();
    // Queued writes and captured preset editors must not outlive permission.
    _coalescer.clear();
    // Dropping pending edits must also discard optimistic strip values.
    _restoreStrips();
    _maps.pending.clear();
    _forgetSent();
    _invalidatePresetOperations('Access limits changed. Reopen presets.');
    _libraryGeneration++;
    _interruptAllLibrary('Access limits changed. Reopen the library.');
    _interruptDestinationEdits(
      'Access limits changed. Reopen this control.',
    );
    _interruptAssignmentEdit(
      'Access limits changed. Reopen Assign.',
    );
    _interruptInputLink();
    _failNameEdits('Access limits changed. Reopen the name editor.');
    _invalidateDerived();
    _dropClosedUndo();
    _syncControlNotes();
    notifyListeners();
  }

  @override
  void _restoreStrips() {
    for (final strip in engine.strips) {
      final ch = strip.ch;
      if (ps.isPending(_maps, ch, 'fader')) {
        strip.fader = _confirmedFader[ch] ?? strip.fader;
      }
      if (ps.isPending(_maps, ch, 'mute')) {
        strip.muted = _confirmedMute[ch] ?? strip.muted;
      }
    }
  }

  /// Puts a prepared show on the mixer, or takes it back.
  static bool _preparedWrite(Map command) =>
      command['cmd'] == 'prepare' &&
      switch (command['action']) {
        {'op': 'put' || 'undo'} => true,
        _ => false,
      };

  bool _accessCommandAllowed(Map command) {
    final cmd = command['cmd'];
    final policy = engine.clientPolicy;
    if (policy != null) {
      if (policy.waiting) {
        // A new actor has no write authority until its own projection arrives.
        return const {
          'hello', 'info', 'stats', 'focus', 'local_library_status',
          'list_shows', 'discover_devices', 'refresh_devices',
          'native_library_cancel',
        }.contains(cmd);
      }
      if (!policy.allowsSharedChanges &&
          const {
            'connect', 'connect_device', 'disconnect', 'scan', 'probe',
            'probe_desk', 'refresh_devices', 'discover_devices',
            'forget_saved_mixers', 'offline', 'offline_push', 'offline_discard',
            'prepare',
            'capture_scene', 'recall_scene', 'delete_scene', 'scene_save',
            'scene_recall', 'scene_rename', 'scene_delete', 'scene_clear',
            'local_library_mutate', 'local_library_recall',
            'local_library_document',
          }.contains(cmd)) {
        return false;
      }
      if (cmd == 'file_upload' && !policy.allowFiles ||
          cmd == 'diagnostics' && policy.role != 'admin' ||
          !policy.allowRecall &&
              (const {'recall_scene', 'scene_recall', 'local_library_recall', 'offline_push'}.contains(cmd) ||
                  cmd == 'layer_action' && command['scene'] != null ||
                  _preparedWrite(command) ||
                  const {'fx_set_type', 'fx_set_type_guarded', 'fx_on', 'fx_bypass', 'fx_param', 'fx_param_guarded'}.contains(cmd)) ||
          !policy.allowMain &&
              (const {'mute_group', 'mute_group_assign'}.contains(cmd) ||
                  cmd == 'spectrum_target' &&
                      (command['spectrum_epoch'] != null ||
                          command['solo_priority'] == true ||
                          command['position'] != null ||
                          command['resume'] == true))) {
        return false;
      }
      if (const {'mixer_name', 'lan_read', 'lan_write', 'setup_action'}.contains(cmd) &&
          !engine.serverSetupAllowed) {
        return false;
      }
      if (cmd == 'native_library' && !engine.serverNativeWriteAllowed) {
        final action = command['action'];
        if (action is! Map ||
            !const {'inspect', 'refresh', 'read_show'}
                .contains(action['op'])) {
          return false;
        }
      }
    }
    if (cmd == 'spectrum_target' &&
        (command['spectrum_epoch'] != null || command['solo_priority'] == true ||
            command['position'] != null || command['resume'] == true)) {
      return _spectrumCommandAllowed(command);
    }
    if (cmd == 'select_strip') return engine.canLeadSelection;
    if (cmd == 'feedback_eq') return _feedbackCommandAllowed(command);
    if (cmd == 'local_group' || cmd == 'processor_group') {
      return _localGroupCommandAllowed(command);
    }
    if (cmd == 'shared_groups') return _sharedGroupsAllowed(command);
    if (cmd == 'gain_compensation') return _gainCommandAllowed(command);
    if (cmd == 'fx_param_guarded' || cmd == 'fx_set_type_guarded') {
      return _fxCommandAllowed(command);
    }
    if (cmd == 'mix_draft') return _mixDraftCommandAllowed(command);
    if (cmd == 'mix_copy') return _mixCopyCommandAllowed(command);
    if (cmd == 'layer_action') return _layerActionCommandAllowed(command);
    if (cmd == 'monitor_group') return _monitorCommandAllowed(command);
    if (cmd == 'send_tap_batch') return _sendTapCommandAllowed(command);
    if (cmd == 'input_link') return _ownsInputLink(command);
    if (cmd == 'level_fade') return _levelFadeAllowed(command);
    if (cmd == 'setup_action') return _ownsSetup(command);
    if (cmd == 'route_step') {
      if (!_ownsRouteStep(command)) return false;
      return (command['rows'] as List).every((row) =>
          row is Map && _accessCommandAllowed({
            'cmd': 'route_patch',
            'driver': command['driver'],
            'epoch': command['epoch'],
            'destination': row['destination'],
            'expected': row['expected'],
            'guard': row['guard'],
            'source': row['source'],
          }));
    }
    if (cmd == 'route_patch') {
      final route = engine.routing
          .where((r) => r['destination'] == command['destination'])
          .singleOrNull;
      final reviewed = reviewedInputAllowed(route);
      final guard = command['guard'];
      if (reviewed != null || guard is Map && guard.containsKey('members')) {
        return reviewed == true &&
            command['driver'] == engine.driver &&
            command['epoch'] == engine.routingCaps['epoch'] &&
            command['expected'] == route?['label'] &&
            jsonEncode(guard) == jsonEncode(route?['guard']);
      }
    }
    final key = command['key'];
    if (_blockedAccess.isEmpty && policy == null &&
        cmd != 'param' && cmd != 'param_guarded' &&
        !(cmd == 'input_processor' && command['partner'] != null)) {
      return true;
    }
    final resolved = key is String
        ? engine.strips
            .where((s) => _targetKey(s.key) == _targetKey(key))
            .firstOrNull
            ?.ch
        : null;
    final ch = resolved ?? command['ch'];
    if (cmd == 'lock' && policy != null) {
      return ch is int && _directEditAllowed(ch);
    }
    if (policy != null &&
        const {'subgroup_assign', 'mute_group_assign'}.contains(cmd) &&
        (ch is! int || !policy.allowsStrip(ch))) {
      return false;
    }
    if (cmd == 'input_processor') {
      final kind = switch (command['processor']) {
        'eq' => ProcessorPresetKind.eq,
        'gate' => ProcessorPresetKind.gate,
        'compressor' => ProcessorPresetKind.compressor,
        _ => null,
      };
      final processing = command['processor'] == 'channel_processing';
      if (ch is! int ||
          (!processing && kind == null) ||
          _presetFamily(ch) == null) {
        return false;
      }
      final fields = engine.supportedParams
          .where((field) =>
              (processing
                  ? channelProcessingField(field)
                  : processorPresetField(kind!, field)) &&
              _stripParamApplies(ch, field))
          .toList();
      final field = command['field'];
      if (fields.isEmpty ||
          (field != null && (field is! String || !fields.contains(field)))) {
        return false;
      }
      // Raw commands share the same complete-block and partner access gate
      // as preset recall, including captures and unchanged-value checks.
      final pair = engine.stereoPairs.where((p) => p.contains(ch)).firstOrNull;
      final partner = command['partner'];
      if (partner != null && processing) {
        if (!engine.inputProcessorGuard || !engine.channelProcessingGuard) {
          return false;
        }
        for (final field in fields) {
          if (_pairedPresetRow(field)?['paired_channel'] != true ||
              pair == null ||
              pair.any((member) => !_stripParamApplies(member, field))) {
            return false;
          }
        }
      }
      if (partner != null &&
          (partner is! String ||
              ch != command['ch'] ||
              !engine.strips.any((s) => s.ch == ch && s.key == key) ||
              pair == null ||
              !engine.strips.any((s) =>
                  s.ch != ch && pair.contains(s.ch) && s.key == partner) ||
              pair.any((member) =>
                  engine.locks.containsKey(member) ||
                  engine.params[member]?['link'] != true))) {
        return false;
      }
      return (pair ?? [ch]).every(
        (member) => fields.every((field) => _accessParamAllowed(member, field)),
      );
    }
    if (const [
          'param',
          'param_guarded',
          'fader',
          'mute',
          'solo',
        ].contains(cmd) &&
        ch is int) {
      return _accessParamAllowed(
        ch,
        cmd == 'param' || cmd == 'param_guarded'
            ? command['field'] as String
            : cmd as String,
        command: command,
      );
    }
    if (cmd == 'patch_set' || cmd == 'patch_clear' || cmd == 'route_patch') {
      final destinations = [
        for (final plane in (engine.routingCaps['planes'] as List? ?? const []))
          if (plane is Map)
            for (final d in (plane['destinations'] as List? ?? const []))
              if (d is Map) d,
      ];
      return routingCommandAccessAllowed(
        command,
        destinations,
        familyAllowed: accessFamilyAllowed,
        targetAllowed: accessTargetAllowed,
        membersFor: (strip) {
          final pair =
              engine.stereoPairs.where((p) => p.contains(strip)).firstOrNull;
          return pair == null ||
                  pair.every((ch) => engine.params[ch]?['link'] == false)
              ? [strip]
              : pair;
        },
        memberKey: (member) =>
            engine.strips.where((s) => s.ch == member).firstOrNull?.key,
      );
    }
    if (cmd == 'clear_solo') {
      return canClearSolos;
    }
    if (cmd == 'fx_preset' || cmd == 'fx_reset') {
      return accessFamilyAllowed(AccessFamily.fx) &&
          command['target'] is String &&
          accessTargetAllowed(command['target'] as String);
    }
    if (cmd == 'destination_param') {
      final control = engine.destinationControls
          .where(
            (c) => c.target == command['target'] && c.id == command['control'],
          )
          .firstOrNull;
      return control != null && _accessDestinationAllowed(control);
    }
    if (cmd is String && cmd.startsWith('fx_')) {
      return accessFamilyAllowed(AccessFamily.fx) &&
          accessTargetAllowed(
            'fx/${command['slot'].toString().padLeft(2, '0')}',
          );
    }
    if (const [
      'set_main_fader',
      'main_fader',
      'main_mute',
      'bus_fader',
      'bus_mute',
      'subgroup_fader',
      'subgroup_mute',
      'subgroup_assign',
    ].contains(cmd)) {
      final own = cmd.toString().startsWith('bus_') &&
          _ownMix('bus/${((command['bus'] as int) + 1).toString().padLeft(2, '0')}');
      if (policy != null &&
          !own &&
          (!policy.allowMain ||
              cmd.toString().endsWith('_fader') &&
                  !policy.allowsFader(command['value']))) {
        return false;
      }
      final target = cmd == 'set_main_fader' ||
              cmd.toString().startsWith('main_')
          ? 'main'
          : cmd.toString().startsWith('bus_')
              ? 'bus/${((command['bus'] as int) + 1).toString().padLeft(2, '0')}'
              : 'subgroup/${((command['group'] as int) + 1).toString().padLeft(2, '0')}';
      return accessTargetAllowed(target);
    }
    if (cmd == 'native_library' && _blockedAccess.isNotEmpty) {
      final action = command['action'];
      if (action is! Map ||
          !const ['inspect', 'refresh', 'read_show'].contains(action['op'])) {
        return false;
      }
    }
    // Bulk state changes cannot be safely split around restricted fields.
    if (_blockedAccess.isNotEmpty && _preparedWrite(command)) return false;
    if (_blockedAccess.isNotEmpty &&
        const [
          'recall_scene',
          'scene_recall',
          'local_library_recall',
          'offline_push',
          'file_upload',
          'local_library_mutate',
          'mixer_name',
          'lan_read',
          'lan_write',
        ].contains(cmd)) {
      return false;
    }
    return true;
  }

  @override
  Future<void> _command(String clientId, String json) async {
    if (!PrefsService.instance.loaded) {
      throw StateError(
        'Access limits are not ready. Wait a moment and try again.',
      );
    }
    if (PrefsService.instance.accessSaving) {
      throw StateError('The access limits are changing. Open this again.');
    }
    final decoded = jsonDecode(json);
    // A level or a setting. Keys that are held still let go.
    if (_lettingGo && decoded is Map && decoded['value'] is num) return;
    if (decoded is Map && !_outputCommandAllowed(decoded)) {
      throw StateError(
        'This output changed or is not available. Open this again.',
      );
    }
    if (decoded is Map) {
      _noteSettingWrite(decoded);
      _noteUndoWrite(decoded);
    }
    // A queued send can outlive an output link, tap, insert mode or lock
    // change even when no local limits are configured.
    if (_blockedAccess.isEmpty && engine.clientPolicy == null &&
        !json.contains(r'\u') &&
        !json.contains('"field"') &&
        !json.contains('"route_step"') &&
        !json.contains('"input_link"') &&
        !json.contains('"setup_action"') &&
        !json.contains('"layer_action"') &&
        !json.contains('"fx_param_guarded"') &&
        !json.contains('"fx_set_type_guarded"') &&
        !json.contains('"spectrum_target"') &&
        !json.contains('"mix_draft"') &&
        !json.contains('"mix_copy"') &&
        !json.contains('"send_tap_batch"') &&
        !json.contains('"local_group"') &&
        !json.contains('"processor_group"') &&
        !json.contains('"shared_groups"') &&
        !json.contains('"gain_compensation"') &&
        !json.contains('"monitor_group"') && !json.contains('"feedback_eq"')) {
      return _api.cmd(clientId, Cmds.bindLiveEdit(json, engine.syncEpoch));
    }
    final command = decoded as Map<String, dynamic>;
    if (!_accessCommandAllowed(command)) {
      final field = command['field'];
      if (field is String &&
          (_sendField.hasMatch(field) || _legacySendField.hasMatch(field))) {
        throw StateError('Send unavailable. Check the tap, access and locks.');
      }
      throw StateError('Blocked by the current access limits.');
    }
    await _api.cmd(clientId,
        Cmds.bindLiveEdit(json, engine.syncEpoch, decoded: command));
  }
}
