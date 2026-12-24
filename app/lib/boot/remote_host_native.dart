import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart' show ValueNotifier;

import '../core/remote_access.dart' show remoteClientCode;
import '../core/wifi_net.dart';
import '../engine_protocol.dart';
import 'host_transport.dart';

/// TLS endpoint and challenge learned before sending any credentials.
class RemoteServer {
  const RemoteServer(this.endpoint, this.fingerprint, this.previousFingerprint,
      this.passwordRequired);
  final Uri endpoint;
  final String fingerprint;
  final String? previousFingerprint;
  final bool passwordRequired;

  /// Only a browser gets this from the host.
  String? get joined => null;
  bool get identityChanged =>
      previousFingerprint != null && previousFingerprint != fingerprint;
}

/// A computer from before devices stayed joined.
class _OlderHost extends StateError {
  _OlderHost()
    : super('Update OpenFader on the computer, or join with a new code.');
}

/// TLS is established and the actual peer certificate checked before the
/// HttpClient receives a socket and can send any request bytes.
class RemoteHost with HostMailbox implements HostTransport, RemoteClientEngine {
  RemoteHost._(this._endpoint, this._fingerprint, this.clientId, this._token);
  @override
  Uri get endpoint => _endpoint;
  Uri _endpoint;

  /// Gives the addresses at which computers in this network say they are. Asked
  /// only while this one does not answer.
  Future<List<Uri>> Function()? nearby;

  /// Called with the former address when the computer has a new one.
  void Function(Uri before)? moved;

  /// Since when it does not answer, and when to look for it next.
  final _away = Stopwatch();
  static const _firstSearch = Duration(seconds: 8);
  static const _searchEvery = Duration(seconds: 30);
  Duration _nextSearch = _firstSearch;
  bool _searching = false;
  final String _fingerprint;
  final String clientId;
  @override
  String get publicSessionCode => remoteClientCode(clientId);
  String get fingerprint => _fingerprint;

  /// Lets this device come back with its own role, until the host removes it.
  /// Null after a plain sign-in.
  String? get deviceToken => _joined ? _token : null;
  bool _joined = false;

  /// Of a plain sign-in, or null.
  String? get signInToken => _joined ? null : _token;

  /// Turns true when the host does not know this device any more.
  final ValueNotifier<bool> removed = ValueNotifier(false);

  /// The name in the code it was joined with, or empty.
  String name = '';
  String? _token;
  WebSocket? _socket;

  /// What [_socket] runs over. Only this one can be ended at once.
  SecureSocket? _wire;
  Future<void>? _connecting;
  bool _disposed = false;

  /// The host is in this network, also when the phone prefers mobile data
  /// because that network has no Internet.
  static Future<void> _route(Uri endpoint) async {
    if (InternetAddress.tryParse(endpoint.host) != null) {
      await WifiNet.prepareConnection(endpoint.host);
    }
  }

  static HttpClient _client(
    Uri endpoint,
    String fingerprint, [
    void Function(SecureSocket socket)? secured,
  ]) {
    final context = SecurityContext(withTrustedRoots: false);
    final client = HttpClient();
    client.findProxy = (_) => 'DIRECT';
    // HTTP sees an already secured socket. Using an http/ws URI internally
    // prevents a second TLS handshake; the factory never opens a plain socket.
    client.connectionFactory = (uri, proxyHost, proxyPort) async {
      if (proxyHost != null ||
          uri.host != endpoint.host ||
          uri.port != endpoint.port) {
        throw StateError('Connection outside pinned endpoint');
      }
      var cancelled = false;
      SecureSocket? connected;
      final future = SecureSocket.connect(endpoint.host, endpoint.port,
              context: context,
              timeout: const Duration(seconds: 10),
              onBadCertificate: (cert) =>
                  sha256.convert(cert.der).toString() == fingerprint)
          .then<Socket>((socket) {
        connected = socket;
        final cert = socket.peerCertificate;
        if (cancelled ||
            cert == null ||
            sha256.convert(cert.der).toString() != fingerprint) {
          socket.destroy();
          throw const HandshakeException('Remote certificate pin mismatch');
        }
        secured?.call(socket);
        return socket;
      });
      return ConnectionTask.fromSocket<Socket>(future, () {
        cancelled = true;
        connected?.destroy();
      });
    };
    return client;
  }

  static const _badAddress =
      'Enter the address in numbers, or the name of the computer.';

