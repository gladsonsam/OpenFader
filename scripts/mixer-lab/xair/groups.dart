import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';
import 'mixing.dart';
import 'reviews.dart';

/// Stereo links, DCAs, mute groups, solo and the monitor section.
extension XairGroups on XairProbe {
  Future<void> groupsPass() async {
    await check('First full read finishes', loaded);
    await _channelLinks();
    await _linkPreamps();
    await _linkPolicies();
    await _policyOff();
    await _busLinks();
    await _dcas();
    await _muteGroups();
    await _solos();
    await _monitor();
    await groupReviews();
  }

  static const _policies = ['preamp', 'eq', 'dyn', 'fdrmute'];

  Future<void> _policy(String id, bool on) => changeRow(
    '/config/linkcfg/$id',
    on ? 1 : 0,
    'link_policies',
    'link_policy',
    id,
    on ? 1 : 0,
  );

  /// An edit guarded the way the app guards linked controls: it carries the
  /// shown values of every field and strip the edit covers.
  String _linkedEdit(List<int> members, String field, Object value) {
    final fields = [
      for (final row
          in params.singleWhere((p) => p['id'] == field)['presentations']
              as List)
        if ((row as Map)['linked_fields'] != null)
          ...(row['linked_fields'] as List).cast<String>(),
    ];
    return Cmds.paramGuarded(
      members.first,
      field,
      value,
      linkedExpect(members, fields, linked: true),
    );
  }

  /// Leaves a link copies, so the pair can be put back afterwards.
  Future<void> _rememberChannels(int odd) async {
    for (final n in [odd, odd + 1]) {
      final strip = root('ch', n);
      for (final leaf in [
        'config/color',
        'preamp/hpon',
        'preamp/hpf',
        'preamp/invert',
        'gate/thr',
        'dyn/thr',
        'eq/on',
        'eq/2/g',
        'mix/fader',
        'mix/on',
        'mix/lr',
        'mix/pan',
        'mix/01/pan',
        'mix/03/pan',
        'mix/05/pan',
        'grp/dca',
        'grp/mute',
        for (var slot = 1; slot <= 10; slot++) ...[
          'mix/${'$slot'.padLeft(2, '0')}/level',
          'mix/${'$slot'.padLeft(2, '0')}/tap',
        ],
      ]) {
        await remember('$strip/$leaf');
      }
    }
  }

  Future<void> _channelLinks() async {
    await check('Every channel pair links and unlinks', () async {
      for (var odd = 1; odd <= 15; odd += 2) {
        await _rememberChannels(odd);
        await linkChannels(odd, true);
        // The mixer pans a new pair hard left and right.
        await settles('${root('ch', odd)}/mix/pan', 0.0);
        await holds(strip('ch', odd), 'pan', -100);
        await settles('${root('ch', odd + 1)}/mix/pan', 1.0);
        await holds(strip('ch', odd + 1), 'pan', 100);
        await linkChannels(odd, false);
        final path = '/config/chlink/$odd-${odd + 1}';
        await external(path, 1, strip('ch', odd), 'link', true);
        await external(path, 0, strip('ch', odd), 'link', false);
      }
    });
    await check('A link review expires when it is used or replaced', () async {
      const path = '/config/chlink/1-2';
      Future<Map<String, dynamic>> send(String operation, String? id) =>
          review('input_link', 'input_link_result', {
            'key': 'ch/01',
            'linked': true,
            'operation': operation,
            'preview_id': ?id,
          });
      final first = await send('preview', null);
      final second = await send('preview', null);
      final stale = await send('apply', first['preview_id'] as String);
      require(stale['status'] == 'refused', 'Old review applied: $stale');
      final again = await send('apply', second['preview_id'] as String);
      require(again['status'] == 'refused', 'Spent review applied: $again');
      await settles(path, 0);
      await refuses(path, Cmds.param(strip('ch', 1), 'link', true));
    });
  }

