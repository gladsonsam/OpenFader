import 'dart:convert';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'faults.dart';
import 'mixing.dart';

/// Reviewed changes to setup the whole mixer shares.
extension XairSetup on XairProbe {
  Future<void> setupPass() async {
    await check('First full read finishes', loaded);
    await _busLinks();
    await _preferences();
    final proxy = await FaultProxy.start();
    try {
      await attach(FaultProxy.address);
      await loaded();
      await _wifi(proxy);
      await _clock(proxy);
      await _otherFirmware(proxy);
    } finally {
      await command(Cmds.disconnect());
      await proxy.stop();
    }
    await attach();
    await loaded();
    await _reset();
  }

  Map? _action(String id) => (caps!['setup_actions'] as List)
      .cast<Map>()
      .where((a) => a['id'] == id)
      .firstOrNull;

  Future<Map<String, dynamic>> _reviewed(
    String action, [
    Map<String, String> values = const {},
  ]) async {
    final reply = await setup('preview', action, values);
    require(reply['status'] == 'preview', '$action review: $reply');
    return reply;
  }

  Future<void> _refusesSetup(
    String action,
    Map<String, String> values,
    String reason,
  ) async {
    final reply = await setup('preview', action, values);
    require(
      reply['status'] == 'refused' && '${reply['message']}'.contains(reason),
      'Expected "$reason": $reply',
    );
  }

  Future<void> _preferences() async {
    await check('Autosave is shown and cannot be changed', () async {
      await externalRow(
        '/-stat/autosave',
        0,
        'device_setup',
        'autosave',
        'autosave',
        0, //
      );
      await externalRow(
        '/-stat/autosave',
        1,
        'device_setup',
        'autosave',
        'autosave',
        1, //
      );
      require(row('device_setup', 'autosave', 'autosave').readOnly, 'Editable');
      await setRow('device_setup', 'autosave', 'autosave', 0, accepted: false);
      await settles('/-stat/autosave', 1);
    });
    await check('MIDI setup lists the connections this mixer has', () async {
      const path = '/-prefs/midiconfig';
      await remember(path);
      await native.write(path, 0x7f);
      await settles(path, 0x7f);
      for (final id in ['din_rx', 'din_tx', 'din_osc']) {
        await shows('midi_setup', 'midi_setup', id, 1);
      }
      final ids = rows('midi_setup', 'midi_setup').map((r) => r.id).toList();
      final expected = [
        ...['din_rx', 'din_tx', 'din_osc'],
        if (console.usbInterface) ...[
          'usb_rx', 'usb_tx', 'usb_osc', 'pass_thru', //
        ],
      ];
      require('$ids' == '$expected', 'Listed $ids');
      // The other bits stay as they are.
      await changeRow(path, 0x7d, 'midi_setup', 'midi_setup', 'din_tx', 0);
      await changeRow(path, 0x7f, 'midi_setup', 'midi_setup', 'din_tx', 1);
    });
    await check('Inputs on USB return to analog', () async {
      if (console.usbInterface) {
        require(_action('analog_inputs') == null, 'Offered with USB audio');
        return;
      }
      await _refusesSetup('analog_inputs', {}, 'analog already');
      final paths = [
        '/ch/03/preamp/rtnsw',
        '/rtn/2/preamp/rtnsw',
        '/rtn/aux/preamp/rtnsw',
      ];
      for (final path in paths) {
        await remember(path);
        await native.write(path, 1);
        await settles(path, 1);
      }
      await holds(strip('ch', 3), 'source', 'USB 3');
      final preview = await _reviewed('analog_inputs');
      final listed = ((preview['review'] as Map)['changes'] as List)
          .map((c) => (c as Map)['target'])
          .toSet();
      require(
        listed.length == 3 &&
            listed.containsAll([
              stripKey('ch', 3),
              stripKey('fxret', 2),
              stripKey('aux', 1),
            ]),
        'Listed $listed',
      );
      final applied = await setup('apply', 'analog_inputs', null, preview);
      require(applied['status'] == 'confirmed', '$applied');
      for (final path in paths) {
        await settles(path, 0);
      }
      await holds(strip('ch', 3), 'source', 'Mic 3');
    });
  }

