part of 'controller.dart';

/// Captures an exact tile, session, output, source and link membership. A
/// gesture cannot migrate to a different layout after the widget rebuilds.
class MusicianHandle implements LayerActionHandle {
  final MixerController _controller;
  final String _layer;
  final MusicianTile tile;
  final MusicianBinding _binding;
  final bool _midi;

  const MusicianHandle._(this._controller, this._layer, this.tile, this._binding, this._midi);

  // A duplicated layer can share its immutable tiles with the original.
  Object get revision => (_layer, tile, _binding);

  bool get _current =>
      !_controller._disposed &&
      _controller.activeLayer.id == _layer &&
      _controller._layoutBinding(tile, midi: _midi) == _binding;

  MixerChannel? get channel {
    if (_binding.channel == null) return null;
    for (final s in _controller.store.engine.strips) {
      if (s.ch == _binding.channel && s.key == tile.strip) {
        return _controller._channel(s);
      }
    }
    return null;
  }

  bool move(double position, {bool Function()? guard}) {
    if (_binding.target != null ||
        tile.control != MusicianControl.level ||
        !position.isFinite ||
        guard?.call() == false ||
        !_current) {
      return false;
    }
    final strip = channel;
    if (strip == null) return false;
    _controller._setLevel(
      strip,
      MixerFaderScale.toEngine(position),
      guard: () => _current && guard?.call() != false,
    );
    return true;
  }

  bool select() {
    if (_binding.target != null || !_current) return false;
    final strip = channel;
    if (strip == null) return false;
    _controller.selectFader(strip);
    return true;
  }

  bool press() {
    if (!_current || tile.actions.isNotEmpty) return false;
    switch (tile.control) {
      case MusicianControl.level:
        return select();
      case MusicianControl.mute:
        final strip = channel;
        if (strip == null) return false;
        _controller.toggleMute(strip, guard: () => _current);
        return true;
      case MusicianControl.shortcut:
        return _focus();
      case MusicianControl.strip ||
          MusicianControl.fader ||
          MusicianControl.group ||
          MusicianControl.meter ||
          MusicianControl.meters ||
          MusicianControl.eq ||
          MusicianControl.button:
        return false;
    }
  }

  /// The sheet owns this exact handle until it closes. Reviewing does not
  /// move local focus. Only a fully verified sequence can do that.
  @override
  Future<void> reviewActions(
    bool Function() visible,
    ValueChanged<LayerReview> update,
  ) async {
    if (tile.actions.isEmpty || !_current || !visible()) {
      update(
        const LayerReview(LayerStage.stopped, message: 'Control unavailable.'),
      );
      return;
    }
    _controller.midi.disarm();
    bool current() => visible() && _current;
    await _controller.store.reviewLayerActions(this, tile.actions, current, (
      review,
    ) {
      if (review.stage == LayerStage.verified && (!current() || !_focus())) {
        update(
          LayerReview(
            LayerStage.verified,
            rows: review.rows,
            message: 'Focus unavailable.',
          ),
        );
      } else {
        update(review);
      }
    });
  }

  @override
  Future<void> runActions(LayerReview reviewed) =>
      _controller.store.runLayerActions(this, reviewed);

  @override
  void cancelActions() => _controller.store.cancelLayerActions(this);

  bool _focus() {
    final store = _controller.store;
    final before = (
      store.musicianEndpoint,
      store.engine.session,
      store.engine.syncEpoch,
      store.controlAccessEpoch,
      store.engine.clientId,
    );
    store.selectBus(_binding.bus);
    final refreshed = _controller._layoutBinding(tile);
    if (refreshed == null ||
        _controller.activeLayer.id != _layer ||
        refreshed.bus != _binding.bus ||
        refreshed.channel != _binding.channel ||
        refreshed.links != _binding.links ||
        store.masterProcessingTarget != tile.mix ||
        before !=
            (
              store.musicianEndpoint,
              store.engine.session,
              store.engine.syncEpoch,
              store.controlAccessEpoch,
              store.engine.clientId,
            )) {
      return false;
    }
    if (tile.strip == null) return true;
    final strip = channel;
    if (strip == null ||
        !store.isMixerStripVisible(
          store.engine.strips.firstWhere((s) => s.ch == _binding.channel),
        )) {
      return false;
    }
    _controller.select(strip);
    return true;
  }
}

extension MusicianControls on MixerController {
  String? get layerEndpoint => _disposed ? null : store.musicianEndpoint;

