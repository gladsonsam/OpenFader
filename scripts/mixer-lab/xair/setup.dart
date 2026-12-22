import '../osc.dart';
import 'client.dart';
import 'mixing.dart';

/// Reviewed changes to setup the whole mixer shares.
extension XairSetup on XairProbe {
  Future<void> setupPass() async {
    await check('First full read finishes', loaded);
    await _busLinks();
  }

  static const _bands = [
    '20', '25', '31.5', '40', '50', '63', '80', '100', '125', '160', '200', //
    '250', '315', '400', '500', '630', '800', '1k', '1k25', '1k6', '2k',
    '2k5', '3k15', '4k', '5k', '6k3', '8k', '10k', '12k5', '16k', '20k',
  ];

  List<String> _busLeaves(int bus) => [
    for (final leaf in [
      'config/name',
      'config/color',
      for (final dyn in [
        'on', 'mode', 'det', 'env', 'thr', 'ratio', 'knee', 'mgain', //
        'attack', 'hold', 'release', 'mix', 'keysrc', 'auto',
        'filter/on', 'filter/type', 'filter/f',
      ])
        'dyn/$dyn',
      'eq/on',
      'eq/mode',
      for (var band = 1; band <= 6; band++)
        for (final part in ['type', 'f', 'g', 'q']) 'eq/$band/$part',
      for (final band in _bands) 'geq/$band',
      'insert/on',
      'insert/sel',
      'mix/on',
      'mix/fader',
      'mix/lr',
      'mix/pan',
      'grp/dca',
      'grp/mute',
    ])
      '${root('bus', bus)}/$leaf',
  ];

  Iterable<(String, int)> get _senders sync* {
    for (final (_, family, n) in strips) {
      if (const {'ch', 'aux', 'fxret'}.contains(family)) yield (family, n);
    }
  }

  /// Every leaf that could follow the link, read without the engine.
  Future<Map<String, Object>> _busState(int odd) async {
    final paths = [
      ..._busLeaves(odd),
      ..._busLeaves(odd + 1),
      for (final (family, n) in _senders)
        for (final slot in [odd, odd + 1])
          for (final leaf in ['level', 'grpon', 'tap', if (slot == odd) 'pan'])
            sendPath(family, n, slot, leaf),
    ];
    final state = <String, Object>{};
    for (var at = 0; at < paths.length; at += 8) {
      await Future.wait([
        for (final path in paths.skip(at).take(8))
          native.read(path).then((value) => state[path] = value),
      ]);
    }
    return state;
  }

