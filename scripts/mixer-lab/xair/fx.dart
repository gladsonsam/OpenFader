import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import '../../../app/lib/core/destination_controls.dart';
import '../../../app/lib/core/fx_edit.dart';
import '../../../app/lib/core/fx_position_scale.dart';
import '../../../app/lib/core/fx_presets.dart';
import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

/// The simulator's effect list, measured on firmware 1.26.
Future<List<Map>> _catalogue() async {
  final matrix = jsonDecode(
    await File.fromUri(Platform.script.resolve('matrix.json')).readAsString(),
  ) as Map;
  final home =
      Platform.environment['OPENFADER_LAB_HOME'] ??
      '${Platform.environment['HOME']}/.cache/openfader-mixer-lab';
  final path =
      '$home/xairsim/${matrix['xairsim_commit']}'
      '/src/xairsim/data/xr18-catalog.yaml';
  final result = await Process.run('python3', [
    '-c',
    'import json, sys, yaml\n'
        'data = yaml.safe_load(open(sys.argv[1]))\n'
        'for row in data["fx_types"]:\n'
        '    for p in row["params"]:\n'
        '        if isinstance(p.get("enum"), str):\n'
        '            p["enum"] = data["enums"][p["enum"]]\n'
        'print(json.dumps(data["fx_types"]))',
    path,
  ]);
  require(result.exitCode == 0, 'Simulator catalogue: ${result.stderr}');
  return (jsonDecode(result.stdout as String) as List).cast<Map>();
}

/// Same option, different spelling in the two lists.
const _labels = {
  'MONO': 'M',
  'M/S': 'MS',
  'LOW': 'Bd1',
  'LO-MID': 'Bd2',
  'MID': 'Bd3',
  'HI-MID': 'Bd4',
  'HIGH': 'Bd5',
  'LIMIT': 'ALL',
};

/// Options whose initial value differs between the two lists.
const _defaults = {'DIMC/par03', 'PQ5S/par01', 'PQ5S/par10'};

/// Effects with a tempo control, and the parameter that sets it.
const _tempo = {
  'DLY': 'par02',
  '3TAP': 'par01',
  '4TAP': 'par01',
  'CRS': 'par01',
  'FLNG': 'par01',
  'PHAS': 'par01',
  'ROTA': 'par01',
  'PAN': 'par01',
  'D/RV': 'par01',
  'CR/R': 'par01',
  'FL/R': 'par01',
  'D/CR': 'par01',
  'D/FL': 'par01',
  'MODD': 'par01',
};

String _par(int index) => 'par${'${index + 1}'.padLeft(2, '0')}';
String _path(int slot, int index) =>
    '/fx/$slot/par/${'${index + 1}'.padLeft(2, '0')}';

extension XairFx on XairProbe {
  Map _slot(int slot) => (latest['fx']!['slots'] as List)
      .cast<Map>()
      .singleWhere((s) => s['slot'] == slot);

  List<Map> get _types => (caps!['fx']['types'] as List).cast<Map>();

  Future<Map<String, dynamic>> _answer(
    String type,
    String id,
    String json, {
    bool reject = false,
  }) async {
    final start = errors.length;
    socket.add(json);
    await until(
      () => latest[type]?['request_id'] == id || errors.length > start,
      '$type for $id',
    );
    final result = latest[type]?['request_id'] == id
        ? latest[type]!
        : errors[start];
    final accepted =
        result['type'] == type &&
        (result.containsKey('accepted')
            ? result['accepted'] == true
            : result['applied'] != null);
    require(accepted != reject, 'Unexpected answer to $id: $result');
    return result;
  }

  /// Wire value of a normalized position, from the simulator's own list.
  Object _wire(Map type, int index, double value) {
    final param = (type['params'] as List)[index] as Map;
    if ((type['tags'] as String)[index] == 'i') {
      return (value * ((param['enum'] as List).length - 1)).round();
    }
    final steps = (param['steps'] as int) - 1;
    return (value * steps).round() / steps;
  }

