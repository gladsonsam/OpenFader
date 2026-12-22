import 'dart:convert';
import 'dart:math' as math;

import '../../../app/lib/core/destination_controls.dart';
import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

/// One processor setting: engine field, desk leaf and the desk's own scale.
class Leaf {
  final String field, path;
  final int steps;

  /// Engine value at a step, and the wire value for the same step.
  final Object Function(int step) value, wire;
  const Leaf(this.field, this.path, this.steps, this.value, this.wire);

  Leaf.linear(String field, String path, double low, double high, int steps)
    : this(
        field,
        path,
        steps,
        (i) => low + (high - low) * i / (steps - 1),
        (i) => i / (steps - 1),
      );

  Leaf.log(String field, String path, double low, double high, int steps)
    : this(
        field,
        path,
        steps,
        (i) => low * math.pow(high / low, i / (steps - 1)),
        (i) => i / (steps - 1),
      );

  Leaf.choice(String field, String path, int count)
    : this(field, path, count, (i) => i, (i) => i);

  Leaf.toggle(String field, String path)
    : this(field, path, 2, (i) => i == 1, (i) => i);
}

const _ratios = [
  1.1,
  1.3,
  1.5,
  2.0,
  2.5,
  3.0,
  4.0,
  5.0,
  7.0,
  10.0,
  20.0,
  100.0,
];
const _geqBands = [
  '20', '25', '31.5', '40', '50', '63', '80', '100', '125', '160', '200', //
  '250', '315', '400', '500', '630', '800', '1k', '1k25', '1k6', '2k',
  '2k5', '3k15', '4k', '5k', '6k3', '8k', '10k', '12k5', '16k', '20k',
];

List<Leaf> _gate(String root) => [
  Leaf.toggle('gate_on', '$root/gate/on'),
  Leaf.choice('gate_mode', '$root/gate/mode', 5),
  Leaf.linear('gate_thr', '$root/gate/thr', -80, 0, 161),
  Leaf.linear('gate_range', '$root/gate/range', 3, 60, 58),
  Leaf.linear('gate_att', '$root/gate/attack', 0, 120, 121),
  Leaf.log('gate_hold', '$root/gate/hold', 0.02, 2000, 101),
  Leaf.log('gate_rel', '$root/gate/release', 5, 4000, 101),
  Leaf.choice('gate_key_src', '$root/gate/keysrc', 23),
  Leaf.toggle('gate_filter_on', '$root/gate/filter/on'),
  Leaf.choice('gate_filter_type', '$root/gate/filter/type', 9),
  Leaf.log('gate_filter_freq', '$root/gate/filter/f', 20, 20000, 201),
];

List<Leaf> _compressor(String root, {bool key = true}) => [
  Leaf.toggle('comp_on', '$root/dyn/on'),
  Leaf.choice('comp_mode', '$root/dyn/mode', 2),
  Leaf.choice('comp_det', '$root/dyn/det', 2),
  Leaf.choice('comp_env', '$root/dyn/env', 2),
  Leaf.linear('comp_thr', '$root/dyn/thr', -60, 0, 121),
  Leaf('comp_ratio', '$root/dyn/ratio', 12, (i) => _ratios[i], (i) => i),
  Leaf.linear('comp_knee', '$root/dyn/knee', 0, 5, 6),
  Leaf.linear('comp_makeup', '$root/dyn/mgain', 0, 24, 49),
  Leaf.linear('comp_att', '$root/dyn/attack', 0, 120, 121),
  Leaf.log('comp_hold', '$root/dyn/hold', 0.02, 2000, 101),
  Leaf.log('comp_rel', '$root/dyn/release', 5, 4000, 101),
  Leaf.linear('comp_mix', '$root/dyn/mix', 0, 100, 51),
  Leaf.toggle('comp_auto', '$root/dyn/auto'),
  if (key) Leaf.choice('comp_key_src', '$root/dyn/keysrc', 23),
  Leaf.toggle('comp_filter_on', '$root/dyn/filter/on'),
  Leaf.choice('comp_filter_type', '$root/dyn/filter/type', 9),
  Leaf.log('comp_filter_freq', '$root/dyn/filter/f', 20, 20000, 201),
];

List<Leaf> _eq(String root, int bands) => [
  Leaf.toggle('eq_on', '$root/eq/on'),
  for (var n = 1; n <= bands; n++) ...[
    Leaf.linear('eq${n}_gain', '$root/eq/$n/g', -15, 15, 121),
    Leaf.log('eq${n}_freq', '$root/eq/$n/f', 20, 20000, 201),
    Leaf.log('eq${n}_q', '$root/eq/$n/q', 10, 0.3, 72),
    Leaf.choice('eq${n}_type', '$root/eq/$n/type', 6),
  ],
];

/// Engine values are 32-bit, so large Hz and ms values need a relative match.
bool _near(Object? actual, Object? expected) => actual is num && expected is num
    ? (actual - expected).abs() <= 0.0005 + expected.abs() * 0.0002
    : actual == expected;

extension XairProcessing on XairProbe {
  int get _ch1 => strip('ch', 1);
  Object? _value(int ch, String field) => values['$ch/$field'];

  Future<void> _sees(int ch, String field, Object? expected, int since) =>
      until(
        () =>
            (observed['$ch/$field'] ?? 0) > since &&
            _near(_value(ch, field), expected),
        'Engine observation of $ch/$field = $expected; '
        'last value ${_value(ch, field)}',
      );

