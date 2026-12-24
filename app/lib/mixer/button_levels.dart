part of 'controller.dart';

/// A level that a button sets: the fader of a strip, or its send to one mix,
/// whatever mix the faders show.
class ButtonLevel {
  final MixerController _mixer;
  final MixerChannel strip;

  /// Null for the fader of the strip itself.
  final String? mix;
  const ButtonLevel._(this._mixer, this.strip, this.mix);

  AppStore get _store => _mixer.store;

  /// Null for the main strip.
  int? get _at => strip.master ? null : strip.channel;

  String? get mixName => mix == null
      ? null
      : _store.stripSends.where((send) => send.key == mix).firstOrNull?.name;

  /// Whether this device may move it.
  bool get open => switch (_at) {
    final at? => _store.stripLevelOpen(at, mix),
    null => !_store.controlLocked(-1, 'fader'),
  };

  /// Whether a finger could move it now.
  bool get ready => switch (_at) {
    final at? => _store.stripLevelReady(at, mix),
    null =>
      _store.masterControlKnown('fader') &&
          _store.mixerFaderIdentity(null) != null,
  };

  bool get confirmed => switch (_at) {
    final at? => _store.stripLevelConfirmed(at, mix),
    null => true,
  };

  /// Where the fader is. Not finite until the mixer has sent it.
  double get now => switch (_at) {
    final at? => _store.stripLevel(at, mix),
    null => ready ? _store.masterFaderNote.value : double.nan,
  };

  Listenable? get changes => switch (_at) {
    final at? => _store.stripLevelNote(at, mix),
    null => _store.masterFaderNote,
  };

  /// A mixer rounds a level to its own steps.
  static const _step = .005;
  static bool same(double a, double b) => (a - b).abs() <= _step;
  bool isAt(double db) => same(now, dbToPos(db));

  /// Whether the limit of this device lets it go up to [db].
  bool mayReach(double db) => mix != null || _store.faderMayReach(_at, db);

  /// Whether this device could put it back where it is now. A level at the
  /// limit itself counts, however it was rounded.
  bool get mayReturn => mayReach(faderDb(now) - .1);

  void setDb(double db) {
    final position = switch (_at) {
      final at? => _store.stripLevelPosition(at, mix, db),
      null => _store.mixerEntryPosition(null, db),
    };
    if (position != null) move(position);
  }

  int? get _fadeAt => mix != null ? null : _at ?? _store.masterFaderStrip;

  /// Whether it can take its time to a level on this mixer.
  bool get fades => switch (_fadeAt) {
    final at? => _store.levelFades(at),
    null => false,
  };

  /// Moves it to [db] in [seconds]. Returns why it did not arrive.
  Future<String?> fadeTo(
    double db,
    int seconds, {
    required Object owner,
  }) async {
    final at = _fadeAt;
    if (at == null) return 'Level unavailable';
    final position = switch (_at) {
      final at? => _store.stripLevelPosition(at, null, db),
      null => _store.mixerEntryPosition(null, db),
    };
    // Null when it is there already.
    return position == null
        ? null
        : _store.fadeStrip(at, position, seconds, owner: owner);
  }

  void move(double position) {
    if (!position.isFinite || !ready) return;
    final store = _store, at = _at;
    final session = store.connectionEpoch, access = store.levelAccessEpoch;
    final destination = store.mixerFaderDestination;
    bool current() =>
        !_mixer._disposed &&
        store.connectionEpoch == session &&
        store.levelAccessEpoch == access &&
        (at == null
            ? store.mixerFaderDestination == destination
            : store.engine.strips.any((s) => s.ch == at && s.key == strip.key));
    if (at == null) {
      store.setMasterFader(position, guard: current);
    } else {
      store.setStripLevel(at, mix, position, guard: current);
    }
  }
}

extension ButtonLevels on MixerController {
  /// The level that [action] sets, or why there is none.
  (ButtonLevel?, String?) buttonLevel(ButtonAction action) {
    final mix = action.mix;
    final (strip, reason) = buttonStrip(action.target, send: mix != null);
    if (strip == null) return (null, reason);
    final level = ButtonLevel._(this, strip, mix);
    final at = level._at;
    if (at == null) return (level, null);
    if (store.stripHasLevel(at, mix)) return (level, null);
    return (null, mix == null ? 'No fader here' : 'No such send here');
  }

  /// Sets the fader of [ch], as the faders show it now, to the level it has.
  /// Null when it has none.
  ButtonAction? levelAction(MixerChannel ch) {
    final mix = ch.master || !store.sendsOnFaders ? null : store.openSendMix;
    if (!ch.master && store.sendsOnFaders && mix == null) return null;
    final target = ch.master ? store.masterProcessingTarget : ch.key;
    final (level, _) = buttonLevel(
      ButtonAction(ButtonKind.level, target, ch.name, mix: mix),
    );
    final now = level?.now ?? double.nan;
    if (level == null || !level.open || !now.isFinite) return null;
    final db = faderDb(now);
    return ButtonAction(
      ButtonKind.level,
      target,
      [ch.name, ?level.mixName].join(' · '),
      mix: mix,
      level: db.isFinite ? double.parse(db.toStringAsFixed(1)) : db,
    );
  }
}
