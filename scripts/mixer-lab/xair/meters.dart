import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'faults.dart';

double _db(num level) => level <= 0 ? -128 : 20 * math.log(level) / math.ln10;
String _pad(int n) => '$n'.padLeft(2, '0');

/// Records all telemetry of one engine client, with the longest silence.
class MeterFeed {
  final WebSocket socket;
  List<double> levels = const [];
  final reduction = <int, (double, double)>{};
  final automix = <int, double?>{};
  Map<String, Map> outputs = const {};

  /// The mixer connection that [outputs] belongs to.
  int? outputsEpoch;
  Map? spectrum;
  final _clock = Stopwatch()..start();
  final _last = <String, int>{}, _worst = <String, int>{};
  final counts = <String, int>{};

  MeterFeed._(this.socket) {
    socket.listen((raw) {
      if (raw is! String) return;
      final e = jsonDecode(raw) as Map<String, dynamic>;
      switch (e['type']) {
        case 'meters':
          levels = [for (final v in e['levels'] as List) (v as num).toDouble()];
          if (levels.isNotEmpty) _seen('levels');
        case 'gr':
          reduction[e['ch'] as int] = (
            (e['gate'] as num).toDouble(),
            (e['comp'] as num).toDouble(),
          );
          _seen('reduction');
        case 'gr_batch':
          for (final row in (e['rows'] as List).cast<List>()) {
            reduction[row[0] as int] = (
              (row[1] as num).toDouble(),
              (row[2] as num).toDouble(),
            );
          }
          _seen('reduction');
        case 'automix_gain_batch':
          // Every batch is complete. A channel it leaves out has no value.
          final rows = (e['rows'] as List).cast<List>();
          automix
            ..updateAll((_, _) => null)
            ..addAll({
              for (final row in rows) row[0] as int: (row[1] as num).toDouble(),
            });
          if (rows.isNotEmpty) _seen('automix');
        case 'automix_gain':
          automix[e['ch'] as int] = (e['db'] as num?)?.toDouble();
          if (e['db'] != null) _seen('automix');
        case 'output_meters':
          outputs = {
            for (final f in (e['frames'] as List).cast<Map>())
              f['target'] as String: f,
          };
          outputsEpoch = e['epoch'] as int?;
          // The banks arrive separately, so time each of them.
          for (final bank in outputs.keys.map(_bank).toSet()) {
            _seen(bank);
          }
        case 'audio_spectrum':
          spectrum = e;
          if ((e['bins_db'] as List).isNotEmpty) _seen('spectrum');
      }
    });
  }

  static String _bank(String target) {
    final parts = target.split('/');
    return parts.length < 3 ? parts.first : parts.take(2).join('/');
  }

  static Future<MeterFeed> open(Uri uri) async {
    final feed = MeterFeed._(await openEngine(uri));
    feed.socket.add(Cmds.hello(false, true));
    return feed;
  }

  void _seen(String stream) {
    final now = _clock.elapsedMilliseconds;
    final gap = now - (_last[stream] ?? now);
    _worst[stream] = math.max(gap, _worst[stream] ?? 0);
    _last[stream] = now;
    counts[stream] = (counts[stream] ?? 0) + 1;
  }

  /// Longest silence of each stream over [time], including a stream that stops.
  Future<Map<String, int>> silence(Duration time) async {
    final start = _clock.elapsedMilliseconds;
    _worst.clear();
    for (final key in _last.keys) {
      _last[key] = start;
    }
    await Future<void>.delayed(time);
    final now = _clock.elapsedMilliseconds;
    return {
      for (final e in _last.entries)
        e.key: math.max(_worst[e.key] ?? 0, now - e.value),
    };
  }

  Future<void> close() => socket.close();
}

/// Meter blobs read straight from the simulator on a separate subscription.
class WireMeters {
  final RawDatagramSocket _socket;
  final NativeOsc _native;
  final frames = <int, List<double>>{};
  late final Timer _renewal;
  WireMeters._(this._socket, this._native) {
    _socket.listen((event) {
      if (event != RawSocketEvent.read) return;
      final data = _socket.receive()?.data;
      if (data == null) return;
      final end = data.indexOf(0);
      final id = int.tryParse(
        utf8.decode(data.sublist(0, end)).split('/').last,
      );
      if (id == null) return;
      // Address, ",b", then a big-endian blob size and a little-endian count.
      final at = (end ~/ 4 + 1) * 4 + 4;
      final view = ByteData.sublistView(data, at);
      final count = view.getInt32(4, Endian.little);
      require(view.getInt32(0) == 4 + 2 * count, 'Meter $id blob size');
      frames[id] = [
        for (var i = 0; i < count; i++)
          view.getInt16(8 + 2 * i, Endian.little) / 256,
      ];
    });
    _subscribe();
    _renewal = Timer.periodic(const Duration(seconds: 2), (_) => _subscribe());
  }

