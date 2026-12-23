import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import '../engine.dart';
import '../ffi_engine_native.dart';
import 'host_transport.dart';

/// How other devices know this computer.
String get hostComputerName => Platform.localHostname;

/// Connects the desktop UI to the independently running local host.
class DesktopHost with HostMailbox implements HostTransport, LocalSceneFileEngine, LocalMidiEngine {
  DesktopHost._(this.endpoint, this.token, this.instanceId);
  @override
  Uri endpoint;
  String token;
  String instanceId;
  WebSocket? _socket;
  Future<void>? _connecting;
  bool _stopping = false;

  // Lease a client per concurrent read. Timing out a slow take list must
  // never cancel a live status request or a command on the same host.
  final _idleReads = <HttpClient>[];

  Future<Map<String, dynamic>> _withClient(
    bool read,
    Future<Map<String, dynamic>> Function(HttpClient) send,
  ) async {
    final client = read && _idleReads.isNotEmpty
        ? _idleReads.removeLast()
        : HttpClient();
    var reusable = false;
    try {
      final result = await send(client);
      reusable = read && !_stopping;
      return result;
    } finally {
      if (reusable) {
        _idleReads.add(client);
      } else {
        client.close(force: true);
      }
    }
  }

  // Only load the local library on explicit MIDI use. Never boot a second
  // engine or forward device data to the desktop host.
  FfiEngine? _midi;
  @override
  bool get midiSupported => true;
  @override
  Object? get midiOwner =>
      !_stopping && _socket?.readyState == WebSocket.open ? _socket : null;
  @override
  Future<String> surfaceMidi(String request) async {
    final local = _midi ??= await FfiEngine.create();
    if (local == null) throw StateError('Native MIDI unavailable.');
    return local.surfaceMidi(request);
  }

  static String get _directory => Platform.isMacOS
      ? '${Platform.environment['HOME']}/Library/Application Support/OpenFader/Recorder'
      : Platform.isLinux
      ? '${(Platform.environment['XDG_DATA_HOME']?.startsWith('/') ?? false) ? Platform.environment['XDG_DATA_HOME'] : '${Platform.environment['HOME']}/.local/share'}/OpenFader/Recorder'
      : '${Platform.environment['LOCALAPPDATA']}\\OpenFader\\Recorder';

  static String _user = '';

  /// The numeric id of this user, or empty.
  static Future<String> _userId() async {
    if (_user.isNotEmpty) return _user;
    final user = await Process.run('/usr/bin/id', ['-u']);
    return user.exitCode == 0 ? _user = '${user.stdout}'.trim() : '';
  }

  static Future<bool> _privatePath(
    String path, {
    required bool directory,
  }) async {
    final type = await FileSystemEntity.type(path, followLinks: false);
    if (type !=
        (directory
            ? FileSystemEntityType.directory
            : FileSystemEntityType.file)) {
      return false;
    }
    if (Platform.isMacOS || Platform.isLinux) {
      final (stat, user) = await (
        Process.run(
          '/usr/bin/stat',
          Platform.isMacOS ? ['-f', '%u %Lp', path] : ['-c', '%u %a', path],
        ),
        _userId(),
      ).wait;
      if (stat.exitCode != 0 || user.isEmpty) return false;
      final fields = '${stat.stdout}'.trim().split(' ');
      final mode = fields.length == 2
          ? int.tryParse(fields[1], radix: 8)
          : null;
      return fields.length == 2 &&
          fields[0] == user &&
          mode != null &&
          (mode & 0x3f) == 0 &&
          (mode & (directory ? 0x1c0 : 0x180)) == (directory ? 0x1c0 : 0x180);
    }
    // Match the host's protected current-user and SYSTEM ACL before reading
    // the bearer credential. Translation failures must reject the descriptor.
    const script =
        r'''$ErrorActionPreference='Stop'; $a=Get-Acl -LiteralPath $env:OPENFADER_DESCRIPTOR_PATH; $u=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; if ($a.Owner -ne (New-Object System.Security.Principal.SecurityIdentifier($u)).Translate([System.Security.Principal.NTAccount]).Value -or !$a.AreAccessRulesProtected) { exit 1 }; foreach($r in $a.Access) { $sid=$r.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value; if($r.IsInherited -or ($r.AccessControlType -eq 'Allow' -and $sid -ne $u -and $sid -ne 'S-1-5-18')) { exit 1 } }''';
    final result = await Process.run(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-Command', script],
      environment: {'OPENFADER_DESCRIPTOR_PATH': path},
    );
    return result.exitCode == 0;
  }

