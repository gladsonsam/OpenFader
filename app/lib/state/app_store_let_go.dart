part of 'app_store.dart';

abstract interface class _AppStoreLetGoContract {
  void _pollLetGo(double now);
  bool get losingHost;
  bool get lastKnown;
  bool get mixerIdentified;
}

/// Something that lasted as long as it was held.
class _LetGo {
  final String notice;

  /// Whether the mixer still has it as it was held. Null while that is not
  /// known.
  final bool? Function() still;

  /// The mixer has not answered the last change.
  final bool Function() waiting;

  /// Which mixer it was. Null when no mixer has said that.
  final String? scope;

  /// The connection that [since] counts in.
  int session;

  /// Since when the mixer answers.
  double? since;

  /// The mixer was not there meanwhile, so what it has now counts.
  bool away = false;

  /// This is another connection than the one it was held in, which reads all.
  bool fresh = false;

  /// The mixer had it back once.
  bool back = false;

  _LetGo(this.notice, this.still, this.waiting, this.scope, this.session);
}

/// Follows what was held until the mixer has it back, and tells when it may
/// have stayed. Nothing is sent here.
mixin _AppStoreLetGo on _AppStoreContext {
  final _letGoes = <Object, _LetGo>{};

  /// The mixer that was connected last.
  String? _letGoScope;

  /// How long the mixer may take to confirm it.
  static const _answerMs = 3000.0;

  /// A new connection has read this value. It may not count at once.
  static const _readMs = 1000.0;

  /// After a silence everything is read again, which takes about this long. So
  /// does what a mixer may never report.
  static const _readAllMs = 10000.0;

  /// [control] is what was held. A newer hold of the same replaces it.
  void followLetGo(
    Object control, {
    required String notice,
    required bool? Function() still,
    bool Function()? waiting,
  }) => _letGoes[control] = _LetGo(
    notice,
    still,
    waiting ?? () => false,
    _letGoScope,
    engine.session,
  );

  /// It is held again, so the newer hold takes care of it.
  void forgetLetGo(Object control) => _letGoes.remove(control);

  @override
  void followSwitch(DestinationControlVm control, {bool Function()? again}) =>
      followLetGo(
        (control.target, control.id),
        notice:
            'Check ${control.talkbackGesture ? 'talkback' : 'key listen'}. '
            'It may still be on.',
        still: () {
          if (again?.call() == true) return false;
          final row = engine.destinationControls
              .where((r) => r.target == control.target && r.id == control.id)
              .firstOrNull;
          if (row == null || row.authority != 'verified') return null;
          return switch (row.value) {
            1 => true,
            0 => false,
            _ => null,
          };
        },
      );

  @override
  void _pollLetGo(double now) {
    if (engine.connected && mixerIdentified) _letGoScope = mixerScope;
    if (_letGoes.isEmpty) return;
    final answers =
        engine.connected &&
        !lastKnown &&
        !losingHost &&
        !engine.mixerSilent &&
        !engine.unread;
    final notices = <String>[];
    for (final MapEntry(key: control, value: held) in _letGoes.entries.toList()) {
      if (!answers) {
        held
          ..away = true
          ..since = null;
        continue;
      }
      if (held.scope != null && mixerIdentified && _letGoScope != held.scope) {
        // Another mixer.
        _letGoes.remove(control);
        continue;
      }
      if (engine.session != held.session) {
        held
          ..session = engine.session
          ..away = held.fresh = true
          ..since = null;
      }
      final waited = now - (held.since ??= now);
      final still = held.still();
      if (still == null &&
          (!engine.capsReady || engine.loadProgress?.finished == false)) {
        held.since = null;
        continue;
      }
      if (still == false && !held.waiting()) held.back = true;
      final done = switch (still) {
        // Somebody set it after it was back.
        true when held.back && !held.away => true,
        _ when held.fresh && still != null => waited >= _readMs,
        true => waited >= _answerMs,
        false => waited >= (held.away ? _readAllMs : _answerMs),
        null => held.back && !held.away || waited >= _readAllMs,
      };
      if (!done) continue;
      _letGoes.remove(control);
      if (still != false && !(held.back && !held.away)) {
        notices.add(held.notice);
      }
    }
    if (notices.isEmpty) return;
    _reportControlNotice(
      notices.length == 1
          ? notices.single
          : '${notices.first} ${notices.length - 1} more to check.',
    );
  }
}
