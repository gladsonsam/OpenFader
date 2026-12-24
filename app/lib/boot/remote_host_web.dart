import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show ValueNotifier;
import 'package:http/http.dart' as http;
import 'package:web_socket_channel/web_socket_channel.dart';

import '../core/remote_access.dart' show remoteClientCode;
import '../engine_protocol.dart';
import '../core/plain_error.dart' show accessOff;
import 'host_transport.dart';

class RemoteServer {
  const RemoteServer(this.endpoint, this.passwordRequired, this.joined);
  final Uri endpoint;
  final bool passwordRequired;

  /// The ID of this browser when it joined before, or null.
  final String? joined;
  String get fingerprint => '';
  String? get previousFingerprint => null;
  bool get identityChanged => false;
}

class _SignInRequired implements Exception {
  const _SignInRequired();
  @override
  String toString() => 'This sign-in has ended. Reload this page to sign in.';
}

/// Same-origin browser transport. The server owns the HttpOnly session cookie;
/// passwords and bearer credentials are never saved in browser storage.
class RemoteHost with HostMailbox implements HostTransport, RemoteClientEngine {
  RemoteHost._(this.endpoint, this.clientId);
  @override
  final Uri endpoint;
  final String clientId;
  @override
  String get publicSessionCode => remoteClientCode(clientId);
  String get fingerprint => '';
  String? get deviceToken => null;
  String? get signInToken => null;

  /// The computer does not know this sign-in any more. Only a new one helps.
  final ValueNotifier<bool> removed = ValueNotifier(false);

  /// The name in the code it was joined with, or empty.
  String name = '';

  /// A page belongs to the address it was opened at, so it never moves.
  Future<List<Uri>> Function()? nearby;
  void Function(Uri before)? moved;
  static Future<Uri?> proven(Iterable<Uri> endpoints, String fingerprint) async =>
      null;
  WebSocketChannel? _socket;
  Future<void>? _connecting;
  bool _disposed = false;
  bool _signInRequired = false;

  static Uri parseAddress(String address) {
    final origin = Uri.parse(Uri.base.origin);
    if (address.isNotEmpty && Uri.parse(address).origin != origin.origin) {
      throw UnsupportedError(
          'Open the web address of the other computer in your browser.');
    }
    if (origin.scheme != 'http' && origin.scheme != 'https') {
      throw StateError('Open OpenFader from the address its computer shows.');
    }
    return origin;
  }

  static String pinKey(Uri endpoint) => 'browser_identity_managed_by_browser';

  static Future<RemoteServer> inspect(String address,
      {String? trustedFingerprint}) async {
    final endpoint = parseAddress(address);
    final challenge = await _request(endpoint, '/web/connect');
    if (challenge['password_required'] is! bool) {
      throw const HostRequestException('No OpenFader answered at that address.');
    }
    return RemoteServer(endpoint, challenge['password_required'] as bool,
        challenge['client_id'] as String?);
  }

  static Future<RemoteHost> connect(RemoteServer server,
      {String? password,
      String? name,
      String? kept,
      bool trustIdentityChange = false}) async {
    final response = await _request(server.endpoint, '/web/connect',
        body: {'password': ?password, 'device': ?name});
    final id = response['client_id'];
    if (id is! String || id.isEmpty) {
      throw const HostRequestException('No OpenFader answered at that address.');
    }
    return RemoteHost._(server.endpoint, id);
  }

  static String deviceKey(String fingerprint) => 'remote_server_device_web';

  static String signInKey(String fingerprint) => 'remote_server_sign_in_web';

  static String get deviceName => '';

  /// The browser holds the credential, so [token] is the ID of the client.
  static Future<RemoteHost?> resume(
    Uri endpoint, {
    required String fingerprint,
    required String token,
  }) async => RemoteHost._(endpoint, token);

  static Future<RemoteHost> join(
    List<Uri> endpoints, {
    required String fingerprint,
    required String secret,
    required String name,
  }) async {
    final endpoint = endpoints.first;
    final response = await _request(endpoint, '/web/join',
        body: {'secret': secret, 'device': name},
        refused: StateError('This code has ended. Scan a new one.'));
    if (response case {'client_id': final String id} when id.isNotEmpty) {
      return RemoteHost._(endpoint, id);
    }
    throw const HostRequestException('No OpenFader answered at that address.');
  }

