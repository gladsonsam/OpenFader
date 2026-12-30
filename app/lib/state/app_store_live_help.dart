part of 'app_store.dart';

abstract interface class _AppStoreLiveHelpContract {
  /// Somebody listens to an analyzer without a page that draws it.
  bool get _liveListens;
}

/// What live help needs to know of the mixer, and nothing else of it.
mixin _AppStoreLiveHelp on _AppStoreContext {
  static final _mainName = RegExp(r'^main\b', caseSensitive: false);

  @override
  bool _liveListens = false;

  void listenLive(bool on) => _liveListens = on;

  /// Inputs with a level that no mute and no fader changes.
  List<Strip> get liveStrips => !engine.connected || !engine.capsReady
      ? const []
      : [
          for (final strip in engine.strips)
            if (engine.metersInput(strip.ch) &&
                engine.hasMeter(strip.ch) &&
                engine.hasConnector(strip.ch) &&
                accessTargetAllowed(strip.key))
              strip,
        ];

  /// Whether this mixer tells enough for it.
  bool get liveHelpOffered =>
      engine.clientPolicy?.role != 'musician' && liveStrips.isNotEmpty;

  LiveRole liveRoleOf(Strip strip) {
    final target = captureNameTarget(strip.ch);
    final icon = target == null
        ? null
        : resolveChannelIcon(target).selection.id;
    return LiveRole.of(
      name: engine.givenName(strip),
      icon: icon,
      iconCategory: openFaderIcon(icon)?.category,
    );
  }

  /// By its own key or by a group. Null while it is not known.
  bool? liveMuteOf(Strip strip) {
    if (!engine.valueKnown(strip.ch, 'mute')) return null;
    return _stripMuteValue(strip.ch, strip.muted) ||
        controlGroupNoteOf(strip.ch).value.mutedBy != null;
  }

  /// With the faders of its groups. Null while one of them is not known.
  double? liveFaderOf(Strip strip) {
    final toDb = lawForDriver(
      mixerProviderPolicy(engine.driver).controlGroupLaw ?? engine.driver,
    )?.toDb;
    double? level(int ch, double fader) =>
        toDb != null && engine.valueKnown(ch, 'fader')
        ? toDb(_stripFaderValue(ch, fader))
        : null;
    var db = level(strip.ch, strip.fader);
    if (db == null) return null;
    for (final group in engine.strips) {
      final field = _dcaField(engine, group.ch);
      if (field == null || !_stripParamApplies(strip.ch, field)) continue;
      if (!engine.valueKnown(strip.ch, field)) return null;
      if (engine.params[strip.ch]?[field] != true) continue;
      final more = level(group.ch, group.fader);
      if (more == null) return null;
      db = db! + more;
    }
    return db;
  }

  Strip? get _liveMain =>
      engine.strips.where((s) => s.key == _primaryMainTarget).firstOrNull;

  String get liveMainTarget => _primaryMainTarget;

  /// Nobody hears the main mix, so nothing about it matters now.
  bool get liveMainMuted => switch (_liveMain) {
    final main? when engine.valueKnown(main.ch, 'mute') => _stripMuteValue(
      main.ch,
      main.muted,
    ),
    _ => engine.mainMuted ?? false,
  };

  /// Null where the mixer does not measure it.
  double? get liveMainDb {
    final meter = engine.outputMeter(_primaryMainTarget);
    return meter.available && !meter.inferred && meter.peak > 0
        ? _linToDb(meter.peak)
        : null;
  }

  /// A new picture of an analyzer that belongs to one channel or to the main
  /// mix. Then [ch] is null.
  ({int? ch, AudioSpectrumFrame frame})? get liveSpectrum {
    final frame = _audioSpectrum.value;
    if (frame == null ||
        frame.ch == null && !_mainName.hasMatch(frame.source)) {
      return null;
    }
    final ch = frame.ch == _liveMain?.ch ? null : frame.ch;
    return (ch: ch, frame: frame);
  }
}
