part of 'app_store.dart';

/// A continuous independent control can still be reset by a link change.
/// Pin the gesture to the observed strip, link and access scope. Only a
/// verified echo of our own write may advance its starting value.
class _StripPanMotion {
  _StripPanMotion(
    this.store,
    this.ch,
    this.key,
    this.scale,
    this.fields,
    this.capture,
  );
  final _AppStoreStrips store;
  final int ch;
  final String key;
  final MixerPanScale scale;
  final List<String> fields;
  _LinkedEdit capture;
  /// The finger that moves it.
  Object? _hand;
  bool observed = false, verified = false;
  double? sent, desired;
  double sentAt = 0;

  /// The step did not get through. The newest position goes out at this time.
  double? retryAt;
  int tries = 1;

  /// Whether a step that does not get through now is sent once more.
  bool get triesAgain => sent != null && tries < ps.moveTries;

  bool get held => _hand != null;

  bool get active => identical(store._panMotions[ch], this);
  _LinkedEdit? read() => store._linkedEdit(ch, 'pan', fields);

  void stop([String? notice]) {
    if (!active) return;
    store._panMotions.remove(ch);
    if (notice != null) store._reportControlNotice(notice);
    store._panNotes[ch]?.value = store.panOf(ch);
  }

  void changed() => stop('Pan changed. Adjust again.');

  MixerPanDrag? begin() {
    if (held || !active) return null;
    final hand = _hand = Object();
    return (
      move: (position) {
        if (identical(_hand, hand)) move(position);
      },
      finish: (cancel) {
        if (!identical(_hand, hand)) return;
        _hand = null;
        if (cancel || sent == null) stop();
      },
    );
  }

  /// The page or the mix changes. The finger lets go, and the last position
  /// still goes to the pan of this strip.
  void leave() {
    _hand = null;
    if (sent == null) stop();
  }

  void move(double position) {
    if (!active || !held || !position.isFinite) return;
    desired = scale.value(position);
    if (sent == null) dispatch();
    if (active) store.panNoteOf(ch).value = scale.position(desired!);
  }

  void dispatch() {
    final current = read();
    if (current == null || current.identity != capture.identity) {
      changed();
      return;
    }
    final value = desired;
    if (value == null || current.observed == value) {
      if (!held) stop();
      return;
    }
    sent = value;
    observed = verified = false;
    sentAt = store._nowMs();
    unawaited(
      store
          ._command(
            store._clientId,
            Cmds.paramGuarded(ch, 'pan', value, current.expected),
          )
          .catchError((Object error) {
            stop('Pan unavailable. Check the connection.');
          }),
    );
  }

  void observe(Map<String, dynamic> event) {
    final type = event['type'], member = event['ch'];
    if (type == 'error' && (member == null || member == ch) ||
        type == 'edit_not_sent' && member == ch && event['field'] == 'pan') {
      if (event['locked_by'] != null || !triesAgain) {
        stop('Pan unconfirmed. Check the mixer.');
      } else {
        retryAt ??= store._nowMs() + ps.moveRetryMs * tries;
      }
      return;
    }
    if (type == 'caps') {
      changed();
      return;
    }
    if (type == 'locks' ||
        type == 'link' ||
        type == 'destination_controls' ||
        type == 'destination_changes' ||
        type == 'param_invalidated' ||
        type == 'param' && event['field'] == 'link' ||
        type == 'params' &&
            (event['values'] as Map?)?.containsKey('link') == true) {
      // A reading that is missing for a moment does not end the drag.
      final now = read();
      if (now == null ? sent == null : now.scope != capture.scope) {
        changed();
        return;
      }
    }
    if (member != ch) return;
    final value = type == 'param' && event['field'] == 'pan'
        ? event['value']
        : type == 'params'
        ? ((event['values'] as Map?)?['pan'])
        : null;
    if (value == null) return;
    final writer = store.engine.clientId.isEmpty
        ? store._clientId
        : store.engine.clientId;
    if (event['by'] != null && event['by'] != writer) {
      changed();
    } else if (sent != null && value == sent) {
      observed = true;
      if (type == 'param' &&
          event['by'] == writer &&
          event['key'] == key &&
          event['authority'] == 'verified') {
        verified = true;
      }
    } else if (observed || value != capture.observed) {
      changed();
    }
  }

  /// Whether nothing but the pan differs from what the drag knew, and the pan
  /// is where it was or where the last step put it.
  bool _ours(_LinkedEdit now) =>
      now.rows.length == capture.rows.length &&
      now.rows.entries.every((row) {
        final had = capture.rows[row.key];
        return had != null &&
            row.value.length == had.length &&
            row.value.entries.every(
              (item) =>
                  item.value == had[item.key] ||
                  item.key == 'pan' && item.value == sent,
            );
      });

  void settle() {
    if (!active) return;
    final current = read();
    if (current == null
        ? sent == null
        : current.scope != capture.scope) {
      changed();
      return;
    }
    if (sent == null) {
      if (current!.identity != capture.identity) changed();
      return;
    }
    final now = store._nowMs();
    if (now - sentAt >= _LinkedMotion._answerMs) {
      stop('Pan unconfirmed. Check the mixer.');
      return;
    }
    if (current == null) return;
    if (retryAt case final at?) {
      if (now < at) return;
      if (!_ours(current)) {
        changed();
        return;
      }
      retryAt = null;
      tries++;
      capture = current;
      observed = verified = false;
      sent = null;
      dispatch();
      return;
    }
    if (!verified) return;
    if (current.observed != sent) {
      changed();
      return;
    }
    capture = current;
    observed = verified = false;
    sent = null;
    tries = 1;
    // The position where the finger let go is sent, however late.
    dispatch();
  }
}
