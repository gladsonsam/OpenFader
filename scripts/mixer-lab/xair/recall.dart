// Scene recalls over a bad network.
import 'dart:async';
import 'dart:convert';

import '../../../app/lib/core/local_library.dart';
import '../../../app/lib/engine_protocol.dart';
import '../commands.dart';
import '../osc.dart';
import 'client.dart';
import 'faults.dart';

String _two(int n) => '$n'.padLeft(2, '0');

extension XairRecall on XairProbe {
  /// Settings from every stage of a recall: the saved value and another one.
  Map<String, (Object, Object)> get _mix => {
    for (var n = 1; n <= console.inputs; n++)
      for (final e in const {
        'mix/fader': (0.75, 0.25),
        'mix/pan': (0.2, 0.8),
        'eq/1/g': (0.7, 0.3),
        'eq/3/g': (0.6, 0.4),
        'gate/thr': (0.6, 0.2),
        'dyn/thr': (0.5, 0.8),
        'mix/01/level': (0.5, 0.0),
        'mix/02/tap': (4, 3),
        'mix/07/level': (0.4, 0.1),
        'mix/10/tap': (3, 4),
        'config/color': (3, 9),
      }.entries)
        '/ch/${_two(n)}/${e.key}': e.value,
    '/ch/01/mix/on': (0, 1),
    '/ch/01/config/name': ('Lead Vox', 'Other'),
    '/headamp/01/gain': (0.5, 0.25),
    '/rtn/aux/mix/10/tap': (3, 4),
    '/bus/1/mix/fader': (0.7, 0.2),
    '/bus/3/eq/1/g': (0.7, 0.3),
    '/lr/mix/fader': (0.6, 0.3),
    '/fx/1/par/01': (0.5, 0.2),
    '/routing/aux/01/src': (26, 0),
  };

  Future<Map<String, Object>> _set(bool saved) async {
    final stored = <String, Object>{};
    for (final MapEntry(key: path, value: (first, second)) in _mix.entries) {
      await remember(path);
      await native.write(path, saved ? first : second);
      stored[path] = await native.read(path);
    }
    return stored;
  }

  Future<List<String>> _wrong(Map<String, Object> wanted) async => [
    for (final e in wanted.entries)
      if (!same(await native.read(e.key), e.value)) e.key,
  ];

  /// Recall scene 1 while [fault] runs, and return the engine's result.
  Future<Map<String, dynamic>> _recallDuring(
    Future<void> Function(bool Function() done) fault, {
    Duration limit = const Duration(seconds: 90),
  }) async {
    await command(Cmds.localLibraryStatus());
    final revision = latest['local_library_status']!['revision'] as int;
    final id = 'network-$sequence';
    bool done() => latest['local_library_recall_result']?['request_id'] == id;
    socket.add(
      Cmds.localLibraryRecall(
        id,
        'xair',
        epoch!,
        LocalRecallTarget(revision, 'Network', number: 1),
      ),
    );
    final running = fault(done);
    final end = DateTime.now().add(limit);
    while (!done()) {
      require(
        DateTime.now().isBefore(end),
        'No recall result after ${limit.inSeconds} s',
      );
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
    await running;
    return latest['local_library_recall_result']!;
  }

  Future<void> recallPass() async {
    final proxy = await FaultProxy.start();
    try {
      await attach(FaultProxy.address);
      late Map<String, Object> saved;
      await check('Save a scene through the proxy', () async {
        saved = await _set(true);
        await until(
          () =>
              values['${strip('ch', 1)}/name'] == 'Lead Vox' &&
              same(values['${strip('main', 1)}/fader'], saved['/lr/mix/fader']),
          'Engine view of the prepared mix',
        );
        await command(LabCmds.sceneSave(1, 'Network'));
      });
      if (results.last['status'] != 'pass') return;

      Future<void> steady(Map<String, Object?> fault) => proxy.set(fault);
      final faults = <String, Future<void> Function(bool Function())>{
        'a good network': (_) async {},
        'a slow network': (_) => steady({'delay': 0.025}),
        'packet loss': (_) => steady({'drop': 0.05}),
        'heavy packet loss': (_) => steady({'drop': 0.15}),
        'delay, loss and reordering': (_) =>
            steady({'delay': 0.02, 'drop': 0.05, 'jitter': 0.04}),
        'short dropouts': (done) async {
          for (var i = 0; i < 4 && !done(); i++) {
            await Future<void>.delayed(const Duration(milliseconds: 700));
            await proxy.set({'silent': true});
            await Future<void>.delayed(const Duration(milliseconds: 1800));
            await proxy.set({'silent': false});
          }
        },
      };
      for (final fault in faults.entries) {
        await check('Recall a scene over ${fault.key}', () async {
          await _set(false);
          final watch = Stopwatch()..start();
          // Lost packets at this delay may repeat most of the recall.
          final both = fault.key == 'delay, loss and reordering';
          final result = await _recallDuring(
            fault.value,
            limit: Duration(seconds: both ? 180 : 90),
          ).whenComplete(proxy.clear);
          final took = watch.elapsedMilliseconds;
          final wrong = await _wrong(saved);
          print('Recall over ${fault.key}: ${result['status']}, $took ms');
          require(
            result['status'] == 'success' && wrong.isEmpty,
            '${result['status']} after $took ms, ${wrong.length} of '
            '${saved.length} settings wrong ${wrong.take(5).toList()}: '
            '${result['message']}',
          );
        });
      }

      // The simulator does not echo a write to the client that sent it, so
      // the engine hears this one as somebody else's change.
      await check('A recall keeps a change another client makes', () async {
        const path = '/ch/03/eq/3/g';
        final mine = saved[path] as double;
        final theirs = mine > 0.5 ? 0.2 : 0.8;
        await _set(false);
        await proxy.set({'delay': 0.025});
        final result = await _recallDuring((done) async {
          while (!done() && !same(await native.read(path), mine)) {
            await Future<void>.delayed(const Duration(milliseconds: 20));
          }
          require(!done(), 'The recall ended before the other change');
          await native.write(path, theirs);
        }).whenComplete(proxy.clear);
        await settles(path, theirs);
        final wrong = [
          for (final entry in await _wrong(saved))
            if (!'$entry'.contains(path)) entry,
        ];
        require(
          result['status'] == 'success' && wrong.isEmpty,
          '${result['status']}: $wrong, ${result['message']}',
        );
        await until(
          () => switch (values['${strip('ch', 3)}/eq3_gain']) {
            final num db => (db > 0) == (theirs > 0.5),
            _ => false,
          },
          'Engine view of the other change',
        );
        await settles(path, theirs);
      });

      await check('A recall stops when a stereo link changes', () async {
        const link = '/config/buslink/1-2';
        await remember(link);
        await _set(false);
        final result = await _recallDuring((done) async {
          for (var on = 1; !done(); on = 1 - on) {
            await native.write(link, on);
            await Future<void>.delayed(const Duration(milliseconds: 150));
          }
        });
        require(
          result['status'] == 'partial' || result['status'] == 'refused',
          'Recall went on: ${jsonEncode(result)}',
        );
      });
    } finally {
      await proxy.clear();
      await command(Cmds.disconnect());
      await proxy.stop();
    }
    await attach();
  }
}
