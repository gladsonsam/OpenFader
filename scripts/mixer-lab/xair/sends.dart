import 'dart:convert';

import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'limited_client.dart';
import 'mixing.dart';
import 'reviews.dart';

/// Faders, mutes, pan and every send.
extension XairSends on XairProbe {
  Future<void> sendsPass() async {
    await check('First full read finishes', loaded);
    await _faders();
    await _mutes();
    await _pans();
    await _sendLevels();
    await _sendTaps();
    await _sendPans();
    await _subgroups();
    await _locks();
    await _sessions();
    await _musicianLimit();
    await sendReviews();
  }

  Future<void> _faders() async {
    await check('Every strip fader follows engine and mixer', () async {
      for (final (ch, family, n) in strips) {
        final path = faderPath(family, n);
        // Halfway between two positions, so an unrounded check would fail.
        final since = sequence;
        await change(path, 512 / 1023, stripEdit(ch, family, n, 'fader', 0.5));
        await observes(ch, 'fader', 512 / 1023, since: since);
        await external(path, 300 / 1023, ch, 'fader', 300 / 1023);
      }
    });
    await check('Fader steps settle on the nearest position', () async {
      final ch = strip('ch', 2), key = stripKey('ch', 2);
      final path = faderPath('ch', 2);
      for (final value in [0.1234, 0.37, 0.6004, 0.7497, 0.75, 0.9, 0.99951]) {
        await change(path, faderStep(value), Cmds.fader(ch, value, key));
        await holds(ch, 'fader', faderStep(value));
      }
    });
    await check('Fader ends hold and values outside them do not', () async {
      for (final (family, n) in const [
        ('ch', 3),
        ('aux', 1),
        ('fxret', 2),
        ('bus', 2),
        ('fxsnd', 2),
        ('main', 1),
        ('dca', 2),
      ]) {
        final ch = strip(family, n);
        final path = faderPath(family, n);
        String edit(num value) => stripEdit(ch, family, n, 'fader', value);
        await change(path, 1.0, edit(1));
        await holds(ch, 'fader', 1.0);
        await change(path, 0.0, edit(0));
        await holds(ch, 'fader', 0.0);
        await refuses(path, edit(1.5));
        await refuses(path, edit(-0.5));
      }
    });
    await check('Main and bus fader commands reach their strips', () async {
      await change('/lr/mix/fader', 614 / 1023, Cmds.mainFader(0.6));
      await until(
        () => same(
          faderStep((latest['main']!['fader'] as num).toDouble()),
          614 / 1023,
        ),
        'Main fader event',
      );
      await change('/lr/mix/on', 0, Cmds.mainMute(true));
      await until(() => latest['main']!['muted'] == true, 'Main mute event');
      await change('/lr/mix/on', 1, Cmds.mainMute(false));
      for (var n = 1; n <= 6; n++) {
        await change(
          faderPath('bus', n),
          faderStep(0.4),
          Cmds.busFader(n - 1, 0.4),
        );
        await holds(strip('bus', n), 'fader', faderStep(0.4));
        await change(onPath('bus', n), 0, Cmds.busMute(n - 1, true));
        await holds(strip('bus', n), 'mute', true);
        await change(onPath('bus', n), 1, Cmds.busMute(n - 1, false));
      }
      await refuses(faderPath('bus', 6), Cmds.busFader(6, 0.2));
    });
  }

  Future<void> _mutes() async {
    await check('Every strip mute follows engine and mixer', () async {
      for (final (ch, family, n) in strips) {
        final path = onPath(family, n);
        await change(path, 0, stripEdit(ch, family, n, 'mute', true));
        await holds(ch, 'mute', true);
        await change(path, 1, stripEdit(ch, family, n, 'mute', false));
        await holds(ch, 'mute', false);
        await external(path, 0, ch, 'mute', true);
        await external(path, 1, ch, 'mute', false);
      }
    });
    await check('A strip key that moved is refused', () async {
      final ch = strip('ch', 1);
      await refuses(
        faderPath('ch', 1),
        Cmds.fader(strip('dca', 4) + 40, 0.2, 'ch/99'),
      );
      await refuses(onPath('ch', 1), Cmds.mute(ch, true, 'none/01'));
    });
  }

