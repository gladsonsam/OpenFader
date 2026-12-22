import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'faults.dart';

/// Every value one parameter had, on the mixer or as an engine client saw it.
class ValueHistory {
  final values = <double>[];

  /// Engine only: the engine said that the mixer confirmed the value.
  final confirmed = <double>[];
  bool has(double value) => values.any((v) => same(v, value));
}

/// Another OSC client on the simulator, registered for change messages.
class OscWatcher {
  final RawDatagramSocket _socket;
  final NativeOsc _native;
  final faders = <String, ValueHistory>{};
  late final Timer _renewal;
  OscWatcher._(this._socket, this._native) {
    _socket.listen((event) {
      final data = event == RawSocketEvent.read
          ? _socket.receive()?.data
          : null;
      if (data == null) return;
      final path = utf8.decode(data.sublist(0, data.indexOf(0)));
      if (!path.endsWith('/mix/fader') || data.length < 8) return;
      final value = ByteData.sublistView(data).getFloat32(data.length - 4);
      faders.putIfAbsent(path, ValueHistory.new).values.add(value);
    });
    _register();
    _renewal = Timer.periodic(const Duration(seconds: 2), (_) => _register());
  }

  static Future<OscWatcher> open(NativeOsc native) async => OscWatcher._(
    await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0),
    native,
  );

  void _register() => send('/xremote');
  void send(String path, [Object? value]) =>
      _socket.send(_native.packet(path, value), _native.address, _native.port);

  void close() {
    _renewal.cancel();
    _socket.close();
  }
}

/// An engine client that keeps every fader value and how sure the engine was.
class FaderFeed {
  final WebSocket socket;
  final faders = <int, ValueHistory>{};
  FaderFeed._(this.socket) {
    socket.listen((raw) {
      if (raw is! String) return;
      final e = jsonDecode(raw) as Map<String, dynamic>;
      final (value, authority) = switch (e['type']) {
        'param' when e['field'] == 'fader' => (e['value'], e['authority']),
        'params' => (
          (e['values'] as Map)['fader'],
          (e['authority'] as Map?)?['fader'],
        ),
        _ => (null, null),
      };
      if (value is! num) return;
      final row = faders.putIfAbsent(e['ch'] as int, ValueHistory.new);
      row.values.add(value.toDouble());
      if (authority == 'verified') row.confirmed.add(value.toDouble());
    });
  }

  static Future<FaderFeed> open(Uri uri) async {
    final feed = FaderFeed._(await WebSocket.connect('$uri'));
    feed.socket.add(Cmds.hello(false, true));
    return feed;
  }
}

double _step(int n) => n / 1023;
String _fader(int channel) => '/ch/${'$channel'.padLeft(2, '0')}/mix/fader';

extension XairLifecycle on XairProbe {
  String _move(int channel, int step) =>
      Cmds.fader(strip('ch', channel), _step(step), stripKey('ch', channel));

  Future<void> _link(String state) =>
      until(() => latest['link']?['state'] == state, 'Link $state');

