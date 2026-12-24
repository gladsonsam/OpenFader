import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../boot/host_transport.dart';
import '../core/plugin_access.dart';
import '../mixer/components/stop_inserts.dart';
import '../ui/console.dart' show showConsoleFeedback;
import 'recorder_store.dart';
import 'stop_over_dialogs.dart' show StopKeyPlace;

/// The key that stops live inserts on a device without plugin screens. All it
/// knows is what the recorder state says about them, which older hosts leave
/// out.
class RemoteInsertStop implements InsertStop {
  RemoteInsertStop(this._host, this._recorder) {
    _recorder.addListener(_look);
  }
  final HostTransport _host;
  final ShellRecorderStore _recorder;
  final _live = ValueNotifier(false);
  final _count = ValueNotifier(0);
  final _ended = ValueNotifier(false);
  bool _on = false;

  @override
  ValueListenable<bool> get live => _live;

  /// Why one ended is told where the plugins are.
  @override
  ValueListenable<bool> get ended => _ended;

  /// Whether this device may use the recorder can change at any time.
  void tick() => _live.value = _on && _recorder.canOperate;

  void _look() {
    final state = _recorder.state;
    final inserts = state['inserts'];
    if (inserts is Map) {
      final returns = inserts['returns'];
      _count.value = returns is List
          ? returns.where((one) => one is Map && one['armed'] == true).length
          : 0;
      // Pending also means that the host does not know.
      _on =
          inserts['running'] == true ||
          inserts['pending'] == true ||
          _count.value > 0;
    } else if (state['input_mode'] != null) {
      _on = false;
    }
    // An error in place of the state leaves what was known.
    tick();
  }

  /// Past every queue, like the host does it, and again on every tap.
  @override
  Future<bool> stop(BuildContext context) async {
    final random = Random.secure();
    String? problem;
    try {
      final answer = await _host.recorderRequest(
        'command',
        body: {
          'request_id': [
            for (var i = 0; i < 16; i++)
              random.nextInt(256).toRadixString(16).padLeft(2, '0'),
          ].join(),
          'action': 'inserts_off',
          'args': const <String, Object?>{},
        },
        timeout: const Duration(seconds: 6),
      );
      if (answer['ok'] != true) {
        problem = '${answer['error'] ?? 'The recorder did not accept that.'}';
      }
    } catch (_) {
      problem =
          'The recorder did not confirm it. Press Stop inserts again, or mute '
          'the outputs on the mixer.';
    }
    unawaited(_recorder.refresh());
    if (problem != null && context.mounted) {
      showConsoleFeedback(context, problem, problem: true);
    }
    return problem == null;
  }

  @override
  Widget stopKey() => StopKeyPlace(
    child: ValueListenableBuilder(
      valueListenable: _count,
      builder: (context, count, _) => StopInsertsKey(
        text: liveInsertsOn(count),
        onPressed: () => unawaited(stop(context)),
      ),
    ),
  );
  @override
  Widget stopBar() => ValueListenableBuilder(
    valueListenable: _count,
    builder: (context, count, _) =>
        InsertsBar(text: liveInsertsOn(count), action: stopKey()),
  );

  void dispose() {
    _recorder.removeListener(_look);
    _live.dispose();
    _ended.dispose();
    _count.dispose();
  }
}