  Future<void> _wifi(FaultProxy proxy) async {
    const secret = 'Zq7secretKey1';
    Future<List<List<Object?>>> packets() => proxy.seen();
    await check('Wi-Fi scan says why it is unavailable', () async {
      require(_action('wifi_scan')?['unavailable'] is String, 'No reason');
    });
    for (final (action, root, security, long) in [
      ('wifi_access_point', '/-prefs/ap', 'WEP', secret),
      (
        'wifi_client',
        '/-prefs/is',
        'WPA2',
        '$secret long network key 0123456789',
      ),
    ]) {
      final point = action == 'wifi_access_point';
      final code = point ? 1 : 3;
      await check('Store the $action settings after a review', () async {
        for (final leaf in ['ssid', 'security', 'key', if (point) 'channel']) {
          await remember('$root/$leaf');
        }
        await remember('/-stat/netmode');
        await native.write('/-stat/netmode', 0);
        await settles('/-stat/netmode', 0);
        await native.write('$root/ssid', 'Old name');
        await native.write('$root/security', 0);
        await native.write('$root/key', 'oldky');
        if (point) await native.write('$root/channel', 3);
        await settles('$root/ssid', 'Old name');
        await proxy.set({'watch': '/-'});
        await packets();
        final read = await setup('read', action);
        require(read['status'] == 'read', '$read');
        final fields = {
          for (final f in (read['fields'] as List).cast<Map>()) f['id']: f,
        };
        require(
          fields['name']!['value'] == 'Old name' &&
              fields['security']!['value'] == 'Open' &&
              fields['active']!['value'] == 'Ethernet' &&
              fields['key']!['value'] == null &&
              fields['key']!['kind'] == 'secret' &&
              (!point || fields['channel']!['value'] == '3'),
          'Read $fields',
        );
        final values = {
          'name': 'Stage net',
          'security': security,
          'key': '${long.length}',
          if (point) 'channel': '11',
          'apply': 'Store only',
        };
        final preview = await _reviewed(action, values);
        require(await native.read('$root/ssid') == 'Old name', 'Review wrote');
        final review = preview['review'] as Map;
        require(
          (review['changes'] as List).length == (point ? 4 : 3) &&
              review['destructive'] == false,
          'Review $review',
        );
        final wrong = await setup('apply', action, null, preview, 'short');
        require(wrong['status'] == 'refused', 'Unreviewed key: $wrong');
        await settles('$root/key', 'oldky');
        final again = await _reviewed(action, values);
        final applied = await setup('apply', action, null, again, long);
        require(applied['status'] == 'sent', '$applied');
        await settles('$root/ssid', 'Stage net');
        await settles('$root/security', code);
        await settles('$root/key', long);
        if (point) await settles('$root/channel', 11);
        require(await native.read('/-stat/netmode') == 0, 'Network switched');

        // Keep the key while another setting changes.
        final rename = await _reviewed(action, {
          ...values..remove('key'),
          'name': 'Stage two',
        });
        final renamed = await setup('apply', action, null, rename);
        require(renamed['status'] == 'confirmed', '$renamed');
        await settles('$root/ssid', 'Stage two');
        await settles('$root/key', long);

        final sent = await packets();
        for (final [path, value] in sent) {
          // Only a write may name the key. A parent row would return it.
          require(
            !(path == '$root/key' && value == null) &&
                path != root &&
                path != '/-prefs' &&
                path != '/node',
            'The engine asked for the key: $path',
          );
          require(path != '/-action/updnet', 'Switched without a review');
        }
        require(
          sent.where((p) => p[0] == '$root/key').length == 1,
          'Key packets: ${sent.where((p) => p[0] == '$root/key').length}',
        );
      });
      await check('Switch to $action only after a warning', () async {
        await proxy.seen();
        final values = {
          'name': 'Stage two',
          'security': security,
          if (point) 'channel': '11',
          'apply': 'Store and switch',
        };
        final preview = await _reviewed(action, values);
        final review = preview['review'] as Map;
        require(
          review['destructive'] == true &&
              '${review['warnings']}'.contains('connection may drop'),
          'Review $review',
        );
        require(
          !(await proxy.seen()).any((p) => p[0] == '/-action/updnet'),
          'The review switched',
        );
        final applied = await setup('apply', action, null, preview);
        require(applied['status'] == 'sent', '$applied');
        final sent = [
          for (final p in await proxy.seen())
            if (p[0] == '/-action/updnet') p[1],
        ];
        require('$sent' == '[${point ? 3 : 2}]', 'Sent $sent');
      });
      await check('Invalid or stale $action settings change nothing', () async {
        final base = {
          'name': 'Stage two',
          'security': security,
          if (point) 'channel': '11',
          'apply': 'Store only',
        };
        await _refusesSetup(action, base, 'Nothing to change');
        for (final (change, reason) in [
          ({'name': ''}, 'network name'),
          ({'name': 'x' * 33}, 'network name'),
          ({'security': 'Best'}, 'security'),
          ({'key': '4'}, 'characters'),
          ({'security': 'Open', 'key': '13'}, 'no key'),
          if (point) ({'channel': '12'}, 'channel'),
          if (!point) ({'security': 'WPA'}, 'Enter a key'),
        ]) {
          await _refusesSetup(action, {...base, ...change}, reason);
        }
        final stale = await _reviewed(action, {...base, 'name': 'Third'});
        await native.write('$root/ssid', 'Someone else');
        await settles('$root/ssid', 'Someone else');
        final reply = await setup('apply', action, null, stale);
        require(reply['status'] == 'refused', 'Stale review: $reply');
        await settles('$root/ssid', 'Someone else');
      });
    }
    await check('No answer from the engine contains a Wi-Fi key', () async {
      require(
        !jsonEncode([events, latest, errors]).contains(secret),
        'A key came back',
      );
    });
  }

