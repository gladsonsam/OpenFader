part of 'app_store.dart';

// A send granted to an individual source can require a live route proof.
// Keep one write in flight per control. A drag replaces the pending value,
// never queues a series of mixer writes that can outlive the gesture.
class _SendEdit {
  final int ch, session, access;
  final String field, source;
  final ps.PendingEdit sent;
  final _SendRoute? route;
  bool Function()? guard;
  bool delivered = false;
  Object? verified;

  /// What the mixer had before, when this left, and how often it was tried.
  final Object? before;
  final double leftAt;
  final int tries;

  /// It did not get through. The newest value goes out at this time.
  double? retryAt;

  /// What to say when it stays that way.
  String? missed;

  /// Only a drag goes out again. A switch that waited does not change the
  /// sound later on.
  bool get moves => _AppStorePoll._sendHotField.hasMatch(field);
  double get lateMs => (moves ? ps.lateMoveMs : ps.confirmTimeoutMs).toDouble();
  _SendEdit(
    this.ch,
    this.field,
    this.source,
    this.session,
    this.access,
    this.sent,
    this.route,
    this.guard, {
    required this.before,
    required this.leftAt,
    this.tries = 1,
  });
}

abstract interface class _AppStoreSendEditsContract {
  void _reportControlNotice(String message);
  bool _queueScopedSend(int ch, String field, Object value,
      {bool Function()? guard});
  bool _observeScopedSend(Map<String, dynamic> frame);
  EditNotSent? _observeNotSent(Map<String, dynamic> frame);
  void _pollScopedSends();
  void _interruptScopedSends([String? reason]);
  void _dropScopedSends();
}

/// An edit that was dropped because the mixer did not answer. The control
/// already shows the last value the mixer had.
class EditNotSent {
  /// The engine command, for example `fader` or `mute`.
  final String command;
  final int? channel;
  final String? field;

  /// It left just as the mixer went silent, so it may have arrived.
  final bool uncertain;

  const EditNotSent({
    required this.command,
    this.channel,
    this.field,
    this.uncertain = false,
  });

  String get message => uncertain
      ? 'The mixer did not answer. Check your last change.'
      : 'The mixer did not answer. Your last change was not sent.';
}