  /// The snapshot the app attaches to an edit: the session, the stereo link
  /// and every setting that shares a native block with [field].
  Future<Map<String, Object>> _snapshot(int ch, String field) async {
    final kind = families.lastWhere((f) => ch >= (f['first'] as int))['kind'];
    final rows = <String, Object>{};
    for (final id in _linkedFields(field)) {
      final scopes = params.singleWhere((p) => p['id'] == id)['scopes'] as List;
      if (!scopes.contains(kind)) continue;
      await until(() => _value(ch, id) != null, 'Engine value of $ch/$id');
      rows[id] = _value(ch, id)!;
    }
    return {
      'epoch': '$epoch',
      'link': kind == 'in' && _value(ch, 'link') == true,
      'members': jsonEncode({'$ch': rows}),
    };
  }

  List<String> _linkedFields(String field) {
    for (final row
        in params.singleWhere((p) => p['id'] == field)['presentations']
                as List? ??
            const []) {
      if (row is Map && row['linked_fields'] is List) {
        return (row['linked_fields'] as List).cast<String>();
      }
    }
    return const [];
  }

  Future<String> _edit(int ch, String field, Object value) async =>
      _linkedFields(field).isEmpty
      ? Cmds.param(ch, field, value)
      : Cmds.paramGuarded(ch, field, value, await _snapshot(ch, field));

  /// Write one step of every leaf through the engine, then read the desk.
  Future<void> _command(
    int ch,
    List<Leaf> leaves,
    int Function(Leaf) at,
  ) async {
    for (final leaf in leaves) {
      if (leaf.field.startsWith('eq') && leaf.field.endsWith('_gain')) {
        // Cut and shelf shapes have no Q, and cuts have no gain.
        final type = leaf.field.replaceFirst('_gain', '_type');
        final path = '${leaf.path.substring(0, leaf.path.length - 1)}type';
        await change(path, 2, await _edit(ch, type, 2));
      }
      await change(
        leaf.path,
        leaf.wire(at(leaf)),
        await _edit(ch, leaf.field, leaf.value(at(leaf))),
      );
    }
  }

  /// Change every leaf on the desk, then wait for the engine to report it.
  Future<void> _desk(int ch, List<Leaf> leaves, int Function(Leaf) at) async {
    for (final leaf in leaves) {
      await remember(leaf.path);
    }
    final since = sequence;
    for (final leaf in leaves) {
      await native.write(leaf.path, leaf.wire(at(leaf)));
    }
    for (final leaf in leaves) {
      await settles(leaf.path, leaf.wire(at(leaf)));
      await _sees(ch, leaf.field, leaf.value(at(leaf)), since);
    }
  }

  /// Both ends, a middle step and a desk edit on the first strip, then a
  /// command and a desk edit on the last one.
  Future<void> _sweep(
    int first,
    List<Leaf> firstLeaves, [
    int? last,
    List<Leaf>? lastLeaves,
  ]) async {
    int top(Leaf l) => l.steps - 1;
    int middle(Leaf l) => l.steps == 2 ? 1 : l.steps ~/ 3;
    int other(Leaf l) => l.steps == 2 ? 0 : l.steps * 2 ~/ 3;
    await _command(first, firstLeaves, top);
    await _command(first, firstLeaves, (_) => 0);
    await _command(first, firstLeaves, middle);
    await _desk(first, firstLeaves, other);
    if (last != null) {
      await _command(last, lastLeaves!, middle);
      await _desk(last, lastLeaves, other);
    }
  }

  Future<void> _refused(String path, String json) async {
    final before = await native.read(path);
    final errors = await command(json, reject: true);
    // A missing snapshot is refused too, and would prove nothing here.
    final message = '${errors.first['message']}';
    require(!message.startsWith('Reopen'), 'Refused for a guard: $message');
    await settles(path, before);
  }

  /// The values the app sends with a guarded input-stage or preamp edit.
  Future<Map<String, Object>> _expect(int ch, String field) async {
    final fields = [
      field,
      if (field == 'gain' || field == 'phantom') ...[
        'source',
        'xair:preamp_state',
      ] else
        'xair:input_stage',
    ];
    await until(
      () => fields.every((f) => _value(ch, f) != null),
      'Engine values of $ch: $fields',
    );
    return {for (final f in fields) f: _value(ch, f)!};
  }

  Future<void> _guarded(
    int ch,
    String field,
    Object value,
    String path,
    Object wire,
  ) async {
    await remember(path);
    await _expect(ch, field);
    if (_near(_value(ch, field), value)) return settles(path, wire);
    final since = sequence;
    await command(
      Cmds.paramGuarded(ch, field, value, await _expect(ch, field)),
    );
    await settles(path, wire);
    await _sees(ch, field, value, since);
  }

  Map _state(int ch) =>
      jsonDecode(_value(ch, 'xair:preamp_state') as String) as Map;

  /// Select an analog source on the desk and wait for the matching preamp.
  Future<void> _deskSource(int ch, int source, String label) async {
    final path = '/ch/${'${ch + 1}'.padLeft(2, '0')}/config/insrc';
    await remember(path);
    await native.write(path, source);
    await settles(path, source);
    await until(
      () =>
          _value(ch, 'source') == label &&
          _value(ch, 'xair:preamp_state') is String &&
          _state(ch)['source'] == label,
      'Source $label on ${ch + 1}; engine has ${_value(ch, 'source')}',
    );
  }

