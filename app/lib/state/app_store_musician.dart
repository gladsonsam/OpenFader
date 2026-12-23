part of 'app_store.dart';

typedef MusicianBinding = ({
  Object owner,
  String bus,
  int? channel,
  String? field,
  String? target,
  String links,
});

/// Resolve the saved keys against this session on every use. The editor gets
/// a read-only snapshot and cannot dispatch any of the live actions.
extension MusicianSurface on AppStore {
  Object? get musicianTargetsContext => _musicianTargets.context;
  Future<void> inspectMusicianTargets() => _musicianTargets.inspect();
  void cancelMusicianTargets() => _musicianTargets.interrupt();
  bool isMusicianTarget(MusicianTile tile) => _musicianTargets.candidate(tile);
  bool hasMusicianTargetProfile(MusicianTile tile) => _musicianTargets.supports(tile);
  bool offersMusicianTarget(String strip, String mix) =>
      _musicianTargets.offers(strip, mix);
  bool loadsMusicianTarget(MusicianTile tile) => _musicianTargets.loading(tile);
  bool musicianTargetSharesLevel(MusicianTile tile, MusicianTile active) {
    final proof = _musicianTargets.resolve(tile);
    return proof != null &&
        proof.strips.contains(active.strip) &&
        proof.outputs.contains(active.mix);
  }
  String? musicianTargetUnavailable(MusicianTile tile) =>
      _musicianTargets.unavailable(tile);
  ValueListenable<MusicianTargetLevel?> musicianTargetNote(MusicianTile tile) =>
      _musicianTargets.note(tile);
  MusicianTargetGesture? beginMusicianTarget(
    MusicianTile tile,
    bool Function() current,
  ) => _musicianTargets.begin(tile, current);

  LocalMidiEngine? get localMidi {
    final api = _api;
    return api is LocalMidiEngine && api.midiSupported ? api : null;
  }

  bool get musicianDrainComplete => !_polling;

  /// MIDI must never pick up from an optimistic fader or reflect an
  /// accepted-only command as verified readback. Keep pending separate so
  /// the bridge can suspend a route while a confirmed write is in flight.
  ({double position, bool pending})? musicianReadback(
    MusicianBinding binding, {
    bool dispatch = false,
  }) {
    final channel = binding.channel;
    final field = binding.field;
    if (binding.target != null ||
        channel == null ||
        field == null ||
        transportError.isNotEmpty ||
        !_hasFaderLaw ||
        !canEditMixerFader(channel) ||
        field != (sendsOnFaders ? _mixerSendLevel(channel) : 'fader')) {
      return null;
    }
    final offline = mixerProviderPolicy(engine.driver).offlineValues;
    var pending = false;
    final value = _maps.confirmed[channel]?[field];
    if (value is! num || !value.isFinite) return null;
    final linked = engine.stereoPairs
        .where((p) => p.contains(channel))
        .firstOrNull;
    if (linked != null && !offline) {
      final link = engine.params[linked.first]?['link'];
      if (link is! bool ||
          _presetVerifiedFields[linked.first]?.contains('link') != true ||
          linked.any((ch) =>
              ps.isPending(_maps, ch, 'link') ||
              engine.valueKnown(ch, 'link') &&
                  engine.params[ch]?['link'] != link)) {
        return null;
      }
    }
    final scope = _inputScope(channel, field);
    if (scope == null ||
        !scope.members.contains(channel) ||
        !scope.fields.contains(field)) {
      return null;
    }
    // A paired send can move two source strips and two bus levels at once.
    // Acknowledge each cell independently, including the unselected bus.
    var aligned = true;
    for (final ch in scope.members) {
      if (!canEditMixerFader(ch)) return null;
      for (final id in scope.fields) {
        final confirmed = _maps.confirmed[ch]?[id];
        if (confirmed is! num ||
            !confirmed.isFinite ||
            !offline &&
                (!engine.valueKnown(ch, id) ||
                    _presetVerifiedFields[ch]?.contains(id) != true ||
                    engine.params[ch]?[id] != confirmed)) {
          return null;
        }
        pending |= ps.isPending(_maps, ch, id);
        aligned &= confirmed == value;
      }
    }
    // Pause feedback while echoes arrive separately. A queued move must
    // still find every confirmed starting value intact at dispatch.
    if (!aligned && (!pending || dispatch)) return null;
    final position = sendsOnFaders
        ? dbToPos(value.toDouble())
        : _protocolFaderToUi(value.toDouble());
    if (!position.isFinite || position < 0 || position > 1) return null;
    return (position: position, pending: pending);
  }