  static Future<Map<String, dynamic>> _request(Uri endpoint, String path,
      {Map<String, dynamic>? body,
      String? expectedClient,
      Object? refused,
      Duration timeout = const Duration(seconds: 4)}) async {
    final uri = endpoint.replace(path: path);
    final headers = {
      'Accept': 'application/json',
      'X-OpenFader-Client': ?expectedClient,
      if (body != null) 'Content-Type': 'application/json',
    };
    final response = await (body == null
            ? http.get(uri, headers: headers)
            : http.post(uri, headers: headers, body: jsonEncode(body)))
        .timeout(timeout);
    if (refused != null && response.statusCode == 401) throw refused;
    if (expectedClient != null && response.statusCode == 401) {
      throw const _SignInRequired();
    }
    if (expectedClient != null && response.statusCode == 403) {
      throw StateError('This device may not do that.');
    }
    // A sign-in is refused like this only for the name in the address bar.
    if (path == '/web/connect' && response.statusCode == 403) {
      throw StateError('Open this page with the IP address of that computer, '
          'or set a password there.');
    }
    if (response.statusCode == 401 || response.statusCode == 403) {
      throw StateError('Wrong password, or access is turned off on that computer.');
    }
    if (response.statusCode == 429) {
      throw StateError('Too many attempts. Wait a moment before trying again.');
    }
    if (response.statusCode == 503) {
      throw StateError(accessOff);
    }
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw StateError('The computer could not answer. Try again.');
    }
    final decoded = jsonDecode(response.body);
    if (decoded is! Map) throw const HostRequestException('No OpenFader answered at that address.');
    return Map<String, dynamic>.from(decoded);
  }

  Future<Map<String, dynamic>> _sessionRequest(String path,
      {Map<String, dynamic>? body,
      Duration timeout = const Duration(seconds: 4)}) async {
    if (_signInRequired) throw const _SignInRequired();
    if (_disposed) throw StateError('The computer is not connected.');
    try {
      final result = await _request(endpoint, path,
          body: body, expectedClient: clientId, timeout: timeout);
      if (_signInRequired) throw const _SignInRequired();
      return result;
    } on _SignInRequired {
      // A different tab can replace the cookie while this socket remains
      // open. Stop the old actor and never auto-adopt the new sign-in.
      if (!_signInRequired) {
        _signInRequired = true;
        final socket = _socket;
        _socket = null;
        resetMailbox();
        unawaited(socket?.sink.close().then<void>((_) {}, onError: (Object _) {}));
        removed.value = true;
      }
      rethrow;
    }
  }

  Future<void> _connect() =>
      _connecting ??= openPaced(_open).whenComplete(() => _connecting = null);

  Future<void> _open() async {
    if (_disposed) throw StateError('The computer is not connected.');
    if (_socket != null) return;
    // Fetch exposes an expired session reliably; browser WebSocket failures
    // deliberately hide the HTTP authentication response.
    await _sessionRequest('/api/recorder/v1/state');
    final socket = WebSocketChannel.connect(endpoint.replace(
        scheme: endpoint.scheme == 'https' ? 'wss' : 'ws',
        path: '/ws',
        queryParameters: {'client_id': clientId, 'page': pageId}));
    try {
      await socket.ready.timeout(const Duration(seconds: 5));
    } catch (_) {
      // A failed handshake has no live stream to finish a close handshake.
      // Drain its error without holding the shell's only poll loop open.
      socket.stream.listen((_) {}, onError: (Object _) {});
      unawaited(socket.sink.close().then<void>((_) {}, onError: (Object _) {}));
      throw StateError(
          'The computer does not answer. If it is on, reload this page.');
    }
    if (_disposed || _signInRequired) {
      await socket.sink.close();
      if (_signInRequired) throw const _SignInRequired();
      return;
    }
    resetMailbox();
    _socket = socket;
    socket.stream.listen((event) {
      if (identical(_socket, socket)) {
        receiveHostData(event, socket.sink.add);
      }
    }, onDone: () {
      if (identical(_socket, socket)) _socket = null;
    }, onError: (Object error) {
      if (identical(_socket, socket)) _socket = null;
    });
    socket.sink.add(Cmds.hello(true, null, true, true, true));
  }

  @override
  bool get supportsAdministration => false;
  @override
  Future<void> quitHost() async =>
      throw UnsupportedError('Close this browser tab to leave OpenFader.');
  @override
  Future<Map<String, dynamic>> recorderRequest(String path,
      {Map<String, dynamic>? body,
      Duration timeout = const Duration(seconds: 4)}) {
    if (!RegExp(r'^[a-z]+(?:/[a-z]+)*$').hasMatch(path)) {
      throw ArgumentError.value(path);
    }
    return _sessionRequest('/api/recorder/v1/$path',
        body: body, timeout: timeout);
  }

  /// Leaves a dead connection. The browser ends it in its own time.
  void _drop() {
    final socket = _socket;
    _socket = null;
    unawaited(socket?.sink.close().then<void>((_) {}, onError: (Object _) {}));
  }

  /// The tab shows again, or the network is another one.
  void wake() => askHost(_socket?.sink.add);

  @override
  Future<String> boot() async {
    await _connect();
    return clientId;
  }

  @override
  Future<void> cmd(String clientId, String json) async {
    if (_signInRequired) throw const _SignInRequired();
    final socket = _socket;
    if (_disposed || socket == null || socket.closeCode != null) {
      throw StateError('The computer is not connected. Nothing was changed.');
    }
    checkHostCommand(json);
    socket.sink.add(json);
  }

  @override
  Future<List<Object>> poll(String clientId, int cap) async {
    if (_socket case final socket? when hostGone(socket.sink.add)) _drop();
    tellHostLoss(open: _socket != null);
    await _connect();
    return drainHostFrames(cap);
  }

  @override
  Future<Uint8List> pollBinary(String clientId, int cap) async =>
      throw UnsupportedError('JSON transport');
  @override
  Future<void> resync(String clientId) async {
    await _connect();
    _socket!.sink.add(Cmds.info());
  }

  Future<void> disconnect() async {
    _disposed = true;
    await _socket?.sink.close();
    _socket = null;
    resetMailbox();
    if (!_signInRequired) {
      await _request(endpoint, '/web/disconnect',
          body: {}, expectedClient: clientId);
    }
  }
}
