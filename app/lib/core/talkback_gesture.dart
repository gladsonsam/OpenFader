import 'dart:async';

import 'destination_controls.dart';

/// Local preference, never a mixer mode parameter.
enum TalkbackModePreference { momentary, latch, auto }

/// Store-owned gesture state. No timers, transport queue, or unrelated restores.
/// https://mackie.com/img/file_resources/Master%20Fader_V5_1_RG.pdf p188:
/// Latch toggles; Momentary follows hold;
/// Auto uses a short tap as latch and a hold as momentary. The guide gives no
/// threshold. OpenFader deliberately uses 500ms, not claimed as native timing.
class TalkbackGestureController {
  static const autoHoldMilliseconds = 500;
  final int Function() session;
  final bool Function() sessionActive;
  final DestinationControlVm? Function() current;
  final bool Function(DestinationControlVm) isCurrent;
  final Future<DestinationEditResult> Function(DestinationControlVm, double)
      write;
  final int Function() nowMilliseconds;
  final void Function() changed;

  /// It was let go, or the connection was lost, and it can still be on.
  final void Function(DestinationControlVm row) mayStayOn;

  TalkbackGestureController(
      {required this.session,
      required this.sessionActive,
      required this.current,
      required this.isCurrent,
      required this.write,
      required this.nowMilliseconds,
      required this.changed,
      required this.mayStayOn});

  _TalkbackPress? _press;
  _TalkbackPress? _activation;
  DestinationControlVm? _owned;
  int? _ownedSession;
  bool _busy = false;
  int? _busySession;

  /// The finger that came down while a switch was on its way.
  _WaitingPress? _waiting;

  /// What to send after the switch that is on its way. Only the last wish
  /// counts, and none is left once that switch is answered.
  bool? _wish;
  bool _disposed = false;
  String? _error;
  bool get held => _press != null || _waiting != null;

  /// This device has it on, or is about to.
  bool get talks => held || _busy || _owned != null;
  bool get busy => _busy;
  String? get error => _error;
  bool get canPress {
    final row = current();
    return !_disposed &&
        sessionActive() &&
        !_busy &&
        !held &&
        row != null &&
        row.talkbackGesture &&
        row.revision != null &&
        row.generation != null &&
        row.authority == 'verified' &&
        (row.value == 0 || row.value == 1) &&
        row.allowsValue(0) &&
        row.allowsValue(1) &&
        isCurrent(row);
  }

  /// Also while a switch is on its way. The press then counts after it.
  bool get takesPress => canPress || _canWait;
  bool get _canWait =>
      !_disposed &&
      _busy &&
      !held &&
      sessionActive() &&
      _busySession == session();

  /// What the mixer has once everything asked for so far is sent.
  bool get _aim {
    final activation = _activation;
    return _wish ??
        (activation != null && !activation.stop && !activation.cancelled);
  }

  void _forget() {
    _waiting = null;
    _wish = null;
  }

  void _notify() {
    if (!_disposed) changed();
  }

  bool _matches(DestinationControlVm row) =>
      sessionActive() &&
      row.authority == 'verified' &&
      current() == row &&
      isCurrent(row);

  /// Called by the existing shell ticker and before each gesture. An observed
  /// peer transition (including ABA) forfeits ownership. Unreceived transitions
  /// and same-value peer writes cannot be attributed by this protocol.
  void poll() {
    if (_busy && (!sessionActive() || _busySession != session())) _forget();
    final press = _press;
    final owned = _owned;
    final activation = _activation;
    if ((!sessionActive() ||
            (press != null && press.session != session()) ||
            (activation != null && activation.session != session()) ||
            (owned != null && _ownedSession != session())) &&
        (press != null ||
            owned != null ||
            (activation != null && !activation.abandoned))) {
      if (press != null) {
        press.cancelled = true;
        press.stop = true;
        press.abandoned = true;
      }
      if (activation != null) activation.abandoned = true;
      final row = owned ?? activation?.initial;
      _press = null;
      _owned = null;
      if (row != null) mayStayOn(row);
      _error =
          'Connection lost. Talkback may still be on.';
      _notify();
    } else if (!_busy &&
        owned != null &&
        (_ownedSession != session() || !_matches(owned))) {
      _owned = null;
      _press?.cancelled = true;
      _press = null;
      _error =
          'Talkback was changed on the mixer.';
      _notify();
    }
  }