  double _position(Map type, int index, Object wire) =>
      (type['tags'] as String)[index] == 'i'
      ? (wire as int) /
            (((type['params'] as List)[index]['enum'] as List).length - 1)
      : (wire as num).toDouble();

  Future<void> _sees(int slot, String code, Map<String, double> expected) =>
      until(() {
        final row = _slot(slot);
        final params = row['params'] as Map;
        return row['type'] == code &&
            expected.entries.every((e) => same(params[e.key], e.value));
      }, 'Engine view of FX $slot $code');

  Future<void> _replace(
    int slot,
    Map row,
    String next, {
    bool reject = false,
  }) async {
    final id = 'type-$slot-$next-$sequence';
    final result = await _answer(
      'fx_type_result',
      id,
      Cmds.fxSetTypeGuarded(
        id,
        _algorithm(row),
        next,
        row['guard'] as Object,
        _values(row),
      ),
      reject: reject,
    );
    require(reject || result['applied'] == next, 'Wrong effect: $result');
  }

  Future<void> _select(int slot, Map type) async {
    final current = await native.read('/fx/$slot/type') as int;
    if (current == type['id']) return;
    await _replace(slot, await _editable(slot, current), '${type['code']}');
    await settles('/fx/$slot/type', type['id'] as int);
  }

  /// Wait until the editor has every value and its write guard.
  Future<Map> _editable(int slot, int type) async {
    final own = _types[type];
    final count = (own['params'] as List).length;
    await until(() {
      final row = _slot(slot);
      return row['type'] == own['id'] &&
          (row['params'] as Map).length == count &&
          (row['guard']?['params'] as Map?)?.length == count;
    }, 'Editable FX $slot ${own['id']}');
    return _slot(slot);
  }

  FxAlgorithm _algorithm(Map row) => (
    driver: row['guard']['driver'] as String,
    epoch: row['guard']['epoch'] as int,
    generation: row['guard']['generation'] as int,
    slot: row['slot'] as int,
    name: row['type'] as String,
    revision: row['guard']['revision'] as int,
  );

  /// What the app keeps when the preset menu opens.
  FxPresetTarget _presetTarget(Map row) => FxPresetTarget.numbered(
    row['guard']['driver'] as String,
    0,
    0,
    (
      target: row['control_target'] as String,
      epoch: row['guard']['epoch'] as int,
      slot: row['slot'] as int,
      algorithm: row['type'] as String,
      effect:
          _types.singleWhere((t) => t['id'] == row['type'])['number'] as int,
      guard: row['guard'] as Object,
      params: _values(row),
      fields: (row['guard']['preset_fields'] as List).cast<String>(),
    ),
  );

  FxPresetValues _preset(FxPresetTarget target) => FxPresetValues(
    target.slot!.effect,
    {for (final id in target.slot!.fields) id: target.slot!.params[id]!},
  );

  Future<void> _load(
    FxPresetTarget target,
    FxPresetValues? values, {
    bool reject = false,
  }) {
    final id = 'preset-$sequence';
    return _answer(
      'fx_preset_result',
      id,
      values == null
          ? Cmds.fxReset(id, target)
          : Cmds.fxPreset(id, target, values),
      reject: reject,
    );
  }

  Future<List<Object?>> _wires(int slot, Map type) async => [
    await native.read('/fx/$slot/type'),
    for (var n = 0; n < (type['params'] as List).length; n++)
      await native.read(_path(slot, n)),
  ];

  FxParameter _parameter(Map row, String id) => (
    algorithm: _algorithm(row),
    id: id,
    revision: row['guard']['params'][id] as int,
    value: (row['params'][id] as num).toDouble(),
  );

  Map<String, double> _values(Map row) => {
    for (final e in (row['params'] as Map).entries)
      e.key as String: (e.value as num).toDouble(),
  };

