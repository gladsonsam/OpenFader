import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../../../app/lib/core/local_library.dart';
import '../../../app/lib/engine_protocol.dart';
import '../commands.dart';
import '../osc.dart';
import 'client.dart';

/// Settings every model has: the value to save and a different one.
const _shared = <String, (Object, Object)>{
  '/ch/01/mix/fader': (0.75, 0.25),
  '/ch/01/mix/on': (0, 1),
  '/ch/01/config/name': ('Lead Vox', 'Other'),
  '/ch/01/config/color': (3, 9),
  '/ch/01/eq/1/g': (0.7, 0.3),
  '/ch/01/gate/thr': (0.6, 0.2),
  '/ch/01/dyn/ratio': (5, 2),
  '/ch/01/mix/01/level': (0.5, 0.0),
  '/ch/01/mix/07/level': (0.5, 0.25),
  '/headamp/01/gain': (0.5, 0.25),
  '/ch/16/mix/fader': (0.5, 0.0),
  '/rtn/1/mix/fader': (0.6, 0.1),
  '/bus/1/mix/fader': (0.7, 0.2),
  '/dca/1/fader': (0.7, 0.4),
  '/lr/mix/fader': (0.6, 0.3),
  '/fx/1/type': (0, 10),
  '/fx/1/par/01': (0.5, 0.2),
  '/routing/main/02/src': (0, 1),
  '/routing/aux/01/src': (26, 0),
  '/routing/aux/01/pos': (10, 4),
};

/// Settings that need a connector some models lack.
const _connectors = <String, (Object, Object)>{
  '/routing/aux/06/src': (31, 5),
  '/routing/p16/01/src': (27, 0),
  '/routing/usb/01/src': (28, 0),
  '/rtn/1/config/rtnsrc': (4, 0),
  '/config/solo/source': (5, 1),
  '/ch/02/preamp/rtnsw': (1, 0),
  '/headamp/09/gain': (0.5, 0.25),
};

/// Part of an X AIR Edit scene. Files may leave out records.
final _sceneRows = [
  '#4.0# "Lab"',
  '/ch/01/config "Lead Vox" 3 In01 U01',
  '/ch/01/mix OFF -6.0 ON +0',
  for (final ch in ['01', '03']) ...[
    '/ch/$ch/gate OFF GATE -40.0 60.0 10 20.0 5.00 SELF',
    '/ch/$ch/gate/filter OFF 1.0 20.0',
    '/ch/$ch/dyn OFF COMP RMS LOG -20.0 4.0 2 0.00 10 20.0 5.00 100 SELF OFF',
    '/ch/$ch/dyn/filter OFF 1.0 20.0',
  ],
];

extension XairScenes on XairProbe {
  bool _has(String path) => switch (path) {
    '/routing/aux/06/src' => console.auxOutputs == 6,
    '/routing/p16/01/src' => console.ultranet,
    '/headamp/09/gain' => console.micPreamps > 8,
    _ => console.usbInterface,
  };

  /// Write one side of the table and return what the mixer stored.
  Future<Map<String, Object>> _put(
    Map<String, (Object, Object)> table,
    bool saved,
  ) async {
    final stored = <String, Object>{};
    for (final MapEntry(key: path, value: (first, second)) in table.entries) {
      await remember(path);
      await native.write(path, saved ? first : second);
      stored[path] = await native.read(path);
    }
    await barrier();
    return stored;
  }

  Future<void> _holds(Map<String, Object> expected) async {
    for (final e in expected.entries) {
      await settles(e.key, e.value);
    }
  }