  static Future<WireMeters> open(NativeOsc native) async => WireMeters._(
    await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0),
    native,
  );

  void _subscribe() {
    for (var id = 1; id <= 8; id++) {
      _socket.send(
        _native.packet('/meters', '/meters/$id'),
        _native.address,
        _native.port,
      );
    }
  }

  void close() {
    _renewal.cancel();
    _socket.close();
  }
}

extension XairMeters on XairProbe {
  /// Every lane gets its own level, so a swapped lane cannot go unnoticed.
  /// Slot order: Behringer's meter list, also in the simulator's meters.yaml.
  static double _seed(int bank, int slot) => switch (bank) {
    1 => -(8 + 1.5 * slot),
    2 => -(9 + 1.25 * slot),
    3 => -(5 + 1.2 * slot),
    4 => -(5 + 0.7 * slot),
    5 => -(7 + 1.6 * slot),
    6 =>
      slot < 16
          ? -(2 + 3.5 * slot)
          : slot < 32
          ? -(1.0 + slot - 16)
          : -(1.25 + 2 * (slot - 32)),
    7 => -(0.5 + 0.7 * slot),
    _ => -(11.0 + 6 * slot),
  };
  static const _sizes = {
    1: 40,
    2: 36,
    3: 56,
    4: 100,
    5: 44,
    6: 39,
    7: 16,
    8: 4,
  };

  /// Strip index and its slots in the main level bank.
  Map<int, List<int>> get _levelLanes => {
    for (var i = 0; i < 16; i++) strip('ch', i + 1): [i],
    strip('aux', 1): [16, 17],
    for (var i = 0; i < 4; i++) strip('fxret', i + 1): [18 + 2 * i, 19 + 2 * i],
    for (var i = 0; i < 6; i++) strip('bus', i + 1): [26 + i],
    for (var i = 0; i < 4; i++) strip('fxsnd', i + 1): [32 + i],
    strip('main', 1): [36, 37],
  };

  /// Connector, FX and DCA meters with their bank and slots on this console.
  Map<String, (int, List<int>)> get _outputLanes => {
    for (var i = 0; i < console.auxOutputs; i++)
      'physical/aux/${_pad(i + 1)}': (5, [i]),
    'physical/main': (5, [6, 7]),
    if (console.ultranet)
      for (var i = 0; i < 16; i++) 'physical/p16/${_pad(i + 1)}': (5, [8 + i]),
    if (console.usbInterface)
      for (var i = 0; i < 18; i++) 'physical/usb/${_pad(i + 1)}': (5, [24 + i]),
    'physical/phones': (5, [42, 43]),
    for (var i = 0; i < console.inputs; i++)
      'input/${i < console.micPreamps ? 'mic' : 'line'}/${_pad(i + 1)}': (2, [i]),
    for (var i = 0; i < 2; i++)
      'input/${console.usbInterface ? 'aux' : 'usb'}/${_pad(i + 1)}': (
        2,
        [16 + i],
      ),
    // The aux lanes carry the stick player where there is no aux input.
    if (console.usbInterface)
      for (var i = 0; i < 18; i++) 'input/usb/${_pad(i + 1)}': (2, [18 + i]),
    for (var i = 0; i < 4; i++) ...{
      'dca/${_pad(i + 1)}': (8, [i]),
      'fxret/${_pad(i + 1)}': (1, [18 + 2 * i, 19 + 2 * i]),
      'fx/${_pad(i + 1)}/input': (3, [14 * i, 14 * i + 1]),
      'fx/${_pad(i + 1)}/output': (3, [14 * i + 12, 14 * i + 13]),
    },
  };

  static bool _near(double a, double b) => (a - b).abs() < 0.05;

  /// The first lane that differs from the independent subscription, if any.
  String? _levelFault(MeterFeed feed, WireMeters wire) {
    final main = wire.frames[1], dca = wire.frames[8];
    if (main == null || dca == null) return 'no independent frames';
    if (feed.levels.isEmpty) return 'no engine levels';
    double louder(List<int> slots) =>
        slots.map((s) => main[s]).reduce(math.max);
    final expected = {
      for (final e in _levelLanes.entries) e.key: louder(e.value),
      for (var i = 0; i < 4; i++) strip('dca', i + 1): dca[i],
    };
    if (feed.levels.length != expected.length) {
      return '${feed.levels.length} levels for ${expected.length} strips';
    }
    for (final e in expected.entries) {
      final shown = _db(feed.levels[e.key]);
      if (!_near(shown, e.value)) {
        return 'strip ${e.key} shows $shown dB, mixer sends ${e.value} dB';
      }
    }
    return null;
  }

