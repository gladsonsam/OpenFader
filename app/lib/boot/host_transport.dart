import 'dart:convert';
import 'dart:math' show Random;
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
  /// The same for every connection of this window. The host ends the one from
  /// before, so that no edit that still waits in it arrives late.
  final String pageId = List.generate(
    4,
    (_) => Random().nextInt(0x7fffffff).toRadixString(16),
  ).join('-');

  final List<Object> _frames = [];
  int _session = 0;
  int _drained = 0;
  bool _ready = false;
  bool _binary = true;

  final _clock = Stopwatch()..start();
  Duration _heard = Duration.zero, _polled = Duration.zero;

  /// When the host was asked for a sign of life. Null once it has answered.
  Duration? _asked;
  Object? _failure;
  Duration _nextTry = Duration.zero, _pause = _firstPause;
  static const _firstPause = Duration(milliseconds: 500);
  static const _longPause = Duration(seconds: 2);

  /// A host says something at least every two seconds.
  static const _silent = Duration(seconds: 3);
  static const _patience = Duration(seconds: 2);

  /// Whether the socket is dead although it looks open, as after a sleep or in
  /// another network. The owner of the socket asks on each poll and then drops
  /// it. [send] writes to that socket.
  bool hostGone(void Function(String json) send) {
    final now = _clock.elapsed;
    final slept = now - _polled > _silent;
    _polled = now;
    // What came meanwhile is not read yet, so the wait starts now.
    if (slept) return _ask(send);
    if (_asked case final at?) return now - at >= _patience;
    return now - _heard >= _silent && _ask(send);
  }

  bool _ask(void Function(String json) send) {
    _asked = _clock.elapsed;
    send(Cmds.stats());
    return false;
  }

  /// Commands are refused by then.
  bool get _late => switch (_asked) {
    final at? => _clock.elapsed - at >= const Duration(seconds: 1),
    null => false,
  };

  bool _lossTold = true;

  /// Called on each poll, before a new connection is made, which can take
  /// some seconds. Throws as soon as the host is gone, so that the page is
  /// not touched meanwhile. A lost connection is told once.
  void tellHostLoss({required bool open}) {
    if (open) {
      if (_late) throw StateError('The computer does not answer.');
    } else if (!_lossTold) {
      _lossTold = true;
      throw StateError('The connection to the computer was lost.');
    }
  }

  /// The app shows again, or the network is another one. Finds out now whether
  /// the host is still there. [send] is null without a socket.
  void askHost(void Function(String json)? send) {
    _failure = null;
    _pause = _firstPause;
    if (send != null) _ask(send);
  }

  /// Opens a connection. After a failure it waits a moment before the next one,
  /// and a little longer when that fails too.
  Future<void> openPaced(Future<void> Function() open) async {
    if (_failure case final failure? when _clock.elapsed < _nextTry) {
      throw failure;
    }
    try {
      await open();
      _failure = null;
      _pause = _firstPause;
    } catch (error) {
      _failure = error;
      _nextTry = _clock.elapsed + _pause;
      _pause *= 2;
      if (_pause > _longPause) _pause = _longPause;
      rethrow;
    }
  }

  void _noteHeard() {
    _heard = _clock.elapsed;
    _asked = null;
  }

  void resetMailbox() {
    _session++;
    _polled = _clock.elapsed;
    _noteHeard();
    _ready = false;
    _binary = true;
    _lossTold = false;
    _frames.clear();
  }

  /// One message of the live socket: a text frame, or a meter frame as bytes.
  /// It keeps its position relative to sync_epoch and disconnect. [send]
  /// answers on the same socket.
  void receiveHostData(Object? data, void Function(String json) send) {
    _noteHeard();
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
    // An edit that waits in a dead socket could still arrive much later.
    final late = _late;
    if (_ready && !late) return;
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
    throw StateError(
      late
          ? 'The computer does not answer. Nothing was changed.'
          : 'Still connecting. Nothing was changed.',
    );
  }
}