  String _socket(int n) => n <= console.micPreamps
      ? 'Mic $n'
      : n <= console.inputs
      ? 'Line $n'
      : 'Input $n';

  Map _route(int ch, String target) =>
      (latest['routing']?['destinations'] as List? ?? const [])
          .cast<Map>()
          .firstWhere(
            (r) => r['strip'] == ch && r['target'] == target,
            orElse: () => throw StateError('No $target route for $ch'),
          );

  Map _plane(String key) => ((caps!['routing'] as Map)['planes'] as List)
      .cast<Map>()
      .firstWhere((p) => p['key'] == key, orElse: () => const {});

  String _patch(Map route, String? group, int index, {String? expected}) =>
      jsonEncode({
        'cmd': 'route_patch',
        'driver': 'xair',
        'epoch': (caps!['routing'] as Map)['epoch'],
        'destination': route['destination'],
        'expected': expected ?? route['label'],
        'guard': route['guard'],
        'source': group == null ? null : {'group': group, 'index': index},
      });

  Future<void> _routeTo(
    int ch,
    String target,
    String? group,
    int index,
    String path,
    Object wire,
  ) async {
    await remember(path);
    final row = _route(ch, target);
    if (row['group'] == (group ?? '') && row['index'] == index) return;
    await command(_patch(row, group, index));
    await settles(path, wire);
    await until(() {
      final now = _route(ch, target);
      return now['group'] == (group ?? '') && now['index'] == index;
    }, 'Route $target of ${ch + 1} to $group $index');
  }

  List<DestinationControlVm> _rows(String surface, String target) => [
    for (final raw
        in (latest['destination_controls']?['controls'] as List? ?? const []))
      if (raw['surface'] == surface && raw['target'] == target)
        DestinationControlVm.fromJson(
          latest['destination_controls']!['epoch'] as int,
          raw as Map,
        )!,
  ];

  DestinationControlVm _row(String surface, String target, String id) =>
      _rows(surface, target).firstWhere(
        (r) => r.id == id,
        orElse: () => throw StateError('No $surface control $target/$id'),
      );

  Future<void> _rowIs(String surface, String target, String id, num value) =>
      until(
        () => _rows(
          surface,
          target,
        ).any((r) => r.id == id && _near(r.value, value)),
        '$target/$id = $value',
      );

  /// Send a destination edit and return its message, or null when accepted.
  Future<String?> _destination(
    DestinationControlVm row,
    double value, {
    List<DestinationControlVm>? guard,
  }) async {
    final id = 'processing-${sequence}-${row.target}-${row.id}';
    socket.add(
      Cmds.destinationParam(
        id,
        row,
        value,
        guard: guard ?? _rows(row.surface, row.target),
      ),
    );
    bool ours(Map e) =>
        e['type'] == 'destination_control_result' && e['request_id'] == id;
    Map? reply;
    await until(() {
      final e = latest['destination_control_result'];
      if (e != null && ours(e)) reply = e;
      return reply != null;
    }, 'Result for ${row.target}/${row.id}');
    return reply!['accepted'] == true ? null : '${reply!['message']}';
  }

  Future<void> _set(
    String surface,
    String target,
    String id,
    double value,
    String path,
    Object wire,
  ) async {
    await remember(path);
    await until(
      () => _rows(surface, target).any((r) => r.id == id && r.value != null),
      'Current value of $target/$id',
    );
    final row = _row(surface, target, id);
    if (!_near(row.value, value)) {
      final error = await _destination(row, value);
      require(error == null, '$target/$id: $error');
    }
    await settles(path, wire);
    await _rowIs(surface, target, id, value);
  }

  /// A change made on the desk reaches the control, and an edit prepared
  /// before that change is refused.
  Future<void> _staleRow(
    String surface,
    String target,
    String id,
    String path,
    Object wire,
    double value,
    double attempt,
  ) async {
    await remember(path);
    final row = _row(surface, target, id);
    final guard = _rows(surface, target);
    require(!_near(row.value, value), 'The desk edit would change nothing');
    await native.write(path, wire);
    await settles(path, wire);
    await _rowIs(surface, target, id, value);
    require(
      await _destination(row, attempt, guard: guard) != null,
      'A stale edit of $target/$id was accepted',
    );
    await settles(path, wire);
  }

  Future<Map> _processor(
    int ch,
    String key,
    String processor, {
    String? field,
    Object? value,
    Map? guard,
  }) async {
    final id = 'processing-$sequence-$key-$processor-$field';
    socket.add(
      jsonEncode({
        'cmd': 'input_processor',
        'request_id': id,
        'epoch': epoch,
        'ch': ch,
        'key': key,
        'processor': processor,
        if (field != null) ...{'field': field, 'value': value, 'guard': guard},
      }),
    );
    await until(
      () => latest['input_processor_result']?['request_id'] == id,
      'Processor result $field',
    );
    return latest['input_processor_result']!;
  }

  Map _processorRow(Map snapshot, String id) =>
      (snapshot['rows'] as List).cast<Map>().singleWhere((r) => r['id'] == id);