  void press(TalkbackModePreference mode, {int elapsedMilliseconds = 0}) {
    poll();
    if (_canWait) {
      final waiting = _waiting = _WaitingPress(
          nowMilliseconds() - elapsedMilliseconds, mode, _aim);
      if (waiting.talks) _wish = true;
      _notify();
      return;
    }
    if (!canPress) return;
    final row = current()!;
    _error = null;
    final press = _TalkbackPress(
        session(), nowMilliseconds() - elapsedMilliseconds, mode, row);
    _press = press;
    // Latch commits on a completed tap, so a cancelled tap never toggles.
    // Active peer talkback is not acquired just by touching the button.
    if (mode != TalkbackModePreference.latch && row.value == 0) {
      unawaited(_activate(press));
    }
    _notify();
  }

  void release() {
    if (_waiting != null) poll();
    if (_waiting case final waiting?) {
      _waiting = null;
      final shortTap =
          nowMilliseconds() - waiting.started < autoHoldMilliseconds;
      _wish = switch (waiting.mode) {
        TalkbackModePreference.momentary => false,
        TalkbackModePreference.latch => !waiting.on,
        TalkbackModePreference.auto => !waiting.on && shortTap,
      };
      _notify();
      return;
    }
    final press = _press;
    if (press == null) return;
    _press = null;
    if (press.session != session() || !sessionActive()) {
      press.abandoned = true;
      press.cancelled = true;
      press.stop = true;
      if (_owned ?? _activation?.initial case final row?) mayStayOn(row);
      _owned = null;
      _error =
          'Connection lost. Talkback may still be on.';
      _notify();
      return;
    }
    final shortTap = nowMilliseconds() - press.started < autoHoldMilliseconds;
    if (press.mode == TalkbackModePreference.latch ||
        (press.mode == TalkbackModePreference.auto &&
            shortTap &&
            press.initial.value == 1)) {
      // Explicit tap-to-OFF may stop the captured active value, including a
      // peer activation. Implicit release/cancel only stops our own receipt.
      if (!_busy && _matches(press.initial)) {
        if (press.initial.value == 0) {
          unawaited(_activate(press));
        } else {
          unawaited(_disable(press.initial, press.session));
        }
      } else {
        _error = 'Talkback changed. Try again.';
      }
    } else {
      press.stop = press.mode == TalkbackModePreference.momentary || !shortTap;
      if (press.stop && !_busy) unawaited(_stopOwned(press.session));
      // If ON is pending, _activate consumes this captured stop intent after
      // the exact independently verified receipt, even after pointer release.
    }
    _notify();
  }

  void tap(TalkbackModePreference mode) {
    if (!takesPress) return;
    press(mode);
    release();
  }

  /// Pointer cancel, route disposal, focus/app interruption, or mode change.
  /// A cancelled Auto short tap must not become a latched activation.
  void cancel() {
    final waiting = _waiting;
    _waiting = null;
    // Nothing that was not sent yet may switch it on after this.
    if (_wish == true ||
        waiting != null && waiting.mode != TalkbackModePreference.latch) {
      _wish = false;
    }
    if (waiting != null) _notify();
    final press = _press;
    if (press == null) return;
    _press = null;
    press.cancelled = true;
    press.stop = true;
    if (!_busy && press.mode != TalkbackModePreference.latch) {
      unawaited(_stopOwned(press.session));
    }
    _notify();
  }

  /// Leaving the page or the app: also ends a latched talkback of ours.
  void letGo() {
    cancel();
    _forget();
    _activation?.stop = true;
    if (!_busy && _owned != null) unawaited(_stopOwned(_ownedSession!));
  }

  Future<DestinationEditResult> _send(
      DestinationControlVm row, double value) async {
    try {
      return await write(row, value);
    } catch (_) {
      return DestinationEditResult(
          'Talkback could not be switched. Check the mixer.');
    }
  }