  Future<void> _pans() async {
    await check('Pan and main balance follow engine and mixer', () async {
      for (final (ch, family, n) in strips) {
        if (!const {'ch', 'aux', 'fxret', 'bus'}.contains(family)) continue;
        final path = '${root(family, n)}/mix/pan';
        await change(path, 0.25, panEdit(ch, -50));
        await holds(ch, 'pan', -50);
        await external(path, 0.8, ch, 'pan', 60);
      }
      const path = '/lr/mix/pan';
      await changeRow(path, 0.3, 'main', 'output_controls', 'balance', -40);
      await externalRow(path, 0.7, 'main', 'output_controls', 'balance', 40);
    });
    await check('Pan ends hold and FX sends and DCAs have none', () async {
      final ch = strip('ch', 4);
      const path = '/ch/04/mix/pan';
      await change(path, 0.0, panEdit(ch, -100));
      await change(path, 1.0, panEdit(ch, 100));
      await refuses(path, panEdit(ch, 101));
      for (final family in ['fxsnd', 'dca']) {
        await refuses(path, Cmds.param(strip(family, 1), 'pan', 10));
      }
    });
  }

  bool _hasSend(String family, int n, int slot) =>
      family == 'ch' ||
      family == 'aux' ||
      family == 'fxret' && (slot <= 6 || slot - 6 != n);

  Iterable<(int, String, int, int)> get _sends sync* {
    for (final (ch, family, n) in strips) {
      for (var slot = 1; slot <= 10; slot++) {
        if (_hasSend(family, n, slot)) yield (ch, family, n, slot);
      }
    }
  }

  /// Strips are independent, so work on a few together. FX returns can feed
  /// each other and take turns.
  Future<void> _eachStrip(
    Future<void> Function(int ch, String family, int n, int slot) run,
  ) async {
    final lanes = List.generate(4, (_) => <(int, String, int, int)>[]);
    for (final send in _sends) {
      lanes[send.$2 == 'fxret' ? 0 : 1 + send.$1 % 3].add(send);
    }
    await Future.wait([
      for (final lane in lanes)
        () async {
          for (final (ch, family, n, slot) in lane) {
            await run(ch, family, n, slot);
          }
        }(),
    ]);
  }

  /// Sends use the mixer's full range. The main mix fader stops at -10 dB on
  /// the mixer's own scale.
  Future<void> _musicianLimit() async {
    for (final allowed in [false, true]) {
      await check(
        'A musician ${allowed ? 'given' : 'without'} the main fader right',
        () => _musician(allowed),
      );
    }
  }

