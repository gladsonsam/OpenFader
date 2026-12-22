import 'dart:convert';

import '../../../app/lib/core/destination_controls.dart';
import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

/// The simulator keeps faders on the nearest of 1024 positions.
double faderStep(double value) => (value * 1023).round() / 1023;

/// Bus and FX send levels have 161 positions on the shared fader curve.
double sendWire(double db) => db >= -10
    ? (db + 30) / 40
    : db >= -30
    ? (db + 50) / 80
    : db >= -60
    ? (db + 70) / 160
    : (db + 90) / 480;

var _request = 0;
String requestId(String kind) => 'lab-$kind-${++_request}';

/// Addresses and reviewed commands shared by the mixing scenarios.
extension XairMixing on XairProbe {
  /// Every strip as (global index, family key, position).
  Iterable<(int, String, int)> get strips sync* {
    for (final f in families) {
      for (var n = 1; n <= (f['count'] as int); n++) {
        yield ((f['first'] as int) + n - 1, f['key'] as String, n);
      }
    }
  }

  String root(String family, int n) => switch (family) {
    'ch' => '/ch/${'$n'.padLeft(2, '0')}',
    'aux' => '/rtn/aux',
    'fxret' => '/rtn/$n',
    'bus' => '/bus/$n',
    'fxsnd' => '/fxsend/$n',
    'main' => '/lr',
    'dca' => '/dca/$n',
    _ => throw StateError('Unknown family $family'),
  };
  String faderPath(String family, int n) =>
      '${root(family, n)}/${family == 'dca' ? '' : 'mix/'}fader';
  String onPath(String family, int n) =>
      '${root(family, n)}/${family == 'dca' ? '' : 'mix/'}on';
  String sendPath(String family, int n, int slot, String leaf) =>
      '${root(family, n)}/mix/${'$slot'.padLeft(2, '0')}/$leaf';

  /// Wait for a reply to [id], by request id.
  Future<Map<String, dynamic>> reply(
    String type,
    String id, [
    LabClient? client,
  ]) async {
    final from = client ?? this;
    Map<String, dynamic>? found;
    await until(() {
      if (from.latest[type]?['request_id'] == id) found = from.latest[type];
      return found != null;
    }, '$type for $id; latest ${from.latest[type]}');
    return found!;
  }

  Future<Map<String, dynamic>> review(
    String command,
    String type,
    Map<String, Object?> body, {
    LabClient? client,
    int? session,
  }) {
    final from = client ?? this;
    final id = requestId(command);
    from.socket.add(
      jsonEncode({
        'cmd': command,
        'request_id': id,
        'epoch': session ?? from.epoch,
        'driver': 'xair',
        ...body,
      }),
    );
    return reply(type, id, from);
  }

  List<DestinationControlVm> rows(
    String target,
    String surface, [
    LabClient? client,
  ]) {
    final all = (client ?? this).latest['destination_controls']!;
    return [
      for (final row in all['controls'] as List)
        if ((row as Map)['target'] == target && row['surface'] == surface)
          DestinationControlVm.fromJson(
            all['epoch'] as int,
            row.cast<String, dynamic>(),
          )!,
    ];
  }

  DestinationControlVm row(String target, String surface, String id) =>
      rows(target, surface).singleWhere((r) => r.id == id);

  /// Send a destination control the way the app does: bound to the exact rows
  /// the operator saw. Older [seen] rows make a stale edit.
  Future<Map<String, dynamic>> setRow(
    String target,
    String surface,
    String id,
    double value, {
    List<DestinationControlVm>? seen,
    LabClient? client,
    bool accepted = true,
  }) async {
    final guard = seen ?? rows(target, surface, client);
    final request = requestId('row');
    (client ?? this).socket.add(
      Cmds.destinationParam(
        request,
        guard.singleWhere((r) => r.id == id),
        value,
        guard: guard,
      ),
    );
    final result = await reply('destination_control_result', request, client);
    require(
      result['accepted'] == accepted,
      '$target $id = $value: expected accepted=$accepted, got $result',
    );
    return result;
  }

  /// Wait until the engine shows [value], confirmed by the mixer.
  Future<void> shows(String target, String surface, String id, double value) =>
      until(() {
        final found = rows(target, surface).where((r) => r.id == id);
        return found.length == 1 &&
            found.single.authority == 'verified' &&
            same(found.single.value, value);
      }, 'Engine row $target/$surface/$id = $value');

  Future<void> changeRow(
    String path,
    Object wire,
    String target,
    String surface,
    String id,
    double value,
  ) async {
    await remember(path);
    await setRow(target, surface, id, value);
    await settles(path, wire);
    await shows(target, surface, id, value);
  }

