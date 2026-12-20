import 'dart:convert';

import '../engine_protocol.dart';

/// An injected host connection. Credentials remain owned by the transport.
abstract interface class HostTransport implements SessionEngineApi {
  Uri get endpoint;
  bool get supportsAdministration;
  Future<Map<String, dynamic>> recorderRequest(String path,
      {Map<String, dynamic>? body,
      Duration timeout = const Duration(seconds: 4)});

  /// Remote hosts reject this operation.
  Future<void> quitHost();
}

/// A host-provided message suitable for presenting to the user.
class HostRequestException implements Exception {
  const HostRequestException(this.message);
  final String message;
  @override
  String toString() => message;
}

/// One ordered inbox per live socket. Control writes never open a socket,
/// wait for one, or move to a replacement connection.
mixin HostMailbox implements SessionEngineApi {
  final List<Object> _frames = [];
  int _session = 0;
  int _drained = 0;
  bool _ready = false;

  void resetMailbox() {
    _session++;
    _ready = false;
    _frames.clear();
  }

  void receiveHostFrame(Object frame) => _frames.add(frame);

  List<Object> drainHostFrames(int cap) {
    _drained = _session;
    final count = cap.clamp(0, _frames.length);
    final result = _frames.sublist(0, count);
    _frames.removeRange(0, count);
    return result;
  }

  @override
  int get polledSession => _drained;

  @override
  void confirmSession(int session) {
    if (session == _session) _ready = true;
  }

  void checkHostCommand(String json) {
    if (_ready) return;
    // Boot and resume request metadata before the first poll. These
    // queries carry no mixer edits or stored configuration.
    final command = jsonDecode(json);
    if (command is Map &&
        const {
          'hello',
          'info',
          'stats',
          'local_library_status',
          'list_shows',
          'focus',
          'refresh_devices',
          'discover_devices',
        }.contains(command['cmd'])) {
      return;
    }
    throw StateError('Waiting for server permissions. No command sent.');
  }
}
