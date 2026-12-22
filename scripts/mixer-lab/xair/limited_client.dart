import 'dart:convert';
import 'dart:io';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

extension LimitedClient on XairProbe {
  /// Pair a second client, as another device does, and let it control only
  /// the given strips as a musician. Main mix faders need their own right.
  Future<LabClient> limitedClient(
    List<String> strips, {
    bool? mainFaders,
  }) async {
    final token = Platform.environment['OPENFADER_RECORDER_TOKEN'];
    if (token == null) throw Blocked('Client access checks need Linux');
    // The host makes its own certificate, and the lab has only loopback.
    final http = HttpClient()
      ..badCertificateCallback = (_, host, _) => host == '127.0.0.1';
    Future<Map> post(
      Uri target, [
      Map body = const {},
      bool accepted = true,
    ]) async {
      final request = await http.postUrl(target);
      request.headers
        ..set(HttpHeaders.authorizationHeader, 'Bearer $token')
        ..contentType = ContentType.json;
      request.write(jsonEncode(body));
      final response = await request.close();
      final reply = jsonDecode(await utf8.decodeStream(response)) as Map;
      require(
        (response.statusCode == 200) == accepted,
        '${target.path} failed: $reply',
      );
      return reply;
    }

    Future<Map> admin(String action, [Map body = const {}]) =>
        post(uri.replace(scheme: 'http', path: '/api/remote/v1/$action'), body);

    final port = (await admin('enable', {
      'ip': '127.0.0.1',
      'port': 0,
    }))['port'];
    final secret = (await admin('pairing'))['secret'];
    final paired = await post(Uri.parse('https://127.0.0.1:$port/pair'), {
      'secret': secret,
    });
    final client = LabClient(
      await WebSocket.connect(
        'wss://127.0.0.1:$port/ws',
        headers: {'Authorization': 'Bearer ${paired['token']}'},
        customClient: http,
      ),
    );
    client.socket.add(Cmds.hello(false, true));
    await until(
      () => client.epoch != null && client.caps != null,
      'Limited client attachment',
    );
    final request = await http.getUrl(
      uri.replace(scheme: 'http', path: '/api/remote/v1/clients'),
    );
    request.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
    final view =
        jsonDecode(await utf8.decodeStream(await request.close())) as Map;
    final access = view['access'] as Map,
        catalogue = access['catalogue'] as Map;
    final offered = [
      for (final target in catalogue['targets'] as List)
        if ((target as Map)['kind'] == 'in') target['key'],
    ];
    require(
      offered.length == console.inputs,
      'Inputs offered for access: $offered',
    );
    Map grant(List<String> strips) => {
      'revision': access['revision'],
      'scope': 'client',
      'client_id': paired['client_id'],
      'role': 'musician',
      'driver': catalogue['driver'],
      'epoch': catalogue['epoch'],
      'strips': strips,
      'main_faders': ?mainFaders,
      'protect_new': true,
    };
    if (console.inputs < 16) {
      // A channel without a connector cannot be granted either.
      await post(
        uri.replace(scheme: 'http', path: '/api/remote/v1/access'),
        grant([...strips, stripKey('ch', console.inputs + 1)]),
        false,
      );
    }
    await admin('access', grant(strips));
    // A read-only client reports the same role, without strips.
    await until(
      () =>
          (client.latest['client_policy']?['allowed_strips'] as List?)
              ?.length ==
          strips.length,
      'Musician role',
    );
    return client;
  }
}