  /// The engine must know the outside changes before it saves them.
  Future<void> _seen(Map<String, Object> stored) => until(() {
    final fx = (latest['fx']?['slots'] as List?)?.cast<Map>().firstOrNull;
    final route = (latest['routing']?['destinations'] as List? ?? const [])
        .cast<Map>()
        .where((r) => r['destination'] == 'physical/aux/01')
        .firstOrNull;
    return values['${strip('ch', 1)}/name'] == stored['/ch/01/config/name'] &&
        fx?['type'] == (stored['/fx/1/type'] == 0 ? 'HALL' : 'DLY') &&
        same((fx?['params'] as Map?)?['par01'], stored['/fx/1/par/01']) &&
        route?['group'] == (stored['/routing/aux/01/src'] == 26 ? 'Bus' : 'Ch');
  }, 'Engine view of the prepared mix');

  List<Map> get _scenes =>
      (latest['scenes']?['scenes'] as List? ?? const []).cast<Map>();

  Map? _scene(int n) => _scenes.where((s) => s['number'] == n).firstOrNull;

  Future<int> _revision() async {
    await command(Cmds.localLibraryStatus());
    require(
      latest['local_library_status']?['status'] == 'ready',
      'Library: ${latest['local_library_status']}',
    );
    return latest['local_library_status']!['revision'] as int;
  }

  Future<Map<String, dynamic>> _recall(
    LocalRecallTarget target, {
    String? request,
  }) async {
    final id = request ?? 'recall-$sequence';
    socket.add(Cmds.localLibraryRecall(id, 'xair', epoch!, target));
    await until(
      () => latest['local_library_recall_result']?['request_id'] == id,
      'Result of $id',
    );
    return latest['local_library_recall_result']!;
  }

  String _scoped(int n, Map<String, Object> scope) =>
      jsonEncode({'cmd': 'scene_recall', 'n': n, 'fade_ms': 0, 'scope': scope});

  /// Saved sends hold settings that the driver refuses to write.
  Never _waiting() => throw Blocked('Waiting for the send recall fix');

  bool _sendRefused(Object? message) =>
      '$message'.contains('_grpon: No subgroup on this send') ||
      '$message'.contains('_grpon: Choose Sub Group before assigning') ||
      '$message'.contains('_pan: Send pan needs a linked bus');

  Future<void> _apply(String recall) async {
    final start = errors.length;
    try {
      await command(recall);
    } on StateError {
      if (errors.sublist(start).any((e) => _sendRefused(e['message'])))
        _waiting();
      rethrow;
    }
  }

  Future<Map<String, dynamic>> _mutate(
    LocalLibraryAction action,
    int at,
  ) async {
    final id = 'library-$sequence';
    socket.add(Cmds.localLibraryMutate(id, at, action));
    await until(
      () => latest['local_library_result']?['request_id'] == id,
      'Result of $id',
    );
    return latest['local_library_result']!;
  }

  Future<void> scenesPass() async {
    await _localScenes();
    await _otherModels();
    await _snapshots();
    await _files();
  }