  String? _outputFault(MeterFeed feed, WireMeters wire, {bool? inferred}) {
    if (feed.outputsEpoch != epoch) return 'frames of an earlier connection';
    for (final e in _outputLanes.entries) {
      final frame = feed.outputs[e.key];
      final bank = wire.frames[e.value.$1];
      if (frame == null || bank == null) return 'no frame for ${e.key}';
      final shown = [for (final v in frame['levels'] as List) _db(v as num)];
      final sent = [for (final s in e.value.$2) bank[s]];
      if (shown.length != sent.length ||
          [for (var i = 0; i < sent.length; i++) i]
              .any((i) => !_near(shown[i], sent[i]))) {
        return '${e.key} shows $shown dB, mixer sends $sent dB';
      }
      if (inferred != null && (frame['inferred'] == true) != inferred) {
        return '${e.key} inferred is ${frame['inferred']}';
      }
    }
    final extra = feed.outputs.keys.toSet().difference(
      _outputLanes.keys.toSet(),
    );
    return extra.isEmpty ? null : 'meters without a connector: $extra';
  }

  String? _reductionFault(MeterFeed feed, WireMeters wire) {
    final bank = wire.frames[6];
    if (bank == null) return 'no independent frames';
    final comp = {
      for (var i = 0; i < 16; i++) strip('ch', i + 1): 16 + i,
      for (var i = 0; i < 6; i++) strip('bus', i + 1): 32 + i,
      strip('main', 1): 38,
    };
    for (final e in comp.entries) {
      final shown = feed.reduction[e.key];
      final gate = e.key < 16 ? -bank[e.key] : 0.0;
      if (shown == null ||
          !_near(shown.$1, gate) ||
          !_near(shown.$2, -bank[e.value])) {
        return 'strip ${e.key} shows $shown, mixer sends '
            '($gate, ${-bank[e.value]})';
      }
    }
    final extra = feed.reduction.keys.toSet().difference(comp.keys.toSet());
    return extra.isEmpty ? null : 'reduction on strips without it: $extra';
  }

  Future<void> _agree(String what, String? Function() fault) async {
    String? last;
    try {
      await until(() => (last = fault()) == null, what);
    } on TimeoutException {
      throw StateError('$what: $last');
    }
  }

  Future<void> metersPass() async {
    final feed = await MeterFeed.open(uri);
    final wire = await WireMeters.open(native);
    try {
      for (final bank in _sizes.entries) {
        for (var slot = 0; slot < bank.value; slot++) {
          final path = '/-sim/meter/idle/${bank.key}/$slot';
          await native.write(path, _seed(bank.key, slot));
          // Reading it back also keeps the simulator from dropping packets.
          await native.read(path);
        }
      }
      await check('The simulator sends the seeded meter slots', () async {
        await _agree('Independent subscription', () {
          for (final bank in _sizes.entries) {
            final frame = wire.frames[bank.key];
            if (frame?.length != bank.value) {
              return 'bank ${bank.key} has ${frame?.length} slots';
            }
            for (var i = 0; i < bank.value; i++) {
              if (!_near(frame![i], _seed(bank.key, i))) {
                return 'bank ${bank.key} slot $i is ${frame[i]}';
              }
            }
          }
          return null;
        });
      });
      await check(
        'Every strip shows its own level',
        () => _agree('Strip levels', () => _levelFault(feed, wire)),
      );
      await check(
        'Gate and compressor reduction are on the right strips',
        () => _agree('Gain reduction', () => _reductionFault(feed, wire)),
      );
      await check('Automix gain is on the right channels', () async {
        await _agree('Automix gain', () {
          final bank = wire.frames[7]!;
          for (var i = 0; i < 16; i++) {
            final shown = feed.automix[i];
            if (shown == null || !_near(shown, bank[i])) {
              return 'channel ${i + 1} shows $shown, mixer sends ${bank[i]}';
            }
          }
          return null;
        });
      });
      await check(
        'Connector meters match the console and are not marked uncertain',
        () => _agree('Connector meters', () {
          final listed = (latest['state']!['output_meter_targets'] as List)
              .toSet();
          final wanted = _outputLanes.keys.toSet();
          if (listed.length != wanted.length || !listed.containsAll(wanted)) {
            return 'listed but absent ${listed.difference(wanted)}, '
                'missing ${wanted.difference(listed)}';
          }
          return _outputFault(feed, wire, inferred: false);
        }),
      );
      await check('One moved slot moves one strip', () async {
        final before = [...feed.levels];
        await native.write('/-sim/meter/idle/1/28', -3.0);
        final bus = strip('bus', 3);
        await until(
          () => feed.levels.isNotEmpty && _near(_db(feed.levels[bus]), -3),
          'Bus 3 level',
        );
        for (var i = 0; i < before.length; i++) {
          require(
            i == bus || feed.levels[i] == before[i],
            'Strip $i moved with bus 3',
          );
        }
        await native.write('/-sim/meter/idle/1/28', _seed(1, 28));
      });
      await _spectrumChecks(feed, wire);
      await check('Meters and RTA run without a gap past 10 seconds', () async {
        final ch = strip('ch', 5);
        try {
          await command(Cmds.spectrumTarget(ch));
          await until(() => feed.spectrum?['ch'] == ch, 'Spectrum');
          await _agree('Strip levels', () => _levelFault(feed, wire));
          final gaps = await feed.silence(const Duration(seconds: 13));
          final late = {
            for (final e in gaps.entries)
              if (e.value > 500) e.key: e.value,
          };
          require(late.isEmpty, 'Longest silence in ms: $late');
        } finally {
          await command(Cmds.spectrumTarget(null));
        }
      });
      await _staleChecks(feed, wire);
    } finally {
      wire.close();
      await feed.close();
    }
  }