  Future<void> _write(int slot, Map type, Map<int, double> values) async {
    // Each control has its own revision, so one view covers the batch.
    final row = await _editable(slot, type['id'] as int);
    final start = errors.length;
    String? last;
    for (final e in values.entries) {
      final param = _parameter(row, _par(e.key));
      final value = fxWireValue(
        _position(type, e.key, _wire(type, e.key, e.value)),
      );
      if (same(param.value, value)) continue;
      last = 'sweep-$slot-${param.id}-$sequence';
      socket.add(Cmds.fxParamGuarded(last, param, value));
    }
    await until(
      () =>
          last == null ||
          latest['fx_param_result']?['request_id'] == last ||
          errors.length > start,
      'Result of $last',
    );
    require(errors.length == start, 'Rejected: ${errors.sublist(start)}');
    // More reads at once would overflow the simulator's receive buffer.
    final wanted = values.entries.toList();
    for (var at = 0; at < wanted.length; at += 8) {
      await Future.wait([
        for (final e in wanted.skip(at).take(8))
          settles(_path(slot, e.key), _wire(type, e.key, e.value)),
      ]);
    }
    await _sees(slot, type['code'] as String, {
      for (final e in values.entries)
        _par(e.key): _position(type, e.key, _wire(type, e.key, e.value)),
    });
  }

  DestinationControlVm? _mode(int slot) {
    final frame = latest['destination_controls'];
    if (frame == null) return null;
    for (final raw in frame['controls'] as List) {
      if (raw['target'] == _slot(slot)['control_target'] &&
          raw['id'] == 'insert_mode') {
        return DestinationControlVm.fromJson(frame['epoch'] as int, raw);
      }
    }
    return null;
  }

  Future<DestinationControlVm> _modeIs(int slot, bool inserted) async {
    await until(
      () => _mode(slot)?.value == (inserted ? 1.0 : 0.0),
      'FX $slot mode',
    );
    return _mode(slot)!;
  }

  /// Proof that a send edit belongs to the slot's present mode.
  Map<String, Object> _context(int slot) {
    final mode = _mode(slot)!;
    return {
      'epoch': '$epoch',
      'mode': jsonEncode([mode.target, mode.generation, mode.revision]),
    };
  }

  String _send(int ch, int slot, double db) => Cmds.paramGuarded(
    ch,
    'fx${slot}_level',
    db,
    {..._context(slot), 'linked': false, 'paired': false},
  );

  Future<void> _setMode(int slot, bool inserted) async {
    final row = await _modeIs(slot, !inserted);
    final id = 'fx-mode-$slot-$inserted-$sequence';
    await _answer(
      'destination_control_result',
      id,
      Cmds.destinationParam(id, row, inserted ? 1 : 0, guard: [row]),
    );
    await settles('/fx/$slot/insert', inserted ? 1 : 0);
    await _modeIs(slot, inserted);
  }

