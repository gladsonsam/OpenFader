part of 'app_store.dart';

abstract interface class _AppStoreLevelFadesContract {
  void _receiveLevelFade(Map<String, dynamic> frame);
  void _pollLevelFades(double now);

  /// With [stop] the mixer connection is told as well, and the faders stay
  /// where they are.
  void _interruptLevelFades(String reason, {bool stop = false});
  bool _levelFadeAllowed(Map command);
}

/// One fader on its way. The engine moves it.
class _LevelFade {
  /// What started it, and what can end it.
  final Object owner, scope;
  final String client, id, key, payload;
  final double deadline;
  final done = Completer<String?>();
  bool stopSent = false;

  _LevelFade({
    required this.owner,
    required this.scope,
    required this.client,
    required this.id,
    required this.key,
    required this.payload,
    required this.deadline,
  });
}

mixin _AppStoreLevelFades on _AppStoreContext {
  final _levelFades = <_LevelFade>[];
  int _levelFadeSequence = 0;

  Object? get _levelFadeScope => !engine.connected || engine.syncEpoch == null
      ? null
      : (
          _clientId,
          engine.clientId,
          engine.driver,
          engine.session,
          engine.syncEpoch,
        );

  /// Returns why it did not arrive.
  Future<String?> _startLevelFade(
    Object owner,
    String key,
    double level,
    int seconds,
  ) {
    final scope = _levelFadeScope;
    if (scope == null) return Future.value('Level unavailable');
    final id =
        'fade-${DateTime.now().microsecondsSinceEpoch}-${++_levelFadeSequence}';
    final fade = _LevelFade(
      owner: owner,
      scope: scope,
      client: _clientId,
      id: id,
      key: key,
      payload: jsonEncode({
        'cmd': 'level_fade',
        'request_id': id,
        'driver': engine.driver,
        'epoch': engine.syncEpoch,
        'key': key,
        'level': level,
        'fade_ms': seconds * 1000,
      }),
      deadline: _nowMs() + seconds * 1000 + 15000,
    );
    _levelFades.add(fade);
    unawaited(
      _command(fade.client, fade.payload).catchError((Object error) {
        _endLevelFade(
          fade,
          error is StateError ? error.message : 'The fade was not sent',
        );
      }),
    );
    return fade.done.future;
  }

  void _endLevelFade(_LevelFade fade, String? problem) {
    if (_levelFades.remove(fade)) fade.done.complete(problem);
  }

  /// Ends what [owner] started, where the faders are now. False when nothing
  /// of it is on its way.
  bool stopLevelFade(Object owner) {
    final fades = [
      for (final fade in _levelFades)
        if (fade.owner == owner) fade,
    ];
    fades.forEach(_sendLevelStop);
    return fades.isNotEmpty;
  }

  // Ends a move and never starts one, so it also goes out while the access
  // changes.
  void _sendLevelStop(_LevelFade fade) {
    if (fade.stopSent || fade.scope != _levelFadeScope) return;
    fade.stopSent = true;
    unawaited(
      Future<void>.sync(
        () => _api.cmd(
          fade.client,
          jsonEncode({
            'cmd': 'level_fade',
            'request_id': '${fade.id}-stop',
            'driver': engine.driver,
            'epoch': engine.syncEpoch,
            'key': fade.key,
          }),
        ),
      ).catchError((Object _) {
        // It can be stopped once more.
        fade.stopSent = false;
      }),
    );
  }

  @override
  bool _levelFadeAllowed(Map command) {
    final ch = engine.strips
        .where((strip) => strip.key == command['key'])
        .firstOrNull
        ?.ch;
    return ch != null &&
        _levelFades.any((fade) => fade.id == command['request_id']) &&
        _accessParamAllowed(ch, 'fader', command: {'value': command['level']});
  }

  @override
  void _interruptLevelFades(String reason, {bool stop = false}) {
    for (final fade in [..._levelFades]) {
      if (stop) _sendLevelStop(fade);
      _endLevelFade(fade, reason);
    }
  }

  @override
  void _receiveLevelFade(Map<String, dynamic> frame) {
    final fade = _levelFades
        .where((fade) => fade.id == frame['request_id'])
        .firstOrNull;
    if (fade == null) return;
    final message = frame['message'];
    _endLevelFade(fade, switch (frame['status']) {
      'arrived' => null,
      'taken' => fade.stopSent ? levelFadeStopped : levelFadeMoved,
      _ => message is String ? message : 'The fade ended. Check the level',
    });
  }

  @override
  void _pollLevelFades(double now) {
    if (_levelFades.isEmpty) return;
    final scope = _levelFadeScope;
    for (final fade in [..._levelFades]) {
      if (fade.scope != scope) {
        _endLevelFade(fade, 'The connection changed. Check the level');
      } else if (now >= fade.deadline) {
        _endLevelFade(fade, 'The mixer did not answer. Check the level');
      }
    }
  }
}

extension LevelFades on AppStore {
  /// The master of the open mix, where the mixer has it as a strip.
  int? get masterFaderStrip => _stripMix ? _mixMaster?.ch : null;

  /// Whether the fader of [ch] can take its time to a level here.
  bool levelFades(int ch) {
    final key = engine.strips.where((strip) => strip.ch == ch).firstOrNull?.key;
    final route = _routes[key];
    return key != null &&
        engine.functions?.contains('level_fade') == true &&
        !engine.prepared &&
        stripLevelOpen(ch, null) &&
        engine.outputRelationshipsValid &&
        _paramOutputContext(ch, 'fader')?.relationship == null &&
        !(route != null && route.master == key && route.reviewed);
  }

  /// Moves the fader of [ch] to [position] in [seconds], with the same limits
  /// as a finger. Returns why it did not arrive.
  Future<String?> fadeStrip(
    int ch,
    double position,
    int seconds, {
    required Object owner,
  }) async {
    final scope = _inputScope(ch, 'fader');
    if (scope == null || !position.isFinite || !stripLevelReady(ch, null)) {
      return 'Level unavailable';
    }
    var level = _uiFaderToProtocol(position.clamp(0.0, 1.0));
    final policy = engine.clientPolicy;
    if (policy != null && !policy.allowsFader(level)) {
      // Stop at the limit. A level already above it must not drop to it.
      if (!policy.allowsFader(_uiFaderToProtocol(faderOf(ch).value))) {
        return 'Limited on this device';
      }
      level = policy.maxFader;
    }
    final members = {ch, if (!scope.native) ...scope.members};
    final keys = [
      for (final strip in engine.strips)
        if (members.contains(strip.ch)) strip.key,
    ];
    if (keys.length != members.length) return 'Level unavailable';
    // A move that still waits would end the fade.
    sendWaitingEdits();
    // Client-managed pairs require one command per channel.
    final ends = await Future.wait([
      for (final key in keys) _startLevelFade(owner, key, level, seconds),
    ]);
    return ends.nonNulls.firstOrNull;
  }
}