  /// Only mic preamps have a gain and 48 V to compare. The mixer still stores
  /// both for line inputs.
  Future<void> _linkPreamps() async {
    Future<void> set(String path, Object wire) async {
      await remember(path);
      await native.write(path, wire);
      await settles(path, wire);
    }

    Future<Map<String, dynamic>> preview() => review(
      'input_link',
      'input_link_result',
      {'key': 'ch/05', 'linked': true, 'operation': 'preview'},
    );
    void refused(Map<String, dynamic> reply, String reason) => require(
      reply['status'] == 'refused' && '$reply'.contains(reason),
      'Expected "$reason": $reply',
    );
    void showsNoGain(Map<String, dynamic> reply) => require(
      reply['status'] == 'preview' &&
          !'$reply'.contains(RegExp(r'Mic \d+ gain')),
      'Pair without a second mic: $reply',
    );
    // Channels 5 and 6 on their own inputs, with different gain and 48 V.
    Future<void> prepare(int left, int right) async {
      await _rememberChannels(5);
      await set('/ch/05/config/insrc', left);
      await set('/ch/06/config/insrc', right);
      for (final (source, gain, phantom) in [
        (left, 0.25, 1),
        (right, 0.5, 0),
      ]) {
        final head = '/headamp/${'${source + 1}'.padLeft(2, '0')}';
        await set('$head/gain', gain);
        await set('$head/phantom', phantom);
      }
    }

    final lines = console.micPreamps < 6;
    await check('Preamps of a new pair are compared only for mics', () async {
      await prepare(4, 5);
      if (!lines) return refused(await preview(), '48 V differs');
      showsNoGain(await preview());
      await linkChannels(5, true);
      // Linking Preamp again checks the same pair.
      await _policy('preamp', false);
      await _policy('preamp', true);
      await linkChannels(5, false);
    });
    await check(
      'A mic and a line input link without a mic gain change',
      () async {
        if (!lines) throw Blocked('Every input on this model has a mic preamp');
        await prepare(4, 1);
        refused(await preview(), 'Mic gain could change');
        await prepare(1, 5);
        final mic = await native.read('/headamp/02/gain');
        showsNoGain(await preview());
        await linkChannels(5, true);
        await settles('/headamp/02/gain', mic);
        await linkChannels(5, false);
        for (final (n, source) in [(5, 4), (6, 5)]) {
          await set('/ch/0$n/config/insrc', source);
        }
      },
    );
  }

