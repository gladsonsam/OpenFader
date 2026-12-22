import '../osc.dart';
import 'client.dart';
import 'mixing.dart';

/// Edits the operator reviews first: copying a mix, tap batches, gain
/// compensation, monitor and input groups, the Main level and mix drafts.
extension XairReviews on XairProbe {
  Future<Map<String, dynamic>> _ask(
    String command,
    Map<String, Object?> body, {
    String? status,
  }) async {
    final reply = await review(command, '${command}_result', body);
    final result = reply['result'] as Map<String, dynamic>;
    require(
      status == null || result['status'] == status,
      '$command ${body['operation']}: expected $status, got $result',
    );
    return result;
  }

  /// Set a leaf directly and wait for the engine to show it.
  Future<void> _set(
    String path,
    Object wire,
    int ch,
    String field,
    Object shown,
  ) async {
    await remember(path);
    await native.write(path, wire);
    await settles(path, wire);
    await holds(ch, field, shown);
  }

  Future<void> _send(int n, int slot, double db, int tap) async {
    final ch = strip('ch', n);
    await _set(sendPath('ch', n, slot, 'tap'), tap, ch, 'send${slot}_tap', tap);
    await _set(
      sendPath('ch', n, slot, 'level'),
      sendWire(db),
      ch,
      'send${slot}_level',
      db,
    );
  }

  Future<void> sendReviews() async {
    const strips = ['ch/01', 'ch/02', 'ch/03'];
    Future<void> prepare() async {
      await _send(1, 1, -10, 3);
      await _send(2, 1, -20, 4);
      await _send(3, 1, -45, 1);
      for (var n = 1; n <= 3; n++) {
        await _send(n, 3, -60, 2);
      }
      for (final bus in [1, 3]) {
        await _set(onPath('bus', bus), 1, strip('bus', bus), 'mute', false);
      }
    }

    await check('Copy one mix to another', () async {
      await prepare();
      Map<String, Object?> selection(String operation) => {
        'operation': operation,
        'source': 'bus/01',
        'destination': 'bus/03',
        'strips': strips,
      };
      final first = await _ask(
        'mix_copy',
        selection('preview'),
        status: 'preview',
      );
      // A change after the review makes it stale.
      await _send(2, 1, -15, 4);
      final stale = await _ask('mix_copy', {
        ...selection('apply'),
        'preview_id': first['preview_id'],
        'mute_destination': true,
      });
      require(stale['status'] != 'verified', 'Stale copy applied: $stale');
      for (var n = 1; n <= 3; n++) {
        await settles(sendPath('ch', n, 3, 'level'), sendWire(-60));
      }
      final next = await _ask(
        'mix_copy',
        selection('preview'),
        status: 'preview',
      );
      await _ask('mix_copy', {
        ...selection('apply'),
        'preview_id': next['preview_id'],
        'mute_destination': true,
      }, status: 'verified');
      // A copy moves levels. The destination keeps its own taps.
      for (final (n, db) in [(1, -10.0), (2, -15.0), (3, -45.0)]) {
        await settles(sendPath('ch', n, 3, 'level'), sendWire(db));
        await holds(strip('ch', n), 'send3_level', db);
        await settles(sendPath('ch', n, 3, 'tap'), 2);
      }
    });
    await check('Change the tap of several sends', () async {
      await prepare();
      final body = {
        'operation': 'preview',
        'destination': 'bus/01',
        'strips': strips,
        'tap': 2,
      };
      final preview = await _ask('send_tap_batch', body, status: 'preview');
      final apply = {
        ...body,
        'operation': 'apply',
        'preview_id': preview['preview_id'],
        'mute_destination': true,
      };
      await _ask('send_tap_batch', apply, status: 'verified');
      for (var n = 1; n <= 3; n++) {
        await settles(sendPath('ch', n, 1, 'tap'), 2);
        await holds(strip('ch', n), 'send1_tap', 2);
      }
      final again = await _ask('send_tap_batch', apply);
      require(again['status'] != 'verified', 'Spent review applied: $again');
    });
    await _gain();
  }

