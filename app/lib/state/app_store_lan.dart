part of 'app_store.dart';

abstract interface class _AppStoreLanContract implements StoredLanStore {
  void _receiveLan(Map<String, dynamic> frame);
  void _pollLan(double now);
}

typedef _LanScope = ({
  String driver,
  String writer,
  String client,
  int session,
  int epoch,
  int access,
});

class _LanRequest {
  final String id;
  final _LanScope scope;
  final bool write;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
  _LanRequest(this.id, this.scope, this.write, this.deadline);

  LanException get interrupted => LanException(
    write
        ? 'The mixer did not confirm that change. Check the mixer.'
        : 'Could not read network settings.',
  );
}

mixin _AppStoreLan on _AppStoreContext {
  _LanRequest? _lanRequest;
  StoredLan? _lanSnapshot;
  _LanScope? _lanOwner;
  int _lanSequence = 0;

  @override
  bool get lanOffered => engine.offers('stored_lan');

  @override
  String? get lanUnavailable {
    if (!engine.connected ||
        engine.linkState != 'connected' ||
        engine.syncEpoch == null ||
        engine.clientId.isEmpty) {
      return 'A live mixer connection is required.';
    }
    final prefs = PrefsService.instance;
    if (!prefs.loaded || prefs.accessSaving || blockedAccess.isNotEmpty ||
        !engine.serverSetupAllowed) {
      return blockedAccess.isNotEmpty
          ? 'Off while access limits are on.'
          : 'Not ready yet.';
    }
    if (engine.locks.values.any((owner) => owner != engine.clientId)) {
      return 'Another device holds a channel lock.';
    }
    return null;
  }

  _LanScope? get _lanScope => lanUnavailable != null
      ? null
      : (
          driver: engine.driver,
          writer: engine.clientId,
          client: _clientId,
          session: engine.session,
          epoch: engine.syncEpoch!,
          access: controlAccessEpoch,
        );

  @override
  bool lanIsCurrent(StoredLan snapshot) =>
      identical(_lanSnapshot, snapshot) && _lanOwner == _lanScope;

  @override
  Future<StoredLan> readStoredLan() async {
    final scope = _lanScope;
    if (scope == null) throw LanException(lanUnavailable!);
    if (_lanRequest != null) {
      throw const LanException('Network request in progress.');
    }
    _lanSnapshot = null;
    _lanOwner = null;
    final result = await _requestLan(scope);
    if (_lanScope != scope || result['status'] != 'read') {
      throw LanException(
        result['status'] == 'unsupported'
            ? 'Network settings are unavailable on this mixer.'
            : 'Could not read network settings. Check access and connection.',
      );
    }
    final snapshot = StoredLan.parse(result, engine.linkIp);
    _lanOwner = scope;
    return _lanSnapshot = snapshot;
  }

  @override
  Future<LanOutcome> writeStoredLan(
    StoredLan snapshot,
    LanValues desired, {
    required bool apply,
  }) async {
    if (!lanIsCurrent(snapshot) ||
        !snapshot.editable ||
        !snapshot.modes.contains(desired.mode) ||
        (apply && !snapshot.canApply) ||
        (!apply && desired == snapshot.stored)) {
      throw const LanException('Network settings changed. Read again.');
    }
    final error = desired.validate(snapshot.stored);
    if (error != null) throw LanException(error);
    final scope = _lanOwner!;
    // The authorization for this exact snapshot is consumed before dispatch.
    _lanSnapshot = null;
    _lanOwner = null;
    final result = await _requestLan(
      scope,
      fields: {
        'expected': snapshot.toWire(),
        'desired': desired.toWire(),
        'apply_requested': apply,
      },
    );
    const uncertain = LanException(
      'The mixer did not confirm that change. Check the mixer.',
    );
    if (_lanScope != scope) throw uncertain;
    if (result['status'] == 'rejected' || result['status'] == 'unsupported') {
      throw const LanException(
        'Network change rejected. Check access and read again.',
      );
    }
    if (result['status'] == 'failed') {
      final failure = result['error'];
      throw LanException(
        failure is Map && failure['possibly_staged'] == false
            ? 'No change sent. Read the mixer again.'
            : 'Some values may be stored. Check the mixer before retrying.',
      );
    }
    final receipt = result['receipt'];
    if (result['status'] != 'stored_verified' || receipt is! Map) {
      throw uncertain;
    }
    final LanValues verified;
    try {
      verified = parseLanValues(receipt['verified_stored']);
    } on LanException {
      throw uncertain;
    }
    if (verified != desired) throw uncertain;
    final status = receipt['apply'];
    if (status is! Map) throw uncertain;
    if (!apply && status['status'] == 'not_requested') return LanOutcome.stored;
    if (apply &&
        const [
          'dispatched_uncertain',
          'dispatch_uncertain',
        ].contains(status['status'])) {
      return LanOutcome.applyUnconfirmed;
    }
    throw uncertain;
  }

  Future<Map<String, dynamic>> _requestLan(
    _LanScope scope, {
    Map<String, dynamic>? fields,
  }) {
    final request = _LanRequest(
      'lan-${DateTime.now().microsecondsSinceEpoch}-${++_lanSequence}',
      scope,
      fields != null,
      _nowMs() + 20000,
    );
    _lanRequest = request;
    // Never enqueue settings for offline replay or retry a disruptive request.
    unawaited(
      _command(
        scope.client,
        jsonEncode({
          'cmd': request.write ? 'lan_write' : 'lan_read',
          'request_id': request.id,
          'driver': scope.driver,
          'epoch': scope.epoch,
          ...?fields,
        }),
      ).catchError((Object _) {
        if (identical(request, _lanRequest)) closeStoredLan();
      }),
    );
    return request.done.future;
  }

  @override
  void _receiveLan(Map<String, dynamic> frame) {
    final request = _lanRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        frame['driver'] != request.scope.driver ||
        frame['epoch'] != request.scope.epoch ||
        frame['operation'] != (request.write ? 'write' : 'read')) {
      return;
    }
    final result = frame['result'];
    if (request.scope != _lanScope || result is! Map<String, dynamic>) {
      closeStoredLan();
      return;
    }
    _lanRequest = null;
    request.done.complete(result);
  }

  @override
  void _pollLan(double now) {
    final request = _lanRequest;
    if ((_lanOwner != null && _lanOwner != _lanScope) ||
        (request != null &&
            (request.scope != _lanScope || now >= request.deadline))) {
      closeStoredLan();
    }
  }

  @override
  void closeStoredLan() {
    _lanSnapshot = null;
    _lanOwner = null;
    final request = _lanRequest;
    if (request == null) return;
    _lanRequest = null;
    // Shared native lane cancellation only revokes this request. It cannot
    // undo a prior dispatch and must also work during an access-policy save.
    if (request.write) {
      unawaited(
        _api
            .cmd(
              request.scope.client,
              jsonEncode({
                'cmd': 'native_library_cancel',
                'request_id': request.id,
              }),
            )
            .catchError((Object _) {}),
      );
    }
    request.done.completeError(request.interrupted);
  }
}