  Future<void> _linkPolicies() async {
    await check('Link policies follow engine and mixer', () async {
      for (final id in _policies) {
        final path = '/config/linkcfg/$id';
        await _policy(id, false);
        await externalRow(path, 1, 'link_policies', 'link_policy', id, 1);
        await externalRow(path, 0, 'link_policies', 'link_policy', id, 0);
        await _policy(id, true);
      }
    });
    // Control, value sent, OSC leaf and wire value for each policy.
    const edits = [
      ('eq', 'eq2_gain', 6.0, 'eq/2/g', 0.7),
      ('dyn', 'comp_thr', -30.0, 'dyn/thr', 0.5),
      ('dyn', 'gate_thr', -40.0, 'gate/thr', 0.5),
    ];
    for (final (policy, field, value, leaf, wire) in edits) {
      await check('Linked $field follows the $policy policy', () async {
        final odd = strip('ch', 11), even = odd + 1;
        final left = '/ch/11/$leaf', right = '/ch/12/$leaf';
        await _rememberChannels(11);
        await linkChannels(11, true);
        try {
          await _policy(policy, true);
          await change(left, wire, _linkedEdit([odd, even], field, value));
          await settles(right, wire);
          await holds(odd, field, value);
          await holds(even, field, value);
          // With the policy off, only the addressed side moves.
          await _policy(policy, false);
          final before = await native.read(right);
          await change(
            left,
            0.25,
            _linkedEdit(
              [odd],
              field,
              switch (field) {
                'eq2_gain' => -7.5,
                'comp_thr' => -45.0,
                _ => -60.0,
              },
            ),
          );
          await settles(right, before);
          await holds(even, field, value);
        } finally {
          await _policy(policy, true);
          await linkChannels(11, false);
        }
      });
    }
    await check('Linked faders and mutes follow the policy', () async {
      final odd = strip('ch', 11), even = odd + 1;
      await _rememberChannels(11);
      await linkChannels(11, true);
      try {
        await change(
          faderPath('ch', 11),
          faderStep(0.61),
          Cmds.fader(odd, 0.61, 'ch/11'),
        );
        await settles(faderPath('ch', 12), faderStep(0.61));
        await holds(even, 'fader', faderStep(0.61));
        await change(onPath('ch', 12), 0, Cmds.mute(even, true, 'ch/12'));
        await settles(onPath('ch', 11), 0);
        await holds(odd, 'mute', true);
        // A lock on one side covers the pair.
        final other = await partner();
        try {
          await other.command(Cmds.lock(even));
          await refuses(faderPath('ch', 11), Cmds.fader(odd, 0.2, 'ch/11'));
          await other.command(Cmds.unlock(even));
        } finally {
          await other.close();
        }
        await _policy('fdrmute', false);
        await change(onPath('ch', 11), 1, Cmds.mute(odd, false, 'ch/11'));
        await settles(onPath('ch', 12), 0);
        await change(
          faderPath('ch', 11),
          faderStep(0.33),
          Cmds.fader(odd, 0.33, 'ch/11'),
        );
        await settles(faderPath('ch', 12), faderStep(0.61));
        await holds(even, 'fader', faderStep(0.61));
      } finally {
        await _policy('fdrmute', true);
        await linkChannels(11, false);
      }
    });
    await check('Linked pan, LR switch and sends', () async {
      final odd = strip('ch', 11), even = odd + 1;
      await _rememberChannels(11);
      await linkChannels(11, true);
      try {
        await change('/ch/11/mix/pan', 0.2, panEdit(odd, -60, linked: true));
        await settles('/ch/12/mix/pan', 1.0);
        final lr = values['$odd/lr_assign'] != true;
        await change(
          '/ch/11/mix/lr',
          lr ? 1 : 0,
          _linkedEdit([odd, even], 'lr_assign', lr),
        );
        await settles('/ch/12/mix/lr', lr ? 1 : 0);
        await holds(even, 'lr_assign', lr);
        await change(
          '/ch/11/mix/02/level',
          sendWire(-12),
          Cmds.paramGuarded(odd, 'send2_level', -12, {
            'epoch': '$epoch',
            'linked': true,
            'paired': false,
          }),
        );
        await settles('/ch/12/mix/02/level', sendWire(-12));
        await holds(even, 'send2_level', -12);
      } finally {
        await linkChannels(11, false);
      }
    });
  }