  Future<void> processingPass() async {
    final ch1 = _ch1, ch16 = strip('ch', 16);
    final buses = [strip('bus', 1), strip('bus', 6)];
    final main = strip('main', 1);

    await check('Gate, every setting', () async {
      await _sweep(ch1, _gate('/ch/01'), ch16, _gate('/ch/16'));
    });
    await check('Channel compressor, every setting', () async {
      await _sweep(ch1, _compressor('/ch/01'), ch16, _compressor('/ch/16'));
    });
    await check('Bus compressor, every setting', () async {
      await _sweep(
        buses[0],
        _compressor('/bus/1'),
        buses[1],
        _compressor('/bus/6'),
      );
    });
    await check('Main compressor, every setting but a key source', () async {
      await _sweep(main, _compressor('/lr', key: false));
      await command(Cmds.param(main, 'comp_key_src', 1), reject: true);
    });
    await check('Channel EQ, four bands', () async {
      await _sweep(ch1, _eq('/ch/01', 4), ch16, _eq('/ch/16', 4));
      await command(Cmds.param(ch1, 'eq5_gain', 3.0), reject: true);
      await change('/ch/01/eq/1/type', 0, await _edit(ch1, 'eq1_type', 0));
      await _refused('/ch/01/eq/1/g', await _edit(ch1, 'eq1_gain', 3.0));
    });
    await check('Return EQ, four bands', () async {
      await _sweep(
        strip('fxret', 1),
        _eq('/rtn/1', 4),
        strip('fxret', 4),
        _eq('/rtn/4', 4),
      );
      final aux = strip('aux', 1), leaves = _eq('/rtn/aux', 4);
      await _command(aux, leaves, (l) => l.steps == 2 ? 1 : l.steps ~/ 3);
      await _desk(aux, leaves, (l) => l.steps == 2 ? 0 : l.steps * 2 ~/ 3);
    });
    await check('Bus EQ, six bands', () async {
      await _sweep(buses[0], _eq('/bus/1', 6), buses[1], _eq('/bus/6', 6));
    });
    await check('Main EQ, six bands', () async {
      await _sweep(main, _eq('/lr', 6));
    });
    await check('Out of range processing is refused', () async {
      for (final (field, value, path) in <(String, Object, String)>[
        ('gate_thr', 1.0, '/ch/01/gate/thr'),
        ('gate_thr', -81.0, '/ch/01/gate/thr'),
        ('gate_mode', 5, '/ch/01/gate/mode'),
        ('gate_key_src', 23, '/ch/01/gate/keysrc'),
        ('gate_filter_type', 9, '/ch/01/gate/filter/type'),
        ('comp_ratio', 101.0, '/ch/01/dyn/ratio'),
        ('comp_mix', 101.0, '/ch/01/dyn/mix'),
        ('eq1_gain', 16.0, '/ch/01/eq/1/g'),
        ('eq1_freq', 10.0, '/ch/01/eq/1/f'),
        ('eq1_type', 6, '/ch/01/eq/1/type'),
        ('automix_group', 3, '/ch/01/automix/group'),
        ('color', 16, '/ch/01/config/color'),
      ]) {
        await _refused(path, await _edit(ch1, field, value));
      }
    });

    await check('A second client sees and shares processing edits', () async {
      final other = await partner();
      try {
        final since = other.sequence;
        final threshold = _gate('/ch/01')[2];
        await _command(ch1, [threshold], (_) => 77);
        await other.observes(
          ch1,
          'gate_thr',
          threshold.value(77),
          since: since,
        );
      } finally {
        await other.close();
      }
    });

    await check('Names and colours on every strip family', () async {
      const roots = {
        'ch': ['/ch/01', '/ch/16'],
        'aux': ['/rtn/aux'],
        'fxret': ['/rtn/1', '/rtn/4'],
        'bus': ['/bus/1', '/bus/6'],
        'fxsnd': ['/fxsend/1', '/fxsend/4'],
        'main': ['/lr'],
        'dca': ['/dca/1', '/dca/4'],
      };
      for (final entry in roots.entries) {
        for (final (i, root) in entry.value.indexed) {
          final ch = strip(
            entry.key,
            i == 0 ? 1 : family(entry.key)['count'] as int,
          );
          final name = '$root/config/name', color = '$root/config/color';
          await change(name, 'Lab name', await _edit(ch, 'name', 'Lab name'));
          await change(color, 15, await _edit(ch, 'color', 15));
          await change(color, 0, await _edit(ch, 'color', 0));
          await external(name, 'Desk', ch, 'name', 'Desk');
          await external(color, 9, ch, 'color', 9);
        }
      }
      await _refused(
        '/ch/01/config/name',
        await _edit(ch1, 'name', 'A name that is far too long for the desk'),
      );
    });

    await check('Automix group and weight', () async {
      for (final (ch, root) in [(ch1, '/ch/01'), (ch16, '/ch/16')]) {
        await _sweep(ch, [
          Leaf.choice('automix_group', '$root/automix/group', 3),
          Leaf.linear('automix_weight', '$root/automix/weight', 0, 1, 49),
        ]);
      }
    });
    await check('Automix enable and lock for both groups', () async {
      for (final (id, path) in [
        ('enable_x', '/config/amixenable/X'),
        ('enable_y', '/config/amixenable/Y'),
        ('lock_x', '/config/amixlock/X'),
        ('lock_y', '/config/amixlock/Y'),
      ]) {
        await _set('automix_settings', 'automix', id, 1, path, 1);
        await _set('automix_settings', 'automix', id, 0, path, 0);
        await _staleRow('automix_settings', 'automix', id, path, 1, 1, 0);
      }
    });

    await check('Low cut and polarity', () async {
      for (final (ch, root) in [
        (ch1, '/ch/01/preamp'),
        (ch16, '/ch/16/preamp'),
      ]) {
        for (final leaf in [
          Leaf.toggle('polarity', '$root/invert'),
          Leaf.toggle('hpf_on', '$root/hpon'),
          Leaf.log('hpf_freq', '$root/hpf', 20, 400, 101),
        ]) {
          for (final step in [leaf.steps - 1, 0, leaf.steps ~/ 2]) {
            await _guarded(
              ch,
              leaf.field,
              leaf.value(step),
              leaf.path,
              leaf.wire(step),
            );
          }
          final stale = await _expect(ch, leaf.field);
          await _desk(ch, [leaf], (_) => 0);
          await _refused(
            leaf.path,
            Cmds.paramGuarded(ch, leaf.field, leaf.value(1), stale),
          );
        }
      }
    });

    await check('Every input reports the right preamp', () async {
      for (var n = 1; n <= 16; n++) {
        await _deskSource(ch1, n - 1, _socket(n));
        final state = _state(ch1), mic = n <= console.micPreamps;
        require(
          state['gain_available'] == mic && state['phantom_available'] == mic,
          '${_socket(n)}: $state',
        );
        for (final field in ['gain', 'phantom']) {
          final reason = state['${field}_reason'];
          require(
            mic ? reason == null : reason is String && reason.isNotEmpty,
            '${_socket(n)} $field reason: $reason',
          );
        }
        if (mic) continue;
        // A guess at the preamp address would move some other input.
        final heads = [
          for (var h = 1; h <= 17; h++)
            await native.read('/headamp/${'$h'.padLeft(2, '0')}/gain'),
        ];
        for (final (field, value) in [('gain', 20.0), ('phantom', true)]) {
          await command(
            Cmds.paramGuarded(ch1, field, value, {
              'source': _value(ch1, 'source')!,
              'xair:preamp_state': _value(ch1, 'xair:preamp_state')!,
              field: _value(ch1, field) ?? (field == 'gain' ? 0.0 : false),
            }),
            reject: true,
          );
        }
        for (var h = 1; h <= 17; h++) {
          await settles('/headamp/${'$h'.padLeft(2, '0')}/gain', heads[h - 1]);
        }
      }
    });
    await check('Gain and phantom power on every mic preamp', () async {
      for (var n = 1; n <= console.micPreamps; n++) {
        final ch = strip('ch', n);
        await _deskSource(ch, n - 1, 'Mic $n');
        final root = '/headamp/${'$n'.padLeft(2, '0')}';
        final gain = Leaf.linear('gain', '$root/gain', -12, 60, 145);
        final ends = n == 1 || n == console.micPreamps;
        for (final step in [if (ends) 144, if (ends) 0, 20 + n]) {
          await _guarded(
            ch,
            'gain',
            gain.value(step),
            gain.path,
            gain.wire(step),
          );
        }
        for (final on in [true, false]) {
          await _guarded(ch, 'phantom', on, '$root/phantom', on ? 1 : 0);
        }
      }
    });
    await check('A 48 V change is shown first on its own channel', () async {
      final n = console.micPreamps, ch = strip('ch', n);
      final path = '/headamp/${'$n'.padLeft(2, '0')}/phantom';
      await _deskSource(ch, n - 1, 'Mic $n');
      await remember(path);
      await barrier();
      for (final on in [1, 0]) {
        await native.write(path, on);
        final watch = Stopwatch()..start();
        await until(
          () =>
              _value(ch, 'phantom') == (on == 1) &&
              _value(ch, 'xair:preamp_state') != null,
          'Mic $n 48 V',
        );
        final took = watch.elapsedMilliseconds;
        print('Mic $n 48 V shown after $took ms');
        require(took < 1000, 'Mic $n 48 V took $took ms');
      }
    });
    await check('Gain follows the source, not the channel', () async {
      final last = console.micPreamps;
      await _deskSource(ch1, last - 1, 'Mic $last');
      final root = '/headamp/${'$last'.padLeft(2, '0')}';
      final gain = Leaf.linear('gain', '$root/gain', -12, 60, 145);
      final own = await native.read('/headamp/01/gain');
      await _guarded(ch1, 'gain', gain.value(50), gain.path, gain.wire(50));
      await settles('/headamp/01/gain', own);
      final stale = await _expect(ch1, 'gain');
      await _desk(ch1, [gain], (_) => 60);
      await _refused(gain.path, Cmds.paramGuarded(ch1, 'gain', 10.0, stale));
      for (final value in [60.5, -12.5]) {
        await _refused(
          gain.path,
          Cmds.paramGuarded(ch1, 'gain', value, await _expect(ch1, 'gain')),
        );
      }
    });
    await check('Stereo input: aux jacks or USB player', () async {
      final kind = console.usbInterface ? 'Aux' : 'USB';
      for (final (source, side) in [(16, 'L'), (17, 'R')]) {
        await _deskSource(ch1, source, '$kind $side');
        final state = _state(ch1);
        require(
          state['gain_available'] == console.usbInterface &&
              state['phantom_available'] == false &&
              state['phantom_reason'] is String &&
              (state['gain_reason'] is String) != console.usbInterface,
          '$kind $side: $state',
        );
      }
      if (console.usbInterface) {
        // One stereo gain serves both sides, and headamp 18 does nothing.
        final gain = Leaf.linear('gain', '/headamp/17/gain', -12, 20, 65);
        final ch2 = strip('ch', 2);
        final unused = await native.read('/headamp/18/gain');
        for (final (source, side) in [(16, 'L'), (17, 'R')]) {
          await _deskSource(ch1, source, 'Aux $side');
          for (final step in [64, 0, 30]) {
            await _guarded(
              ch1,
              'gain',
              gain.value(step),
              gain.path,
              gain.wire(step),
            );
          }
        }
        await settles('/headamp/18/gain', unused);
        await _deskSource(ch2, 16, 'Aux L');
        await until(
          () => '${_state(ch1)['consumers']}' == '${[ch1, ch2]}',
          'Shared aux gain; engine has ${_state(ch1)['consumers']}',
        );
      }
      await _deskSource(ch1, 18, 'Off');
      require(_state(ch1)['gain_available'] == false, 'Off has a gain');
    });

    await check('Source choices match the connectors', () async {
      final destinations = _plane('input/analog')['destinations'] as List;
      require(destinations.length == 16, 'Not every channel has a source');
      final options = [
        for (final group in destinations.first['source_groups'] as List)
          ...group['options'] as List,
      ];
      final stereo = console.usbInterface ? 'Aux' : 'USB';
      final expected = [
        for (var n = 1; n <= console.inputs; n++) _socket(n),
        '$stereo L',
        '$stereo R',
      ];
      require('$options' == '$expected', 'Offered $options');
      for (final key in ['input/usb', 'input/bank']) {
        require(
          _plane(key).isNotEmpty == console.usbInterface,
          '$key offered: ${_plane(key).isNotEmpty}',
        );
      }
    });
    await check('Input source selection', () async {
      for (final (ch, path) in [
        (ch1, '/ch/01/config/insrc'),
        (ch16, '/ch/16/config/insrc'),
      ]) {
        await _routeTo(ch, 'analog', 'Mic', 1, path, 0);
        await _routeTo(
          ch,
          'analog',
          'Mic',
          console.inputs,
          path,
          console.inputs - 1,
        );
        await _routeTo(ch, 'analog', 'Aux', 2, path, 17);
        await _routeTo(ch, 'analog', null, 0, path, 18);
      }
      const path = '/ch/01/config/insrc';
      final stale = _route(ch1, 'analog');
      await _deskSource(ch1, 3, _socket(4));
      await until(() => _route(ch1, 'analog')['index'] == 4, 'Desk source 4');
      await _refused(path, _patch(stale, 'Mic', 2));
      await _refused(
        path,
        _patch(_route(ch1, 'analog'), 'Mic', console.inputs + 1),
      );
    });
    await check('A saved scene brings back source and subgroup send', () async {
      const path = '/ch/01/config/insrc', send = '/ch/01/mix/01';
      // Tap 5 is Sub Group. The switch on send 2 has no effect at tap 3.
      Future<void> sends(int tap, int on, int idle) async {
        for (final (leaf, wire, field, value) in [
          ('$send/tap', tap, 'send1_tap', tap as Object),
          ('$send/grpon', on, 'send1_grpon', on == 1),
          ('/ch/01/mix/02/tap', 3, 'send2_tap', 3),
          ('/ch/01/mix/02/grpon', idle, 'send2_grpon', idle == 1),
        ]) {
          await remember(leaf);
          await native.write(leaf, wire);
          await settles(leaf, wire);
          await until(() => _near(_value(ch1, field), value), '$field $value');
        }
      }

      await _deskSource(ch1, 2, 'Mic 3');
      await sends(5, 1, 1);
      await command(Cmds.captureScene('lab', 'inputs'));
      await _deskSource(ch1, console.inputs - 1, _socket(console.inputs));
      await sends(3, 0, 0);
      await command(Cmds.recallScene('lab', 'inputs'));
      await settles(path, 2);
      await settles('$send/tap', 5);
      await settles('$send/grpon', 1);
      await until(
        () =>
            _value(ch1, 'source') == 'Mic 3' &&
            _route(ch1, 'analog')['index'] == 3,
        'Recalled source',
      );
    });
    await check('USB input controls exist only with USB audio', () async {
      final params = this.params.map((p) => p['id']).toSet();
      final interface = _rows('usb_interface', 'device_setup');
      if (!console.usbInterface) {
        require(
          !params.contains('trim') &&
              !params.contains('xair:return_trim') &&
              interface.isEmpty,
          'USB controls offered without USB audio',
        );
        await until(
          () => _value(ch1, 'xair:input_stage') != null,
          'Input stage',
        );
        await _refused(
          '/ch/01/preamp/rtntrim',
          Cmds.paramGuarded(ch1, 'trim', 3.0, {
            'trim': 0.0,
            'xair:input_stage': _value(ch1, 'xair:input_stage')!,
          }),
        );
        return;
      }
      require(interface.isNotEmpty, 'USB interface mode missing');
      const root = '/ch/01';
      await _routeTo(ch1, 'usb', 'USB', 18, '$root/config/rtnsrc', 17);
      await _routeTo(ch1, 'usb', 'USB', 1, '$root/config/rtnsrc', 0);
      await _routeTo(ch1, 'bank', 'Bank', 2, '$root/preamp/rtnsw', 1);
      await until(
        () =>
            _value(ch1, 'source') == 'USB 1' &&
            _value(ch1, 'xair:preamp_state') != null &&
            _state(ch1)['source'] == 'USB 1',
        'USB 1 active',
      );
      require(_state(ch1)['gain_available'] == false, 'USB has a mic gain');
      final trim = Leaf.linear('trim', '$root/preamp/rtntrim', -18, 18, 145);
      for (final step in [144, 0, 50]) {
        await _guarded(
          ch1,
          'trim',
          trim.value(step),
          trim.path,
          trim.wire(step),
        );
      }
      await _desk(ch1, [trim], (_) => 90);
      await _routeTo(ch1, 'bank', 'Bank', 1, '$root/preamp/rtnsw', 0);
    });

    await check('Inserts on channels, buses and main', () async {
      for (final (surface, target, root, top) in [
        ('input_insert', stripKey('ch', 1), '/ch/01', 8),
        ('input_insert', stripKey('ch', 16), '/ch/16', 8),
        ('output_controls', stripKey('bus', 1), '/bus/1', 8),
        ('output_controls', stripKey('bus', 6), '/bus/6', 8),
        ('output_controls', stripKey('main', 1), '/lr', 4),
      ]) {
        final on = '$root/insert/on', select = '$root/insert/sel';
        final choices = _row(surface, target, 'insert_sel').choices;
        require(
          choices.map((c) => c.value).reduce(math.max) == top,
          '$target offers ${choices.map((c) => c.value)}',
        );
        await _set(surface, target, 'insert_sel', 1, select, 1);
        await _set(surface, target, 'insert_sel', top.toDouble(), select, top);
        await _set(surface, target, 'insert_sel', 0, select, 0);
        await _set(surface, target, 'insert_on', 1, on, 1);
        await _set(surface, target, 'insert_on', 0, on, 0);
        await _staleRow(surface, target, 'insert_sel', select, 2, 2, 1);
      }
    });
    await check('Main stereo balance', () async {
      final target = stripKey('main', 1);
      for (final (value, wire) in [(100.0, 1.0), (-100.0, 0.0), (20.0, 0.6)]) {
        await _set(
          'output_controls',
          target,
          'balance',
          value,
          '/lr/mix/pan',
          wire,
        );
      }
      await _staleRow(
        'output_controls',
        target,
        'balance',
        '/lr/mix/pan',
        0.3,
        -40,
        0,
      );
    });
    await check('Graphic EQ on every band of a bus and main', () async {
      for (final (target, root) in [
        (stripKey('bus', 1), '/bus/1'),
        (stripKey('main', 1), '/lr'),
      ]) {
        for (final mode in [1, 2]) {
          await _set(
            'output_geq',
            target,
            'eq_mode',
            mode.toDouble(),
            '$root/eq/mode',
            mode,
          );
        }
        for (final (i, band) in _geqBands.indexed) {
          final id = 'geq${'${i + 1}'.padLeft(2, '0')}_gain';
          final step = i == 0
              ? 60
              : i == 30
              ? 0
              : 5 + i;
          await _set(
            'output_geq',
            target,
            id,
            -15 + step / 2,
            '$root/geq/$band',
            step / 60,
          );
        }
        await _staleRow(
          'output_geq',
          target,
          'geq16_gain',
          '$root/geq/630',
          40 / 60,
          5,
          1,
        );
        await _set('output_geq', target, 'eq_mode', 0, '$root/eq/mode', 0);
      }
    });

    await check('Key listen selects, moves and releases', () async {
      const path = '/-stat/keysolo';
      await remember(path);
      for (final (target, id, selector) in [
        (stripKey('ch', 1), 'gate_key_listen', 1),
        (stripKey('ch', 16), 'comp_key_listen', 32),
        (stripKey('bus', 6), 'comp_key_listen', 38),
        (stripKey('main', 1), 'comp_key_listen', 39),
      ]) {
        await _set('key_listen', target, id, 1, path, selector);
        await _set('key_listen', target, id, 0, path, 0);
      }
    });
    await check('Closing a client ends the key listen it started', () async {
      const path = '/-stat/keysolo';
      final target = stripKey('ch', 1);
      final other = await partner();
      var open = true;
      try {
        await until(
          () => _rows('key_listen', target).any((r) => r.value == 0),
          'Key listen off',
        );
        final row = _row('key_listen', target, 'gate_key_listen');
        other.socket.add(
          Cmds.destinationParam(
            'partner-key-listen',
            row,
            1,
            guard: _rows('key_listen', target),
          ),
        );
        await settles(path, 1);
        await until(
          () => other.latest['destination_control_result']?['accepted'] == true,
          'Partner key listen result',
        );
        await other.close();
        open = false;
        await settles(path, 0);
      } finally {
        if (open) await other.close();
      }
    });

    await check('Copy a whole channel and refuse a stale copy', () async {
      final from = _gate('/ch/01') + _compressor('/ch/01') + _eq('/ch/01', 4);
      await _command(ch1, from, (l) => l.steps == 2 ? 1 : l.steps ~/ 4);
      final reply = await _processor(
        ch1,
        stripKey('ch', 1),
        'channel_processing',
      );
      require(reply['snapshot'] is Map, 'Capture failed: ${reply['message']}');
      final source = reply['snapshot'] as Map;
      final to = _gate('/ch/16') + _compressor('/ch/16') + _eq('/ch/16', 4);
      for (final leaf in to) {
        await remember(leaf.path);
      }
      final key = stripKey('ch', 16);
      final first = await _processor(ch16, key, 'channel_processing');
      require(first['snapshot'] is Map, 'Capture failed: ${first['message']}');
      var guard = first['snapshot'] as Map;
      final stale = guard;
      for (final leaf in to) {
        final value = _processorRow(source, leaf.field)['value'];
        if (_processorRow(guard, leaf.field)['value'] == value) continue;
        final step = await _processor(
          ch16,
          key,
          'channel_processing',
          field: leaf.field,
          value: value,
          guard: guard,
        );
        require(
          step['snapshot'] is Map,
          'Copy of ${leaf.field} failed: ${step['message']}',
        );
        guard = step['snapshot'] as Map;
      }
      require(!identical(guard, stale), 'The copy changed nothing');
      for (final leaf in to) {
        await settles(
          leaf.path,
          leaf.wire(leaf.steps == 2 ? 1 : leaf.steps ~/ 4),
        );
      }
      final refused = await _processor(
        ch16,
        key,
        'channel_processing',
        field: 'gate_thr',
        value: -10.0,
        guard: stale,
      );
      require(refused['snapshot'] == null, 'A stale copy was accepted');
      final threshold = to.firstWhere((l) => l.field == 'gate_thr');
      await settles(threshold.path, threshold.wire(threshold.steps ~/ 4));
    });

    await check('Recall output processors as a preset does', () async {
      final listed = {
        for (final t
            in (caps!['guarded_processor_targets'] as List).cast<Map>())
          t['processor']: (t['strip_keys'] as List).cast<String>(),
      };
      for (final processor in ['eq', 'compressor']) {
        for (final (family, n) in [('bus', 1), ('bus', 6), ('main', 1)]) {
          require(
            listed[processor]!.contains(stripKey(family, n)),
            '$processor presets are not offered on $family $n',
          );
        }
      }
      require(
        !listed['gate']!.any((key) => key.startsWith('bus')) &&
            !listed['channel_processing']!.any((key) => key.startsWith('bus')),
        'A bus offers a processor it does not have',
      );
      List<Leaf> block(String root, String processor) => processor == 'eq'
          ? _eq(root, 6)
          : _compressor(root, key: root != '/lr');
      for (final (processor, fromStrip, fromRoot, toStrip, toKey, toRoot) in [
        ('eq', buses[0], '/bus/1', buses[1], stripKey('bus', 6), '/bus/6'),
        (
          'compressor',
          buses[0],
          '/bus/1',
          buses[1],
          stripKey('bus', 6),
          '/bus/6',
        ),
        ('eq', buses[1], '/bus/6', main, stripKey('main', 1), '/lr'),
        ('compressor', buses[1], '/bus/6', main, stripKey('main', 1), '/lr'),
      ]) {
        int at(Leaf l) => l.steps == 2 ? 1 : l.steps ~/ 3;
        await native.write('$fromRoot/eq/mode', 0);
        await native.write('$toRoot/eq/mode', 0);
        await _command(fromStrip, block(fromRoot, processor), at);
        final source = await _processor(
          fromStrip,
          fromStrip == buses[0] ? stripKey('bus', 1) : stripKey('bus', 6),
          processor,
        );
        require(source['snapshot'] is Map, 'Capture: ${source['message']}');
        final first = await _processor(toStrip, toKey, processor);
        require(first['snapshot'] is Map, 'Target: ${first['message']}');
        final stale = first['snapshot'] as Map;
        var guard = stale;
        // A preset leaves the switches of its target alone.
        bool switched(Leaf l) => l.field.endsWith('_on');
        final all = block(toRoot, processor);
        final to = [...all.where((l) => !switched(l))];
        final switches = {
          for (final leaf in all.where(switched))
            leaf.path: await native.read(leaf.path),
        };
        for (final leaf in to) {
          await remember(leaf.path);
          final value = _processorRow(
            source['snapshot'] as Map,
            leaf.field,
          )['value'];
          if (_processorRow(guard, leaf.field)['value'] == value) continue;
          final step = await _processor(
            toStrip,
            toKey,
            processor,
            field: leaf.field,
            value: value,
            guard: guard,
          );
          require(step['snapshot'] is Map, '${leaf.field}: ${step['message']}');
          guard = step['snapshot'] as Map;
        }
        require(!identical(guard, stale), 'The recall changed nothing');
        for (final leaf in to) {
          await settles(leaf.path, leaf.wire(at(leaf)));
        }
        for (final e in switches.entries) {
          await settles(e.key, e.value);
        }
        final on = await _processor(
          toStrip,
          toKey,
          processor,
          field: switches.keys.first.endsWith('/eq/on') ? 'eq_on' : 'comp_on',
          value: switches.values.first == 0,
          guard: guard,
        );
        require(on['snapshot'] == null, 'A recall changed the switch');
        final field = processor == 'eq' ? 'eq1_gain' : 'comp_thr';
        final late = await _processor(
          toStrip,
          toKey,
          processor,
          field: field,
          value: -3.0,
          guard: stale,
        );
        require(late['snapshot'] == null, 'A stale recall was accepted');
        final leaf = to.firstWhere((l) => l.field == field);
        await settles(leaf.path, leaf.wire(at(leaf)));
      }
      // A graphic EQ and a linked pair need their own operation.
      const mode = '/bus/1/eq/mode', link = '/config/buslink/1-2';
      for (final (path, on, processor) in [
        (mode, 1, 'eq'),
        (link, 1, 'compressor'),
      ]) {
        await remember(path);
        await native.write(path, on);
        await settles(path, on);
        final reply = await _processor(buses[0], stripKey('bus', 1), processor);
        require(reply['snapshot'] == null, '$path = $on: captured $processor');
        await native.write(path, 0);
        await settles(path, 0);
      }
    });
  }
}