  /// The engine shows what the mixer has, whatever that is by now.
  Future<void> _agrees(int channel, NativeOsc mixer) async {
    final key = '${strip('ch', channel)}/fader';
    final end = DateTime.now().add(const Duration(seconds: 15));
    while (true) {
      final actual = await mixer.read(_fader(channel));
      if (same(values[key], actual)) return;
      require(
        DateTime.now().isBefore(end),
        'Channel $channel shows ${values[key]}, mixer has $actual',
      );
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
  }

  /// Edit while the engine recovers. It refuses an edit made for the session
  /// that it just replaced, and the user repeats it. Any other error fails.
  Future<void> _editAfterRecovery(String json) async {
    for (var replaced = 0; ; replaced++) {
      final session = epoch;
      final start = errors.length;
      socket.add(Cmds.bindLiveEdit(json, session));
      await barrier();
      final found = errors.sublist(start);
      if (found.isEmpty) return;
      require(
        replaced < 3 &&
            epoch != session &&
            found.every(
              (e) => '${e['message']}'.startsWith('Mixer connection changed'),
            ),
        'Command error: $found',
      );
    }
  }

  Future<void> lifecyclePass() async {
    await check('Every model answers the shared strip layout', () async {
      final layout = {for (final f in families) f['key']: f['count']};
      const expected = {
        'ch': 16,
        'aux': 1,
        'fxret': 4,
        'bus': 6,
        'fxsnd': 4,
        'main': 1,
        'dca': 4,
      };
      require(
        layout.length == expected.length &&
            expected.entries.every((e) => layout[e.key] == e.value),
        'Unexpected layout $layout',
      );
    });
    await check(
      'Disconnect blocks writes and reconnect starts a new session',
      () async {
        final path = _fader(1);
        final original = await remember(path);
        final first = epoch;
        await command(Cmds.disconnect());
        require(latest['link']?['state'] == 'disconnected', 'Still connected');
        final closed = epoch;
        require(closed != first, 'Disconnect kept the old session');
        await command(_move(1, 512), reject: true);
        await settles(path, original);
        await attach();
        require(epoch != closed, 'Reconnect reused the closed session');
        await change(path, _step(255), _move(1, 255));
      },
    );
    await _sharedSession();
    final proxy = await FaultProxy.start();
    try {
      await _identity(proxy);
      await _silence(proxy);
      await _badNetwork(proxy);
    } finally {
      await command(Cmds.disconnect());
      await proxy.stop();
    }
    await _restart();
    await attach();
  }

  Future<void> _sharedSession() async {
    await check('Two engine clients and another OSC client agree', () async {
      final other = await partner();
      final osc = await OscWatcher.open(native);
      try {
        for (final n in [2, 3, 4]) {
          await remember(_fader(n));
        }
        final (mine, theirs) = (sequence, other.sequence);
        // All three edit at the same time, each on its own channel.
        osc.send(_fader(4), _step(300));
        await Future.wait([
          command(_move(2, 100)),
          other.command(_move(3, 200)),
        ]);
        for (final (n, step) in [(2, 100), (3, 200), (4, 300)]) {
          await settles(_fader(n), _step(step));
          final ch = strip('ch', n);
          await observes(ch, 'fader', _step(step), since: mine);
          await other.observes(ch, 'fader', _step(step), since: theirs);
          await until(
            () => osc.faders[_fader(n)]?.has(_step(step)) ?? false,
            'OSC client sees channel $n',
          );
        }
        // All three edit one channel. The mixer decides, everyone follows.
        osc.send(_fader(2), _step(700));
        await Future.wait([
          command(_move(2, 500)),
          other.command(_move(2, 600)),
        ]);
        await _agrees(2, native);
        final last = await native.read(_fader(2));
        await until(
          () => same(other.values['${strip('ch', 2)}/fader'], last),
          'Second client agrees on channel 2',
        );
      } finally {
        osc.close();
        await other.close();
      }
    });
  }

  Future<List<Map>> _devices(String type, String request) async {
    socket.add(request);
    await until(
      () => latest['device_operation_complete']?['request_id'] == type,
      '$type completes',
    );
    return (latest['devices']!['list'] as List).cast<Map>();
  }

  Future<void> _identity(FaultProxy proxy) async {
    final name = console.name;
    Map? row(List<Map> rows) =>
        rows.where((d) => d['ip'] == FaultProxy.address).firstOrNull;
    Set<String> controls() => {for (final p in params) p['id'] as String};
    final known = controls();
    final targets = '${latest['state']!['output_meter_targets']}';
    await command(Cmds.disconnect());
    await check('Discovery finds and names the mixer', () async {
      for (final model in [name, '$name V2']) {
        await proxy.set({'model': model});
        final id = 'discover $model';
        final found = row(await _devices(id, Cmds.discoverDevices(id)));
        require(found?['model'] == model, '$model was listed as $found');
      }
    });
    for (final model in [name, '${name}V2', '$name V2', '${name}W']) {
      await check('A mixer that reports $model is identified', () async {
        await proxy.set({'model': model});
        final id = 'refresh $model';
        final found = row(
          await _devices(id, Cmds.refreshDevices(id, [FaultProxy.address])),
        );
        require(found?['model'] == model, 'Listed as $found');
        await command(Cmds.connectDevice(found!['id'] as String));
        await until(
          () => latest['info']?['model'] == model && caps != null,
          'Identity of $model',
        );
        await _link('connected');
        final got = controls();
        require(
          got.length == known.length && got.containsAll(known),
          'Controls differ: ${known.difference(got)} ${got.difference(known)}',
        );
        await barrier();
        require(
          '${latest['state']!['output_meter_targets']}' == targets,
          'Connector meters differ',
        );
        await command(Cmds.disconnect());
      });
    }
    await check('Foreign and unknown mixers are refused', () async {
      await attach();
      for (final model in ['X32', '${name}X', 'XR24', 'XAIR99', '']) {
        await proxy.set({'model': model});
        final errors = await command(
          Cmds.connect('xair', FaultProxy.address),
          reject: true,
        );
        require(
          errors.any((e) => '${e['message']}'.contains('not an X-Air mixer')),
          '$model refused for another reason: $errors',
        );
      }
      // The refused mixer must not replace the one in use.
      await _link('connected');
      require(latest['link']?['ip'] == '127.0.0.1', 'Link ${latest['link']}');
      await change(_fader(1), _step(77), _move(1, 77));
      await command(Cmds.disconnect());
    });
    await proxy.clear();
  }

  Future<void> _silence(FaultProxy proxy) async {
    await check('A silent mixer shows as lost and recovers', () async {
      await remember(_fader(5));
      await attach(FaultProxy.address);
      await _agrees(5, native);
      final feed = await FaderFeed.open(uri);
      final session = epoch;
      await proxy.set({'silent': true});
      // An edit in the first seconds cannot be confirmed by a silent mixer.
      final early = sequence;
      socket.add(Cmds.bindLiveEdit(_move(5, 111), epoch));
      await _link('reconnecting');
      require(sequence > early, 'No answer to the lost edit');
      final before = await native.read(_fader(5));
      await command(_move(5, 222), reject: true);
      // Changes that the engine cannot see while the mixer is silent.
      await native.write(_fader(5), _step(333));
      await settles(_fader(5), _step(333));
      final ch = strip('ch', 5);
      final claims = feed.faders[ch]?.confirmed ?? const [];
      require(
        claims.every((v) => same(v, before)),
        'Confirmed without the mixer: $claims, mixer had $before',
      );
      final since = sequence;
      await proxy.set({'silent': false});
      await _link('connected');
      await observes(ch, 'fader', _step(333), since: since);
      require(epoch == session, 'Recovery started another session');
      await change(_fader(5), _step(444), _move(5, 444));
      await feed.socket.close();
    });
    await check('Connecting to a silent mixer fails with a reason', () async {
      await command(Cmds.disconnect());
      await proxy.set({'silent': true});
      final errors = await command(
        Cmds.connect('xair', FaultProxy.address),
        reject: true,
      );
      require(
        errors.any((e) => '${e['message']}'.contains('no reply')),
        'Other reason: $errors',
      );
      require(latest['link']?['state'] != 'connected', 'Shows as connected');
      await proxy.clear();
    });
  }

  Future<void> _badNetwork(FaultProxy proxy) async {
    const faults = {
      'delay': {'delay': 0.15},
      'loss': {'drop': 0.15},
      'duplicates': {'duplicate': 0.5},
      'reordering': {'jitter': 0.12},
      'all of them': {
        'delay': 0.03,
        'drop': 0.1,
        'duplicate': 0.2,
        'jitter': 0.06,
      },
    };
    await attach(FaultProxy.address);
    for (final fault in faults.entries) {
      await check('Fader moves survive ${fault.key}', () async {
        final path = _fader(6);
        await remember(path);
        await _agrees(6, native);
        final osc = await OscWatcher.open(native);
        final feed = await FaderFeed.open(uri);
        osc.faders
            .putIfAbsent(path, ValueHistory.new)
            .values
            .add(await native.read(path) as double);
        try {
          await proxy.set(fault.value);
          for (var i = 1; i <= 25; i++) {
            socket.add(Cmds.bindLiveEdit(_move(6, 40 * i), epoch));
            await Future<void>.delayed(const Duration(milliseconds: 40));
          }
          // Agreement has to come while the network is still bad.
          await _agrees(6, native);
          await Future<void>.delayed(const Duration(seconds: 1));
          await _agrees(6, native);
          final mixer = osc.faders[path]!;
          final claims = feed.faders[strip('ch', 6)]?.confirmed ?? const [];
          final invented = claims.where((v) => !mixer.has(v)).toList();
          require(
            invented.isEmpty,
            'Confirmed values the mixer never had: $invented',
          );
        } finally {
          await proxy.clear();
          osc.close();
          await feed.socket.close();
        }
      });
    }
  }

  Future<void> _restart() async {
    await check('A restarted mixer replaces the old values', () async {
      final spareOsc = NativeOsc(
        address: InternetAddress(SpareMixer.address),
        port: 10024,
      );
      var mixer = await SpareMixer.start();
      try {
        await attach(SpareMixer.address);
        final factory = await spareOsc.read(_fader(7));
        await command(_move(7, 600));
        await _agrees(7, spareOsc);
        require(!same(await spareOsc.read(_fader(7)), factory), 'No change');
        await mixer.cutPower();
        mixer = await SpareMixer.start();
        require(same(await spareOsc.read(_fader(7)), factory), 'Not restarted');
        await _agrees(7, spareOsc);
        await _link('connected');
        // The engine has to register for change messages again.
        await spareOsc.write(_fader(8), _step(321));
        await _agrees(8, spareOsc);
        await until(
          () => (latest['meters']?['levels'] as List?)?.isNotEmpty ?? false,
          'Meters after the restart',
        );
        await _editAfterRecovery(_move(8, 654));
        require(
          same(await spareOsc.read(_fader(8)), _step(654)),
          'The edit after the restart did not arrive',
        );
        await _agrees(8, spareOsc);
        await command(Cmds.disconnect());
      } finally {
        await mixer.cutPower();
      }
    });
  }
}