  Future<void> _gain() async {
    await check('Gain compensation on a mic input', () async {
      await _compensate('gain');
    });
    await check('Gain compensation on a USB input', () async {
      if (!console.usbInterface) {
        throw Blocked('This model has no USB audio inputs');
      }
      await _compensate(null);
    });
  }

  /// Factory routing sends channel 4 straight to output 4.
  Future<void> _refusesDirect(String path, String? field) async {
    await remember(path);
    await native.write(path, 3);
    await settles(path, 3);
    final refused = await _ask('gain_compensation', {
      'key': 'ch/04',
      'field': ?field,
      'operation': 'preview',
    }, status: 'refused');
    require(
      '${refused['message']}'.contains('Direct output'),
      'Unexpected refusal: $refused',
    );
    await native.write(path, 4);
    await settles(path, 4);
  }

  Future<void> _compensate(String? field) async {
    final mic = field == 'gain';
    final ch = strip('ch', 4);
    await _set('/ch/04/mix/lr', 0, ch, 'lr_assign', false);
    await _set('/ch/04/eq/on', 0, ch, 'eq_on', false);
    for (var slot = 2; slot <= 10; slot++) {
      await _send(4, slot, -90, 4);
    }
    await _send(4, 1, -10, 3);
    await _set('/ch/04/preamp/rtnsw', mic ? 0 : 1, ch, 'rtnsw', !mic);
    final input = mic ? '/headamp/04/gain' : '/ch/04/preamp/rtntrim';
    await remember(input);
    // Mic gain runs -12 to 60 dB and trim -18 to 18 dB.
    await native.write(input, mic ? 2 / 72 : 12 / 36);
    await settles(input, mic ? 2 / 72 : 12 / 36);
    // A direct output would carry the gain change past the monitor send.
    if (console.ultranet) await _refusesDirect('/routing/p16/04/src', field);
    if (console.usbInterface)
      await _refusesDirect('/routing/usb/04/src', field);
    final select = {'key': 'ch/04', 'field': ?field};
    await _ask('gain_compensation', {'operation': 'capabilities'});
    Map<String, dynamic> preview = await _ask('gain_compensation', {
      ...select,
      'operation': 'preview',
    }, status: 'preview');
    final deltas = (preview['preview']['deltas_db'] as List).cast<num>();
    final delta = deltas.reduce((a, b) => a > b ? a : b).toDouble();
    await _ask('gain_compensation', {
      ...select,
      'operation': 'apply',
      'preview_id': preview['preview_id'],
      'delta_db': delta,
    }, status: 'confirmed');
    await settles(input, mic ? (2 + delta) / 72 : (12 + delta) / 36);
    await settles('/ch/04/mix/01/level', sendWire(-10 - delta));
    await holds(ch, 'send1_level', -10 - delta);
  }