  Future<void> _musician(bool allowed) async {
    final ch = strip('ch', 1), key = stripKey('ch', 1);
    final keys = [key, stripKey('ch', 2)];
    final faders = [faderPath('ch', 1), faderPath('ch', 2)];
    final mutes = [onPath('ch', 1), onPath('ch', 2)];
    final send = sendPath('ch', 1, 1, 'level');
    final other = sendPath('ch', 1, 2, 'level');
    final taps = [sendPath('ch', 1, 1, 'tap'), sendPath('ch', 2, 1, 'tap')];
    for (final path in [send, other, ...faders, ...mutes, ...taps]) {
      await remember(path);
    }
    for (final path in taps) {
      await native.write(path, 3);
      await settles(path, 3);
    }
    for (final path in mutes) {
      await native.write(path, 1);
      await settles(path, 1);
    }
    for (final path in faders) {
      await native.write(path, faderStep(0.3));
      await settles(path, faderStep(0.3));
    }
    // The right is off unless the host gives it.
    final musician = await limitedClient([
      ...keys,
      stripKey('bus', 1),
    ], mainFaders: allowed ? true : null);
    String level(int slot, num db) => Cmds.paramGuarded(
      ch,
      'send${slot}_level',
      db,
      _seen(ch, 'ch', 1, slot, 'level'),
    );
    Future<Map> ask(String command, Map<String, Object?> body) async =>
        (await review(
              command,
              '${command}_result',
              body,
              client: musician,
            ))['result']
            as Map;
    Future<void> fadersAt(double value) async {
      for (final path in faders) {
        await settles(path, faderStep(value));
      }
    }

    try {
      final policy = musician.latest['client_policy']!;
      require(
        policy['allow_main_faders'] == allowed &&
            same(policy['max_fader'], sendWire(-10)),
        'Access is $policy',
      );
      for (final db in [-20.0, -9.75, 10.0]) {
        await musician.command(level(1, db));
        await settles(send, sendWire(db));
        await holds(ch, 'send1_level', db);
      }
      final before = await native.read(other);
      await musician.command(level(2, -20), reject: true);
      require(same(await native.read(other), before), 'A send was not refused');

      // The limit is -10 dB, at 0.5 on this scale.
      await musician.command(Cmds.fader(ch, 0.5, key), reject: !allowed);
      await settles(faders[0], faderStep(allowed ? 0.5 : 0.3));
      await musician.command(Cmds.fader(ch, 0.51, key), reject: true);
      await settles(faders[0], faderStep(allowed ? 0.5 : 0.3));
      await musician.command(Cmds.fader(ch, 0.3, key), reject: !allowed);
      await settles(faders[0], faderStep(0.3));

      final main = await ask('monitor_group', {
        'operation': 'main_capture',
        'destination': 'main',
        'strips': [key],
      });
      require(
        (main['status'] == 'captured') == allowed,
        'Reviewed Main level: $main',
      );
      final sends = await ask('monitor_group', {
        'operation': 'capture',
        'destination': stripKey('bus', 1),
        'strips': keys,
      });
      require(sends['status'] == 'captured', 'Monitor group: $sends');

      final actions = await ask('layer_action', {'operation': 'inspect'});
      final levels = [
        for (final rows in (actions['levels'] as Map).values)
          for (final row in rows as List) row['value'] as num,
      ];
      require(
        levels.isNotEmpty == allowed && levels.every((v) => v <= 0.5),
        'Layer levels: $actions',
      );

      Future<Map> capture() => ask('local_group', {
        'operation': 'capture',
        'destination': 'main',
        'strips': keys,
      });
      var group = await capture();
      final moves = group['group']?['moves'] as List?;
      require(
        moves != null && moves.isNotEmpty == allowed,
        'Input group: $group',
      );
      final moved = await ask('local_group', {
        'operation': 'move',
        'token': group['token'],
        'choice': 0,
      });
      require(
        (moved['status'] == 'verified') == allowed,
        'Input group move: $moved',
      );
      if (allowed) {
        await ask('local_group', {
          'operation': 'restore',
          'token': moved['token'] ?? moved['restore_token'],
        });
      }
      await fadersAt(0.3);

      // Mutes do not depend on the right.
      group = await capture();
      final muted = await ask('local_group', {
        'operation': 'mute',
        'token': group['token'],
      });
      require(muted['status'] == 'verified', 'Input group mute: $muted');
      for (final path in mutes) {
        await settles(path, 0);
      }
      await musician.command(Cmds.mainFader(0.2), reject: true);
    } finally {
      await musician.close();
    }
  }