  static Uri parseAddress(String address) {
    var input = address.trim();
    if (input.isEmpty || RegExp(r'\s').hasMatch(input)) {
      throw const HostRequestException(_badAddress);
    }
    final numeric = InternetAddress.tryParse(input);
    if (numeric?.type == InternetAddressType.IPv6) input = '[$input]';
    final uri = Uri.tryParse(input.contains('://') ? input : 'https://$input');
    if (uri == null ||
        uri.scheme != 'https' ||
        uri.host.isEmpty ||
        uri.userInfo.isNotEmpty ||
        (uri.path.isNotEmpty && uri.path != '/') ||
        uri.hasQuery ||
        uri.hasFragment ||
        uri.port < 1 ||
        uri.port > 65535) {
      throw const HostRequestException(_badAddress);
    }
    return uri.replace(port: uri.hasPort ? uri.port : 8845, path: '');
  }

  static String pinKey(Uri endpoint) =>
      'remote_server_pin_${sha256.convert(utf8.encode(endpoint.toString()))}';

  /// Where the token for the host with this [fingerprint] is kept.
  static String deviceKey(String fingerprint) =>
      'remote_server_device_$fingerprint';

  /// Where the token of the last sign-in to that host is kept. It gives this
  /// device the same rights at the next sign-in.
  static String signInKey(String fingerprint) =>
      'remote_server_sign_in_$fingerprint';

  /// What the host calls this device in its list.
  static String get deviceName => switch (Platform.localHostname) {
    '' || 'localhost' => switch (Platform.operatingSystem) {
      'android' => 'Android device',
      'ios' => 'Apple device',
      _ => 'Device',
    },
    final name => name,
  };

  static Future<RemoteServer> inspect(String address,
      {String? trustedFingerprint}) async {
    final endpoint = parseAddress(address);
    await _route(endpoint);
    // This socket only learns the server identity; it sends no application data.
    final socket = await SecureSocket.connect(endpoint.host, endpoint.port,
        context: SecurityContext(withTrustedRoots: false),
        onBadCertificate: (_) => true,
        timeout: const Duration(seconds: 4));
    final cert = socket.peerCertificate;
    socket.destroy();
    if (cert == null) {
      throw const HandshakeException('The computer has no TLS certificate');
    }
    final fingerprint = sha256.convert(cert.der).toString();
    final challenge = await _request(endpoint, fingerprint, '/connect');
    if (challenge['password_required'] is! bool ||
        challenge['fingerprint'] != fingerprint) {
      throw const HostRequestException('No OpenFader answered at that address.');
    }
    return RemoteServer(endpoint, fingerprint, trustedFingerprint,
        challenge['password_required'] as bool);
  }

  /// The first of the [endpoints] where the computer with this [fingerprint]
  /// answers. Only the holder of its private key can end the handshake, and
  /// nothing else is sent.
  static Future<Uri?> proven(Iterable<Uri> endpoints, String fingerprint) async {
    Future<Uri?> prove(Uri endpoint) async {
      try {
        await _route(endpoint);
        final socket = await SecureSocket.connect(
          endpoint.host,
          endpoint.port,
          context: SecurityContext(withTrustedRoots: false),
          onBadCertificate: (cert) =>
              sha256.convert(cert.der).toString() == fingerprint,
          timeout: const Duration(seconds: 3),
        );
        final cert = socket.peerCertificate;
        socket.destroy();
        return cert != null &&
                sha256.convert(cert.der).toString() == fingerprint
            ? endpoint
            : null;
      } catch (_) {
        return null; // Another computer, or nobody.
      }
    }

    final answers = await Future.wait(endpoints.take(16).map(prove));
    return answers.nonNulls.firstOrNull;
  }

  /// [kept] is the [signInToken] of the last sign-in to this server.
  static Future<RemoteHost> connect(RemoteServer server,
      {String? password,
      String? name,
      String? kept,
      bool trustIdentityChange = false}) async {
    if (server.identityChanged && !trustIdentityChange) {
      throw const HandshakeException('The identity of the computer changed');
    }
    final result = await _request(
        server.endpoint, server.fingerprint, '/connect',
        body: {'password': ?password, 'device': ?name, 'kept': kept ?? ''});
    if (result['client_id'] is! String ||
        (result['client_id'] as String).isEmpty ||
        result['token'] is! String ||
        (result['token'] as String).isEmpty) {
      throw const HostRequestException('No OpenFader answered at that address.');
    }
    return RemoteHost._(server.endpoint, server.fingerprint,
        result['client_id'] as String, result['token'] as String);
  }