  static Future<DesktopHost?> _discover() async {
    try {
      final file = File('$_directory${Platform.pathSeparator}host.json');
      // Checking the owner is slow, and pointless before there is a file.
      if (!await file.exists()) return null;
      final checked = await Future.wait([
        _privatePath(_directory, directory: true),
        _privatePath(file.path, directory: false),
      ]);
      if (checked.contains(false)) return null;
      final descriptor = jsonDecode(await file.readAsString());
      if (descriptor is! Map ||
          descriptor['version'] != 1 ||
          descriptor['instance_id'] is! String ||
          descriptor['token'] is! String ||
          (descriptor['token'] as String).length < 32 ||
          descriptor['endpoint'] is! String) {
        return null;
      }
      final uri = Uri.parse(descriptor['endpoint'] as String);
      if (uri.scheme != 'http' ||
          uri.host != '127.0.0.1' ||
          !uri.hasPort ||
          uri.userInfo.isNotEmpty ||
          uri.path.isNotEmpty ||
          uri.hasQuery ||
          uri.hasFragment) {
        return null;
      }
      final host = DesktopHost._(
        uri,
        descriptor['token'] as String,
        descriptor['instance_id'] as String,
      );
      final identity = await host._request('host');
      if (identity['version'] != 1 ||
          identity['instance_id'] != host.instanceId) {
        return null;
      }
      return host;
    } catch (_) {
      return null;
    }
  }

  /// Discover only: explicit Quit must never launch a replacement server.
  static Future<void> shutdownExisting() async {
    final host = await _discover();
    if (host == null) return;
    final state = await host.recorderRequest('state');
    if (state['input_mode'] != 'live' || state['soundcheck_pending'] == true) {
      throw StateError(
        'Return the local recorder to live mode before quitting.',
      );
    }
    if (state['transport'] == 'recording') {
      final result = await host.recorderRequest(
        'command',
        body: {
          'request_id': 'quit-${DateTime.now().microsecondsSinceEpoch}',
          'action': 'stop',
          'args': <String, dynamic>{},
        },
        timeout: const Duration(seconds: 30),
      );
      if (result['ok'] != true) {
        throw StateError(
          '${result['error'] ?? "Could not finalize recording"}',
        );
      }
    }
    await host.quitHost();
  }

  /// Set in a window that belongs to another one, which starts the host.
  static bool joinOnly = false;