  Future<void> _sendLevels() async {
    await check('Every send level follows engine and mixer', () async {
      await _eachStrip((ch, family, n, slot) async {
        final path = sendPath(family, n, slot, 'level');
        final field = 'send${slot}_level';
        await change(
          path,
          sendWire(-20),
          Cmds.paramGuarded(
            ch,
            field,
            -20,
            _seen(ch, family, n, slot, 'level'),
          ),
        );
        await holds(ch, field, -20);
        await external(path, sendWire(-6), ch, field, -6);
        // Two FX returns feeding each other would be a loop.
        if (family == 'fxret' && slot > 6) {
          await external(path, 0.0, ch, field, -90);
        }
      });
    });
    await check('A return feeding back into its own FX is refused', () async {
      await external('/rtn/1/mix/08/level', 0.5, 16, 'send8_level', -10);
      final ch = strip('fxret', 2);
      await refuses(
        '/rtn/2/mix/07/level',
        Cmds.paramGuarded(
          ch,
          'send7_level',
          -10,
          _seen(ch, 'fxret', 2, 7, 'level'),
        ),
      );
      await external('/rtn/1/mix/08/level', 0.0, 16, 'send8_level', -90);
    });
    await check('Send level steps and limits', () async {
      final ch = strip('ch', 5);
      const path = '/ch/05/mix/03/level', field = 'send3_level';
      for (final db in [-90.0, -87.0, -60.0, -45.0, -29.5, -10.0, 0.0, 10.0]) {
        await change(path, sendWire(db), Cmds.param(ch, field, db));
        await holds(ch, field, db);
      }
      await refuses(path, Cmds.param(ch, field, 10.5));
      await refuses(path, Cmds.param(ch, field, 'loud'));
    });
    await check('A send with a stale pairing is refused', () async {
      final ch = strip('ch', 5);
      const path = '/ch/05/mix/01/level';
      await refuses(
        path,
        Cmds.paramGuarded(ch, 'send1_level', -33, {
          'epoch': '$epoch',
          'linked': true,
          'paired': false,
        }),
      );
      await refuses(
        path,
        Cmds.paramGuarded(ch, 'send1_level', -33, {
          'epoch': '${epoch! - 1}',
          'linked': false,
          'paired': false,
        }),
      );
    });
    await check('Sends a strip does not have are refused', () async {
      for (var n = 1; n <= 4; n++) {
        final slot = n + 6;
        await refuses(
          sendPath('fxret', n, n == 1 ? 8 : 7, 'level'),
          Cmds.param(strip('fxret', n), 'send${slot}_level', -10),
        );
      }
      for (final family in ['bus', 'fxsnd', 'main', 'dca']) {
        await refuses(
          '/ch/01/mix/01/level',
          Cmds.param(strip(family, 1), 'send1_level', -10),
        );
      }
      await refuses(
        '/ch/01/mix/10/level',
        Cmds.param(strip('ch', 1), 'send11_level', -10),
      );
    });
  }

  /// The live state the app attaches to a send edit.
  ///
  /// Taps and subgroup switches carry the values shown for every affected
  /// send. A return sent into another FX slot names both slots instead.
  Map<String, Object> _seen(
    int ch,
    String family,
    int n,
    int slot,
    String leaf, {
    bool linked = false,
    bool paired = false,
  }) {
    final field = 'send${slot}_$leaf';
    if (family == 'fxret' && slot > 6) {
      final from = row('fx/0$n', 'fx', 'insert_mode');
      final to = row('fx/0${slot - 6}', 'fx', 'insert_mode');
      final all = latest['destination_controls']!['controls'] as List;
      final assigned = all.cast<Map>().firstWhere(
        (r) => r['id'] == 'insert_sel',
      );
      return {
        field: values['$ch/$field']!,
        'epoch': '$epoch',
        'mode': jsonEncode([
          from.target,
          to.target,
          from.generation,
          from.revision,
          to.revision,
          assigned['revision'],
        ]),
      };
    }
    final mode = slot > 6
        ? {'mode': fxMode(slot - 6)}
        : const <String, String>{};
    if (leaf == 'level' || leaf == 'pan') {
      return {'epoch': '$epoch', ...mode, 'linked': linked, 'paired': paired};
    }
    final odd = slot.isOdd ? slot : slot - 1;
    return {
      'epoch': '$epoch',
      ...mode,
      'members': jsonEncode({
        for (final member in linked ? [ch, ch.isEven ? ch + 1 : ch - 1] : [ch])
          '$member': {
            for (final s in paired ? [odd, odd + 1] : [slot])
              for (final id in ['level', 'tap', if (slot <= 6) 'grpon'])
                'send${s}_$id': values['$member/send${s}_$id'],
          },
      }),
    };
  }

