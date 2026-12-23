import 'dart:convert';
import 'dart:typed_data';

import '../engine.dart';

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
  bool _binary = true;

  void resetMailbox() {
    _session++;
    _ready = false;
    _binary = true;
    _frames.clear();
  }

  /// One message of the live socket: a text frame, or a meter frame as bytes.
  /// It keeps its position relative to sync_epoch and disconnect. [send]
  /// answers on the same socket.
  void receiveHostData(Object? data, void Function(String json) send) {
    if (data is String) {
      // One message can hold several events, one per line.
      _frames.addAll(data.split('\n'));
    } else if (data is List<int>) {
      // A message is a single frame, without the native batch prefix.
      final frame = parseBinary(
        data is Uint8List ? data : Uint8List.fromList(data),
      );
      if (frame != null) {
        _frames.add(frame);
      } else if (_binary) {
        // The host may use a different wire version.
        _binary = false;
        send(Cmds.hello(false, null, true, false));
      }
    }
  }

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
