import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';

/// Connectors on each console, from the makers' specification sheets.
class Console {
  final String name;
  final int inputs, micPreamps, auxOutputs;
  final bool ultranet, usbInterface;
  const Console(
    this.name, {
    this.inputs = 16,
    this.micPreamps = 16,
    this.auxOutputs = 6,
    this.ultranet = true,
    this.usbInterface = true,
  });
}

const consoles = [
  Console('XR18'),
  Console('X18'),
  Console('MR18'),
  Console(
    'XR16',
    micPreamps: 8,
    auxOutputs: 4,
    ultranet: false,
    usbInterface: false,
  ),
  Console(
    'XR12',
    inputs: 12,
    micPreamps: 4,
    auxOutputs: 2,
    ultranet: false,
    usbInterface: false,
  ),
  Console(
    'MR12',
    inputs: 12,
    micPreamps: 4,
    auxOutputs: 2,
    ultranet: false,
    usbInterface: false,
  ),
];

/// A host that also records asks every client for its token.
Future<WebSocket> openEngine(Uri uri) {
  final token = Platform.environment['OPENFADER_RECORDER_TOKEN'];
  return WebSocket.connect(
    '$uri',
    headers: {if (token != null) 'Authorization': 'Bearer $token'},
  );
}

/// One engine client. [XairProbe] can open more to test shared sessions.
class LabClient {
  final WebSocket socket;
  late final StreamSubscription<dynamic> _subscription;
  final latest = <String, Map<String, dynamic>>{};
  final counts = <String, int>{};
  final values = <String, Object?>{}, observed = <String, int>{};
  final errors = <Map<String, dynamic>>[], events = <Map<String, dynamic>>[];
  Map<String, dynamic>? caps;
  var sequence = 0;

  LabClient(this.socket) {
    _subscription = socket.listen((raw) {
      if (raw is! String) return;
      final e = jsonDecode(raw) as Map<String, dynamic>;
      final type = e['type'] as String;
      sequence++;
      latest[type] = e;
      counts[type] = (counts[type] ?? 0) + 1;
      if (type != 'meters' && events.length < 5000) events.add(e);
      void set(Object? ch, String field, Object? value) {
        values['$ch/$field'] = value;
        observed['$ch/$field'] = sequence;
      }

      switch (type) {
        case 'caps' when e['driver'] == 'xair':
          caps = e;
        case 'error':
          errors.add(e);
        case 'sync_epoch':
          values.clear();
          observed.clear();
        case 'param_invalidated':
          for (final field in e['fields'] as List) {
            values.remove('${e['ch']}/$field');
            observed.remove('${e['ch']}/$field');
          }
        case 'params':
          (e['values'] as Map).forEach((k, v) => set(e['ch'], '$k', v));
        case 'param':
          set(e['ch'], e['field'] as String, e['value']);
      }
    });
  }

  int? get epoch => latest['sync_epoch']?['epoch'] as int?;

  /// Hello is answered on the same serialized stream, even with no mixer.
  Future<void> barrier() async {
    final start = counts['hello'] ?? 0;
    socket.add(Cmds.hello(false, true));
    await until(() => (counts['hello'] ?? 0) > start, 'Command completion');
  }

  Future<void> _commands = Future.value();

  /// Send one command and return its errors. An unexpected result throws.
  /// Overlapping calls take turns: replies and errors do not name a command.
  Future<List<Map<String, dynamic>>> command(
    String json, {
    bool reject = false,
  }) async {
    final previous = _commands;
    final done = Completer<void>();
    _commands = done.future;
    final List<Map<String, dynamic>> found;
    try {
      await previous;
      final start = errors.length;
      socket.add(Cmds.bindLiveEdit(json, epoch));
      await barrier();
      found = errors.sublist(start);
    } finally {
      done.complete();
    }
    require(
      reject ? found.isNotEmpty : found.isEmpty,
      reject ? 'Expected a rejection' : 'Command error: $found',
    );
    return found;
  }

  /// Wait until the engine reports [expected] in an event newer than [since].
  Future<void> observes(
    int ch,
    String field,
    Object? expected, {
    required int since,
  }) => until(
    () =>
        (observed['$ch/$field'] ?? 0) > since &&
        same(values['$ch/$field'], expected),
    'Engine observation of $ch/$field = $expected; '
    'last value ${values['$ch/$field']}',
  );

  Future<void> close() async {
    await _subscription.cancel();
    await socket.close();
  }
}

