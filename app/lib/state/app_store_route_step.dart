part of 'app_store.dart';

abstract interface class _AppStoreRouteStepContract {
  void _receiveRouteStep(Map<String, dynamic> frame);
  void _pollRouteStep(double now);
  void _interruptRouteStep();
  bool _ownsRouteStep(Map command);
}

enum _RouteStatus { applied, refused, uncertain }

class _PendingRoute {
  final Object scope;
  final String id, destination, payload;
  final double deadline;
  final done = Completer<_RouteStatus>();
  Map? observed;

  _PendingRoute(
    this.scope,
    this.id,
    this.destination,
    this.payload,
    this.deadline,
  );
}

mixin _AppStoreRouteStep on _AppStoreContext {
  _PendingRoute? _routeRequest;
  int _routeSequence = 0;

  Object? get _routeScope {
    final epoch = engine.routingCaps['epoch'];
    if (!engine.connected ||
        !engine.capsReady ||
        epoch is! int ||
        engine.syncEpoch != epoch ||
        engine.clientId.isEmpty) {
      return null;
    }
    return (
      _clientId,
      engine.clientId,
      engine.driver,
      engine.session,
      epoch,
      controlAccessEpoch,
    );
  }

  // Only the reviewed step can go over the transport. The access boundary also
  // checks the same local permissions as individual patches for all its rows.
  @override
  bool _ownsRouteStep(Map command) {
    final request = _routeRequest;
    return request != null &&
        request.scope == _routeScope &&
        command['rows'] is List &&
        jsonEncode(command) == request.payload;
  }

  Future<String?> applyRouteStep(
    String plane,
    String destination,
    List<Map<String, Object>> rows,
  ) async {
    final scope = _routeScope;
    if (_routeRequest != null || scope == null || rows.isEmpty) {
      return 'Routing unavailable';
    }
    final id =
        'route-${DateTime.now().microsecondsSinceEpoch}-${++_routeSequence}';
    final payload = jsonEncode({
      'cmd': 'route_step',
      'request_id': id,
      'driver': engine.driver,
      'epoch': engine.routingCaps['epoch'],
      'plane': plane,
      'destination': destination,
      'rows': rows,
    });
    final request = _routeRequest = _PendingRoute(
      scope,
      id,
      destination,
      payload,
      _nowMs() + 15000,
    );
    unawaited(
      _command(_clientId, payload).catchError((Object _) {
        if (identical(request, _routeRequest)) _interruptRouteStep();
      }),
    );
    return switch (await request.done.future) {
      _RouteStatus.applied => null,
      _RouteStatus.refused => 'Route refused',
      _RouteStatus.uncertain => 'Check routing',
    };
  }

  void _finishStep(_RouteStatus outcome) {
    final request = _routeRequest;
    _routeRequest = null;
    request?.done.complete(outcome);
  }

  @override
  void _interruptRouteStep() => _finishStep(_RouteStatus.uncertain);

  @override
  void _receiveRouteStep(Map<String, dynamic> frame) {
    final request = _routeRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        request.observed != null) {
      return;
    }
    if (request.scope != _routeScope ||
        frame['driver'] != engine.driver ||
        frame['epoch'] != engine.syncEpoch ||
        frame['destination'] != request.destination) {
      _interruptRouteStep();
      return;
    }
    final observed = frame['observed'];
    if (frame['status'] == 'refused' && observed == null) {
      _finishStep(_RouteStatus.refused);
    } else if (frame['status'] == 'applied' &&
        observed is Map &&
        observed['destination'] == request.destination) {
      // The direct reply can arrive a poll before the routing broadcast.
      request.observed = observed;
    } else {
      _interruptRouteStep();
    }
  }

  @override
  void _pollRouteStep(double now) {
    final request = _routeRequest;
    if (request == null) return;
    if (request.scope != _routeScope || now >= request.deadline) {
      _interruptRouteStep();
      return;
    }
    final observed = request.observed;
    if (observed == null) return;
    final row = engine.routing
        .where((row) => row['destination'] == request.destination)
        .singleOrNull;
    if (row != null &&
        const [
          'key',
          'strip',
          'target',
          'authority',
          'group',
          'index',
          'label',
        ].every((field) => observed[field] == row[field]) &&
        jsonEncode(observed['guard']) == jsonEncode(row['guard'])) {
      _finishStep(_RouteStatus.applied);
    }
  }
}