  /// Firmware 1.20 was measured on a desk: with the fader policy off, LR and
  /// DCA assignments stop following the pair and sends still do. The simulator
  /// does the reverse and marks its sends rule as an assumption.
  Future<void> _policyOff() async {
    await check('Linked assignments and sends with the policy off', () async {
      final odd = strip('ch', 11), even = odd + 1;
      await _rememberChannels(11);
      for (final n in [11, 12]) {
        await native.write('/ch/$n/mix/04/level', 0.0);
        await holds(strip('ch', n), 'send4_level', -90);
      }
      await linkChannels(11, true);
      final differs = <String>[];
      try {
        await _policy('fdrmute', false);
        Future<void> edit(
          String json,
          String leaf,
          String field,
          bool follows,
          Object Function(Object wire) shown,
        ) async {
          final before = await native.read('/ch/12/$leaf');
          // The driver may refuse the result; it must not show a wrong one.
          socket.add(Cmds.bindLiveEdit(json, epoch));
          await barrier();
          final own = await native.read('/ch/11/$leaf');
          final peer = await native.read('/ch/12/$leaf');
          require(!same(own, before), '$field was never sent');
          await holds(odd, field, shown(own));
          await holds(even, field, shown(peer));
          if (same(peer, own) != follows) differs.add(field);
        }

        final lr = values['$odd/lr_assign'] != true;
        await edit(
          _linkedEdit([odd], 'lr_assign', lr),
          'mix/lr',
          'lr_assign',
          false,
          (wire) => wire == 1,
        );
        final dca = values['$odd/dca1_assign'] != true;
        await edit(
          _linkedEdit([odd], 'dca1_assign', dca),
          'grp/dca',
          'dca1_assign',
          false,
          (wire) => (wire as int) & 1 == 1,
        );
        await edit(
          Cmds.paramGuarded(odd, 'send4_level', -30, {
            'epoch': '$epoch',
            'linked': true,
            'paired': false,
          }),
          'mix/04/level',
          'send4_level',
          true,
          (wire) => ((wire as double) * 160).round() == 40 ? -30 : -90,
        );
      } finally {
        await _policy('fdrmute', true);
        await linkChannels(11, false);
      }
      if (differs.isNotEmpty) {
        throw Blocked(
          'The driver (firmware 1.20, desk) and the simulator (1.26) link '
          '${differs.join(', ')} differently with the fader policy off. '
          'A 1.26 desk must decide.',
        );
      }
    });
  }

  Future<void> _busLinks() async {
    for (final odd in [1, 3, 5]) {
      await check('Buses $odd and ${odd + 1} link and move together', () async {
        for (final n in [odd, odd + 1]) {
          for (final leaf in [
            'config/color',
            'dyn/thr',
            'eq/on',
            'eq/2/g',
            'mix/fader',
            'mix/on',
            'mix/pan',
            'mix/lr',
            'grp/dca',
            'grp/mute',
          ]) {
            await remember('${root('bus', n)}/$leaf');
          }
        }
        final target = 'pair_${odd}_${odd + 1}';
        final path = '/config/buslink/$odd-${odd + 1}';
        final seen = rows('bus_links', 'bus_link');
        await linkBuses(odd, true);
        final a = strip('bus', odd), b = a + 1;
        try {
          await setRow(
            'bus_links',
            'bus_link',
            target,
            1,
            seen: seen,
            accepted: false,
          );
          await change(
            faderPath('bus', odd),
            faderStep(0.52),
            Cmds.fader(a, 0.52, stripKey('bus', odd)),
          );
          await settles(faderPath('bus', odd + 1), faderStep(0.52));
          await holds(b, 'fader', faderStep(0.52));
          await change(
            onPath('bus', odd + 1),
            0,
            Cmds.mute(b, true, stripKey('bus', odd + 1)),
          );
          await settles(onPath('bus', odd), 0);
          await holds(a, 'mute', true);
          await change(
            onPath('bus', odd),
            1,
            Cmds.mute(a, false, stripKey('bus', odd)),
          );
          await holds(b, 'mute', false);
          await change(
            '${root('bus', odd)}/dyn/thr',
            0.5,
            _linkedEdit([a, b], 'comp_thr', -30.0),
          );
          await settles('${root('bus', odd + 1)}/dyn/thr', 0.5);
          await holds(b, 'comp_thr', -30);
        } finally {
          await linkBuses(odd, false);
        }
        await externalRow(path, 1, 'bus_links', 'bus_link', target, 1);
        await externalRow(path, 0, 'bus_links', 'bus_link', target, 0);
      });
    }
  }

  static const _assignable = {'ch', 'aux', 'fxret', 'bus', 'fxsnd'};
  static const _dcaFields = [
    'dca1_assign',
    'dca2_assign',
    'dca3_assign',
    'dca4_assign',
  ];