class XairProbe extends LabClient {
  final Uri uri;
  final Console console;

  /// Reads and writes the simulator directly, without the engine.
  final native = NativeOsc(port: 10024);
  final results = <Map<String, Object?>>[];
  final originals = <String, Object>{};

  XairProbe(this.uri, this.console, super.socket);

  List<Map> get families => (caps!['topology'] as List).cast<Map>();
  List<Map> get params => (caps!['params'] as List).cast<Map>();
  Map family(String key) => families.singleWhere((f) => f['key'] == key);

  /// Global strip index for a 1-based position in a family.
  int strip(String key, int position) =>
      (family(key)['first'] as int) + position - 1;
  String stripKey(String key, int position) =>
      (family(key)['strip_keys'] as List)[position - 1] as String;

  Future<LabClient> partner() async {
    final client = LabClient(await openEngine(uri));
    client.socket.add(Cmds.hello(false, true));
    await until(
      () => client.epoch != null && client.caps != null,
      'Second client attachment',
    );
    return client;
  }

  Future<void> check(String name, Future<void> Function() run) async {
    final watch = Stopwatch()..start();
    var status = 'pass';
    String? reason;
    try {
      await run();
    } on Blocked catch (e) {
      (status, reason) = ('blocked', e.reason);
    } catch (e) {
      (status, reason) = ('fail', '$e');
    }
    results.add({
      'check': name,
      'status': status,
      if (reason != null) 'reason': reason,
      'elapsed_ms': watch.elapsedMilliseconds,
    });
    stdout.writeln(
      '${status.toUpperCase()} $name${reason == null ? '' : ': $reason'}',
    );
  }

  /// Read a leaf and restore it when the probe finishes.
  Future<Object> remember(String path) async {
    final value = await native.read(path);
    originals.putIfAbsent(path, () => value);
    return value;
  }

  /// Send an engine command, then read the result from the simulator.
  Future<void> change(String path, Object expected, String json) async {
    await remember(path);
    await command(json);
    await settles(path, expected);
  }

  /// Change a leaf behind the engine's back, then wait for the engine to see it.
  Future<void> external(
    String path,
    Object wire,
    int ch,
    String field,
    Object? expected,
  ) async {
    await remember(path);
    final since = sequence;
    await native.write(path, wire);
    await settles(path, wire);
    await observes(ch, field, expected, since: since);
  }

  /// Independent readback with time for the write to arrive.
  Future<void> settles(String path, Object expected) async {
    final end = DateTime.now().add(const Duration(seconds: 3));
    while (true) {
      final actual = await native.read(path);
      if (same(actual, expected)) return;
      require(
        DateTime.now().isBefore(end),
        '$path expected $expected, simulator has $actual',
      );
      await Future<void>.delayed(const Duration(milliseconds: 40));
    }
  }

  /// Connect the engine. [address] can be a proxy in front of the simulator.
  Future<void> attach([String address = '127.0.0.1']) async {
    socket.add(Cmds.hello(false, true));
    socket.add(Cmds.connect('xair', address));
    await until(
      () =>
          caps != null &&
          epoch != null &&
          latest['info']?['driver'] == 'xair' &&
          latest['info']?['model'] == console.name,
      '${console.name} attachment',
    );
    await barrier();
  }

  Future<void> finish(String path, String? scenario) async {
    final failures = <String>[];
    for (final entry in originals.entries) {
      try {
        await native.write(entry.key, entry.value);
        await settles(entry.key, entry.value);
      } catch (e) {
        failures.add('${entry.key}: $e');
      }
    }
    results.add({
      'check': 'Restore changed simulator values',
      'status': failures.isEmpty ? 'pass' : 'fail',
      'leaf_count': originals.length,
      'failures': failures,
    });
    await close();
    await File(path).writeAsString(
      '${const JsonEncoder.withIndent('  ').convert({
        'time_utc': DateTime.now().toUtc().toIso8601String(),
        'fixture': console.name.toLowerCase(),
        'scenario': scenario ?? 'full',
        'checks': results,
        'caps': caps,
        'engine_errors': errors,
        'limits': ['Simulator evidence only: no physical desk, audio, USB or screen was checked.', 'Only the simulated XR18 was measured against a desk. The other models are derived from it.'],
      })}\n',
    );
    exitCode = results.any((r) => r['status'] == 'fail')
        ? 1
        : results.any((r) => r['status'] == 'blocked')
        ? 2
        : 0;
  }
}