  Future<void> _spectrumChecks(MeterFeed feed, WireMeters wire) async {
    const source = '/-stat/rta/source', position = '/-stat/rta/pos';
    Future<void> follows(int ch) => _agree('Spectrum of strip $ch', () {
      final frame = feed.spectrum, bank = wire.frames[4]!;
      if (frame == null || frame['ch'] != ch) return 'source ${frame?['ch']}';
      final bins = (frame['bins_db'] as List).cast<num>();
      if (bins.length != bank.length) return '${bins.length} bins';
      for (var i = 0; i < bins.length; i++) {
        if (!_near(bins[i].toDouble(), bank[i])) {
          return 'bin $i shows ${bins[i]}, mixer sends ${bank[i]}';
        }
      }
      return null;
    });
    await remember(source);
    await remember(position);
    await check('RTA selects a channel, a bus and the main mix', () async {
      try {
        // Selector numbers: channels 0 to 15, buses 21 to 26, main 31.
        for (final (ch, number) in [
          (strip('ch', 5), 4),
          (strip('bus', 2), 22),
          (strip('main', 1), 31),
        ]) {
          await command(Cmds.spectrumTarget(ch));
          await settles(source, number);
          await follows(ch);
        }
      } finally {
        await command(Cmds.spectrumTarget(null));
      }
      await settles(source, originals[source]!);
      await until(
        () => (feed.spectrum?['bins_db'] as List?)?.isEmpty ?? true,
        'Released spectrum clears',
      );
    });
  }

  Future<void> _staleChecks(MeterFeed feed, WireMeters wire) async {
    final proxy = await FaultProxy.start();
    Future<void> connectThrough(String? firmware) async {
      final before = epoch;
      await proxy.set({'firmware': firmware});
      await command(Cmds.disconnect());
      await attach(FaultProxy.address);
      await until(() => epoch != before, 'New mixer connection');
      await _agree('Strip levels', () => _levelFault(feed, wire));
    }

    try {
      await check('A silent mixer clears every meter', () async {
        await connectThrough(null);
        await _agree('Connector meters', () => _outputFault(feed, wire));
        await proxy.set({'silent': true});
        final reductions = feed.counts['reduction'];
        final watch = Stopwatch()..start();
        await until(
          () =>
              feed.levels.isEmpty &&
              feed.outputs.isEmpty &&
              feed.automix.values.every((v) => v == null),
          'Meters clear',
        );
        require(
          watch.elapsedMilliseconds < 2000,
          'Old meters stayed for ${watch.elapsedMilliseconds} ms',
        );
        require(reductions != null, 'No gain reduction before the silence');
        final stopped = feed.counts['reduction'];
        await Future<void>.delayed(const Duration(seconds: 1));
        require(
          feed.counts['reduction'] == stopped,
          'Old gain reduction still sent',
        );
        await proxy.set({'silent': false});
        await _agree('Strip levels', () => _levelFault(feed, wire));
        await _agree('Connector meters', () => _outputFault(feed, wire));
        await _agree('Gain reduction', () => _reductionFault(feed, wire));
      });
      await check('Meters work on older and unlisted firmware', () async {
        for (final firmware in ['1.20', '1.17', '1.99']) {
          await connectThrough(firmware);
          await _agree('$firmware meters', () => _outputFault(feed, wire));
          // Lanes that nobody checked on this firmware stay marked.
          final marked = feed.outputs['physical/main']!['inferred'] == true;
          require(
            marked == (firmware != '1.20'),
            'Firmware $firmware marks its connector meters $marked',
          );
        }
      });
    } finally {
      await command(Cmds.disconnect());
      await proxy.stop();
      await attach();
    }
  }
}