  MusicianCatalog? layoutCatalog(Iterable<String> keys) =>
      _disposed ? null : store.musicianCatalog(keys.where((key) => !isSpace(key)));

  /// Whether this mixer has what [piece] shows. One it does not have is left
  /// out, also while another mix is open.
  bool hasPiece(MusicianTile piece) => pieceMissing(piece) == null;

  /// Why [piece] is left out here, or null.
  String? pieceMissing(MusicianTile piece) {
    const absent = 'Not on this mixer';
    if (piece.strip case final key?) {
      final strip = pieceStrip(key);
      if (strip == null) {
        return store.engine.strips.any((s) => s.key == key) &&
                !store.accessTargetAllowed(key)
            ? 'Limited for you'
            : absent;
      }
      final has = switch (piece.control) {
        MusicianControl.eq => hasProcessor(strip, ChannelTab.eq),
        MusicianControl.meter => store.groups.any(
          (group) => group.ladders.any((lane) => lane.ch == strip.channel),
        ),
        _ => true,
      };
      if (!has) return absent;
    }
    if (piece.control == MusicianControl.group) {
      return groupMembers(piece.members).isEmpty ? absent : null;
    }
    return piece.control.ofMix ? store.musicianMissing(piece) : null;
  }

  MusicianLayout? get musicianLayout {
    if (_disposed || !isCustomLayerActive) return null;
    return activeLayer.arrangementFor(store.musicianEndpoint);
  }

  MusicianBinding? _layoutBinding(MusicianTile tile, {bool midi = false}) {
    if (musicianLayout?.tiles.contains(tile) != true ||
        tile.actions.any(
          (step) => !activeLayer.channelKeys.contains(step.strip),
        ) ||
        (tile.strip != null && !activeLayer.channelKeys.contains(tile.strip))) {
      return null;
    }
    return store.musicianBinding(tile, midi: midi);
  }

  MusicianHandle? musicianHandle(MusicianTile tile, {bool midi = false}) {
    final binding = _layoutBinding(tile, midi: midi);
    return binding == null
        ? null
        : MusicianHandle._(this, activeLayer.id, tile, binding, midi);
  }

  Object? get musicianTargetsContext =>
      _disposed ? null : store.musicianTargetsContext;

  Future<void> inspectMusicianTargets() => store.inspectMusicianTargets();

  bool offersTarget(String strip, String mix) =>
      !_disposed && store.offersMusicianTarget(strip, mix);

  bool isMusicianTarget(MusicianTile tile) =>
      !_disposed && store.isMusicianTarget(tile);

  ValueListenable<MusicianTargetLevel?> targetNote(MusicianTile tile) =>
      store.musicianTargetNote(tile);

  String? targetUnavailable(MusicianTile tile) =>
      store.musicianTargetUnavailable(tile);

  bool loadsTarget(MusicianTile tile) => store.loadsMusicianTarget(tile);
  bool loadsLevel(MusicianTile tile) => store.musicianLevelLoading(tile);

  bool canRetryTarget(MusicianTile tile) => !store.hasMusicianTargetProfile(tile);

  MixerChannel? targetChannel(MusicianTile tile, double level) {
    final input = store.engine.strips.where((s) => s.key == tile.strip).singleOrNull;
    if (input == null || !activeLayer.channelKeys.contains(tile.strip)) return null;
    return _channel(input, selected: false, levelOverride: level,
        nameOverride: '${musicianStripName(input.key)}, ${musicianMixName(tile.mix)}');
  }

  MusicianTargetGesture? beginTarget(MusicianTile tile, bool Function() visible) {
    final layout = musicianLayout, layer = activeLayer.id;
    final owner = musicianTargetsContext, initialMix = musicianMix;
    if (owner == null || layout == null || !layout.tiles.contains(tile)) return null;
    bool current() =>
        !_disposed &&
        visible() &&
        owner == musicianTargetsContext &&
        (tile.mix != 'main' || initialMix == musicianMix && store.sendsOnFaders) &&
        activeLayer.id == layer &&
        identical(layout, musicianLayout) &&
        activeLayer.channelKeys.contains(tile.strip);
    if (!current()) return null;
    final move = store.beginMusicianTarget(tile, current);
    if (move != null) midi._pauseForTarget(tile);
    return move;
  }

  String musicianMixName(String key) => store.musicianMixName(key);
  String get musicianMix => store.masterProcessingTarget;

  String musicianStripName(String key) {
    final strip = store.engine.strips.where((s) => s.key == key).firstOrNull;
    return strip == null ? key : layerChannel(store.engine, strip).name;
  }
}
