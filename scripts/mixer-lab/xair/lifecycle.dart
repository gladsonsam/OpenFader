import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

extension XairLifecycle on XairProbe {
  Future<void> lifecyclePass() async {
    await check('Every model answers the shared strip layout', () async {
      final layout = {for (final f in families) f['key']: f['count']};
      const expected = {
        'ch': 16,
        'aux': 1,
        'fxret': 4,
        'bus': 6,
        'fxsnd': 4,
        'main': 1,
        'dca': 4,
      };
      require(
        layout.length == expected.length &&
            expected.entries.every((e) => layout[e.key] == e.value),
        'Unexpected layout $layout',
      );
    });
    await check(
      'Disconnect blocks writes and reconnect starts a new session',
      () async {
        const path = '/ch/01/mix/fader';
        final original = await remember(path);
        final first = epoch;
        await command(Cmds.disconnect());
        require(latest['link']?['state'] == 'disconnected', 'Still connected');
        final closed = epoch;
        require(closed != first, 'Disconnect kept the old session');
        await command(
          Cmds.fader(strip('ch', 1), 0.5, stripKey('ch', 1)),
          reject: true,
        );
        await settles(path, original);
        await attach();
        require(epoch != closed, 'Reconnect reused the closed session');
        await change(
          path,
          255 / 1023,
          Cmds.fader(strip('ch', 1), 255 / 1023, stripKey('ch', 1)),
        );
      },
    );
  }
}
