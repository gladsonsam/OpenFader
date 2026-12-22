// Network faults and mixer restarts for the connection and meter checks.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../osc.dart';

/// A UDP proxy in front of the simulator. The engine connects to [address].
class FaultProxy {
  static const address = '127.0.0.2';
  static const broadcast = '127.255.255.255';
  final Process _process;
  final _replies = StreamController<String>.broadcast();
  final _errors = StringBuffer();
  FaultProxy._(this._process) {
    _process.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen(_replies.add, onDone: _replies.close);
    _process.stderr.transform(utf8.decoder).listen(_errors.write);
  }

  static Future<FaultProxy> start({String target = '127.0.0.1'}) async {
    final script = Platform.script.resolve('xair/udp_proxy.py').toFilePath();
    final proxy = FaultProxy._(
      await Process.start('python3', [
        '-B',
        script,
        '--listen=$address:10024',
        '--target=$target:10024',
        '--broadcast=$broadcast',
      ]),
    );
    await proxy._answer('ready');
    return proxy;
  }

  Future<void> _answer(String expected) async {
    final reply = await _replies.stream.first
        .timeout(const Duration(seconds: 10))
        .catchError((Object e) => 'no answer ($e): $_errors');
    require(reply == expected, 'UDP proxy: $reply');
  }

  /// Settings are described in udp_proxy.py. Omitted settings do not change.
  Future<void> set(Map<String, Object?> settings) async {
    final done = _answer('ok');
    _process.stdin.writeln(jsonEncode(settings));
    await done;
  }

  /// What the engine sent under the watched prefix since the last call.
  Future<List<List<Object?>>> seen() async {
    final reply = _replies.stream.first.timeout(const Duration(seconds: 10));
    _process.stdin.writeln(jsonEncode({'seen': true}));
    return [for (final row in jsonDecode(await reply) as List) row as List];
  }

  Future<void> clear() => set({
    'drop': 0,
    'duplicate': 0,
    'delay': 0,
    'jitter': 0,
    'silent': false,
    'target': '127.0.0.1:10024',
    'model': null,
    'firmware': null,
    'watch': null,
  });

  Future<void> stop() async {
    _process.kill();
    await _process.exitCode;
  }
}

/// A second simulator that a check may stop and start.
class SpareMixer {
  static const address = '127.0.0.3';
  final Process _process;
  SpareMixer._(this._process);

  static Future<SpareMixer> start() async {
    final raw = Platform.environment['OPENFADER_LAB_EMULATOR'];
    require(raw != null, 'Run this check through lab.py');
    final config = jsonDecode(raw!) as Map;
    final command = [
      for (final a in config['command'] as List)
        a == '127.0.0.1' ? address : '$a',
    ];
    final process = await Process.start(
      command.first,
      command.sublist(1),
      environment: (config['env'] as Map).cast<String, String>(),
    );
    final ready = Completer<void>();
    for (final stream in [process.stdout, process.stderr]) {
      stream.transform(utf8.decoder).transform(const LineSplitter()).listen((
        line,
      ) {
        if (line.contains('listening on udp') && !ready.isCompleted) {
          ready.complete();
        }
      });
    }
    try {
      await ready.future.timeout(const Duration(seconds: 20));
    } catch (_) {
      process.kill();
      rethrow;
    }
    return SpareMixer._(process);
  }

  /// Stop without a goodbye, like a mixer that lost power.
  Future<void> cutPower() async {
    _process.kill(ProcessSignal.sigkill);
    await _process.exitCode;
  }
}