  String? get musicianEndpoint {
    final local = mixerProviderPolicy(engine.driver).offlineValues;
    if (!engine.connected ||
        !engine.capsReady ||
        engine.driver.isEmpty ||
        !local && (engine.linkIp.isEmpty || engine.model.isEmpty)) {
      return null;
    }
    final key = local
        ? jsonEncode([engine.driver, engine.model, null])
        : mixerScope;
    return key.length <= 512 ? key : null;
  }

  Object? get _musicianOwner {
    final scope = _mixScope;
    final endpoint = musicianEndpoint;
    return scope == null || endpoint == null ? null : (scope, endpoint, _busId);
  }

  String _musicianTarget(MixerBusRow row) =>
      _processingTargetForAccessBus(row.id);

  String musicianMixName(String key) =>
      busRows.where((r) => _musicianTarget(r) == key).firstOrNull?.name ?? key;

  MixerBusRow? _musicianBus(String key) {
    if (!accessTargetAllowed(key)) return null;
    final row = busRows
        .where(
          (r) =>
              _musicianTarget(r) == key &&
              (r.id == 'main' ||
                  r.id.startsWith('bus') ||
                  r.id.startsWith('send:')),
        )
        .firstOrNull;
    if (row == null || row.insert) return null;
    if (key == 'main') {
      final hasStrip = engine.strips.any((s) => s.key == key);
      return !hasStrip || _mixMemberAvailable(key) ? row : null;
    }
    final route = _routes[key];
    final members = _mixMembers(key);
    if (route == null ||
        (route.master != null) != row.id.startsWith('send:') ||
        !accessTargetAllowed(route.target) ||
        _insertMode(route) ||
        members.isEmpty ||
        !members.contains(key) ||
        !members.every(_mixMemberAvailable)) {
      return null;
    }
    return row;
  }

  bool _musicianSource(Strip strip, String mix, {required bool mute}) {
    if (strip.key == 'main' || !_mixMemberAvailable(strip.key)) return false;
    final ch = strip.ch;
    final key = _channelTarget(ch);
    if (key != null) {
      for (final target in _targetMembers(key)) {
        final member = engine.strips
            .where((s) => _AppStoreAccess._targetKey(s.key) == target)
            .firstOrNull;
        if (member == null || !_mixMemberAvailable(member.key)) return false;
      }
    }
    final field = mute ? 'mute' : mix == 'main' ? 'fader' : _routes[mix]?.level;
    final scope = field == null ? null : _inputScope(ch, field);
    if (scope == null) return false;
    for (final member in scope.native ? scope.members : _linkedStrips(ch)) {
      final owner = engine.locks[member];
      if (owner != null && owner != engine.clientId ||
          ps.isPending(_maps, member, 'link')) {
        return false;
      }
    }
    // A channel mute button must not be bound to an output or group master.
    if (mute) {
      return key == null && mix == 'main' && canEditControl(ch, 'mute');
    }
    if (mix == 'main') return canEditControl(ch, 'fader');
    final route = _routes[mix];
    if (route == null ||
        !_hasFaderLaw ||
        !_stripParamApplies(ch, route.level) ||
        route.destination['allow_self'] == false &&
            (route.target == strip.key || route.master == strip.key)) {
      return false;
    }
    // Individually authorized routes may need a longer verified edit queue.
    // Keep those on their dedicated surface.
    return _explicitStripScope(ch, route.level) == null &&
        _mixRange(ch, route.level) != null;
  }

  bool _actionInput(Strip strip, [LayerTarget? step]) {
    final field = step?.field ?? LayerField.mute;
    if (field == LayerField.pan ||
        field == LayerField.fader &&
            engine.clientPolicy?.allowsFader(step?.target.value) == false) {
      return false;
    }
    return _musicianSource(strip, 'main', mute: field == LayerField.mute) &&
        _layerInputAvailable(strip, field);
  }