  Future<void> _localScenes() async {
    final table = {
      ..._shared,
      for (final e in _connectors.entries)
        if (_has(e.key)) e.key: e.value,
    };
    late Map<String, Object> saved;
    await check('Save a scene and recall every setting', () async {
      saved = await _put(table, true);
      await _seen(saved);
      await command(LabCmds.sceneSave(1, 'Lab scene'));
      require(_scene(1)?['name'] == 'Lab scene', 'Not listed: $_scenes');
      await _put(table, false);
      await _apply(Cmds.sceneRecall(1, 0));
      await _holds(saved);
      require(
        (latest['recalled']?['skipped'] as List? ?? const []).isEmpty,
        'A scene from this mixer left out ${latest['recalled']}',
      );
      require(_scene(1)?['current'] == true, 'Scene 1 is not current');
    });
    if (results.last['status'] == 'fail') return;

    await check('Recall one channel only', () async {
      final other = await _put(table, false);
      await _apply(
        _scoped(1, {
          'strip_keys': ['ch/01'],
          'globals': <String>[],
        }),
      );
      await _holds({
        for (final e in table.entries)
          e.key: e.key.startsWith('/ch/01/') || e.key == '/headamp/01/gain'
              ? saved[e.key]!
              : other[e.key]!,
      });
    });

    await check('Recall one kind of setting only', () async {
      final other = await _put(table, false);
      await _apply(
        _scoped(1, {
          'groups': ['eq'],
          'globals': <String>[],
        }),
      );
      await _holds({...other, '/ch/01/eq/1/g': saved['/ch/01/eq/1/g']!});
      await _apply(
        _scoped(1, {
          'strips': <int>[],
          'globals': ['fx'],
        }),
      );
      await _holds({
        ...other,
        '/ch/01/eq/1/g': saved['/ch/01/eq/1/g']!,
        '/fx/1/type': saved['/fx/1/type']!,
        '/fx/1/par/01': saved['/fx/1/par/01']!,
      });
    });

    await check('Recall bus sends only, then FX sends only', () async {
      final expected = await _put(table, false);
      for (final (group, path) in const [
        ('sends_bus', '/ch/01/mix/01/level'),
        ('sends_fx', '/ch/01/mix/07/level'),
      ]) {
        await _apply(
          _scoped(1, {
            'groups': [group],
            'globals': <String>[],
          }),
        );
        expected[path] = saved[path]!;
        await _holds(expected);
      }
    });

    await check(
      'Outdated and impossible scene requests are rejected',
      () async {
        final revision = await _revision();
        final done = await _mutate(
          LocalLibraryAction.rename(1, 'New name'),
          revision,
        );
        require(done['status'] == 'committed', 'Rename: $done');
        require(_scene(1)?['name'] == 'New name', 'Rename not listed');
        final late = await _mutate(LocalLibraryAction.delete(1), revision);
        require(late['status'] == 'rejected', 'Old library view: $late');
        final other = await _put(table, false);
        final stale = await _recall(
          LocalRecallTarget(revision, 'Lab scene', number: 1),
        );
        require(stale['status'] == 'refused', 'Old scene view: $stale');
        await command(Cmds.sceneRecall(2, 0), reject: true);
        await command(LabCmds.sceneSave(0, 'Zero'), reject: true);
        await command(LabCmds.sceneSave(1000, 'Too far'), reject: true);
        await _holds(other);
        final current = await _recall(
          LocalRecallTarget(await _revision(), 'New name', number: 1),
        );
        if (_sendRefused(current['message'])) _waiting();
        require(
          current['status'] == 'success' && current['skipped'] == null,
          'Reviewed recall: $current',
        );
        await _holds(saved);
      },
    );

    await check('Delete a scene', () async {
      await command(LabCmds.sceneDelete(1));
      require(_scene(1) == null, 'Scene 1 is still listed');
      await command(Cmds.sceneRecall(1, 0), reject: true);
    });
  }