  Future<void> _sendTaps() async {
    await check('Every send tap follows engine and mixer', () async {
      await _eachStrip((ch, family, n, slot) async {
        final path = sendPath(family, n, slot, 'tap');
        final field = 'send${slot}_tap';
        await change(
          path,
          3,
          Cmds.paramGuarded(ch, field, 3, _seen(ch, family, n, slot, 'tap')),
        );
        await holds(ch, field, 3);
        await external(path, 1, ch, field, 1);
      });
    });
    await check('Send tap choices and stale taps', () async {
      final ch = strip('ch', 6);
      const bus = '/ch/06/mix/02/tap', fx = '/ch/06/mix/08/tap';
      for (var tap = 0; tap <= 5; tap++) {
        await change(bus, tap, Cmds.param(ch, 'send2_tap', tap));
      }
      for (var tap = 0; tap <= 4; tap++) {
        await holds(ch, 'send8_tap', await native.read(fx));
        await change(
          fx,
          tap,
          Cmds.paramGuarded(ch, 'send8_tap', tap, _seen(ch, 'ch', 6, 8, 'tap')),
        );
      }
      await refuses(bus, Cmds.param(ch, 'send2_tap', 6));
      await refuses(
        fx,
        Cmds.paramGuarded(ch, 'send8_tap', 5, _seen(ch, 'ch', 6, 8, 'tap')),
      );
      final stale = _seen(ch, 'ch', 6, 2, 'tap');
      await external('/ch/06/mix/02/level', 0.5, ch, 'send2_level', -10);
      await refuses(bus, Cmds.paramGuarded(ch, 'send2_tap', 1, stale));
    });
  }

  Future<void> _sendPans() async {
    await check('Send pan needs a linked bus pair', () async {
      await refuses(
        '/ch/01/mix/01/pan',
        Cmds.param(strip('ch', 1), 'send1_pan', 20),
      );
    });
    for (final odd in [1, 3, 5]) {
      await check('Sends to linked buses $odd and ${odd + 1}', () async {
        final linked = [
          for (final (ch, family, n) in strips)
            if (_hasSend(family, n, odd)) (ch, family, n),
        ];
        for (final (_, family, n) in linked) {
          for (final slot in [odd, odd + 1]) {
            for (final leaf in ['level', 'tap', 'grpon']) {
              await remember(sendPath(family, n, slot, leaf));
            }
          }
          await remember(sendPath(family, n, odd, 'pan'));
        }
        await _rememberPair('bus', odd);
        await linkBuses(odd, true);
        try {
          for (final (ch, family, n) in linked) {
            final path = sendPath(family, n, odd, 'pan');
            final field = 'send${odd}_pan';
            await change(
              path,
              0.6,
              Cmds.paramGuarded(ch, field, 20, {
                'epoch': '$epoch',
                'linked': false,
                'paired': true,
              }),
            );
            await holds(ch, field, 20);
            await external(path, 0.35, ch, field, -30);
          }
          // One send now drives both sides of the pair.
          final ch = strip('ch', 7);
          await command(
            Cmds.paramGuarded(ch, 'send${odd}_level', -15, {
              'epoch': '$epoch',
              'linked': false,
              'paired': true,
            }),
          );
          for (final slot in [odd, odd + 1]) {
            await settles(sendPath('ch', 7, slot, 'level'), sendWire(-15));
            await holds(ch, 'send${slot}_level', -15);
          }
          await command(
            Cmds.paramGuarded(
              ch,
              'send${odd + 1}_tap',
              4,
              _seen(ch, 'ch', 7, odd, 'tap', paired: true),
            ),
          );
          for (final slot in [odd, odd + 1]) {
            await settles(sendPath('ch', 7, slot, 'tap'), 4);
            await holds(ch, 'send${slot}_tap', 4);
          }
          await refuses(
            sendPath('ch', 7, odd, 'level'),
            Cmds.paramGuarded(ch, 'send${odd}_level', -40, {
              'epoch': '$epoch',
              'linked': false,
              'paired': false,
            }),
          );
        } finally {
          await linkBuses(odd, false);
        }
      });
    }
  }