  Future<void> externalRow(
    String path,
    Object wire,
    String target,
    String surface,
    String id,
    double value,
  ) async {
    await remember(path);
    await native.write(path, wire);
    await settles(path, wire);
    await shows(target, surface, id, value);
  }

  /// A rejected edit must leave the mixer alone.
  Future<void> refuses(String path, String json) async {
    final before = await native.read(path);
    try {
      await command(json, reject: true);
    } on StateError {
      throw StateError('$path: the engine accepted $json');
    }
    require(
      same(await native.read(path), before),
      '$path changed after a rejected edit',
    );
  }

  /// Wait until the engine shows a value, whether or not it just changed.
  Future<void> holds(int ch, String field, Object expected) => until(
    () => same(values['$ch/$field'], expected),
    'Engine value $ch/$field = $expected; has ${values['$ch/$field']}',
  );

  /// The guard the app sends with an edit that covers a linked pair.
  Map<String, Object> linkedExpect(
    List<int> members,
    List<String> fields, {
    required bool linked,
  }) => {
    'epoch': '$epoch',
    'link': linked,
    'members': jsonEncode({
      for (final ch in members)
        '$ch': {for (final f in fields) f: values['$ch/$f']},
    }),
  };

  /// The FX slot state an operator saw: [target, generation, revision].
  String fxMode(int slot) {
    final mode = row('fx/0$slot', 'fx', 'insert_mode');
    return jsonEncode([mode.target, mode.generation, mode.revision]);
  }

  /// Faders and mutes. An FX send master also names the FX slot mode.
  String stripEdit(int ch, String family, int n, String field, Object value) =>
      family == 'fxsnd'
      ? Cmds.paramGuarded(ch, field, value, {
          'epoch': '$epoch',
          'mode': fxMode(n),
        })
      : field == 'fader'
      ? Cmds.fader(ch, (value as num).toDouble(), stripKey(family, n))
      : Cmds.mute(ch, value as bool, stripKey(family, n));

  String panEdit(int ch, num value, {bool linked = false}) => Cmds.paramGuarded(
    ch,
    'pan',
    value,
    linkedExpect([ch], ['pan'], linked: linked),
  );

  /// Reviews are refused until the first full read of the mixer is done.
  Future<void> loaded() async {
    final end = DateTime.now().add(const Duration(seconds: 15));
    while (true) {
      final reply = await review('input_link', 'input_link_result', {
        'key': stripKey('ch', 1),
        'linked': true,
        'operation': 'preview',
      });
      if (reply['status'] == 'preview') return;
      require(DateTime.now().isBefore(end), 'Mixer never loaded: $reply');
    }
  }

  Future<void> linkChannels(int odd, bool on) async {
    final key = stripKey('ch', odd);
    final path = '/config/chlink/$odd-${odd + 1}';
    await remember(path);
    final preview = await review('input_link', 'input_link_result', {
      'key': key,
      'linked': on,
      'operation': 'preview',
    });
    require(preview['status'] == 'preview', 'Link review: $preview');
    final applied = await review('input_link', 'input_link_result', {
      'key': key,
      'linked': on,
      'operation': 'apply',
      'preview_id': preview['preview_id'],
    });
    require(applied['status'] == 'confirmed', 'Link apply: $applied');
    await settles(path, on ? 1 : 0);
    await holds(strip('ch', odd), 'link', on);
    await holds(strip('ch', odd + 1), 'link', on);
  }

  /// One step of a reviewed setup action. Apply takes its [preview].
  Future<Map<String, dynamic>> setup(
    String operation,
    String action, [
    Map<String, String>? values,
    Map<String, dynamic>? preview,
    String? secret,
  ]) => review('setup_action', 'setup_action_result', {
    'action': action,
    'operation': operation,
    'values': ?values,
    'preview_id': ?preview?['preview_id'],
    'secret': ?secret,
  });

  Future<void> linkBuses(int odd, bool on) async {
    final path = '/config/buslink/$odd-${odd + 1}';
    final id = 'pair_${odd}_${odd + 1}';
    await remember(path);
    final preview = await setup('preview', 'bus_link', {
      'pair': id,
      'linked': '$on',
    });
    require(preview['status'] == 'preview', 'Bus link review: $preview');
    final applied = await setup('apply', 'bus_link', null, preview);
    require(applied['status'] == 'confirmed', 'Bus link: $applied');
    await settles(path, on ? 1 : 0);
    await shows('bus_links', 'bus_link', id, on ? 1 : 0);
  }
}