  Future<void> _activate(_TalkbackPress press) async {
    if (_busy || press.session != session() || !_matches(press.initial)) return;
    _busy = true;
    _busySession = press.session;
    _activation = press;
    _notify();
    final result = await _send(press.initial, 1);
    if (identical(_activation, press)) _activation = null;
    _busy = false;
    final receipt = result.applied;
    var applied = false;
    if (press.abandoned || press.session != session() || !sessionActive()) {
      if (identical(_press, press)) _press = null;
      _owned = null;
      _error =
          'Connection lost. Talkback may still be on.';
      mayStayOn(press.initial);
    } else if (result.error != null ||
        receipt == null ||
        receipt.target != press.initial.target ||
        receipt.id != press.initial.id ||
        receipt.epoch != press.initial.epoch ||
        receipt.generation != press.initial.generation ||
        receipt.revision == null ||
        receipt.revision == press.initial.revision ||
        receipt.value != 1 ||
        !_matches(receipt)) {
      if (identical(_press, press)) _press = null;
      _owned = null;
      _error = result.error ??
          'Talkback may be on. Check the mixer.';
      mayStayOn(press.initial);
    } else {
      _owned = receipt;
      _ownedSession = press.session;
      applied = true;
      final stop = switch (_wish) {
        final wish? => !wish,
        null => press.stop || press.cancelled,
      };
      _wish = null;
      // A finger that is down stays in line until it is off.
      stop
          ? await _stopOwned(press.session)
          : _takeOver(press.session, receipt, press.initial);
    }
    if (!applied) _forget();
    _notify();
  }

  /// The finger that waited holds the key from now on.
  void _takeOver(int session, DestinationControlVm row,
      [DestinationControlVm? before]) {
    final waiting = _waiting;
    if (waiting == null) return;
    _waiting = null;
    // One that talks now is released like the press that switched it on.
    _press = _TalkbackPress(session, waiting.started, waiting.mode,
        waiting.talks && before != null ? before : row);
  }

  Future<void> _stopOwned(int capturedSession) async {
    final owned = _owned;
    if (owned == null) return; // Never stop somebody else's held activation.
    if (capturedSession != session() ||
        _ownedSession != capturedSession ||
        !_matches(owned)) {
      _owned = null;
      _forget();
      _error =
          'Talkback may still be on. Check the mixer.';
      mayStayOn(owned);
      _notify();
      return;
    }
    await _disable(owned, capturedSession);
  }

  Future<void> _disable(
      DestinationControlVm captured, int capturedSession) async {
    if (_busy) return;
    if (capturedSession != session() || !_matches(captured)) {
      _owned = null;
      _forget();
      _error = 'Talkback may still be on. Check the mixer.';
      mayStayOn(captured);
      _notify();
      return;
    }
    _busy = true;
    _busySession = capturedSession;
    _owned = null; // A failed/uncertain OFF cannot retain enable ownership.
    _notify();
    final result = await _send(captured, 0);
    _busy = false;
    final receipt = result.applied;
    if (capturedSession != session() ||
        result.error != null ||
        receipt == null ||
        receipt.target != captured.target ||
        receipt.id != captured.id ||
        receipt.epoch != captured.epoch ||
        receipt.generation != captured.generation ||
        receipt.revision == null ||
        receipt.revision == captured.revision ||
        receipt.value != 0 ||
        !_matches(receipt)) {
      _forget();
      _error = result.error ??
          'Talkback may still be on. Check the mixer.';
      mayStayOn(captured);
    } else {
      final again = _wish == true && !_disposed;
      _wish = null;
      if (again) {
        final waiting = _waiting;
        final holds = waiting != null && waiting.talks;
        final press = _TalkbackPress(
            capturedSession,
            holds ? waiting.started : nowMilliseconds(),
            holds ? waiting.mode : TalkbackModePreference.latch,
            receipt);
        if (holds) {
          _waiting = null;
          _press = press;
        }
        unawaited(_activate(press));
      } else {
        _takeOver(capturedSession, receipt);
      }
    }
    _notify();
  }

  void dispose() {
    cancel();
    _disposed = true;
    // A pending ON may still finish: its captured cancel intent can only
    // clean up its exact receipt on the same session. It can never re-enable.
  }
}

class _WaitingPress {
  final int started;
  final TalkbackModePreference mode;

  /// Whether talkback was to be on without this press.
  final bool on;
  _WaitingPress(this.started, this.mode, this.on);

  /// Wants it on for as long as the finger is down.
  bool get talks =>
      mode == TalkbackModePreference.momentary ||
      mode == TalkbackModePreference.auto && !on;
}

class _TalkbackPress {
  final int session;
  final int started;
  final TalkbackModePreference mode;
  final DestinationControlVm initial;
  bool abandoned = false;
  bool cancelled = false;
  bool stop = false;
  _TalkbackPress(this.session, this.started, this.mode, this.initial);
}