  Future<void> _clock(FaultProxy proxy) async {
    await check('Set the clock where the mixer uses it', () async {
      final action = _action('set_clock')!;
      if (console.usbInterface) {
        require(action['unavailable'] is String, 'Offered: $action');
        final reply = await setup('preview', 'set_clock', {
          'time': '2026-02-28T23:59:59',
        });
        require(reply['status'] == 'refused', '$reply');
        return;
      }
      await proxy.set({'watch': '/-action/setclock'});
      await proxy.seen();
      for (final time in ['2026-02-29T10:00:00', '2026-13-01T10:00:00', '']) {
        await _refusesSetup('set_clock', {'time': time}, 'Invalid');
      }
      final preview = await _reviewed('set_clock', {
        'time': '2028-02-28T23:59:59',
      });
      require((await proxy.seen()).isEmpty, 'The review set the clock');
      await Future<void>.delayed(const Duration(milliseconds: 1100));
      final applied = await setup('apply', 'set_clock', null, preview);
      require(applied['status'] == 'sent', '$applied');
      final sent = await proxy.seen();
      // The wait before the confirmation counts, here past midnight.
      require(
        sent.length == 1 &&
            RegExp(r'^2028022900000\d$').hasMatch('${sent.single[1]}'),
        'Sent $sent',
      );
    });
  }