  Future<void> _dcas() async {
    await check('DCA membership on every strip', () async {
      for (final (ch, family, n) in strips) {
        if (!_assignable.contains(family)) continue;
        final path = '${root(family, n)}/grp/dca';
        await change(path, 0, _dca(ch, 0, false));
        var mask = 0;
        for (var dca = 0; dca < 4; dca++) {
          mask |= 1 << dca;
          await change(path, mask, _dca(ch, dca, true));
          await holds(ch, _dcaFields[dca], true);
        }
        final since = sequence;
        await external(path, 5, ch, 'dca2_assign', false);
        await observes(ch, 'dca4_assign', false, since: since);
        final stale = _dca(ch, 0, false);
        await external(path, 4, ch, 'dca1_assign', false);
        await refuses(path, stale);
        await change(path, 0, _dca(ch, 2, false));
      }
    });
    await check('DCA masters leave member faders alone', () async {
      final ch = strip('ch', 13), dca = strip('dca', 3);
      const path = '/ch/13/grp/dca';
      await external(path, 4, ch, 'dca3_assign', true);
      final fader = await native.read(faderPath('ch', 13));
      final on = await native.read(onPath('ch', 13));
      await change(
        faderPath('dca', 3),
        faderStep(0.41),
        Cmds.fader(dca, 0.41, 'dca/03'),
      );
      await change(onPath('dca', 3), 0, Cmds.mute(dca, true, 'dca/03'));
      await holds(dca, 'mute', true);
      await settles(faderPath('ch', 13), fader);
      await settles(onPath('ch', 13), on);
      await change(onPath('dca', 3), 1, Cmds.mute(dca, false, 'dca/03'));
      await external(path, 0, ch, 'dca3_assign', false);
    });
    await check('DCA names', () async {
      final ch = strip('dca', 1);
      const path = '/dca/1/config/name';
      await change(path, 'Drums', _name(ch, 'Drums'));
      await holds(ch, 'name', 'Drums');
      await external(path, 'Band', ch, 'name', 'Band');
    });
  }

  String _name(int ch, String value) => Cmds.paramGuarded(
    ch,
    'name',
    value,
    linkedExpect([ch], ['name'], linked: false),
  );

  String _dca(int ch, int dca, bool member) => Cmds.paramGuarded(
    ch,
    _dcaFields[dca],
    member,
    linkedExpect([ch], _dcaFields, linked: false),
  );

  /// Wait for a membership event from this change, not an older one.
  Future<void> _member(int ch, int group, bool member) => until(
    () => events.any(
      (e) =>
          e['type'] == 'mute_group_assign' &&
          e['ch'] == ch &&
          e['group'] == group &&
          e['member'] == member,
    ),
    'Mute group ${group + 1} membership of strip $ch = $member',
  );

  String _group(int n) => 'mgroup/0$n';