mixin _AppStoreSendEdits on _AppStoreContext {
  final _sendEdits = <String, _SendEdit>{};
  final _sendNotice = ValueNotifier<String?>(null);
  ValueListenable<String?> get sendNotice => _sendNotice;
  double _noticeUntil = 0;
  int? _sendErrorRevision;

  /// A lost connection. Stays until the mixer answers again.
  String get mixerBanner =>
      _transportError.isEmpty ? '' : plainError(_transportError);

  int get errorRevision => _errorRevision;

  /// What the mixer said about the last edit it refused. Empty while it is
  /// disconnected, and for a send, which has its own notice.
  String get controlError =>
      !engine.connected || _sendErrorRevision == _errorRevision
          ? ''
          : engine.error;

  Map<String, Object> _sendCommand(_SendEdit edit) => {
    'cmd': 'param_guarded',
    'ch': edit.ch,
    'key': edit.source,
    'field': edit.field,
    'value': edit.sent.value,
    'expect': {
      edit.field: engine.params[edit.ch]?[edit.field],
      if (edit.route case final route?) ...{
        'epoch': route.epoch.toString(),
        'mode': jsonEncode([
          route.from, route.to, route.generation,
          route.sourceRevision, route.targetRevision, route.assignmentRevision,
        ]),
      },
    },
  };

  @override
  void _reportControlNotice(String message) {
    _noticeUntil = _nowMs() + 4000;
    _sendNotice.value = message;
  }

  @override
  bool _queueScopedSend(int ch, String field, Object value,
      {bool Function()? guard}) {
    if (!field.startsWith('send')) return false;
    final source = _explicitStripScope(ch, field);
    if (source == null) return false;
    final key = ps.pendingKey(ch, field);
    final scope = _inputScope(ch, field);
    final current = _sendEdits[key];
    if (scope == null || guard?.call() == false ||
        current != null && (current.route != scope.route || current.guard?.call() == false)) {
      _finishSend(key);
      _reportControlNotice('That send was changed elsewhere. This is its value now.');
      return true;
    }
    final pending = ps.PendingEdit(value: value, atMs: _nowMs(), held: true);
    final edit = _SendEdit(
      ch,
      field,
      source,
      engine.session,
      controlAccessEpoch,
      pending,
      scope.route,
      guard,
      before: engine.params[ch]?[field],
      leftAt: _nowMs(),
    );
    if (!_accessParamAllowed(ch, field, command: _sendCommand(edit))) {
      _reportControlNotice('In Insert mode this send can only go down.');
      return true;
    }
    _maps.pending[key] = pending;
    if (current == null) {
      _dispatchSend(key, edit);
    } else {
      current.guard = guard;
    }
    return true;
  }

  void _dispatchSend(String key, _SendEdit edit) {
    _sendEdits[key] = edit;
    unawaited(
      _command(_clientId, jsonEncode(_sendCommand(edit))).then<void>(
        (_) {
          edit.delivered = true;
        },
        onError: (Object error) {
          if (!identical(_sendEdits[key], edit)) return;
          _finishSend(key, 'That send did not change. Check your access and the connection.');
        },
      ),
    );
  }

  void _sendAgain(String key, _SendEdit edit, ps.PendingEdit value, int tries) =>
      _dispatchSend(
        key,
        _SendEdit(
          edit.ch,
          edit.field,
          edit.source,
          edit.session,
          edit.access,
          value,
          edit.route,
          edit.guard,
          before: engine.params[edit.ch]?[edit.field],
          leftAt: _nowMs(),
          tries: tries,
        ),
      );

  /// A step did not get through. The newest value of a drag still goes out,
  /// once the mixer shows that nobody else changed the send. A switch only
  /// waits for what the mixer has.
  void _missSend(String key, _SendEdit edit, String error) {
    if (edit.retryAt != null) return;
    final pending = _maps.pending[key];
    if (pending == null ||
        edit.tries >= ps.moveTries ||
        _nowMs() - pending.atMs > edit.lateMs) {
      _finishSend(key, error);
    } else {
      edit.missed = error;
      edit.retryAt = _nowMs() + ps.moveRetryMs * edit.tries;
    }
  }

  void _finishSend(String key, [String? error]) {
    final edit = _sendEdits.remove(key);
    if (edit == null) return;
    _maps.pending.remove(key);
    _invalidateDerived();
    if (error != null) _reportControlNotice(error);
    _syncControlNotes();
    if (!edit.moves) notifyListeners();
  }

  @override
  void _interruptScopedSends([String? reason]) {
    if (reason == null) {
      _dropScopedSends();
      _sendNotice.value = null;
      return;
    }
    for (final key in _sendEdits.keys.toList()) {
      _finishSend(key, reason);
    }
  }

  @override
  void _dropScopedSends() {
    for (final key in _sendEdits.keys) {
      _maps.pending.remove(key);
    }
    _sendEdits.clear();
  }

  /// Put the control back and say that its last change was not sent. A drag of
  /// a send or a pan tries again first.
  @override
  EditNotSent? _observeNotSent(Map<String, dynamic> frame) {
    if (frame['type'] != 'edit_not_sent') return null;
    final edit = EditNotSent(
      command: frame['cmd'] as String? ?? '',
      channel: (frame['ch'] as num?)?.toInt(),
      field: frame['field'] as String?,
      uncertain: frame['uncertain'] == true,
    );
    final ch = edit.channel, field = edit.field;
    if (ch != null && field != null) {
      final key = ps.pendingKey(ch, field);
      final send = _sendEdits[key];
      if (send != null && send.moves) {
        _missSend(key, send, edit.message);
        return _sendEdits.containsKey(key) ? null : edit;
      }
      _finishSend(key);
      _maps.pending.remove(key);
      _invalidateDerived();
      if (field == 'pan' && _panMotions[ch]?.triesAgain == true) return null;
    }
    if (_retryLinkedEdit(frame)) return null;
    _reportControlNotice(edit.message);
    return edit;
  }

  @override
  bool _observeScopedSend(Map<String, dynamic> frame) {
    final ch = frame['ch'];
    if (frame['type'] == 'error') {
      for (final entry in _sendEdits.entries.toList()) {
        if (ch == null || ch == entry.value.ch) {
          _sendErrorRevision = _errorRevision;
          final error =
              plainMessage(frame['message'] as String? ?? 'Send unavailable');
          if (frame['locked_by'] != null) {
            _finishSend(entry.key, error);
          } else {
            _missSend(entry.key, entry.value, error);
          }
        }
      }
      return false;
    }
    final field = frame['field'];
    if (frame['type'] != 'param' ||
        ch is! int ||
        field is! String ||
        !field.startsWith('send')) {
      return false;
    }
    final key = ps.pendingKey(ch, field);
    final edit = _sendEdits[key];
    final writer = engine.clientId.isEmpty ? _clientId : engine.clientId;
    final own =
        edit != null && frame['by'] == writer && frame['key'] == edit.source;
    if (frame['authority'] == 'accepted' &&
        _explicitStripScope(ch, field) != null) {
      // A fallback echo contains the requested value, not a desk reading.
      if (own) _missSend(key, edit, 'Send unconfirmed. Check the mixer.');
      return true;
    }
    if (own && frame['authority'] == 'verified') edit.verified = frame['value'];
    return false;
  }

  @override
  void _pollScopedSends() {
    final now = _nowMs();
    if (_sendNotice.value != null && now >= _noticeUntil) {
      _sendNotice.value = null;
    }
    if (_sendEdits.isEmpty) return;
    // Settle only after draining this batch, including locks and mode changes.
    for (final entry in _sendEdits.entries.toList()) {
      final key = entry.key;
      final edit = entry.value;
      final pending = _maps.pending[key];
      // A newer value waits for this one.
      final limit = pending != null && pending.value != edit.sent.value
          ? edit.lateMs
          : ps.confirmTimeoutMs;
      if (pending == null ||
          edit.retryAt == null && now - edit.leftAt >= limit) {
        _finishSend(key, 'Send unconfirmed. Check the mixer.');
      } else if (engine.session != edit.session ||
          controlAccessEpoch != edit.access ||
          !engine.connected ||
          !engine.capsReady ||
          _explicitStripScope(edit.ch, edit.field) != edit.source ||
          edit.retryAt == null && !engine.valueKnown(edit.ch, edit.field) ||
          _presetEditingBlocked(edit.ch, edit.field)) {
        _finishSend(key, 'Send unavailable');
      } else if (edit.guard?.call() == false ||
          edit.route != _inputScope(edit.ch, edit.field)?.route) {
        _finishSend(key, 'That send was changed elsewhere. This is its value now.');
      } else if (edit.retryAt case final at?) {
        if (now < at) continue;
        final has = engine.params[edit.ch]?[edit.field];
        if (!engine.valueKnown(edit.ch, edit.field) || has == null) {
          if (now - edit.leftAt >= edit.lateMs) {
            _finishSend(key, 'Send unconfirmed. Check the mixer.');
          }
        } else if (ps.valuesEqual(has, pending.value)) {
          _finishSend(key);
        } else if (!edit.moves) {
          _finishSend(key, edit.missed);
        } else if (!ps.valuesEqual(edit.before, has) &&
            // The mixer has fewer digits than the slider.
            !ps.valuesEqual(has, edit.sent.value) &&
            !ps.valuesEqual(edit.verified, has)) {
          _finishSend(key, 'Send changed. Check its current value.');
        } else if (!_accessParamAllowed(edit.ch, edit.field)) {
          _finishSend(key, 'Send unavailable');
        } else {
          _sendAgain(key, edit, pending, edit.tries + 1);
        }
      } else if (edit.delivered && edit.verified != null) {
        if (edit.sent.value == pending.value ||
            pending.value == engine.params[edit.ch]?[edit.field]) {
          _finishSend(key);
        } else if (engine.params[edit.ch]?[edit.field] != edit.verified) {
          _finishSend(key, 'Send changed. Check its current value.');
        } else if (!_accessParamAllowed(edit.ch, edit.field)) {
          _finishSend(key, 'Send unavailable');
        } else {
          _sendAgain(key, edit, pending, 1);
        }
      }
    }
  }
}
