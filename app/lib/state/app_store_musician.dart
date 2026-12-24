part of 'app_store.dart';

typedef PieceBinding = ({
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
  bool isMusicianTarget(PagePiece tile) => _musicianTargets.candidate(tile);
  bool hasMusicianTargetProfile(PagePiece tile) => _musicianTargets.supports(tile);
  bool offersMusicianTarget(String strip, String mix) =>
      _musicianTargets.offers(strip, mix);
  bool loadsMusicianTarget(PagePiece tile) => _musicianTargets.loading(tile);
  String? musicianTargetUnavailable(PagePiece tile) =>
      _musicianTargets.unavailable(tile);
  ValueListenable<MusicianTargetLevel?> musicianTargetNote(PagePiece tile) =>
      _musicianTargets.note(tile);
  MusicianTargetGesture? beginMusicianTarget(
    PagePiece tile,
    bool Function() current,
  ) => _musicianTargets.begin(tile, current);

  LocalMidiEngine? get localMidi {
    final api = _api;
    return api is LocalMidiEngine && api.midiSupported ? api : null;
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
      busRows.where((r) => _musicianTarget(r) == key).firstOrNull?.name ??
      plainKey(key);

  MixerBusRow? _musicianBus(String key) {
    if (!_mixTargetAllowed(key)) return null;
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
      // A lock on the master only matters to who may move it.
      final hasStrip = engine.strips.any((s) => s.key == key);
      return !hasStrip || !accessTargetAllowed(key) || _mixMemberAvailable(key)
          ? row
          : null;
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

  bool _actionInput(Strip strip, LayerField field) {
    if (field == LayerField.pan) return false;
    return _musicianSource(strip, 'main', mute: field == LayerField.mute) &&
        _layerInputAvailable(strip, field);
  }

  PieceCatalog? pieceCatalog(Iterable<String> keys) {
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
    return PieceCatalog(
      endpoint: musicianEndpoint!,
      owner: owner,
      activeMix: _mixScope?.source,
      mixes: mixes,
      inspectActions: !engine.offers('layer_actions') ? null : () async {
        if (owner != _musicianOwner || _musicianBus('main') == null) {
          return const LayerActionMenu.disabled();
        }
        final menu = await inspectLayerActions({
          for (final strip in engine.strips)
            if (selected.contains(strip.key) &&
                (_actionInput(strip, LayerField.mute) ||
                    _actionInput(strip, LayerField.fader)))
              strip.key,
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

  bool _musicianMixOpen(String key) =>
      busRows.any((row) => row.id == _busId && _musicianTarget(row) == key);

  /// Why a piece of one mix is not on the mixer here, or null. What is only
  /// not read yet, or in use by someone else, is there.
  String? musicianMissing(PagePiece tile) {
    const absent = 'Not on this mixer', limited = 'Limited for you';
    if (!hasMusicianMix(tile.mix)) return absent;
    if (!_mixTargetAllowed(tile.mix)) return limited;
    final mutes = engine.clientPolicy?.allowsChannels != false;
    for (final step in tile.actions) {
      if (!engine.strips.any((s) => s.key == step.strip)) return absent;
      if (!accessTargetAllowed(step.strip) ||
          step.field == LayerField.mute && !mutes ||
          step.field == LayerField.fader &&
              engine.clientPolicy?.allowsFader(step.target.value) == false) {
        return limited;
      }
    }
    if (tile.control == PieceKind.shortcut) return null;
    if (tile.control == PieceKind.mute && !mutes) return limited;
    final level = tile.control == PieceKind.level;
    if (level &&
        tile.mix == 'main' &&
        engine.clientPolicy?.allowMainFaders == false) {
      return limited;
    }
    if (isMusicianTarget(tile)) {
      return _musicianTargets.missing(tile) ? absent : null;
    }
    return _musicianMixOpen(tile.mix)
        ? null
        : 'Only while its mix is open';
  }

  /// Whether the level of a piece in the open mix is still to be read.
  bool musicianLevelLoading(PagePiece tile) {
    final strip = engine.strips.where((s) => s.key == tile.strip).firstOrNull;
    final field = tile.control == PieceKind.mute
        ? 'mute'
        : tile.mix == 'main'
        ? 'fader'
        : _routes[tile.mix]?.level;
    return strip != null && field != null && !engine.valueKnown(strip.ch, field);
  }

  PieceBinding? pieceBinding(PagePiece tile) {
    final owner = _musicianOwner;
    if (owner == null || !tile.valid) return null;
    // Targeted touch gestures use a separate reviewed send, never _setLevel.
    if (isMusicianTarget(tile)) return null;
    final row = _musicianBus(tile.mix);
    final shortcut = tile.control == PieceKind.shortcut;
    if (row == null || !shortcut && row.id != _busId) return null;
    if (tile.actions.isNotEmpty) {
      if (_musicianBus('main') == null) return null;
      for (final step in tile.actions) {
        final input = engine.strips.where((s) => s.key == step.strip).firstOrNull;
        if (input == null ||
            !_actionInput(input, step.field) ||
            step.field == LayerField.fader &&
                engine.clientPolicy?.allowsFader(step.target.value) == false) {
          return null;
        }
      }
    }
    final strip = engine.strips.where((s) => s.key == tile.strip).firstOrNull;
    final mute = tile.control == PieceKind.mute;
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