  static Future<DesktopHost> start() async {
    var host = await _discover();
    if (host != null) return host;
    if (joinOnly) {
      // The page asks again as long as it is open.
      await Future<void>.delayed(const Duration(milliseconds: 500));
      host = await _discover();
      if (host != null) return host;
      throw StateError('The main window has not started the mixer engine yet.');
    }
    final executable =
        Platform.environment['OPENFADER_SERVE_PATH'] ??
        (Platform.isMacOS || Platform.isLinux
            ? '${File(Platform.resolvedExecutable).parent.path}/openfader-serve'
            : '${File(Platform.resolvedExecutable).parent.path}\\openfader-serve.exe');
    final process = await Process.start(executable, [
      '--desktop-host',
    ], mode: ProcessStartMode.detached);
    // A competing launch can win the host lock. Discovery, not child exit,
    // determines whether startup succeeded.
    final waited = Stopwatch()..start();
    while (waited.elapsed < const Duration(seconds: 10)) {
      host = await _discover();
      if (host != null) return host;
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    throw StateError(
      'Could not discover a secure recorder host (launch PID ${process.pid}).',
    );
  }

  Future<Map<String, dynamic>> _request(
    String path, {
    bool post = false,
  }) async {
    final client = HttpClient();
    try {
      final uri = endpoint.resolve('/api/recorder/v1/$path');
      final request = await (post ? client.postUrl(uri) : client.getUrl(uri))
          .timeout(const Duration(seconds: 3));
      request.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
      if (post) {
        request.headers.contentType = ContentType.json;
        request.write('{}');
      }
      final response = await request.close().timeout(
        const Duration(seconds: 3),
      );
      final text = await utf8.decoder
          .bind(response)
          .join()
          .timeout(const Duration(seconds: 3));
      final value = jsonDecode(text);
      if (value is! Map) throw const FormatException('Invalid host response');
      if (response.statusCode != 200 || (post && value['ok'] != true)) {
        throw StateError(
          '${value['error'] ?? 'Host returned HTTP ${response.statusCode}'}',
        );
      }
      return Map<String, dynamic>.from(value);
    } finally {
      client.close(force: true);
    }
  }

  @override
  bool get supportsAdministration => true;

  @override
  Future<Map<String, dynamic>> recorderRequest(
    String path, {
    Map<String, dynamic>? body,
    Duration timeout = const Duration(seconds: 4),
  }) => _withClient(body == null, (client) async {
      // A long verification only delays response headers. Connection setup
      // and the small JSON acknowledgement still need short deadlines.
      final ioTimeout = timeout > const Duration(minutes: 1)
          ? const Duration(seconds: 10)
          : timeout;
      final uri = endpoint.resolve('/api/recorder/v1/$path');
      final request =
          await (body == null ? client.getUrl(uri) : client.postUrl(uri))
              .timeout(ioTimeout);
      request.headers.set(HttpHeaders.acceptHeader, 'application/json');
      request.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
      if (body != null) {
        request.headers.contentType = ContentType.json;
        request.write(jsonEncode(body));
      }
      final response = await request.close().timeout(timeout);
      final text = await utf8.decoder.bind(response).join().timeout(ioTimeout);
      if (response.statusCode < 200 || response.statusCode >= 300) {
        throw HttpException(
          'Recorder host returned HTTP ${response.statusCode}: $text',
        );
      }
      final value = jsonDecode(text);
      if (value is! Map) {
        throw const FormatException('Invalid recorder response');
      }
      return Map<String, dynamic>.from(value);
    });

  Future<Map<String, dynamic>> remoteAdminRequest(
    String path, {
    Map<String, dynamic>? body,
  }) => _withClient(body == null, (client) async {
      final uri = endpoint.resolve('/api/remote/v1/$path');
      final request =
          await (body == null ? client.getUrl(uri) : client.postUrl(uri))
              .timeout(const Duration(seconds: 4));
      request.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
      if (body != null) {
        request.headers.contentType = ContentType.json;
        request.write(jsonEncode(body));
      }
      final response = await request.close().timeout(
        const Duration(seconds: 4),
      );
      final text = await utf8.decoder
          .bind(response)
          .join()
          .timeout(const Duration(seconds: 4));
      final value = jsonDecode(text);
      if (value is! Map) {
        throw const FormatException('Invalid administration response');
      }
      if (value['error'] is String && (value['error'] as String).isNotEmpty) {
        throw HostRequestException(value['error'] as String);
      }
      if (response.statusCode < 200 || response.statusCode >= 300) {
        throw const HostRequestException('Could not update access settings. Try again.');
      }
      return Map<String, dynamic>.from(value);
    });

  @override
  Future<void> quitHost() async {
    _stopping = true;
    try {
      // Finish a connection already in flight before shutting down its host.
      await _connecting;
      await _request('shutdown', post: true);
      for (final client in _idleReads) {
        client.close(force: true);
      }
      _idleReads.clear();
      try {
        await _socket?.close().timeout(const Duration(seconds: 2));
      } on TimeoutException {
        // Shutdown is already acknowledged; the listener check below remains
        // authoritative even if a WebSocket close handshake stalls.
      }
      _socket = null;
      // Wait for our authenticated host to release its listener. Do not use
      // start()/reconnect or kill processes by their shared executable name.
      final deadline = DateTime.now().add(const Duration(seconds: 12));
      while (DateTime.now().isBefore(deadline)) {
        try {
          final socket = await Socket.connect(
            endpoint.host,
            endpoint.port,
            timeout: const Duration(milliseconds: 300),
          );
          socket.destroy();
        } on SocketException {
          return;
        }
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
      throw StateError('The local recorder host did not finish shutting down.');
    } catch (_) {
      _stopping = false;
      rethrow;
    }
  }

  Future<void> _connect() {
    if (_stopping) throw StateError('The desktop host is shutting down.');
    return _connecting ??= _open().whenComplete(() => _connecting = null);
  }

  Future<void> _open() async {
    if (_socket != null) return;
    try {
      await _openSocket();
    } catch (_) {
      if (_stopping) rethrow;
      final replacement = await start();
      endpoint = replacement.endpoint;
      token = replacement.token;
      instanceId = replacement.instanceId;
      await _openSocket();
    }
  }

  Future<void> _openSocket() async {
    final socket = await WebSocket.connect(
      endpoint.replace(scheme: 'ws', path: '/ws').toString(),
      headers: {HttpHeaders.authorizationHeader: 'Bearer $token'},
    ).timeout(const Duration(seconds: 3));
    resetMailbox();
    _socket = socket;
    var binary = true;
    socket.listen(
      (data) {
        if (!identical(_socket, socket)) return;
        if (data is String) {
          receiveHostFrame(data);
        } else if (data is List<int>) {
          // A WS message is a single frame, without the native batch prefix.
          // Preserve its position relative to sync_epoch and disconnect.
          final frame = parseBinary(
            data is Uint8List ? data : Uint8List.fromList(data),
          );
          if (frame != null) {
            receiveHostFrame(frame);
          } else if (binary) {
            // An independently running host may use a different wire version.
            binary = false;
            socket.add(Cmds.hello(false));
          }
        }
      },
      onDone: () {
        if (identical(_socket, socket)) _socket = null;
      },
      onError: (_) {
        if (identical(_socket, socket)) _socket = null;
      },
    );
    socket.add(Cmds.hello());
  }

  @override
  Future<String> boot() async {
    await _connect();
    return 'desktop';
  }

  @override
  Future<void> cmd(String clientId, String json) async {
    final socket = _socket;
    if (_stopping || socket == null || socket.readyState != WebSocket.open) {
      throw StateError('Host disconnected. No command sent.');
    }
    checkHostCommand(json);
    socket.add(json);
  }

  @override
  Future<List<Object>> poll(String clientId, int cap) async {
    if (_socket == null || _stopping) await _connect();
    return drainHostFrames(cap);
  }

  @override
  Future<Uint8List> pollBinary(String clientId, int cap) async =>
      throw UnsupportedError('WebSocket telemetry is delivered by poll');
  @override
  Future<void> resync(String clientId) async {
    await _connect();
    _socket!.add(Cmds.info());
  }
}
