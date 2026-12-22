// The USB stick recorder of the models with a host port. The simulator keeps
// the recorder's values but plays nothing, so the mixer's own changes are
// written to it here.
import '../../../app/lib/engine_protocol.dart';
import '../osc.dart';
import 'client.dart';

extension XairRecorder on XairProbe {
  Future<Map> _reply(String type, String id, String command) async {
    socket.add(command);
    await until(() => latest[type]?['request_id'] == id, '$type for $id');
    return latest[type]!;
  }

  Future<Map> _page(String path) async {
    final id = 'recorder-page-$sequence-${_serial++}';
    final reply = await _reply(
      'console_controls',
      id,
      Cmds.consoleControls(id, path),
    );
    return reply['node'] as Map;
  }

  Map _row(Map page, String path) => (page['items'] as List)
      .cast<Map>()
      .singleWhere((row) => row['path'] == path);

  Future<void> _press(
    Map row,
    Object value, {
    String expected = 'verified',
  }) async {
    final id = 'recorder-set-$sequence-${_serial++}';
    final reply = await _reply(
      'console_control_result',
      id,
      Cmds.consoleControlSet(
        id,
        epoch!,
        row['path'] as String,
        value,
        row['revision'] as Object,
      ),
    );
    final result = reply;
    require(
      result['status'] == expected,
      '${row['path']} $value: ${result['status']}, ${result['message']}',
    );
  }

  List<Object?> _choices(Map row) => [
    for (final choice in row['choices'] as List) (choice as Map)['value'],
  ];

  Future<void> recorderPass() async {
    if (console.usbInterface) {
      await check('No USB recorder on this model', () async {
        final page = await _page('/');
        require(
          (page['items'] as List).isEmpty &&
              page['unavailable_reason'] is String,
          'Recorder offered: $page',
        );
      });
      return;
    }
    const mounted = '/-stat/usbmounted';
    const state = '/-stat/tape/state', file = '/-stat/tape/file';
    const folder = '/-stat/usb/path', count = '/-stat/usb/count';
    const elapsed = '/-stat/tape/etime', remaining = '/-stat/tape/rtime';
    const next = '/-prefs/playnext';
    const listing = [('..', 1), ('Sets', 1), ('Song one.wav', 0)];
    for (final path in [
      mounted, state, file, folder, count, elapsed, remaining, next, //
    ]) {
      await remember(path);
    }
    for (var n = 1; n <= listing.length; n++) {
      await remember('/-stat/usb/00$n/name');
      await remember('/-stat/usb/00$n/type');
    }

    await check('Without a stick the recorder says so', () async {
      await native.write(mounted, 0);
      await native.write(state, 0);
      await settles(mounted, 0);
      final page = await _page('/');
      for (final path in ['/transport', '/record', '/files']) {
        final reason = _row(page, path)['unavailable_reason'];
        require('$reason'.contains('No USB stick'), '$path: $reason');
      }
      await _press(_row(page, '/record'), 4, expected: 'rejected');
      await settles(state, 0);
    });

    await check('Folders and files on the stick', () async {
      await native.write(mounted, 1);
      await native.write(folder, 'Live');
      await native.write(count, listing.length);
      for (final (index, (name, type)) in listing.indexed) {
        await native.write('/-stat/usb/00${index + 1}/name', name);
        await native.write('/-stat/usb/00${index + 1}/type', type);
      }
      await settles(count, listing.length);
      await settles('/-stat/usb/003/name', 'Song one.wav');
      var page = await _page('/files');
      require(
        _row(page, '/files/folder')['value'] == 'Live' &&
            _row(page, '/files/001')['label'] == 'Up one folder' &&
            _row(page, '/files/002')['label'] == 'Sets/' &&
            _row(page, '/files/003')['label'] == 'Song one.wav' &&
            (page['items'] as List).length == 4,
        'Files: ${page['items']}',
      );
      await _press(_row(page, '/files/003'), 'Song one.wav');
      await settles(file, 'Song one.wav');
      final old = _row(page, '/files/003');
      await _press(_row(page, '/files/002'), 'Sets');
      await settles(folder, 'Live/Sets');
      await _press(old, 'Song one.wav', expected: 'rejected');
      page = await _page('/files');
      await _press(_row(page, '/files/001'), '..');
      await settles(folder, 'Live');
    });

    await check('Transport, times and play next', () async {
      await native.write(elapsed, 65);
      await native.write(remaining, 3700);
      await settles(remaining, 3700);
      var page = await _page('/');
      require(
        _row(page, '/elapsed')['value'] == '1:05' &&
            _row(page, '/remaining')['value'] == '1:01:40' &&
            _row(page, '/file')['value'] == 'Song one.wav' &&
            _row(page, '/state')['value'] == 0,
        'Recorder: ${page['items']}',
      );
      // Rows are fetched again before every press, as the app does.
      for (final (from, press) in [
        (0, 2),
        (2, 1),
        (1, 2),
        (2, 6),
        (6, 2),
        (2, 0),
      ]) {
        page = await _page('/');
        final row = _row(page, '/transport');
        require(
          _row(page, '/state')['value'] == from &&
              _choices(row).contains(press),
          'State $from offers ${_choices(row)}',
        );
        await _press(row, press);
        await settles(state, press);
      }
      final before = await native.read(next) as int;
      for (final value in [1 - before, before]) {
        page = await _page('/');
        await _press(_row(page, '/play_next'), value == 1);
        await settles(next, value);
      }
    });

    await check('Recording starts only from its own button', () async {
      var page = await _page('/');
      require(
        !_choices(_row(page, '/transport')).contains(4),
        'Transport offers recording while stopped',
      );
      await _press(_row(page, '/transport'), 4, expected: 'rejected');
      await settles(state, 0);
      final stale = _row(page, '/record');
      await _press(stale, 4);
      await settles(state, 4);
      await native.write(remaining, -4);
      await settles(remaining, -4);
      page = await _page('/');
      require(
        _row(page, '/state')['value'] == 4 &&
            _row(page, '/dropouts')['value'] == 3 &&
            _row(page, '/record')['unavailable_reason'] is String,
        'While recording: ${page['items']}',
      );
      await _press(_row(page, '/transport'), 0);
      await settles(state, 0);
      // A page from before another client used the recorder is refused.
      page = await _page('/');
      await native.write(state, 2);
      await settles(state, 2);
      await _press(_row(page, '/record'), 4, expected: 'rejected');
      await settles(state, 2);
      await native.write(state, 0);
      await settles(state, 0);
    });

    await check('The recorder leaves the mixer values alone', () async {
      final since = _dropped;
      final page = await _page('/');
      await _press(_row(page, '/transport'), 2);
      await barrier();
      require(_dropped == since, 'A recorder button cleared the mixer values');
      await _press(_row(await _page('/'), '/transport'), 0);
    });

    await check('A full stick is reported', () async {
      throw Blocked('The simulator starts every recording');
    });
  }

  int get _dropped => counts['native_controls_invalidated'] ?? 0;
}

int _serial = 0;
