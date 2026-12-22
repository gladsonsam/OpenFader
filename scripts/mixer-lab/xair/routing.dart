import 'dart:convert';

import '../../../app/lib/core/destination_controls.dart';
import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'soundcheck.dart';

/// Source order of the mixer's own selectors.
const _mono = {
  'Ch': 16,
  'Aux': 2,
  'FxReturn': 8,
  'Bus': 6,
  'FxSend': 4,
  'Main': 2,
  'USB': 18,
};
const _stereo = {'Main': 1, 'Monitor': 1, 'USBPair': 9};

typedef _Source = ({String group, int index, int wire});

String _two(int n) => '$n'.padLeft(2, '0');

extension XairRouting on XairProbe {
  List<Map> get _planes =>
      ((caps!['routing'] as Map)['planes'] as List).cast<Map>();

  List<Map> _destinations(String plane) => [
    for (final p in _planes)
      if (p['key'] == plane) ...(p['destinations'] as List).cast<Map>(),
  ];

  Map? _route(String id) =>
      ((latest['routing']?['destinations'] as List?) ?? const [])
          .cast<Map>()
          .where((r) => r['destination'] == id)
          .firstOrNull;

  Future<Map> _shows(String id, _Source source) async {
    await until(() {
      final row = _route(id);
      return row?['guard'] != null &&
          row!['group'] == source.group &&
          row['index'] == source.index;
    }, '$id on ${source.group} ${source.index}, last ${_route(id)}');
    return _route(id)!;
  }

  String _patch(String id, Map row, String? group, [int index = 1]) =>
      jsonEncode({
        'cmd': 'route_patch',
        'driver': 'xair',
        'epoch': epoch,
        'destination': id,
        'expected': row['label'],
        'guard': row['guard'],
        'source': group == null ? null : {'group': group, 'index': index},
      });

  List<_Source> _sources(String plane) {
    final stereo = plane == 'physical/stereo';
    final sources = <_Source>[];
    var wire = 0;
    for (final MapEntry(key: group, value: count)
        in (stereo ? _stereo : _mono).entries) {
      final offered = switch (group) {
        'USB' => console.usbInterface && plane != 'physical/usb',
        'USBPair' => console.usbInterface,
        _ => true,
      };
      final present = group == 'Ch' ? console.inputs : count;
      for (var i = 1; i <= count; i++, wire++) {
        if (offered && i <= present)
          sources.add((group: group, index: i, wire: wire));
      }
    }
    return sources;
  }

  String _wirePath(String id) => switch (id) {
    'physical/main' => '/routing/main/01',
    'physical/phones' => '/routing/main/02',
    _ => id.replaceFirst('physical', '/routing'),
  };

  Future<void> _select(String id, _Source from, _Source to) async {
    final row = await _shows(id, from);
    await change(
      '${_wirePath(id)}/src',
      to.wire,
      _patch(id, row, to.group, to.index),
    );
    await _shows(id, to);
  }

  Future<_Source> _external(String id, _Source to) async {
    final path = '${_wirePath(id)}/src';
    await remember(path);
    await native.write(path, to.wire);
    await settles(path, to.wire);
    await _shows(id, to);
    return to;
  }

  DestinationControlVm? _tap(String id) {
    final frame = latest['destination_controls'];
    if (frame == null) return null;
    for (final raw in frame['controls'] as List) {
      if (raw['target'] == id && raw['id'] == 'tap') {
        return DestinationControlVm.fromJson(frame['epoch'] as int, raw);
      }
    }
    return null;
  }

  Future<DestinationControlVm> _tapIs(String id, int value) async {
    await until(
      () => _tap(id)?.value == value.toDouble(),
      '$id tap $value, last ${_tap(id)?.value}',
    );
    return _tap(id)!;
  }

  Future<void> _setTap(
    DestinationControlVm row,
    int value, {
    bool reject = false,
  }) async {
    final id = 'tap-${row.target}-$sequence';
    socket.add(Cmds.destinationParam(id, row, value.toDouble(), guard: [row]));
    await until(
      () => latest['destination_control_result']?['request_id'] == id,
      'Result of $id',
    );
    final result = latest['destination_control_result']!;
    require(result['accepted'] != reject, 'Unexpected tap answer $result');
  }