  Future<void> _otherFirmware(FaultProxy proxy) async {
    Future<void> connectAs(String firmware) async {
      await command(Cmds.disconnect());
      await proxy.set({'firmware': firmware});
      caps = null;
      await attach(FaultProxy.address);
    }

    Future<void> noReset() async {
      require(_action('reset')?['unavailable'] is String, 'Reset offered');
      final reply = await setup('preview', 'reset', {});
      require(reply['status'] == 'refused', '$reply');
    }

    await check('Unmeasured firmware gets no reset or link review', () async {
      await connectAs('1.17');
      require(_action('bus_link') == null, 'Link review offered');
      await noReset();
    });
    await check('Firmware 1.20 reviews a bus link by its own rules', () async {
      await connectAs('1.20');
      await loaded();
      await noReset();
      await _olderLinkRules();
    });
    await check(
      'A bus link that copies something else is not confirmed',
      () async {
        const path = '/config/buslink/3-4';
        final before = await _busState(3);
        final preview = await setup('preview', 'bus_link', {
          'pair': 'pair_3_4',
          'linked': 'true',
        });
        require(preview['status'] == 'preview', 'Bus link review: $preview');
        // The simulator links like 1.26, so it also copies the return sends.
        final applied = await setup('apply', 'bus_link', null, preview);
        require(
          applied['status'] == 'uncertain' &&
              '${applied['message']}'.contains('readback differs'),
          'Bus link: $applied',
        );
        await settles(path, 1);
        final aux = sendPath('aux', 1, 4, 'level');
        require(!same(before[aux], await native.read(aux)), 'Nothing differed');
        await shows('bus_links', 'bus_link', 'pair_3_4', 1);
        await linkBuses(3, false);
      },
    );
    await check('Firmware 1.20 confirms a link that matches', () async {
      // Both rule sets agree once these are equal on both buses.
      for (final leaf in ['insert/on', 'dyn/keysrc', 'dyn/filter/f']) {
        final value = await native.read('/bus/3/$leaf');
        await native.write('/bus/4/$leaf', value);
        await settles('/bus/4/$leaf', value);
      }
      for (final (leaf, wire) in <(String, Object)>[
        ('/bus/3/config/color', 6),
        ('/bus/3/dyn/thr', 0.375),
        (sendPath('ch', 5, 3, 'level'), 0.25),
      ]) {
        await remember(leaf);
        await native.write(leaf, wire);
        await settles(leaf, wire);
      }
      await linkBuses(3, true);
      require(await native.read('/bus/4/config/color') == 6, 'Color');
      await linkBuses(3, false);
    });
  }

  /// The copies measured on an XR18 with firmware 1.20, by link preference.
  static bool _copiedOn120(String leaf, Set<String> policy) {
    if (leaf == 'config/color' || leaf.startsWith('dyn/filter/')) return true;
    if (const {'config/name', 'insert/sel', 'dyn/keysrc'}.contains(leaf)) {
      return false;
    }
    if (leaf == 'insert/on' || leaf.startsWith('dyn/')) {
      return policy.contains('dyn');
    }
    if (leaf.startsWith('eq/') || leaf.startsWith('geq/')) {
      return policy.contains('eq');
    }
    return policy.contains('fdrmute');
  }

  Future<void> _olderLinkRules() async {
    for (final (leaf, a, b) in <(String, Object, Object)>[
      ('config/name', 'Left', 'Right'),
      ('config/color', 3, 4),
      ('dyn/filter/f', 0.5, 0.25),
      ('dyn/filter/type', 1, 2),
      ('dyn/filter/on', 1, 0),
      ('dyn/keysrc', 2, 1),
      ('dyn/on', 1, 0),
      ('dyn/mode', 1, 0),
      ('dyn/thr', 0.5, 0.25),
      ('dyn/ratio', 4, 5),
      ('insert/on', 1, 0),
      ('insert/sel', 0, 1),
      ('eq/on', 1, 0),
      ('eq/mode', 1, 0),
      ('eq/2/g', 0.25, 0.5),
      ('geq/1k', 0.25, 0.5),
      ('mix/on', 0, 1),
      ('mix/fader', faderStep(0.4), faderStep(0.6)),
      ('mix/lr', 1, 0),
      ('mix/pan', 0.25, 0.25),
      ('grp/dca', 5, 0),
      ('grp/mute', 2, 0),
    ]) {
      for (final (path, wire) in [('/bus/3/$leaf', a), ('/bus/4/$leaf', b)]) {
        await remember(path);
        await native.write(path, wire);
        await settles(path, wire);
      }
    }
    for (final (family, n) in [('ch', 4), ('aux', 1), ('fxret', 2)]) {
      for (final (leaf, a, b) in <(String, Object, Object)>[
        ('level', 0.5, 0.25),
        ('tap', 4, 3),
        ('grpon', 1, 0),
      ]) {
        for (final (bus, wire) in [(3, a), (4, b)]) {
          final path = sendPath(family, n, bus, leaf);
          await remember(path);
          await native.write(path, wire);
          await settles(path, wire);
        }
      }
    }
    const all = {'eq', 'dyn', 'fdrmute'};
    for (final id in all) {
      await remember('/config/linkcfg/$id');
    }
    // All preferences come last: the next check links with them on.
    for (final policy in [
      const <String>{},
      for (final id in all) {id},
      all,
    ]) {
      for (final id in all) {
        final on = policy.contains(id) ? 1 : 0;
        await native.write('/config/linkcfg/$id', on);
        await settles('/config/linkcfg/$id', on);
      }
      final state = await _busState(3);
      final expected = <String>[
        // The pan moves to the sides on both buses.
        stripKey('bus', 3),
        stripKey('bus', 4),
        for (final odd in _busLeaves(3).where((p) => !p.endsWith('/mix/pan')))
          if (!same(
                state[odd],
                state[odd.replaceFirst('/bus/3/', '/bus/4/')],
              ) &&
              _copiedOn120(odd.substring('/bus/3/'.length), policy))
            stripKey('bus', 4),
        for (final (family, n) in _senders)
          if (family == 'ch')
            for (final leaf in ['level', 'tap', 'grpon'])
              if (!same(
                state[sendPath(family, n, 3, leaf)],
                state[sendPath(family, n, 4, leaf)],
              ))
                stripKey(family, n),
      ]..sort();
      final preview = await setup('preview', 'bus_link', {
        'pair': 'pair_3_4',
        'linked': 'true',
      });
      require(preview['status'] == 'preview', 'Bus link review: $preview');
      final changes = ((preview['review'] as Map)['changes'] as List)
          .cast<Map>();
      final listed = [for (final c in changes) c['target'] as String]..sort();
      require(
        '$listed' == '$expected' && listed.contains(stripKey('ch', 4)),
        'With $policy: listed $changes, expected $expected',
      );
    }
  }