  MusicianCatalog? musicianCatalog(Iterable<String> keys) {
    final owner = _musicianOwner;
    if (owner == null) return null;
    final selected = keys.toSet();
    final strips = engine.strips
        .where((s) => selected.contains(s.key) && engine.hasConnector(s.ch))
        .toList();
    final mixes = <String, LayoutMix>{};
    for (final row in busRows) {
      final key = _musicianTarget(row);
      if (_musicianBus(key)?.id != row.id) continue;
      final sources = {
        for (final s in strips)
          if (_musicianSource(s, key, mute: false)) s.key,
      };
      mixes[key] = (name: row.name, sources: sources);
    }
    return MusicianCatalog(
      endpoint: musicianEndpoint!,
      owner: owner,
      activeMix: _mixScope?.source,
      mixes: mixes,
      inspectActions: () async {
        if (owner != _musicianOwner || _musicianBus('main') == null) {
          return const LayerActionMenu.disabled();
        }
        final menu = await inspectLayerActions({
          for (final strip in engine.strips)
            if (selected.contains(strip.key) && _actionInput(strip)) strip.key,
        });
        return owner == _musicianOwner ? menu : const LayerActionMenu.disabled();
      },
      mutes: {
        if (mixes.containsKey('main'))
          for (final s in strips)
            if (_musicianSource(s, 'main', mute: true)) s.key,
      },
    );
  }

  bool hasMusicianMix(String key) =>
      busRows.any((row) => _musicianTarget(row) == key);

  /// Why a piece of one mix is not on the mixer here, or null. What is only
  /// not read yet, or in use by someone else, is there.
  String? musicianMissing(MusicianTile tile) {
    const absent = 'Not on this mixer', limited = 'Limited for you';
    if (!hasMusicianMix(tile.mix)) return absent;
    if (!accessTargetAllowed(tile.mix)) return limited;
    for (final step in tile.actions) {
      if (!engine.strips.any((s) => s.key == step.strip)) return absent;
      if (!accessTargetAllowed(step.strip) ||
          step.field == LayerField.fader &&
              engine.clientPolicy?.allowsFader(step.target.value) == false) {
        return limited;
      }
    }
    if (tile.control == MusicianControl.shortcut) return null;
    final level = tile.control == MusicianControl.level;
    if (level &&
        tile.mix == 'main' &&
        engine.clientPolicy?.allowMainFaders == false) {
      return limited;
    }
    if (isMusicianTarget(tile)) {
      return _musicianTargets.missing(tile) ? absent : null;
    }
    return busRows.any(
          (row) => row.id == _busId && _musicianTarget(row) == tile.mix,
        )
        ? null
        : 'Only while its mix is open';
  }

  /// Whether the level of a piece in the open mix is still to be read.
  bool musicianLevelLoading(MusicianTile tile) {
    final strip = engine.strips.where((s) => s.key == tile.strip).firstOrNull;
    final field = tile.control == MusicianControl.mute
        ? 'mute'
        : tile.mix == 'main'
        ? 'fader'
        : _routes[tile.mix]?.level;
    return strip != null && field != null && !engine.valueKnown(strip.ch, field);
  }

  MusicianBinding? musicianBinding(MusicianTile tile, {bool midi = false}) {
    final owner = _musicianOwner;
    if (owner == null || !tile.valid) return null;
    // MIDI still follows the selected mix and its verified pickup path.
    // Targeted touch gestures use a separate reviewed send, never _setLevel.
    if (!midi && isMusicianTarget(tile)) return null;
    final row = _musicianBus(tile.mix);
    final shortcut = tile.control == MusicianControl.shortcut;
    if (row == null || !shortcut && row.id != _busId) return null;
    if (tile.actions.isNotEmpty) {
      if (_musicianBus('main') == null) return null;
      for (final step in tile.actions) {
        final input = engine.strips.where((s) => s.key == step.strip).firstOrNull;
        if (input == null || !_actionInput(input, step)) return null;
      }
    }
    final strip = engine.strips.where((s) => s.key == tile.strip).firstOrNull;
    final mute = tile.control == MusicianControl.mute;
    final field = mute ? 'mute' : tile.mix == 'main' ? 'fader' : _routes[tile.mix]?.level;
    _InputScope? scope;
    if (tile.strip != null) {
      if (strip == null || field == null ||
          !_musicianSource(strip, tile.mix, mute: mute)) {
        return null;
      }
      scope = _inputScope(strip.ch, field);
      if (scope == null) return null;
      for (final member in scope.members) {
        if (member == strip.ch) continue;
        final partner = engine.strips.where((s) => s.ch == member).firstOrNull;
        if (partner == null || !_musicianSource(partner, tile.mix, mute: mute)) {
          return null;
        }
      }
      if (!shortcut && !isMixerStripVisible(strip)) return null;
    }
    return (
      owner: owner,
      bus: row.id,
      channel: strip?.ch,
      field: shortcut ? null : field,
      target: null,
      links: jsonEncode([
        scope?.members,
        scope?.fields,
        scope?.paired,
        scope?.generation,
        scope?.revision,
        _mixMembers(tile.mix),
      ]),
    );
  }
}