  Future<void> _muteGroups() async {
    await check('Mute group membership on every strip', () async {
      for (final (ch, family, n) in strips) {
        if (!_assignable.contains(family)) continue;
        final path = '${root(family, n)}/grp/mute';
        await remember(path);
        await native.write(path, 0);
        await settles(path, 0);
        var mask = 0;
        for (var group = 0; group < 4; group++) {
          mask |= 1 << group;
          events.clear();
          await change(path, mask, Cmds.muteGroupAssign(ch, group, true));
          await _member(ch, group, true);
        }
        events.clear();
        await native.write(path, 10);
        await _member(ch, 0, false);
        await _member(ch, 2, false);
        await change(path, 2, Cmds.muteGroupAssign(ch, 3, false));
        await change(path, 0, Cmds.muteGroupAssign(ch, 1, false));
      }
    });
    await check('Mute group membership limits', () async {
      const path = '/ch/01/grp/mute';
      await refuses(path, Cmds.muteGroupAssign(strip('ch', 1), 4, true));
      await refuses(path, Cmds.muteGroupAssign(strip('dca', 1), 0, true));
      final other = await partner();
      try {
        await other.command(Cmds.lock(strip('ch', 1)));
        await refuses(path, Cmds.muteGroupAssign(strip('ch', 1), 0, true));
        await other.command(Cmds.unlock(strip('ch', 1)));
      } finally {
        await other.close();
      }
    });
    await check('Mute group masters mute their members', () async {
      const members = [('ch', 14), ('fxret', 3), ('bus', 4)];
      for (var group = 1; group <= 4; group++) {
        final path = '/config/mute/$group';
        for (final (family, n) in members) {
          final mask = '${root(family, n)}/grp/mute';
          await remember(mask);
          await remember(onPath(family, n));
          await native.write(onPath(family, n), 1);
          events.clear();
          await change(
            mask,
            1 << (group - 1),
            Cmds.muteGroupAssign(strip(family, n), group - 1, true),
          );
          await _member(strip(family, n), group - 1, true);
          await holds(strip(family, n), 'mute', false);
        }
        await until(
          () =>
              rows(_group(group), 'mute_group').firstOrNull?.members.length ==
              3,
          'Members of mute group $group',
        );
        final seen = rows(_group(group), 'mute_group');
        await changeRow(path, 1, _group(group), 'mute_group', 'member_mute', 1);
        for (final (family, n) in members) {
          await settles(onPath(family, n), 0);
          await holds(strip(family, n), 'mute', true);
        }
        await setRow(
          _group(group),
          'mute_group',
          'member_mute',
          1,
          seen: seen,
          accepted: false,
        );
        await externalRow(
          path,
          0,
          _group(group),
          'mute_group',
          'member_mute',
          0,
        );
        for (final (family, n) in members) {
          await settles(onPath(family, n), 1);
          await holds(strip(family, n), 'mute', false);
          await command(
            Cmds.muteGroupAssign(strip(family, n), group - 1, false),
          );
          await settles('${root(family, n)}/grp/mute', 0);
        }
      }
    });
    await check('Hard mutes and DCA mute settings', () async {
      for (final id in ['hardmute', 'dcamute']) {
        final path = '/-prefs/$id';
        final target = _behavior;
        await remember(path);
        final on = await native.read(path) == 1;
        await changeRow(
          path,
          on ? 0 : 1,
          target,
          'mute_behavior',
          id,
          on ? 0 : 1,
        );
        await externalRow(
          path,
          on ? 1 : 0,
          target,
          'mute_behavior',
          id,
          on ? 1 : 0,
        );
      }
    });
    await check('Hard mute groups leave channel mutes alone', () async {
      await remember('/-prefs/hardmute');
      await remember('/ch/15/grp/mute');
      final on = onPath('ch', 15);
      await remember(on);
      await native.write(on, 1);
      await settles(on, 1);
      await setRow(_behavior, 'mute_behavior', 'hardmute', 1);
      await settles('/-prefs/hardmute', 1);
      await command(Cmds.muteGroupAssign(strip('ch', 15), 0, true));
      await settles('/ch/15/grp/mute', 1);
      await until(
        () => rows(_group(1), 'mute_group').any((r) => r.id == 'mute'),
        'Hard mute group control',
      );
      await changeRow('/config/mute/1', 1, _group(1), 'mute_group', 'mute', 1);
      await settles(on, 1);
      await holds(strip('ch', 15), 'mute', false);
      await changeRow('/config/mute/1', 0, _group(1), 'mute_group', 'mute', 0);
      await command(Cmds.muteGroupAssign(strip('ch', 15), 0, false));
      await setRow(_behavior, 'mute_behavior', 'hardmute', 0);
      await settles('/-prefs/hardmute', 0);
    });
    await check('Mute group names stay fixed', () async {
      // The protocol has no name for a mute group.
      for (var group = 1; group <= 4; group++) {
        final row = rows(_group(group), 'mute_group').single;
        require(
          row.targetName == null && row.targetLabel == 'Mute group $group',
          'Unexpected mute group label ${row.targetLabel} ${row.targetName}',
        );
      }
      require(caps!['groups']['mute_groups'] == 4, 'Expected 4 mute groups');
    });
  }

