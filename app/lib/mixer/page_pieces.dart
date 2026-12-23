part of 'controller.dart';

/// Captures an exact tile, session, output, source and link membership. A
/// gesture cannot migrate to a different layout after the widget rebuilds.
class PieceHandle implements LayerActionHandle {
  final MixerController _controller;
  final String _layer;
  final PagePiece tile;
  final PieceBinding _binding;

  const PieceHandle._(this._controller, this._layer, this.tile, this._binding);

  // A duplicated layer can share its immutable tiles with the original.
  Object get revision => (_layer, tile, _binding);

  bool get _current =>
      !_controller._disposed &&
      _controller.activeLayer.id == _layer &&
      _controller._layoutBinding(tile) == _binding;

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
        tile.control != PieceKind.level ||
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
      case PieceKind.level:
        return select();
      case PieceKind.mute:
        final strip = channel;
        if (strip == null) return false;
        _controller.toggleMute(strip, guard: () => _current);
        return true;
      case PieceKind.shortcut:
        return _focus();
      case PieceKind.strip ||
          PieceKind.fader ||
          PieceKind.group ||
          PieceKind.meter ||
          PieceKind.meters ||
          PieceKind.eq ||
          PieceKind.button:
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
    _controller.midi.release();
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

extension PagePieces on MixerController {
  String? get layerEndpoint => _disposed ? null : store.musicianEndpoint;

  /// The mixes of [keys], or of every channel.
  PieceCatalog? layoutCatalog([Iterable<String>? keys]) => _disposed
      ? null
      : store.pieceCatalog([
          for (final key in keys ?? this.layerChannels.map((option) => option.key))
            if (!isSpace(key)) key,
        ]);

  /// Whether this mixer has what [piece] shows. One it does not have is left
  /// out, also while another mix is open.
  bool hasPiece(PagePiece piece) => pieceMissing(piece) == null;

  /// Why [piece] is left out here, or null.
  String? pieceMissing(PagePiece piece) {
    const absent = 'Not on this mixer';
    if (piece.strip case final key?) {
      final strip = _pieceStrip(key);
      if (strip == null) {
        return store.engine.strips.any((s) => s.key == key) &&
                !store.accessTargetAllowed(key)
            ? 'Limited for you'
            : absent;
      }
      final has = switch (piece.control) {
        PieceKind.eq => store.stripHasProcessor(strip.ch, ChannelTab.eq),
        PieceKind.meter =>
          store.engine.hasMeter(strip.ch) &&
              store.groups.any(
                (group) =>
                    group.ladders.any((lane) => lane.ch == strip.ch),
              ),
        _ => true,
      };
      if (!has) return absent;
    }
    if (piece.control == PieceKind.group) {
      return piece.members.every((key) => _pieceStrip(key) == null)
          ? absent
          : null;
    }
    return piece.control.ofMix ? store.musicianMissing(piece) : null;
  }

  /// The open page as this window shows it, or in an edit the chosen size.
  PageLayout? get pageLayout {
    if (_disposed || !isCustomLayerActive) return null;
    final page = activeLayer.arrangementFor(store.musicianEndpoint);
    var fit = pageFit;
    if (page == null || fit == null) return page;
    if (edit.active) fit = fit.on(edit.size);
    // Worked out once for a page and a size, never while a fader moves.
    final last = _fitted;
    if (last != null && identical(last.from, page) && last.fit == fit) {
      return last.page;
    }
    final fitted = fit.show(page);
    _fitted = (from: page, fit: fit, page: fitted);
    return fitted;
  }

  PieceBinding? _layoutBinding(PagePiece tile) {
    if (pageLayout?.tiles.contains(tile) != true) return null;
    return store.pieceBinding(tile);
  }

  PieceHandle? pieceHandle(PagePiece tile) {
    final binding = _layoutBinding(tile);
    return binding == null
        ? null
        : PieceHandle._(this, activeLayer.id, tile, binding);
  }

  Object? get musicianTargetsContext =>
      _disposed ? null : store.musicianTargetsContext;

  Future<void> inspectMusicianTargets() => store.inspectMusicianTargets();

  bool offersTarget(String strip, String mix) =>
      !_disposed && store.offersMusicianTarget(strip, mix);

  bool isMusicianTarget(PagePiece tile) =>
      !_disposed && store.isMusicianTarget(tile);

  ValueListenable<MusicianTargetLevel?> targetNote(PagePiece tile) =>
      store.musicianTargetNote(tile);

  String? targetUnavailable(PagePiece tile) =>
      store.musicianTargetUnavailable(tile);

  bool loadsTarget(PagePiece tile) => store.loadsMusicianTarget(tile);
  bool loadsLevel(PagePiece tile) => store.musicianLevelLoading(tile);

  bool canRetryTarget(PagePiece tile) => !store.hasMusicianTargetProfile(tile);

  MixerChannel? targetChannel(PagePiece tile, double level) {
    final input = store.engine.strips.where((s) => s.key == tile.strip).singleOrNull;
    if (input == null || pageLayout?.strips.contains(tile.strip) != true) return null;
    return _channel(input, selected: false, levelOverride: level,
        nameOverride: '${musicianStripName(input.key)}, ${musicianMixName(tile.mix)}');
  }

  MusicianTargetGesture? beginTarget(PagePiece tile, bool Function() visible) {
    final layout = pageLayout, layer = activeLayer.id;
    final owner = musicianTargetsContext, initialMix = musicianMix;
    if (owner == null || layout == null || !layout.tiles.contains(tile)) return null;
    bool current() =>
        !_disposed &&
        visible() &&
        owner == musicianTargetsContext &&
        (tile.mix != 'main' || initialMix == musicianMix && store.sendsOnFaders) &&
        activeLayer.id == layer &&
        identical(layout, pageLayout);
    if (!current()) return null;
    final move = store.beginMusicianTarget(tile, current);
    return move;
  }

  String musicianMixName(String key) => store.musicianMixName(key);
  String get musicianMix => store.masterProcessingTarget;

  String musicianStripName(String key) {
    final strip = store.engine.strips.where((s) => s.key == key).firstOrNull;
    return strip == null ? key : layerChannel(store.engine, strip).name;
  }
}