  Future<void> _busLinks() async {
    for (final odd in [1, 3, 5]) {
      await check(
        'Bus $odd–${odd + 1} link does what its review said',
        () async {
          final even = odd + 1;
          final path = '/config/buslink/$odd-$even';
          for (final entry in (await _busState(odd)).entries) {
            originals.putIfAbsent(entry.key, () => entry.value);
          }
          // Make both buses differ in every group the link can copy.
          final a = root('bus', odd), b = root('bus', even);
          for (final (leaf, wire) in <(String, Object)>[
            ('$a/config/name', 'Wedge left'),
            ('$b/config/name', 'Wedge right'),
            ('$a/config/color', 3),
            ('$a/dyn/on', 1),
            ('$a/dyn/ratio', 4),
            ('$a/dyn/thr', 0.5),
            ('$a/dyn/keysrc', 2),
            ('$a/dyn/filter/f', 0.5),
            ('$a/eq/on', 1),
            ('$a/eq/mode', 1),
            ('$a/eq/6/g', 0.25),
            ('$a/geq/1k', 0.25),
            ('$a/geq/20k', 0.75),
            ('$a/mix/fader', faderStep(0.4)),
            ('$a/mix/on', 0),
            ('$b/mix/on', 1),
            ('$a/mix/lr', 1),
            ('$a/mix/pan', 0.25),
            ('$b/mix/pan', 0.25),
            ('$a/grp/dca', 5),
            ('$a/grp/mute', 2),
            (sendPath('ch', 1, odd, 'level'), 0.5),
            (sendPath('ch', 16, odd, 'grpon'), 1),
            (sendPath('ch', 16, odd, 'pan'), 0.25),
            (sendPath('fxret', 4, odd, 'level'), 0.25),
            (sendPath('fxret', 4, odd, 'tap'), 4),
            (sendPath('aux', 1, odd, 'level'), 0.75),
          ]) {
            await native.write(leaf, wire);
            await settles(leaf, wire);
          }
          final before = await _busState(odd);
          final preview = await setup('preview', 'bus_link', {
            'pair': 'pair_${odd}_$even',
            'linked': 'true',
          });
          require(preview['status'] == 'preview', 'Bus link review: $preview');
          require(await native.read(path) == 0, 'The review already linked');
          final promised = ((preview['review'] as Map)['changes'] as List)
              .cast<Map>();
          final applied = await setup('apply', 'bus_link', null, preview);
          require(applied['status'] == 'confirmed', 'Bus link: $applied');
          await settles(path, 1);
          final after = await _busState(odd);
          final changed = [
            for (final leaf in before.keys)
              if (!same(before[leaf], after[leaf])) leaf,
          ];
          require(
            changed.length == promised.length && changed.length >= 20,
            'The review listed ${promised.length} changes, the mixer made '
            '${changed.length}: $changed',
          );
          String owner(String leaf) => leaf.startsWith('$a/')
              ? stripKey('bus', odd)
              : leaf.startsWith('$b/')
              ? stripKey('bus', even)
              : _senders
                    .where((s) => leaf.startsWith('${root(s.$1, s.$2)}/'))
                    .map((s) => stripKey(s.$1, s.$2))
                    .single;
          final expected = changed.map(owner).toList()..sort();
          final listed = promised.map((c) => c['target'] as String).toList()
            ..sort();
          require(
            '$expected' == '$listed',
            'Listed $listed, changed $expected',
          );
          for (final leaf in ['config/name', 'insert/on', 'insert/sel']) {
            require(!changed.contains('$b/$leaf'), 'The link copied $leaf');
          }
          // The engine shows the copied values without another command.
          final right = strip('bus', even);
          await holds(right, 'fader', faderStep(0.4));
          await holds(right, 'mute', true);
          await holds(right, 'pan', 100);
          await holds(strip('ch', 1), 'send${even}_level', -10);
          await shows('bus_links', 'bus_link', 'pair_${odd}_$even', 1);

          final linked = await _busState(odd);
          await linkBuses(odd, false);
          final separate = await _busState(odd);
          for (final leaf in linked.keys) {
            require(same(linked[leaf], separate[leaf]), 'Unlink changed $leaf');
          }
        },
      );
    }
    await check('A bus link review leaves out what the policy keeps', () async {
      for (final id in ['eq', 'dyn', 'fdrmute']) {
        final path = '/config/linkcfg/$id';
        await remember(path);
        await native.write(path, 0);
        await settles(path, 0);
      }
      for (final (leaf, wire) in <(String, Object)>[
        ('/bus/1/dyn/thr', 0.25),
        ('/bus/1/eq/1/g', 0.75),
        ('/bus/1/geq/40', 0.25),
        ('/bus/1/mix/fader', faderStep(0.3)),
        ('/bus/1/config/color', 5),
      ]) {
        await native.write(leaf, wire);
        await settles(leaf, wire);
      }
      final before = await _busState(1);
      await linkBuses(1, true);
      final after = await _busState(1);
      for (final leaf in ['dyn/thr', 'eq/1/g', 'geq/40', 'mix/fader']) {
        require(
          same(before['/bus/2/$leaf'], after['/bus/2/$leaf']),
          'Policy off, but the link copied $leaf',
        );
      }
      require(after['/bus/2/config/color'] == 5, 'Color was not copied');
      await linkBuses(1, false);
      for (final id in ['eq', 'dyn', 'fdrmute']) {
        await native.write('/config/linkcfg/$id', 1);
        await settles('/config/linkcfg/$id', 1);
      }
    });
    await check('A bus link needs a current review', () async {
      const path = '/config/buslink/1-2';
      const values = {'pair': 'pair_1_2', 'linked': 'true'};
      Future<void> refused(Map<String, dynamic> preview, String why) async {
        final reply = await setup('apply', 'bus_link', null, preview);
        require(reply['status'] == 'refused', '$why applied: $reply');
        await settles(path, 0);
      }

      await setRow('bus_links', 'bus_link', 'pair_1_2', 1, accepted: false);
      await settles(path, 0);
      final first = await setup('preview', 'bus_link', values);
      final second = await setup('preview', 'bus_link', values);
      await refused(first, 'Replaced review');
      await refused(second, 'Review spent by a wrong token');
      final stale = await setup('preview', 'bus_link', values);
      const send = '/ch/09/mix/01/level';
      await remember(send);
      await native.write(send, 0.375);
      await settles(send, 0.375);
      await refused(stale, 'Review older than a send');
      const solo = '/-stat/solosw/40';
      await remember(solo);
      await native.write(solo, 1);
      await settles(solo, 1);
      final soloed = await setup('preview', 'bus_link', values);
      require(soloed['status'] == 'refused', 'Linked a soloed bus: $soloed');
      await native.write(solo, 0);
      await settles(solo, 0);
      final wrong = await setup('preview', 'bus_link', {
        'pair': 'pair_2_3',
        'linked': 'true',
      });
      require(wrong['status'] == 'refused', 'Accepted $wrong');
    });
  }
}