  String get _behavior =>
      (latest['destination_controls']!['controls'] as List)
              .cast<Map>()
              .firstWhere((r) => r['surface'] == 'mute_behavior')['target']
          as String;

  /// Solo switch numbers are one bank across every strip family.
  int _soloSwitch(String family, int n) =>
      n +
      const {
        'ch': 0,
        'aux': 16,
        'fxret': 17,
        'bus': 39,
        'fxsnd': 45,
        'main': 49,
        'dca': 50,
      }[family]!;
  String _soloPath(String family, int n) =>
      '/-stat/solosw/${'${_soloSwitch(family, n)}'.padLeft(2, '0')}';

  Future<void> _solos() async {
    await check('Solo on every strip and output', () async {
      for (final (_, family, n) in strips) {
        final key = stripKey(family, n), path = _soloPath(family, n);
        await changeRow(path, 1, key, 'manual_solo', 'solo', 1);
        await changeRow(path, 0, key, 'manual_solo', 'solo', 0);
        await externalRow(path, 1, key, 'manual_solo', 'solo', 1);
        await externalRow(path, 0, key, 'manual_solo', 'solo', 0);
      }
    });
    await check('Stale and locked solos are refused', () async {
      final path = _soloPath('ch', 2);
      final seen = rows('ch/02', 'manual_solo');
      await externalRow(path, 1, 'ch/02', 'manual_solo', 'solo', 1);
      await setRow(
        'ch/02',
        'manual_solo',
        'solo',
        1,
        seen: seen,
        accepted: false,
      );
      await externalRow(path, 0, 'ch/02', 'manual_solo', 'solo', 0);
      final other = await partner();
      try {
        await other.command(Cmds.lock(strip('ch', 2)));
        await setRow('ch/02', 'manual_solo', 'solo', 1, accepted: false);
        await settles(path, 0);
        await other.command(Cmds.unlock(strip('ch', 2)));
      } finally {
        await other.close();
      }
      // Unguarded solo commands could overwrite another operator.
      await refuses(path, Cmds.solo(strip('ch', 2), true));
      await refuses(path, Cmds.clearSolo());
    });
    await check('Exclusive solo replaces the last one', () async {
      Future<void> pick(String key, bool on) =>
          setRow(key, 'exclusive_solo', 'exclusive_solo', on ? 1 : 0);
      final first = _soloPath('ch', 3), second = _soloPath('fxret', 2);
      await remember(first);
      await remember(second);
      await pick('ch/03', true);
      await settles(first, 1);
      await shows('ch/03', 'exclusive_solo', 'exclusive_solo', 1);
      await pick('fxret/02', true);
      await settles(second, 1);
      await settles(first, 0);
      await shows('fxret/02', 'exclusive_solo', 'exclusive_solo', 1);
      // Another operator's solo is not replaced.
      final foreign = _soloPath('ch', 5);
      await externalRow(foreign, 1, 'ch/05', 'manual_solo', 'solo', 1);
      await until(
        () => [
          'ch/03',
          'fxret/02',
        ].every((key) => rows(key, 'exclusive_solo').single.value == null),
        'Exclusive solo unavailable beside another solo',
      );
      await externalRow(foreign, 0, 'ch/05', 'manual_solo', 'solo', 0);
      await setRow('fxret/02', 'solo_release', 'release_solo', 0);
      await settles(second, 0);
      await shows('ch/03', 'exclusive_solo', 'exclusive_solo', 0);
      await pick('ch/03', true);
      await settles(first, 1);
      await pick('ch/03', false);
      await settles(first, 0);
    });
    await check('Clear all solos empties the whole bank', () async {
      const soloed = [
        ('ch', 1),
        ('aux', 1),
        ('bus', 3),
        ('main', 1),
        ('dca', 2),
      ];
      for (final (family, n) in soloed) {
        await externalRow(
          _soloPath(family, n),
          1,
          stripKey(family, n),
          'manual_solo',
          'solo',
          1,
        );
      }
      await setRow('monitor', 'solo_clear', 'clear_solos', 0);
      for (final (family, n) in soloed) {
        await settles(_soloPath(family, n), 0);
        await shows(stripKey(family, n), 'manual_solo', 'solo', 0);
      }
    });
    await check('Solo on a linked pair covers both sides', () async {
      await _rememberChannels(9);
      await linkChannels(9, true);
      try {
        await setRow('ch/09', 'manual_solo', 'solo', 1);
        await settles(_soloPath('ch', 9), 1);
        await settles(_soloPath('ch', 10), 1);
        await shows('ch/10', 'manual_solo', 'solo', 1);
        await setRow('ch/10', 'manual_solo', 'solo', 0);
        await settles(_soloPath('ch', 9), 0);
        await settles(_soloPath('ch', 10), 0);
      } finally {
        await linkChannels(9, false);
      }
    });
  }