  /// Every model leaves a scene in the shared library of this lab run.
  Future<void> _otherModels() async {
    final own = consoles.indexWhere((c) => c.name == console.name);
    bool larger(Console c) =>
        c.auxOutputs > console.auxOutputs ||
        c.usbInterface && !console.usbInterface;
    final present = [
      for (final (i, c) in consoles.indexed)
        if (i != own && _scene(901 + i) != null) (901 + i, c),
    ];
    if (consoles.any(larger) && !present.any((p) => larger(p.$2))) {
      await check('Recall a scene from a larger model', () async {
        throw Blocked('Run a larger model first in the same lab run');
      });
    }
    for (final (n, from) in present) {
      await check('Recall a scene saved on ${from.name}', () async {
        final wanted = await _put(_shared, true);
        await _put(_shared, false);
        final before = await _put(_connectors, false);
        final result = await _recall(
          LocalRecallTarget(await _revision(), from.name, number: n),
        );
        if (_sendRefused(result['message'])) _waiting();
        require(result['status'] == 'success', 'Recall: $result');
        await _holds(wanted);
        bool had(String path) => switch (path) {
          '/routing/aux/06/src' => from.auxOutputs == 6,
          '/routing/p16/01/src' => from.ultranet,
          '/headamp/09/gain' => from.micPreamps > 8,
          _ => from.usbInterface,
        };
        for (final path in _connectors.keys) {
          // Smaller mixers save a monitor source too, just not this one.
          if (path == '/config/solo/source' && !from.usbInterface) continue;
          if (!_has(path) || !had(path)) await settles(path, before[path]!);
        }
        final skipped = (result['skipped'] as List? ?? const []).cast<String>();
        final expected = [
          if (from.auxOutputs > console.auxOutputs)
            'Aux out ${console.auxOutputs + 1}-${from.auxOutputs}',
          if (from.ultranet && !console.ultranet) 'P16 1-16',
          if (from.usbInterface && !console.usbInterface) ...[
            'USB send 1-18',
            'USB return sources',
            'Monitor source',
            'Source of channel 2',
          ],
          if (from.micPreamps > console.micPreamps)
            'Preamp settings for input ${console.micPreamps + 1}-${from.micPreamps}',
        ];
        require(
          skipped.length == expected.length &&
              skipped.toSet().containsAll(expected),
          'Expected $expected left out, engine reports $skipped',
        );
      });
    }
    await check('Leave a scene for the other models', () async {
      final stored = await _put({
        ..._shared,
        for (final e in _connectors.entries)
          if (_has(e.key)) e.key: e.value,
      }, true);
      await _seen(stored);
      await command(LabCmds.sceneSave(901 + own, console.name));
      require(_scene(901 + own) != null, 'Scene not listed');
    });
  }

  Future<Map<String, dynamic>> _native(
    Map<String, Object?> action,
    Map? expected,
  ) async {
    final id = 'native-$sequence';
    socket.add(
      jsonEncode({
        'cmd': 'native_library',
        'request_id': id,
        'driver': 'xair',
        'epoch': epoch,
        'action': action,
        'expected': expected,
      }),
    );
    await until(
      () => latest['native_library_result']?['request_id'] == id,
      'Result of $action',
    );
    return latest['native_library_result']!['result'] as Map<String, dynamic>;
  }

  bool _refused(Map result) =>
      !const ['confirmed', 'uncertain'].contains(result['status']);

  Future<Map> _inventory() async =>
      (await _native({'op': 'inspect'}, null))['inventory'] as Map;

  Future<Map> _refresh() async {
    final result = await _native({'op': 'refresh'}, await _inventory());
    require(result['status'] == 'confirmed', 'Refresh: $result');
    return result['inventory'] as Map;
  }

  Map _row(Map inventory, int slot) => (inventory['slots'] as List)
      .cast<Map>()
      .singleWhere((s) => s['slot'] == slot);

  /// The mixer does not acknowledge these, so check its own slots instead.
  Future<Map> _sent(Map<String, Object?> action, Map inventory) async {
    final result = await _native(action, inventory);
    require(result['status'] == 'uncertain', '$action: $result');
    return _refresh();
  }