  /// Uses the one-time secret of a join code at the first of the [endpoints]
  /// that answers. It is sent only to the host with this [fingerprint]. A
  /// [StateError] is a refusal.
  static Future<RemoteHost> join(
    List<Uri> endpoints, {
    required String fingerprint,
    required String secret,
    required String name,
  }) async {
    var other = false;
    Object? failure;
    for (final endpoint in endpoints) {
      try {
        await _route(endpoint);
        final result = await _request(
          endpoint,
          fingerprint,
          '/pair',
          body: {'secret': secret, 'device': name},
          refused: StateError(
            'This code has ended. Scan a new one.',
          ),
        );
        if (result case {
          'client_id': final String id,
          'token': final String token,
        } when id.isNotEmpty && token.isNotEmpty) {
          return RemoteHost._(endpoint, fingerprint, id, token)
            .._joined = true;
        }
        throw const HostRequestException('No OpenFader answered at that address.');
      } on TlsException {
        other = true;
      } on StateError {
        rethrow;
      } catch (error) {
        failure = error;
      }
    }
    if (other) throw StateError('Another computer answered. Scan a new code.');
    throw failure ?? StateError('This code has no address. Scan a new one.');
  }

  /// Comes back as a device that joined before, or gives null when the host
  /// has removed it.
  static Future<RemoteHost?> resume(
    Uri endpoint, {
    required String fingerprint,
    required String token,
  }) async {
    const removed = FormatException('Unknown device');
    try {
      final result = await _request(
        endpoint,
        fingerprint,
        '/device',
        token: token,
        refused: removed,
      );
      if (result case {'client_id': final String id} when id.isNotEmpty) {
        return RemoteHost._(endpoint, fingerprint, id, token).._joined = true;
      }
      throw const HostRequestException('No OpenFader answered at that address.');
    } on FormatException catch (error) {
      if (identical(error, removed)) return null;
      rethrow;
    }
  }

  static Future<Map<String, dynamic>> _request(
      Uri endpoint, String fingerprint, String path,
      {String? token,
      Map<String, dynamic>? body,
      Object? refused,
      Duration timeout = const Duration(seconds: 4)}) async {
    final client = _client(endpoint, fingerprint);
    try {
      return await _exchange(client, endpoint, path,
          token: token, body: body, refused: refused, timeout: timeout);
    } finally {
      client.close(force: true);
    }
  }

  /// Leaves no connection behind in [client] that did not answer in time.
  static Future<Map<String, dynamic>> _exchange(
      HttpClient client, Uri endpoint, String path,
      {String? token,
      Map<String, dynamic>? body,
      Object? refused,
      required Duration timeout}) async {
    HttpClientRequest? open;
    try {
      // A long verification only delays response headers. Connection setup
      // and the small JSON acknowledgement still need short deadlines.
      final ioTimeout = timeout > const Duration(minutes: 1)
          ? const Duration(seconds: 10)
          : timeout;
      final uri = endpoint.replace(scheme: 'http', path: path);
      final opening = body == null ? client.getUrl(uri) : client.postUrl(uri);
      final req = await opening.timeout(ioTimeout, onTimeout: () {
        opening.then((opened) => opened.abort(), onError: (_) {});
        throw TimeoutException('The computer does not answer', ioTimeout);
      });
      open = req;
      req.followRedirects = false;
      req.headers.set(HttpHeaders.acceptHeader, 'application/json');
      if (token != null) {
        req.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
      }
      if (body != null) {
        req.headers.contentType = ContentType.json;
        req.write(jsonEncode(body));
      }
      final response = await req.close().timeout(timeout);
      final text =
          await utf8.decoder.bind(response.timeout(ioTimeout)).join();
      if (response.statusCode == 401 || response.statusCode == 403) {
        throw refused ?? StateError(
            'Wrong password, or access is turned off on that computer.');
      }
      if (response.statusCode == 429) {
        throw StateError(
            'Too many attempts. Wait a moment before trying again.');
      }
      if (response.statusCode == 404 && path == '/device') {
        throw _OlderHost();
      }
      if (response.statusCode < 200 || response.statusCode >= 300) {
        throw HttpException(
            'The computer returned HTTP ${response.statusCode}: $text');
      }
      final value = jsonDecode(text);
      if (value is! Map) throw const HostRequestException('No OpenFader answered at that address.');
      return Map<String, dynamic>.from(value);
    } catch (_) {
      open?.abort();
      rethrow;
    }
  }

  /// Keeps its connections open between the many requests of the recorder.
  /// Each new one checks the certificate like any other.
  HttpClient? _requests;
  Uri? _requestsTo;

  HttpClient _requestClient(Uri endpoint) {
    if (_requestsTo != endpoint) _endRequests();
    _requestsTo = endpoint;
    return _requests ??= _client(endpoint, _fingerprint);
  }

  /// A request that still runs may end, unless [now].
  void _endRequests({bool now = false}) {
    _requests?.close(force: now);
    _requests = null;
  }