  Future<void> _monitor() async {
    Future<void> both(
      String id,
      String leaf,
      Object wire,
      double value,
      Object nextWire,
      double next,
    ) async {
      final path = '/config/solo/$leaf';
      await changeRow(path, wire, 'monitor', 'output_monitor', id, value);
      await externalRow(path, nextWire, 'monitor', 'output_monitor', id, next);
    }

    await check('Monitor level, trim and dim gain', () async {
      await both('level', 'level', 0.5, 0.5, 0.75, 0.75);
      await both('trim', 'sourcetrim', 0.25, 0.25, 0.75, 0.75);
      await both('dim_gain', 'dimatt', 0.25, 0.25, 0.75, 0.75);
      for (final value in [0.0, 1.0]) {
        await changeRow(
          '/config/solo/level',
          value,
          'monitor',
          'output_monitor',
          'level',
          value,
        );
      }
    });
    await check('Monitor switches', () async {
      const switches = {
        'channel_mode': 'chmode',
        'bus_mode': 'busmode',
        'dim': 'dim',
        'mono': 'mono',
        'mute': 'mute',
        'dim_pfl': 'dimpfl',
      };
      for (final MapEntry(key: id, value: leaf) in switches.entries) {
        await both(id, leaf, 1, 1, 0, 0);
        await both(id, leaf, 1, 1, 0, 0);
      }
    });
    await check('Every monitor source', () async {
      final choices = row('monitor', 'output_monitor', 'source').choices;
      final missing = [
        for (final (value, name) in [(4.0, 'Aux'), (5.0, 'USB 17/18')])
          if (!console.usbInterface) (value, name),
      ];
      require(
        choices.length == 15 - missing.length &&
            !choices.any((c) => missing.any((m) => m.$1 == c.value)),
        'Offered ${choices.map((c) => c.label)}',
      );
      for (final (value, name) in missing) {
        // Another app can still select it. Name it, but never offer it again.
        await externalRow(
          '/config/solo/source',
          value.toInt(),
          'monitor',
          'output_monitor',
          'source',
          value,
        );
        require(
          row('monitor', 'output_monitor', 'source').valueLabel == name,
          'Source $name has no name',
        );
      }
      for (final choice in choices) {
        await changeRow(
          '/config/solo/source',
          choice.value.toInt(),
          'monitor',
          'output_monitor',
          'source',
          choice.value,
        );
      }
      final seen = rows('monitor', 'output_monitor');
      await externalRow(
        '/config/solo/source',
        2,
        'monitor',
        'output_monitor',
        'source',
        2,
      );
      await setRow(
        'monitor',
        'output_monitor',
        'source',
        1,
        seen: seen,
        accepted: false,
      );
      await settles('/config/solo/source', 2);
    });
  }
}
