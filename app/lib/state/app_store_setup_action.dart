part of 'app_store.dart';

abstract interface class _AppStoreSetupActionContract
    implements SetupActionStore {
  bool _ownsSetup(Map command);
  void _receiveSetup(Map<String, dynamic> frame);
  void _pollSetup(double now);
}

typedef _SetupScope = ({
  String driver,
  String writer,
  String client,
  int session,
  int epoch,
  int access,
});

class _SetupRequest {
  final String id, action, operation;
  final _SetupScope scope;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
  _SetupRequest(
    this.id,
    this.action,
    this.operation,
    this.scope,
    this.deadline,
  );

  SetupException get interrupted => SetupException(
    operation == 'apply'
        ? 'Result unknown. Check the mixer before trying again.'
        : 'Could not read the mixer. Try again.',
  );
}

mixin _AppStoreSetupAction on _AppStoreContext {
  _SetupRequest? _setupRequest;
  ({SetupReview review, _SetupScope scope, String token, double expires})?
  _setupReview;
  int _setupSequence = 0;

  @override
  List<SetupAction> get setupActions => engine.setupActions;

  @override
  String? get setupUnavailable {
    if (!engine.connected ||
        engine.linkState != 'connected' ||
        engine.syncEpoch == null ||
        engine.clientId.isEmpty) {
      return 'Connect a mixer first.';
    }
    final prefs = PrefsService.instance;
    if (!prefs.loaded ||
        prefs.accessSaving ||
        blockedAccess.isNotEmpty ||
        !engine.serverSetupAllowed) {
      return blockedAccess.isNotEmpty
          ? 'Off while access limits are on.'
          : 'Not ready yet.';
    }
    if (engine.locks.values.any((owner) => owner != engine.clientId)) {
      return 'Another device has locked a channel.';
    }
    return null;
  }

  _SetupScope? get _setupScope => setupUnavailable != null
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
  bool _ownsSetup(Map command) =>
      _setupRequest?.id == command['request_id'] &&
      _setupRequest?.scope == _setupScope;

  @override
  Future<List<SetupField>> readSetup(String action) async {
    final result = await _requestSetup(action, 'read');
    final fields = result['fields'];
    if (result['status'] != 'read' || fields is! List || fields.isEmpty) {
      throw const SetupException('Could not read the mixer. Try again.');
    }
    return [for (final field in fields) SetupField.parse(field)];
  }

  @override
  Future<SetupReview> reviewSetup(
    String action,
    Map<String, String> values,
  ) async {
    _setupReview = null;
    final expires = _nowMs() + 60000;
    final scope = _setupScope;
    final result = await _requestSetup(action, 'preview', {'values': values});
    final token = result['preview_id'];
    if (result['status'] != 'preview' ||
        token is! String ||
        token.isEmpty ||
        scope == null ||
        scope != _setupScope) {
      throw const SetupException('That did not work. Try again.');
    }
    final review = SetupReview.parse(action, result['review']);
    _setupReview = (
      review: review,
      scope: scope,
      token: token,
      expires: expires,
    );
    return review;
  }

  @override
  bool setupReviewIsCurrent(SetupReview review) {
    final held = _setupReview;
    return held != null &&
        identical(held.review, review) &&
        held.scope == _setupScope &&
        _nowMs() < held.expires;
  }

  @override
  Future<String> applySetup(SetupReview review, {String? secret}) async {
    if (!setupReviewIsCurrent(review)) {
      throw const SetupException('Mixer changed. Review again.');
    }
    final token = _setupReview!.token;
    _setupReview = null;
    final result = await _requestSetup(review.action, 'apply', {
      'preview_id': token,
      if (secret != null && secret.isNotEmpty) 'secret': secret,
    });
    final message = result['message'];
    return switch (result['status']) {
      'confirmed' =>
        message is String && message.isNotEmpty && !hasInnerWords(message)
            ? message
            : 'Done.',
      'sent' =>
        message is String && message.isNotEmpty
            ? plainMessage(message)
            : 'Sent. The mixer does not confirm this.',
      _ => throw const SetupException(
        'Result unknown. Check the mixer before trying again.',
      ),
    };
  }

  /// A secret stays out of every message, field and retry path here.
  Future<Map<String, dynamic>> _requestSetup(
    String action,
    String operation, [
    Map<String, Object>? fields,
  ]) {
    final scope = _setupScope;
    if (scope == null) throw SetupException(setupUnavailable!);
    if (_setupRequest != null) {
      throw const SetupException('The last change is still on its way.');
    }
    final request = _setupRequest = _SetupRequest(
      'setup-${DateTime.now().microsecondsSinceEpoch}-${++_setupSequence}',
      action,
      operation,
      scope,
      _nowMs() + 20000,
    );
    unawaited(
      _command(
        scope.client,
        jsonEncode({
          'cmd': 'setup_action',
          'request_id': request.id,
          'driver': scope.driver,
          'epoch': scope.epoch,
          'action': action,
          'operation': operation,
          ...?fields,
        }),
      ).catchError((Object _) {
        if (identical(request, _setupRequest)) _interruptSetup();
      }),
    );
    return request.done.future;
  }

  void _interruptSetup() {
    final request = _setupRequest;
    _setupRequest = null;
    request?.done.completeError(request.interrupted);
  }

  @override
  void _receiveSetup(Map<String, dynamic> frame) {
    final request = _setupRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        frame['driver'] != request.scope.driver ||
        frame['epoch'] != request.scope.epoch ||
        frame['action'] != request.action ||
        frame['operation'] != request.operation) {
      return;
    }
    _setupRequest = null;
    final message = frame['message'];
    if (const {'refused', 'uncertain'}.contains(frame['status'])) {
      request.done.completeError(
        message is String && message.isNotEmpty
            ? SetupException(plainMessage(message))
            : request.interrupted,
      );
      return;
    }
    request.done.complete(frame);
  }

  @override
  void _pollSetup(double now) {
    final request = _setupRequest;
    if (request != null &&
        (request.scope != _setupScope || now >= request.deadline)) {
      _interruptSetup();
    }
    final held = _setupReview;
    if (held != null && !setupReviewIsCurrent(held.review)) {
      _setupReview = null;
      notifyListeners();
    }
  }

  @override
  void closeSetup() {
    _setupReview = null;
    _interruptSetup();
  }

  @override
  String? setupTargetLabel(String key) {
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip != null && !engine.hasConnector(strip.ch)) return null;
    final target = strip == null ? null : captureNameTarget(strip.ch);
    if (target == null) return strip == null ? plainKey(key) : engine.stripName(strip);
    return [
      target.label,
      if (target.givenName.isNotEmpty) target.givenName,
    ].join(' · ');
  }
}