  String get _credential =>
      _token ?? (throw StateError('The computer is not connected.'));
  @override
  bool get supportsAdministration => false;
  @override
  Future<void> quitHost() async =>
      throw UnsupportedError('Only possible on the computer itself');
  @override
  Future<Map<String, dynamic>> recorderRequest(String path,
      {Map<String, dynamic>? body,
      Duration timeout = const Duration(seconds: 4)}) {
    if (!RegExp(r'^[a-z]+(?:/[a-z]+)*$').hasMatch(path)) {
      throw ArgumentError.value(path);
    }
    if (removed.value) {
      // The computer refuses this device until it joins again.
      throw StateError('The computer is not connected.');
    }
    final token = _credential, endpoint = this.endpoint;
    return _exchange(
        _requestClient(endpoint), endpoint, '/api/recorder/v1/$path',
        token: token, body: body, timeout: timeout);
  }

  /// Permanently drops in-memory credentials and closes the active socket.
  Future<void> disconnect() async {
    _disposed = true;
    _token = null;
    _endRequests(now: true);
    final socket = _socket;
    _socket = null;
    await socket?.close();
    resetMailbox();
  }

  Future<void> _connect() =>
      _connecting ??= openPaced(_open).whenComplete(() => _connecting = null);
  Future<void> _open() async {
    final token = _credential;
    if (_socket != null) return;
    final endpoint = this.endpoint;
    await _route(endpoint);
    SecureSocket? wire;
    final client = _client(
      endpoint,
      _fingerprint,
      (socket) => wire = socket,
    );
    try {
      final socket = await WebSocket.connect(
              endpoint.replace(
                scheme: 'ws',
                path: '/ws',
                queryParameters: {'page': pageId},
              ).toString(),
              headers: {HttpHeaders.authorizationHeader: 'Bearer $token'},
              customClient: client)
          .timeout(const Duration(seconds: 3));
      if (_disposed) {
        await socket.close();
        throw StateError('The computer is not connected.');
      }
      resetMailbox();
      _socket = socket;
      _wire = wire;
      _away
        ..stop()
        ..reset();
      _nextSearch = _firstSearch;
      socket.listen((data) {
        if (identical(_socket, socket)) receiveHostData(data, socket.add);
      }, onDone: () {
        if (identical(_socket, socket)) _socket = null;
        client.close(force: true);
      }, onError: (_) {
        if (identical(_socket, socket)) _socket = null;
        client.close(force: true);
      });
      socket.add(Cmds.hello(true, null, true, true, true));
    } catch (error) {
      client.close(force: true);
      // The host answered but did not let it in.
      if (error is WebSocketException && !_disposed) {
        RemoteHost? known;
        try {
          known = await resume(
            endpoint,
            fingerprint: _fingerprint,
            token: token,
          );
        } on _OlderHost {
          // It forgets its sign-ins when it closes, so only a new one helps.
          if (_joined) rethrow;
        }
        if (known == null && !_disposed) removed.value = true;
      } else if (!_disposed) {
        _away.start();
        unawaited(_search());
      }
      rethrow;
    }
  }

  /// The computer can have another address by now.
  Future<void> _search() async {
    final nearby = this.nearby;
    if (nearby == null || _searching || _away.elapsed < _nextSearch) return;
    _searching = true;
    final before = _endpoint;
    try {
      final found = await proven([
        for (final other in await nearby())
          if (other != before) other,
      ], _fingerprint);
      if (found == null || _disposed || _socket != null) return;
      _endpoint = found;
      askHost(null);
      moved?.call(before);
    } catch (_) {
      // The next search can find it.
    } finally {
      _nextSearch = _away.elapsed + _searchEvery;
      _searching = false;
    }
  }

  /// Ends a dead connection without a last word. What still waits in it is
  /// thrown away, so that no edit from before arrives when the network is back.
  void _drop() {
    _endRequests();
    final wire = _wire;
    _socket = null;
    _wire = null;
    if (wire == null) return;
    try {
      final linux = Platform.isAndroid || Platform.isLinux;
      if (linux || Platform.isIOS || Platform.isMacOS) {
        // SO_LINGER, on, for no time.
        wire.setRawOption(
          RawSocketOption(
            RawSocketOption.levelSocket,
            linux ? 13 : 0x80,
            Uint8List.sublistView(Int32List.fromList([1, 0])),
          ),
        );
      }
    } catch (_) {
      // It ends the usual way.
    }
    wire.destroy();
  }

  /// The app shows again, or the network is another one.
  void wake() => askHost(_socket?.add);

  @override
  Future<String> boot() async {
    await _connect();
    return 'remote';
  }

  @override
  Future<void> cmd(String clientId, String json) async {
    final socket = _socket;
    if (_disposed || socket == null || socket.readyState != WebSocket.open) {
      throw StateError('The computer is not connected. Nothing was changed.');
    }
    checkHostCommand(json);
    socket.add(json);
  }

  @override
  Future<List<Object>> poll(String clientId, int cap) async {
    if (_socket case final socket? when hostGone(socket.add)) _drop();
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
    _socket!.add(Cmds.info());
  }
}