  Future<void> routingPass() async {
    final outputs = {
      'physical/stereo': 2,
      'physical/aux': console.auxOutputs,
      if (console.ultranet) 'physical/p16': 16,
      if (console.usbInterface) 'physical/usb': 18,
    };
    await check('Only outputs and sources the mixer has are offered', () async {
      final offered = {
        for (final p in _planes)
          if ('${p['key']}'.startsWith('physical/'))
            p['key']: (p['destinations'] as List).length,
      };
      require(
        offered.length == outputs.length &&
            outputs.entries.every((e) => offered[e.key] == e.value),
        'Expected $outputs, engine offers $offered',
      );
      for (final plane in outputs.keys) {
        final counts = <String, int>{};
        for (final s in _sources(plane)) {
          counts[s.group] = (counts[s.group] ?? 0) + 1;
        }
        for (final d in _destinations(plane)) {
          final groups = {
            for (final g in (d['source_groups'] as List).cast<Map>())
              g['key']: g['count'],
          };
          require(
            groups.length == counts.length &&
                counts.entries.every((e) => groups[e.key] == e.value),
            '${d['id']} offers $groups, expected $counts',
          );
        }
      }
      // Rows for absent connectors must not reach any screen either.
      final known = {
        for (final plane in outputs.keys)
          for (final d in _destinations(plane)) d['id'],
      };
      final rows = (latest['routing']!['destinations'] as List).cast<Map>();
      final controls = (latest['destination_controls']!['controls'] as List)
          .cast<Map>();
      final extra = [
        for (final id in [
          ...rows.map((r) => r['destination']),
          ...controls.map((r) => r['target']),
        ])
          if ('$id'.startsWith('physical/') && !known.contains(id)) id,
      ];
      require(extra.isEmpty, 'Rows for missing outputs: $extra');
    });

    for (final plane in outputs.keys) {
      final sources = _sources(plane);
      final rows = _destinations(plane);
      await check('$plane follows every source', () async {
        final id = rows.first['id'] as String;
        var at = await _external(id, sources.last);
        for (final next in sources) {
          await _select(id, at, next);
          at = next;
        }
      });
      await check('$plane routes every output both ways', () async {
        for (final (n, d) in rows.indexed) {
          final id = d['id'] as String;
          final a = sources[(n * 5) % sources.length];
          final b = sources[(n * 5 + 1) % sources.length];
          await _external(id, a);
          await _select(id, a, b);
        }
      });
      if (plane == 'physical/stereo') continue;
      await check('$plane taps', () async {
        for (final (n, d) in rows.indexed) {
          final id = d['id'] as String, path = '${_wirePath(id)}/pos';
          await remember(path);
          await native.write(path, 10);
          await settles(path, 10);
          await _tapIs(id, 10);
          for (final tap
              in n == 0 ? [for (var i = 0; i <= 10; i++) i] : [n % 10]) {
            final row = await _tapIs(id, tap == 0 || n > 0 ? 10 : tap - 1);
            require(
              row.choices.length == 11,
              '$id has ${row.choices.length} taps',
            );
            await _setTap(row, tap);
            await settles(path, tap);
            await _tapIs(id, tap);
          }
        }
      });
    }

    await check('Outdated and invalid output edits are rejected', () async {
      const id = 'physical/aux/01', path = '/routing/aux/01/src';
      final sources = _sources('physical/aux');
      await _external(id, sources[0]);
      final old = await _shows(id, sources[0]);
      await _external(id, sources[1]);
      // The same source again is still a newer state than the open editor.
      await _external(id, sources[0]);
      await command(_patch(id, old, 'Bus', 1), reject: true);
      final row = await _shows(id, sources[0]);
      for (final json in [
        _patch(id, {...row, 'label': 'Ch 2'}, 'Bus', 1),
        _patch(id, {...row, 'guard': null}, 'Bus', 1),
        _patch(id, row, 'Bus', 7),
        _patch(id, row, 'Bus', 0),
        _patch(id, row, 'Mic', 1),
        _patch(id, row, null),
        _patch('physical/aux/07', row, 'Bus', 1),
        jsonEncode({
          ...jsonDecode(_patch(id, row, 'Bus', 1)) as Map,
          'epoch': epoch! + 1,
        }),
      ]) {
        await command(json, reject: true);
      }
      await settles(path, 0);

      const pos = '/routing/aux/01/pos';
      await remember(pos);
      await native.write(pos, 4);
      final tap = await _tapIs(id, 4);
      await native.write(pos, 6);
      await _tapIs(id, 6);
      await _setTap(tap, 8, reject: true);
      await settles(pos, 6);
    });

    await check('Outputs this mixer lacks cannot be changed', () async {
      final missing = [
        for (var n = console.auxOutputs + 1; n <= 6; n++) 'aux/${_two(n)}',
        if (!console.ultranet) ...['p16/01', 'p16/16'],
        if (!console.usbInterface) ...['usb/01', 'usb/18'],
      ];
      final guard = await _shows(
        'physical/main',
        _sources('physical/stereo')[await native.read('/routing/main/01/src')
            as int],
      );
      for (final name in missing) {
        final path = '/routing/$name/src';
        final before = await native.read(path);
        await command(_patch('physical/$name', guard, 'Bus', 2), reject: true);
        await settles(path, before);
      }
      if (!console.usbInterface) {
        const id = 'physical/aux/01';
        final row = await _shows(id, _sources('physical/aux')[0]);
        await command(_patch(id, row, 'USB', 1), reject: true);
        await command(
          _patch('physical/main', guard, 'USBPair', 1),
          reject: true,
        );
        await settles('/routing/aux/01/src', 0);
      }
    });

    await check(
      'A mapping step answers its author and reaches others',
      () async {
        const id = 'physical/phones';
        final sources = _sources('physical/stereo');
        await _external(id, sources[0]);
        final other = await partner();
        try {
          final row = await _shows(id, sources[0]);
          String step(String request) => jsonEncode({
            'cmd': 'route_step',
            'request_id': request,
            'driver': 'xair',
            'epoch': epoch,
            'plane': 'physical/stereo',
            'destination': id,
            'rows': [
              {
                'destination': id,
                'expected': row['label'],
                'guard': row['guard'],
                'source': {'group': 'Monitor', 'index': 1},
              },
            ],
          });
          Future<Map> answer(String request) async {
            socket.add(step(request));
            await until(
              () => latest['route_step_result']?['request_id'] == request,
              'Result of $request',
            );
            return latest['route_step_result']!;
          }

          final done = await answer('step');
          await settles('/routing/main/02/src', 1);
          require(done['status'] == 'applied', 'Unexpected answer $done');
          await until(
            () =>
                (other.latest['routing']?['destinations'] as List? ?? const [])
                    .cast<Map>()
                    .any(
                      (r) => r['destination'] == id && r['group'] == 'Monitor',
                    ),
            'Phones source on the second client',
          );
          final again = await answer('step-again');
          require(again['status'] == 'refused', 'Reused an old review: $again');
          await settles('/routing/main/02/src', 1);
        } finally {
          await other.close();
        }
      },
    );

    await soundcheckPass();
    await check('Return sources', () async {
      const usb = 'input/return_usb', bank = 'input/return_bank';
      final trim = params.where((p) => p['id'] == 'xair:return_trim').toList();
      if (!console.usbInterface) {
        require(
          _destinations(usb).isEmpty && _destinations(bank).isEmpty,
          'USB return sources offered without a USB interface',
        );
        require(trim.isEmpty, 'USB return trim offered: $trim');
        for (final key in ['aux', for (var n = 1; n <= 4; n++) 'fxret/0$n']) {
          await until(
            () => (latest['routing']!['destinations'] as List).cast<Map>().any(
              (r) =>
                  r['key'] == key &&
                  r['target'] == 'return_usb' &&
                  r['destination'] == null &&
                  r['guard']?['read_only'] == true &&
                  r['guard']['return_bank'] == 0,
            ),
            'Read-only source of $key',
          );
        }
        final before = await native.read('/rtn/1/preamp/rtnsw');
        await command(
          _patch(
            '$bank/fxret/01',
            const {'label': 'ReturnBank 1'},
            'ReturnBank',
            2,
          ),
          reject: true,
        );
        await settles('/rtn/1/preamp/rtnsw', before);
        return;
      }
      require(trim.length == 1, 'Expected one return trim, found $trim');
      require(
        _destinations(usb).length == 5 && _destinations(bank).length == 5,
        'Expected the aux return and four FX returns',
      );
      for (final (n, root) in [
        for (var i = 1; i <= 4; i++) ('fxret/${_two(i)}', '/rtn/$i'),
        ('aux', '/rtn/aux'),
      ]) {
        for (final (id, group, path, last) in [
          ('$usb/$n', 'USBPair', '$root/config/rtnsrc', 8),
          ('$bank/$n', 'ReturnBank', '$root/preamp/rtnsw', 1),
        ]) {
          _Source at(int wire) => (group: group, index: wire + 1, wire: wire);
          await remember(path);
          await native.write(path, 0);
          final old = await _shows(id, at(0));
          await change(path, last, _patch(id, old, group, last + 1));
          await _shows(id, at(last));
          await command(_patch(id, old, group, 1), reject: true);
          await command(
            _patch(id, await _shows(id, at(last)), group, last + 2),
            reject: true,
          );
          await settles(path, last);
          await native.write(path, 0);
          await _shows(id, at(0));
        }
      }
    });
  }
}
