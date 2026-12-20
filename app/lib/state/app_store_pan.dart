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
  bool held = false, observed = false, verified = false;
  double? sent, desired;
  double lastMove = 0, sentAt = 0;

  bool get active => identical(store._panMotions[ch], this);
  _LinkedEdit? read() =>
      store.sendsOnFaders ? null : store._linkedEdit(ch, 'pan', fields);

  void stop([String? notice]) {
    if (!active) return;
    store._panMotions.remove(ch);
    if (notice != null) store._reportControlNotice(notice);
    store._panNotes[ch]?.value = store.panOf(ch);
  }

  void changed() => stop('Pan changed. Adjust again.');

  MixerPanDrag? begin() {
    if (held || !active) return null;
    held = true;
    return (
      move: move,
      finish: (cancel) {
        held = false;
        if (cancel || sent == null) stop();
      },
    );
  }

  void move(double position) {
    if (!active || !held || !position.isFinite) return;
    desired = scale.value(position);
    lastMove = store._nowMs();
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
    if (type == 'error' && (member == null || member == ch)) {
      stop('Pan unconfirmed. Check the mixer.');
      return;
    }
    if (type == 'caps') {
      changed();
      return;
    }
    if (type == 'locks' ||
        type == 'link' ||
        type == 'destination_controls' ||
        type == 'param_invalidated' ||
        type == 'param' && event['field'] == 'link' ||
        type == 'params' &&
            (event['values'] as Map?)?.containsKey('link') == true) {
      if (read()?.scope != capture.scope) {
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

  void settle() {
    if (!active) return;
    final current = read();
    if (current == null || current.scope != capture.scope) {
      changed();
      return;
    }
    if (sent == null) {
      if (current.identity != capture.identity) changed();
      return;
    }
    final now = store._nowMs();
    if (now - sentAt >= ps.confirmTimeoutMs) {
      stop('Pan unconfirmed. Check the mixer.');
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
    if (now - lastMove > 320 && desired != current.observed) {
      stop('Pan response delayed. Adjust again.');
      return;
    }
    dispatch();
  }
}