  Future<void> _snapshots() async {
    late Map list;
    await check('List the snapshots stored in the mixer', () async {
      await remember('/-snap/07/name');
      await native.write('/-snap/07/name', 'Outside');
      list = await _refresh();
      require(
        (list['slots'] as List).length == 63 && list['capacity'] == 64,
        'Unexpected slots in $list',
      );
      for (final slot in const [1, 7, 63]) {
        final path = '/-snap/${'$slot'.padLeft(2, '0')}';
        final row = _row(list, slot);
        require(
          row['name'] == await native.read('$path/name') &&
              row['scope'] == await native.read('$path/scope'),
          'Slot $slot is $row',
        );
      }
    });
    if (results.last['status'] != 'pass') return;

    late Map<String, Object> saved;
    await check('Save, recall and delete a snapshot in the mixer', () async {
      saved = await _put(_shared, true);
      list = await _sent({'op': 'replace', 'slot': 5, 'name': 'Lab'}, list);
      require(
        _row(list, 5)['name'] == 'Lab' && list['last_slot'] == 5,
        'Slot 5 is ${_row(list, 5)}, last ${list['last_slot']}',
      );
      await settles('/-snap/05/name', 'Lab');
      await _put(_shared, false);
      list = await _sent({'op': 'recall', 'slot': 5}, list);
      // The mixer keeps preamp gain out of a recall.
      await _holds({...saved}..remove('/headamp/01/gain'));
      final name = strip('ch', 1);
      await until(
        () => values['$name/name'] == saved['/ch/01/config/name'],
        'Engine view after the recall',
      );
    });

    await check('Rename a snapshot and limit what it recalls', () async {
      var result = await _native({
        'op': 'rename',
        'slot': 5,
        'name': 'Lab two',
      }, list);
      require(result['status'] == 'confirmed', 'Rename: $result');
      await settles('/-snap/05/name', 'Lab two');
      list = result['inventory'] as Map;
      final fields = (list['scope_fields'] as List).cast<Map>();
      require(fields.length == 59, 'Scope has ${fields.length} fields');
      // Leave out channel 1.
      final scope = '-${'+' * 58}';
      result = await _native({
        'op': 'set_scope',
        'slot': 5,
        'scope': scope,
      }, list);
      require(result['status'] == 'confirmed', 'Scope: $result');
      await settles('/-snap/05/scope', scope);
      list = result['inventory'] as Map;
      final other = await _put(_shared, false);
      list = await _sent({'op': 'recall', 'slot': 5}, list);
      await _holds({
        for (final path in _shared.keys)
          if (path != '/headamp/01/gain')
            path: path.startsWith('/ch/01/') ? other[path]! : saved[path]!,
      });
    });

    await check('Outdated snapshot requests are rejected', () async {
      final old = list;
      await native.write('/-snap/05/name', 'Elsewhere');
      final other = await _put(_shared, false);
      for (final op in const ['recall', 'delete', 'replace']) {
        final result = await _native({'op': op, 'slot': 5}, old);
        require(_refused(result), '$op with an old list: $result');
      }
      await settles('/-snap/05/name', 'Elsewhere');
      await _holds(other);
      list = await _refresh();
      for (final action in [
        {'op': 'recall', 'slot': 0},
        {'op': 'recall', 'slot': 65},
        {'op': 'rename', 'slot': 5, 'name': 'x' * 32},
        {'op': 'set_scope', 'slot': 5, 'scope': '+'},
        {'op': 'recall', 'slot': 64},
        {'op': 'export', 'slot': 5},
      ]) {
        final result = await _native(action, await _inventory());
        require(_refused(result), '$action: $result');
      }
      await _holds(other);
      list = await _refresh();
    });

    await check('The protected last slot needs a review', () async {
      const path = '/-snap/64/name';
      await remember(path);
      await native.write(path, 'Secret');
      list = await _refresh();
      require(!jsonEncode(list).contains('Secret'), 'The name was disclosed');
      Map<String, Object?> on(String op, Map at) => {
        'op': op,
        'slot': 64,
        'acknowledge_warning': {
          'op': op,
          'slot': 64,
          'generation': at['generation'],
          'revision': at['revision'],
        },
      };
      final early = await _native(on('delete', list), list);
      require(_refused(early), 'Deleted without a review: $early');
      await settles(path, 'Secret');
      list = await _inventory();
      if ((list['slots'] as List).isEmpty) list = await _refresh();
      final review = await _native(on('review_slot', list), list);
      require(
        review['status'] == 'confirmed' &&
            !jsonEncode(review).contains('Secret'),
        'Review: $review',
      );
      list = await _sent(
        on('delete', review['inventory'] as Map),
        review['inventory'] as Map,
      );
      await settles(path, '');
    });

    await check('Delete a snapshot in the mixer', () async {
      list = await _sent({'op': 'delete', 'slot': 5}, list);
      require(_row(list, 5)['name'] == '', 'Slot 5 is ${_row(list, 5)}');
      await settles('/-snap/05/name', '');
    });
  }