  /// Last, because it changes nearly every setting.
  Future<void> _reset() async {
    await check('Reset does what its review said', () async {
      const lost = <String, Object>{
        '/ch/02/mix/fader': 0.0,
        '/ch/02/config/name': '',
        '/ch/02/eq/1/g': 0.5,
        '/ch/02/mix/03/level': 0.0,
        '/bus/2/grp/dca': 0,
        '/headamp/01/phantom': 0,
        '/config/solo/mono': 0,
        '/lr/mix/fader': 0.0,
      };
      const changed = <String, Object>{
        '/ch/02/mix/fader': 0.75,
        '/ch/02/config/name': 'Before',
        '/ch/02/eq/1/g': 0.75,
        '/ch/02/mix/03/level': 0.5,
        '/bus/2/grp/dca': 4,
        '/headamp/01/phantom': 1,
        '/config/solo/mono': 1,
        '/lr/mix/fader': 0.5,
      };
      const kept = <String, Object>{
        '/-prefs/name': 'Stage left',
        '/-prefs/midiconfig': 5,
        '/-prefs/ponmute': 1,
        '/-snap/07/name': 'Keep me',
        '/-prefs/ap/ssid': 'Keep net',
      };
      for (final e in {...changed, ...kept}.entries) {
        await remember(e.key);
        await native.write(e.key, e.value);
        await settles(e.key, await native.read(e.key));
      }
      final before = {for (final p in kept.keys) p: await native.read(p)};
      require(before['/-snap/07/name'] == 'Keep me', 'Snapshot not stored');
      await holds(strip('ch', 2), 'name', 'Before');
      final preview = await _reviewed('reset');
      final review = preview['review'] as Map;
      require(
        review['destructive'] == true &&
            (review['lost'] as List).isNotEmpty &&
            (review['kept'] as List).isNotEmpty,
        'Review $review',
      );
      for (final e in changed.entries) {
        require(
          !same(await native.read(e.key), lost[e.key]),
          'The review reset ${e.key}',
        );
      }
      final applied = await setup('apply', 'reset', null, preview);
      require(applied['status'] == 'confirmed', '$applied');
      for (final e in {...lost, ...before}.entries) {
        await settles(e.key, e.value);
      }
      final ch2 = strip('ch', 2);
      await holds(ch2, 'name', '');
      await holds(ch2, 'fader', 0);
      await holds(ch2, 'send3_level', -90);
      await until(
        () => same(latest['main']?['value'] ?? 0, 0),
        'Main fader ${latest['main']}',
      );
      final spent = await setup('apply', 'reset', null, preview);
      require(spent['status'] == 'refused', 'Reset twice: $spent');
    });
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