  /// A new link copies the odd side over the even one. Save what it touches.
  Future<void> _rememberPair(String family, int odd) async {
    for (final n in [odd, odd + 1]) {
      for (final leaf in ['fader', 'on', 'pan', 'lr']) {
        await remember('${root(family, n)}/mix/$leaf');
      }
      for (final leaf in ['mute', 'dca']) {
        await remember('${root(family, n)}/grp/$leaf');
      }
    }
  }

  Future<void> _subgroups() async {
    await check('Subgroup switch on every bus send', () async {
      await _eachStrip((ch, family, n, slot) async {
        if (slot > 6) return;
        final tap = sendPath(family, n, slot, 'tap');
        final path = sendPath(family, n, slot, 'grpon');
        final field = 'send${slot}_grpon';
        await external(tap, 5, ch, 'send${slot}_tap', 5);
        final original = await remember(path);
        final next = original == 0;
        await change(
          path,
          next ? 1 : 0,
          Cmds.paramGuarded(
            ch,
            field,
            next,
            _seen(ch, family, n, slot, 'grpon'),
          ),
        );
        await holds(ch, field, next);
        await external(path, next ? 0 : 1, ch, field, !next);
      });
    });
    await check('Subgroup switch needs the subgroup tap', () async {
      final ch = strip('ch', 8);
      await change('/ch/08/mix/01/tap', 4, Cmds.param(ch, 'send1_tap', 4));
      await holds(ch, 'send1_tap', 4);
      await refuses(
        '/ch/08/mix/01/grpon',
        Cmds.param(ch, 'send1_grpon', values['$ch/send1_grpon'] != true),
      );
      await refuses('/ch/08/mix/07/grpon', Cmds.param(ch, 'send7_grpon', true));
    });
  }

  Future<void> _locks() async {
    await check('A strip locked by another client refuses edits', () async {
      final other = await partner();
      final ch = strip('ch', 9);
      try {
        await other.command(Cmds.lock(ch));
        await refuses(faderPath('ch', 9), Cmds.fader(ch, 0.2, 'ch/09'));
        await refuses(onPath('ch', 9), Cmds.mute(ch, true, 'ch/09'));
        await refuses('/ch/09/mix/pan', Cmds.param(ch, 'pan', 20));
        await refuses(
          '/ch/09/mix/02/level',
          Cmds.param(ch, 'send2_level', -12),
        );
        // The holder can still work, and this client sees the result.
        await remember(faderPath('ch', 9));
        await other.command(Cmds.fader(ch, 0.25, 'ch/09'));
        await settles(faderPath('ch', 9), faderStep(0.25));
        await holds(ch, 'fader', faderStep(0.25));
        await other.command(Cmds.unlock(ch));
      } finally {
        await other.close();
      }
      await change(
        faderPath('ch', 9),
        faderStep(0.3),
        Cmds.fader(ch, 0.3, 'ch/09'),
      );
    });
  }

  Future<void> _sessions() async {
    await check('Edits from an earlier session are refused', () async {
      final ch = strip('ch', 10);
      final stale = epoch! - 1;
      final before = await remember(faderPath('ch', 10));
      final start = errors.length;
      for (final json in [
        Cmds.fader(ch, 0.9, 'ch/10'),
        Cmds.mute(ch, true, 'ch/10'),
        Cmds.param(ch, 'send1_level', 0),
      ]) {
        final body = jsonDecode(json) as Map<String, dynamic>;
        socket.add(jsonEncode({...body, 'epoch': stale}));
      }
      await barrier();
      require(errors.length >= start + 3, 'Stale edits raised no error');
      await settles(faderPath('ch', 10), before);
    });
  }
}