  Future<void> fxPass() async {
    late final List<Map> types;
    await check('FX catalogue matches the simulator', () async {
      types = await _catalogue();
      final fx = caps!['fx'] as Map;
      require(fx['slots'] == 4, 'Expected four FX slots');
      require(fx['state_controls'] != true, 'X Air has no FX on/bypass state');
      require(
        _types.length == 61 && types.length == 61,
        'Expected 61 effects, engine has ${_types.length}',
      );
      final wrong = <String>[];
      for (var i = 0; i < types.length; i++) {
        final sim = types[i], own = _types[i];
        final code = sim['code'] as String;
        final theirs = (sim['params'] as List).cast<Map>();
        final ours = (own['params'] as List).cast<Map>();
        if (own['id'] != code || ours.length != theirs.length) {
          wrong.add('$code is ${own['id']} with ${ours.length} parameters');
          continue;
        }
        final slots = own['slots'] as List?;
        if (slots != null && slots.isNotEmpty) wrong.add('$code slots $slots');
        for (var n = 0; n < ours.length; n++) {
          final a = ours[n], b = theirs[n];
          final name = '$code/${_par(n)}';
          final options = (a['choices'] as List? ?? []).cast<Map>();
          final position = a['position'] as Map?;
          if (a['id'] != _par(n)) wrong.add('$name is ${a['id']}');
          final initial = _position(sim, n, sim['defaults'][n] as Object);
          final chosen = (a['default'] as num).toDouble();
          if (!same(_wire(sim, n, chosen), _wire(sim, n, initial)) &&
              !_defaults.contains(name)) {
            wrong.add('$name default ${a['default']}, simulator $initial');
          }
          if ((sim['tags'] as String)[n] == 'i') {
            final labels = [for (final o in b['enum'] as List) '$o'];
            if (position != null || options.length != labels.length) {
              wrong.add('$name options $options');
              continue;
            }
            for (var o = 0; o < labels.length; o++) {
              final label = '${options[o]['label']}'.toUpperCase();
              if (!same(options[o]['value'], o / (labels.length - 1)) ||
                  label != labels[o].toUpperCase() &&
                      label != _labels[labels[o]]?.toUpperCase()) {
                wrong.add('$name option ${options[o]}, expected ${labels[o]}');
              }
            }
          } else {
            final scale = b['scale'] as Map;
            bool close(Object? x, Object? y) =>
                ((x as num) - (y as num)).abs() <= 0.001 * (y.abs() + 1);
            if (position == null ||
                position['steps'] != (b['steps'] as int) - 1 ||
                !'${scale['kind']}'.startsWith(
                  '${position['curve']}'.substring(0, 3),
                ) ||
                options.isEmpty &&
                    (!close(a['min'], scale['min']) ||
                        !close(a['max'], scale['max']))) {
              wrong.add('$name $a, simulator $b');
            }
          }
        }
      }
      require(wrong.isEmpty, wrong.join('; '));
    });
    if (results.last['status'] != 'pass') return;
    results.add({
      'check': 'FX values that differ by firmware',
      'status': 'evidence',
      'initial_values': _defaults.toList(),
      'option_labels': _labels,
    });

    // Restore the effect first: selecting one resets its parameters.
    for (var slot = 1; slot <= 4; slot++) {
      final type = types[await remember('/fx/$slot/type') as int];
      for (var n = 0; n < (type['params'] as List).length; n++) {
        await remember(_path(slot, n));
      }
    }

    // The models share one effects processor. The measured one gets every
    // effect in all slots and every parameter; the others the outer ones.
    final measured = console.name == 'XR18';
    for (final type in types) {
      final code = type['code'] as String, id = type['id'] as int;
      final count = (type['params'] as List).length, last = count - 1;
      final full = 1 + id % 4;
      final title = measured
          ? 'FX $code in all slots, full sweep in slot $full'
          : 'FX $code in slot $full, first and last parameter';
      await check(title, () async {
        final slots = measured ? const [1, 2, 3, 4] : [full];
        for (final slot in slots) {
          await _select(slot, type);
          await _sees(slot, code, const {});
        }
        for (var n = 0; n < count; n++) {
          if (!measured && n != 0 && n != last) continue;
          await settles(_path(full, n), type['defaults'][n] as Object);
        }
        for (final slot in slots) {
          final sweep = measured && slot == full;
          for (final value in [1.0, 0.0, if (sweep) 0.37]) {
            await _write(slot, type, {
              if (sweep)
                for (var n = 0; n < count; n++) n: value
              else ...{0: value, last: value},
            });
          }
        }
        // A change made on another controller reaches the engine.
        for (final n in {0, last}) {
          final wire = _wire(type, n, 1);
          await native.write(_path(full, n), wire);
          await settles(_path(full, n), wire);
        }
        await _sees(full, code, {_par(0): 1, _par(last): 1});
      });
    }

    final hall = types[0], delay = types[10];
    await check('Invalid and unguarded FX edits are rejected', () async {
      await _select(1, hall);
      await _write(1, hall, {0: 0.5});
      final row = await _editable(1, 0);
      final param = _parameter(row, 'par01');
      Future<void> refuse(
        String why, {
        double value = 0,
        int slot = 1,
        String id = 'par01',
      }) => _answer(
        'fx_param_result',
        why,
        Cmds.fxParamGuarded(why, (
          algorithm: (
            driver: param.algorithm.driver,
            epoch: param.algorithm.epoch,
            generation: param.algorithm.generation,
            slot: slot,
            name: param.algorithm.name,
            revision: param.algorithm.revision,
          ),
          id: id,
          revision: param.revision,
          value: param.value,
        ), value),
        reject: true,
      );
      await refuse('below the range', value: -0.01);
      await refuse('above the range', value: 1.01);
      await refuse('no such slot', slot: 5);
      await refuse('unused parameter', id: 'par13');
      await refuse('unknown parameter', id: 'mix');
      await _replace(1, row, 'NONE', reject: true);
      await command(Cmds.fxParam(1, 'par01', 0), reject: true);
      await command(Cmds.fxSetType(1, 'DLY'), reject: true);
      await command(Cmds.fxOn(1, false), reject: true);
      await command(Cmds.fxBypass(1, true), reject: true);
      await settles('/fx/1/type', 0);
      await settles('/fx/1/par/01', 0.5);
    });

    await check('An effect loaded on another controller is followed', () async {
      await native.write('/fx/2/type', 10);
      final row = await _editable(2, 10);
      final params = _values(row);
      for (var n = 0; n < params.length; n++) {
        final wire = await native.read(_path(2, n));
        require(
          same(params[_par(n)], _position(delay, n, wire)),
          'DLY ${_par(n)} is $wire, engine shows ${params[_par(n)]}',
        );
      }
    });

    await check('Guarded effect change refuses an outdated view', () async {
      await _select(1, hall);
      final old = await _editable(1, 0);
      await _write(1, hall, {1: same(old['params']['par02'], 1) ? 0 : 1});
      await _replace(1, old, 'DLY', reject: true);
      await settles('/fx/1/type', 0);
      await _replace(1, await _editable(1, 0), 'DLY');
      await settles('/fx/1/type', 10);
    });

    await check('Guarded parameter change refuses an outdated view', () async {
      await _select(1, hall);
      final row = await _editable(1, 0);
      final param = _parameter(row, 'par02');
      final target = param.value == 1 ? 0.0 : 1.0;
      final result = await _answer(
        'fx_param_result',
        'param-current',
        Cmds.fxParamGuarded('param-current', param, target),
      );
      require(same(result['applied'], target), 'Wrong value: $result');
      await settles('/fx/1/par/02', target);
      await _answer(
        'fx_param_result',
        'param-stale',
        Cmds.fxParamGuarded('param-stale', param, 0.5),
        reject: true,
      );
      await settles('/fx/1/par/02', target);
      // The same effect loaded again is a different one to an open editor.
      final open = _parameter(await _editable(1, 0), 'par02');
      await native.write('/fx/1/type', 10);
      await _editable(1, 10);
      await native.write('/fx/1/type', 0);
      await _editable(1, 0);
      final loaded = await native.read('/fx/1/par/02');
      await _answer(
        'fx_param_result',
        'param-reloaded',
        Cmds.fxParamGuarded('param-reloaded', open, 0.5),
        reject: true,
      );
      await settles('/fx/1/par/02', loaded);
    });

    // Freeze is a live control, so neither a preset nor a reset moves it.
    final frozen = types.singleWhere((t) => t['code'] == 'VRM');
    for (final type in [hall, frozen]) {
      final code = type['code'] as String, id = type['id'] as int;
      await check('Reset loads the defaults of $code', () async {
        await _select(1, hall);
        await _select(2, type);
        final count = (type['params'] as List).length;
        await _write(2, type, {for (var n = 0; n < count; n++) n: 1});
        final other = await _wires(1, hall);
        final target = _presetTarget(await _editable(2, id));
        final stored = target.slot!.fields;
        require(
          (stored.length < count) == (type == frozen),
          '$code stores $stored of $count parameters',
        );
        await _load(target, null);
        for (var n = 0; n < count; n++) {
          if (_defaults.contains('$code/${_par(n)}')) continue;
          final keeps = !stored.contains(_par(n));
          await settles(
            _path(2, n),
            keeps ? _wire(type, n, 1) : type['defaults'][n] as Object,
          );
        }
        require(
          '${await _wires(1, hall)}' == '$other',
          'Reset of FX 2 changed FX 1',
        );
        await _load(target, null, reject: true);
      });
    }

    await check('A stored preset restores its effect and values', () async {
      await _select(1, hall);
      final count = (hall['params'] as List).length;
      await _write(1, hall, {for (var n = 0; n < count; n++) n: n.isEven ? 1 : 0});
      final wanted = await _wires(1, hall);
      final values = _preset(_presetTarget(await _editable(1, 0)));
      await _select(1, delay);
      await _select(2, hall);
      final other = await _wires(2, hall);
      final open = _presetTarget(await _editable(1, 10));
      final before = await _wires(1, delay);
      await _load(
        open,
        FxPresetValues(values.algorithm, {...values.parameters}..remove('par01')),
        reject: true,
      );
      await _load(
        open,
        FxPresetValues(values.algorithm, {...values.parameters, 'par01': 0.5001}),
        reject: true,
      );
      await _load(open, FxPresetValues(99, values.parameters), reject: true);
      require('${await _wires(1, delay)}' == '$before', 'Refused preset wrote');
      await _load(open, values);
      require('${await _wires(1, hall)}' == '$wanted', 'Preset differs');
      await _sees(1, 'HALL', values.parameters);
      require('${await _wires(2, hall)}' == '$other', 'Preset changed FX 2');
      await _load(open, values, reject: true);
    });

    await check('Tap tempo sets the time or rate of each effect', () async {
      final offered = {
        for (final t in _types)
          if (t['tap_target'] != null) t['id']: t['tap_target'],
      };
      require(
        offered.length == _tempo.length &&
            _tempo.entries.every((e) => offered[e.key] == e.value),
        'Unexpected tempo controls $offered',
      );
      for (final entry in _tempo.entries) {
        final type = types.singleWhere((t) => t['code'] == entry.key);
        final n = int.parse(entry.value.substring(3)) - 1;
        final own = _types.singleWhere((t) => t['id'] == entry.key);
        final scale = fxPositionScale(
          'xair',
          (own['params'] as List)[n] as Map,
        );
        final taps = scale?.startTapping();
        require(taps != null, '${entry.key} has no tempo conversion');
        double? position;
        // Six taps at 120 beats per minute.
        for (var beat = 0; beat < 6; beat++) {
          position = taps!.tap(beat * 500) ?? position;
        }
        require(position != null, '${entry.key} ignored six taps');
        await _select(3, type);
        await _write(3, type, {n: position!});
        final wire = await native.read(_path(3, n)) as double;
        final range = (type['params'] as List)[n]['scale'] as Map;
        final low = (range['min'] as num).toDouble();
        final high = (range['max'] as num).toDouble();
        if (range['kind'] == 'lin') {
          final ms = low + (high - low) * wire;
          require((ms - 500).abs() < 1.01, '${entry.key} is $ms ms at 120 BPM');
        } else {
          final steps = ((type['params'] as List)[n]['steps'] as int) - 1;
          double at(num step) =>
              low * _power(high / low, (step / steps).clamp(0, 1).toDouble());
          final step = (wire * steps).round();
          require(
            at(step - 1) <= 2 && at(step + 1) >= 2,
            '${entry.key} is ${at(step)} Hz at 120 BPM',
          );
        }
      }
    });

    for (var slot = 1; slot <= 4; slot++) {
      final n = slot;
      await check('FX $n insert mode', () async {
        final path = '/fx/$n/insert';
        final original = await remember(path);
        await native.write(path, 0);
        final stale = await _modeIs(n, false);
        await _setMode(n, true);
        await _answer(
          'destination_control_result',
          'fx-mode-stale-$n',
          Cmds.destinationParam('fx-mode-stale-$n', stale, 1, guard: [stale]),
          reject: true,
        );
        await settles(path, 1);
        // An inserted effect no longer takes a send.
        final send = '/ch/01/mix/${'${6 + n}'.padLeft(2, '0')}/level';
        final level = await remember(send);
        await command(_send(strip('ch', 1), n, -10), reject: true);
        await settles(send, level);
        await _setMode(n, false);
        await change(send, 0.5, _send(strip('ch', 1), n, -10));
        await native.write(path, 1);
        await _modeIs(n, true);
        await native.write(path, original);
        await _modeIs(n, original == 1);
      });
    }

    for (var slot = 1; slot <= 4; slot++) {
      final n = slot;
      await check('FX $n send, send master and return', () async {
        await remember('/fx/$n/insert');
        await native.write('/fx/$n/insert', 0);
        await _modeIs(n, false);
        for (final ch in const [1, 16]) {
          final path =
              '/ch/${'$ch'.padLeft(2, '0')}/mix/${'${6 + n}'.padLeft(2, '0')}/level';
          final at = strip('ch', ch);
          await change(path, 0.75, _send(at, n, 0));
          await change(path, 0.0, _send(at, n, -90));
          await external(path, 0.5, at, 'fx${n}_level', -10.0);
        }
        // The send master is only live while the slot is in Send mode.
        final master = strip('fxsnd', n);
        for (final (leaf, field, wire, value)
            in <(String, String, Object, Object)>[
              ('fader', 'fader', 1.0, 1.0),
              ('fader', 'fader', 0.0, 0.0),
              ('on', 'mute', 0, true),
              ('on', 'mute', 1, false),
            ]) {
          await change(
            '/fxsend/$n/mix/$leaf',
            wire,
            Cmds.paramGuarded(master, field, value, _context(n)),
          );
        }
        final at = strip('fxret', n), key = stripKey('fxret', n);
        await change('/rtn/$n/mix/fader', 1.0, Cmds.fader(at, 1, key));
        await change('/rtn/$n/mix/fader', 0.0, Cmds.fader(at, 0, key));
        await change('/rtn/$n/mix/on', 0, Cmds.mute(at, true, key));
        await change('/rtn/$n/mix/on', 1, Cmds.mute(at, false, key));
        require(
          '${_slot(n)['ret_label']}'.isNotEmpty,
          'FX $n does not name its return',
        );
      });
    }

    await check('FX preset steps are verified one control at a time', () async {
      await _setModeIfNeeded(1);
      await _select(1, hall);
      Future<Map<String, dynamic>> step(
        String request,
        Map row,
        String id,
        double value, {
        bool reject = false,
      }) {
        final mode = _mode(1)!;
        final edit = jsonDecode(
          Cmds.fxParamGuarded(request, _parameter(row, id), value),
        ) as Map<String, dynamic>;
        edit['preset'] = {
          'guard': row['guard'],
          'expected': row['params'],
          'mode_revision': mode.revision,
          'mode': mode.value == 1,
          'verify_only': same(value, row['params'][id]),
        };
        return _answer(
          'fx_param_result',
          request,
          jsonEncode(edit),
          reject: reject,
        );
      }

      await _write(1, hall, {
        for (var n = 0; n < (hall['params'] as List).length; n++) n: 0.7,
      });
      var row = await _editable(1, 0);
      final saved = _values(row);
      require(
        (row['guard']['preset_fields'] as List).length == saved.length,
        'A Hall preset must hold every control',
      );
      await _write(1, hall, {for (var n = 0; n < saved.length; n++) n: 0});
      final stale = await _editable(1, 0);
      for (final id
          in (stale['guard']['preset_fields'] as List).cast<String>()) {
        row = await _editable(1, 0);
        await step('preset-$id', row, id, saved[id]!);
        await _sees(1, 'HALL', {id: saved[id]!});
      }
      for (var n = 0; n < saved.length; n++) {
        await settles(_path(1, n), saved[_par(n)]!);
      }
      await step('preset-stale', stale, 'par01', 1, reject: true);
      await settles('/fx/1/par/01', saved['par01']!);
    });
  }

  Future<void> _setModeIfNeeded(int slot) async {
    await remember('/fx/$slot/insert');
    await native.write('/fx/$slot/insert', 0);
    await _modeIs(slot, false);
  }
}

double _power(double base, double exponent) =>
    math.pow(base, exponent) as double;