  Future<void> groupReviews() async {
    await check('Move several monitor sends together', () async {
      await _send(1, 1, -10, 3);
      await _send(2, 1, -20, 3);
      final capture = await _ask('monitor_group', {
        'operation': 'capture',
        'destination': 'bus/01',
        'strips': ['ch/01', 'ch/02'],
      }, status: 'captured');
      final steps = (capture['offsets_db'] as List).cast<num>();
      final offset = steps.firstWhere((s) => s > 0).toDouble();
      await _ask('monitor_group', {
        'operation': 'move',
        'destination': 'bus/01',
        'strips': ['ch/01', 'ch/02'],
        'capture_id': capture['capture_id'],
        'offset_db': offset,
      }, status: 'verified');
      await settles('/ch/01/mix/01/level', sendWire(-10 + offset));
      await settles('/ch/02/mix/01/level', sendWire(-20 + offset));
      await holds(strip('ch', 2), 'send1_level', -20 + offset);
    });
    await check('Reviewed Main level lands on its exact step', () async {
      for (final tick in [1, 311, 512, 767, 1022]) {
        await _set(faderPath('ch', 1), 100 / 1023, 0, 'fader', 100 / 1023);
        final select = {
          'destination': 'main',
          'strips': ['ch/01'],
        };
        final capture = await _ask('monitor_group', {
          'operation': 'main_capture',
          ...select,
        }, status: 'captured');
        await _ask('monitor_group', {
          'operation': 'move',
          ...select,
          'capture_id': capture['capture_id'],
          'tick': tick,
        }, status: 'verified');
        await settles(faderPath('ch', 1), tick / 1023);
        await holds(0, 'fader', tick / 1023);
      }
    });
    await check('Move, mute and restore an input group', () async {
      await _set(faderPath('ch', 1), 500 / 1023, 0, 'fader', 500 / 1023);
      await _set(faderPath('ch', 2), 700 / 1023, 1, 'fader', 700 / 1023);
      Future<Map<String, dynamic>> capture() => _ask('local_group', {
        'operation': 'capture',
        'destination': 'main',
        'strips': ['ch/01', 'ch/02'],
      }, status: 'captured');
      final group = await capture();
      final moves = group['group']['moves'] as List;
      final choice = moves.indexWhere(
        (m) => (m as Map)['offset_db'] as num > 0,
      );
      final levels = (moves[choice]['levels'] as List).cast<Map>();
      final moved = await _ask('local_group', {
        'operation': 'move',
        'token': group['token'],
        'choice': choice,
      }, status: 'verified');
      for (var n = 1; n <= 2; n++) {
        await settles(
          faderPath('ch', n),
          (levels[n - 1]['value'] as num).toDouble(),
        );
      }
      await _ask('local_group', {
        'operation': 'restore',
        'token': moved['token'] ?? moved['restore_token'],
      }, status: 'restored');
      await settles(faderPath('ch', 1), 500 / 1023);
      await settles(faderPath('ch', 2), 700 / 1023);
      final mute = await capture();
      await _ask('local_group', {
        'operation': 'mute',
        'token': mute['token'],
      }, status: 'verified');
      for (var n = 1; n <= 2; n++) {
        await settles(onPath('ch', n), 0);
        await holds(strip('ch', n), 'mute', true);
        await _set(onPath('ch', n), 1, strip('ch', n), 'mute', false);
      }
    });
    await check('Compare and apply a mix draft', () async {
      await _set(faderPath('ch', 1), 200 / 1023, 0, 'fader', 200 / 1023);
      await _set(onPath('ch', 2), 1, 1, 'mute', false);
      await remember(onPath('ch', 2));
      await _ask('mix_draft', {
        'operation': 'capabilities',
      }, status: 'available');
      Future<Map<String, dynamic>> compare(int tick) async {
        final pull = await _ask('mix_draft', {
          'operation': 'pull',
        }, status: 'captured');
        return _ask('mix_draft', {
          'operation': 'compare',
          'capture_id': pull['capture_id'],
          'edits': [
            {'key': 'ch/01', 'field': 'fader', 'value': tick / 1023},
            {'key': 'ch/02', 'field': 'mute', 'value': true},
          ],
        }, status: 'compared');
      }

      Map<String, Object?> apply(Map<String, dynamic> compared) => {
        'operation': 'apply',
        'capture_id': compared['capture_id'],
        'review_id': compared['review_id'],
        'selection': [
          {'key': 'ch/01', 'field': 'fader'},
          {'key': 'ch/02', 'field': 'mute'},
        ],
      };
      final stale = await compare(613);
      require(stale['review_id'] != null, 'No draft review: $stale');
      await _set(faderPath('ch', 1), 210 / 1023, 0, 'fader', 210 / 1023);
      final refused = await _ask('mix_draft', apply(stale));
      require(refused['verified'] != 2, 'Stale draft applied: $refused');
      await settles(faderPath('ch', 1), 210 / 1023);
      await settles(onPath('ch', 2), 1);
      await _ask('mix_draft', apply(await compare(613)), status: 'applied');
      await settles(faderPath('ch', 1), 613 / 1023);
      await settles(onPath('ch', 2), 0);
      await holds(0, 'fader', 613 / 1023);
      await holds(1, 'mute', true);
    });
  }
}