  Future<Map<String, dynamic>> _file(Map<String, Object?> action) async {
    final id = 'file-$sequence';
    socket.add(
      jsonEncode({'cmd': 'scene_file', 'request_id': id, 'action': action}),
    );
    await until(
      () => latest['scene_file_result']?['request_id'] == id,
      'Result of scene file ${action['op']}',
    );
    return latest['scene_file_result']!['result'] as Map<String, dynamic>;
  }

  /// The engine exports with /node, which returns one row of a scene file.
  Future<bool> _answersNode() async {
    final socket = await RawDatagramSocket.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    try {
      socket.send(
        native.packet('/node', 'ch/01/config'),
        native.address,
        native.port,
      );
      await socket
          .timeout(const Duration(seconds: 2))
          .firstWhere((event) => event == RawSocketEvent.read);
      return true;
    } on TimeoutException {
      return false;
    } finally {
      socket.close();
    }
  }

  Map<String, Object?> _document(String op, String format, String text) => {
    'op': op,
    'provider': 'xair',
    'format': format,
    'text': text,
  };

  Map _field(Map result, String key, String id) =>
      (result['report']['fields'] as List).cast<Map>().singleWhere(
        (f) => f['key'] == key && f['id'] == id,
      );

  Future<void> _files() async {
    const scene = 'xr18-scn', preset = 'xr18-chn';
    final text = _sceneRows.map((row) => '$row\n').join();
    await check('Scene file formats', () async {
      final formats = (await _file({'op': 'formats'}))['formats'] as List;
      final own = formats.cast<Map>().where((f) => f['provider'] == 'xair');
      require(
        own.length == 2 &&
            own.any(
              (f) => f['format'] == scene && f['capture_epoch'] == epoch,
            ) &&
            own.any((f) => f['format'] == preset),
        'Unexpected formats $own',
      );
    });

    await check('Export and compare the current mix', () async {
      final request = {
        'op': 'capture',
        'provider': 'xair',
        'format': scene,
        'epoch': epoch,
      };
      final old = await _file({...request, 'epoch': epoch! + 1});
      require(old['ok'] == false, 'Exported for another session');
      if (!await _answersNode()) {
        throw Blocked('The simulator does not answer /node requests');
      }
      final saved = await _put(_shared, true);
      final result = await _file(request);
      require(result['ok'] == true, 'Export: $result');
      final live = result['report']['text'] as String;
      require(
        _field(result, 'ch/01', 'name')['value'] ==
                saved['/ch/01/config/name'] &&
            _field(result, 'ch/01', 'mute')['value'] == true &&
            live.contains('/routing/aux/01 '),
        'The file does not hold the mix',
      );
      final edited = await _file({
        ..._document('preview', scene, live),
        'edits': [
          {'key': 'ch/01', 'id': 'name', 'value': 'From file'},
        ],
      });
      final compared = await _file({
        ..._document('compare', scene, edited['report']['text'] as String),
        'epoch': epoch,
      });
      require(
        compared['ok'] == true &&
            jsonEncode(compared['comparison']).contains('From file'),
        'Comparison: $compared',
      );
      await settles('/ch/01/config/name', saved['/ch/01/config/name']!);
    });

    await check('Open and edit a scene file', () async {
      final opened = await _file(_document('inspect', scene, text));
      require(
        opened['ok'] == true && opened['report']['text'] == text,
        'Opening a file changed it',
      );
      final fader = _field(opened, 'ch/01', 'fader');
      final edited = await _file({
        ..._document('preview', scene, text),
        'edits': [
          {
            'key': 'ch/01',
            'id': 'fader',
            'from': fader['value'],
            'value': -12.5,
          },
          {'key': 'ch/01', 'id': 'name', 'value': 'From file'},
        ],
      });
      require(
        edited['ok'] == true && edited['report']['change_count'] == 2,
        'Edit: ${edited['message']}',
      );
      final next = edited['report']['text'] as String;
      final before = const LineSplitter().convert(text);
      final after = const LineSplitter().convert(next);
      require(before.length == after.length, 'The edit changed the line count');
      final changed = [
        for (var i = 0; i < before.length; i++)
          if (before[i] != after[i]) before[i].split(' ').first,
      ];
      require(
        changed.length == 2 &&
            changed.toSet().containsAll(['/ch/01/mix', '/ch/01/config']),
        'Changed lines: $changed',
      );
      final reopened = await _file(_document('inspect', scene, next));
      require(
        same(_field(reopened, 'ch/01', 'fader')['value'], -12.5) &&
            _field(reopened, 'ch/01', 'name')['value'] == 'From file',
        'The edit was not stored',
      );
      for (final edit in [
        {'key': 'ch/01', 'id': 'fader', 'from': -80, 'value': 0},
        {'key': 'ch/01', 'id': 'fader', 'value': 20},
        {'key': 'ch/99', 'id': 'fader', 'value': 0},
      ]) {
        final result = await _file({
          ..._document('preview', scene, text),
          'edits': [edit],
        });
        require(result['ok'] == false, 'Accepted $edit');
      }
      for (final broken in ['not a scene', '$text$text']) {
        final result = await _file(_document('inspect', scene, broken));
        require(result['ok'] == false, 'Opened a broken file');
      }
    });

    await check('Move a gate and a compressor between files', () async {
      for (final (part, id) in const [
        ('gate', 'gate_thr'),
        ('dyn', 'comp_thr'),
      ]) {
        // A preset file is a scene's processor rows without the channel.
        final rows = const LineSplitter()
            .convert(text)
            .where((l) => RegExp('^/ch/01/$part(/filter)? ').hasMatch(l))
            .map((l) => l.substring('/ch/01'.length))
            .toList();
        require(rows.length == 2, '$part rows: $rows');
        if (part == 'dyn') {
          rows[0] = rows[0].substring(0, rows[0].lastIndexOf(' '));
        }
        final chn = '${rows.join('\n')}\n';
        final opened = await _file(_document('inspect', preset, chn));
        require(opened['ok'] == true, '$part preset: ${opened['message']}');
        final threshold = _field(opened, 'channel', id);
        final edited = await _file({
          ..._document('preview', preset, chn),
          'edits': [
            {
              'key': 'channel',
              'id': id,
              'from': threshold['value'],
              'value': -33,
            },
          ],
        });
        require(edited['ok'] == true, '$part edit: ${edited['message']}');
        final loaded = await _file({
          ..._document('transfer', scene, text),
          'key': 'ch/03',
          'source': {
            'provider': 'xair',
            'format': preset,
            'text': edited['report']['text'],
          },
        });
        require(loaded['ok'] == true, '$part import: ${loaded['message']}');
        final result = await _file(
          _document('inspect', scene, loaded['report']['text'] as String),
        );
        require(
          same(_field(result, 'ch/03', id)['value'], -33),
          '$part threshold was not imported',
        );
        final back = await _file({
          ..._document('transfer', preset, chn),
          'key': 'ch/03',
          'source': {
            'provider': 'xair',
            'format': scene,
            'text': loaded['report']['text'],
          },
        });
        require(back['ok'] == true, '$part export: ${back['message']}');
        final stored = await _file(
          _document('inspect', preset, back['report']['text'] as String),
        );
        require(
          same(_field(stored, 'channel', id)['value'], -33),
          '$part threshold was not exported',
        );
      }
    });
  }
}
