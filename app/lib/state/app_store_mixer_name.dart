part of 'app_store.dart';

abstract interface class _AppStoreMixerNameContract implements MixerNameStore {
  void _receiveMixerName(Map<String, dynamic> frame);
  void _observeMixerNameChange();
  void _pollMixerName(double now);
}

typedef _MixerNameScope = ({
  String driver,
  String writer,
  String client,
  String endpoint,
  int session,
  int epoch,
  int access,
});

class _MixerNameRequest {
  final String id;
  final _MixerNameScope scope;
  final String operation;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
  int labelChanges = 0;
  _MixerNameRequest(this.id, this.scope, this.operation, this.deadline);

  MixerNameException get interrupted => MixerNameException(
    operation == 'rename'
        ? 'Rename unconfirmed. Check the mixer before retrying.'
        : 'Could not verify the mixer name.',
  );
}

mixin _AppStoreMixerName on _AppStoreContext {
  _MixerNameRequest? _nameRequest;
  _MixerNameScope? _nameOwner;
  MixerNameTarget? _nameTarget;
  String? _priorLinkLabel;
  bool _nameConflict = false;
  int _nameSequence = 0;

  @override
  String get currentMixerName => engine.linkName;
  @override
  String get currentMixerModel => engine.model;

  @override
  bool get mixerNameOffered => engine.offers('mixer_name');

  @override
  String? get mixerNameUnavailable {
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

  _MixerNameScope? get _nameScope => mixerNameUnavailable != null
      ? null
      : (
          driver: engine.driver,
          writer: engine.clientId,
          client: _clientId,
          endpoint: engine.linkIp,
          session: engine.session,
          epoch: engine.syncEpoch!,
          access: controlAccessEpoch,
        );

  @override
  bool mixerNameIsCurrent(MixerNameTarget target) =>
      identical(_nameTarget, target) &&
      _nameOwner == _nameScope &&
      !_nameConflict &&
      (target.name == currentMixerName || _priorLinkLabel == currentMixerName);

  @override
  bool mixerNameChanged(MixerNameTarget target) =>
      identical(_nameTarget, target) &&
      _nameOwner == _nameScope &&
      _nameConflict;

  @override
  void _observeMixerNameChange() {
    final request = _nameRequest;
    if (request != null) request.labelChanges++;
    final target = _nameTarget;
    if (target == null) return;
    // Once a peer changes the label, a later return to the original spelling
    // cannot reactivate a stale draft. A fresh read is required.
    _priorLinkLabel = null;
    if (target.name != currentMixerName) _nameConflict = true;
  }

  @override
  Future<MixerNameTarget> readMixerName() async {
    final scope = _nameScope;
    if (scope == null) throw MixerNameException(mixerNameUnavailable!);
    return _requestMixerName(scope);
  }

  @override
  Future<void> renameMixer(MixerNameTarget target, String name) async {
    if (!mixerNameIsCurrent(target) || name == target.name) {
      throw const MixerNameException('Mixer name changed. Read again.');
    }
    final error = target.validate(name);
    if (error != null) throw MixerNameException(error);
    await _requestMixerName(_nameOwner!, expected: target, name: name);
  }

  Future<MixerNameTarget> _requestMixerName(
    _MixerNameScope scope, {
    MixerNameTarget? expected,
    String? name,
  }) async {
    if (_nameRequest != null) {
      throw const MixerNameException('Mixer name request in progress.');
    }
    _nameTarget = null;
    _nameOwner = null;
    _nameConflict = false;
    // The direct read receipt may precede the link broadcast by one poll.
    // Only the label present at dispatch can stand in for that pending frame.
    _priorLinkLabel = currentMixerName;
    final request = _nameRequest = _MixerNameRequest(
      'name-${DateTime.now().microsecondsSinceEpoch}-${++_nameSequence}',
      scope,
      expected == null ? 'read' : 'rename',
      _nowMs() + 8000,
    );
    // Direct and one-shot. An interrupted rename cannot enter offline replay.
    unawaited(
      _command(
        scope.client,
        jsonEncode({
          'cmd': 'mixer_name',
          'request_id': request.id,
          'writer': scope.writer,
          'driver': scope.driver,
          'epoch': scope.epoch,
          'action': {
            'op': request.operation,
            if (expected != null) ...{
              'expected': {
                'generation': expected.generation,
                'name': expected.name,
              },
              'name': name,
            },
          },
        }),
      ).catchError((Object _) {
        if (identical(request, _nameRequest)) closeMixerName();
      }),
    );
    final result = await request.done.future;
    if (!identical(request, _nameRequest)) throw request.interrupted;
    _nameRequest = null;
    if (_nameScope != scope) throw request.interrupted;
    if (result['status'] == 'unsupported') {
      throw const MixerNameException(
        'Name changes are unavailable on this mixer.',
      );
    }
    if (result['status'] == 'rejected') {
      throw const MixerNameException(
        'Check access and read the mixer name again.',
      );
    }
    final target = MixerNameTarget.parse(result);
    if (target == null) throw request.interrupted;
    if (request.labelChanges > 0) {
      _priorLinkLabel = null;
      if (request.labelChanges > 1 || target.name != currentMixerName) {
        throw request.interrupted;
      }
    }
    if (expected == null) {
      _nameOwner = scope;
      _nameTarget = target;
    } else if (target.generation != expected.generation ||
        target.name != name) {
      throw request.interrupted;
    }
    return target;
  }

  @override
  void _receiveMixerName(Map<String, dynamic> frame) {
    final request = _nameRequest;
    if (request == null ||
        request.done.isCompleted ||
        frame['request_id'] != request.id ||
        frame['driver'] != request.scope.driver ||
        frame['epoch'] != request.scope.epoch ||
        frame['operation'] != request.operation) {
      return;
    }
    final result = frame['result'];
    if (request.scope != _nameScope || result is! Map<String, dynamic>) {
      closeMixerName();
      return;
    }
    request.done.complete(result);
  }

  @override
  void _pollMixerName(double now) {
    final request = _nameRequest;
    final target = _nameTarget;
    if (target != null && target.name == currentMixerName) {
      _priorLinkLabel = null;
    }
    if ((target != null && _nameOwner != _nameScope) ||
        (request != null &&
            (request.scope != _nameScope || now >= request.deadline))) {
      closeMixerName();
    }
  }

  @override
  void closeMixerName() {
    _nameTarget = null;
    _nameOwner = null;
    _priorLinkLabel = null;
    _nameConflict = false;
    final request = _nameRequest;
    _nameRequest = null;
    if (request == null || request.done.isCompleted) return;
    if (request.operation == 'rename') {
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
