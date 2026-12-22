import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import '../osc.dart';
import 'client.dart';

/// Models whose USB routing the engine may switch for a soundcheck.
const _reviewed = {'XR18', 'MR18'};
const _tracks = 18, _rate = 48000, _interface = 'alsa:openfader_lab';

/// The recorder API of the lab host, with its virtual interface.
class _Recorder {
  final Uri base;
  final String token;
  final Directory data;
  final _http = HttpClient();
  var _requests = 0;
  _Recorder(this.base, this.token, this.data);

  Future<Map> _send(String method, String path, [Object? body]) async {
    final request = await _http.openUrl(
      method,
      base.replace(path: '/api/recorder/v1/$path'),
    );
    request.headers
      ..set(HttpHeaders.authorizationHeader, 'Bearer $token')
      ..contentType = ContentType.json;
    if (body != null) request.write(jsonEncode(body));
    final response = await request.close();
    return jsonDecode(await utf8.decodeStream(response)) as Map;
  }

  /// State fields may sit beside or below the reply status.
  Future<Map> state() async {
    final reply = await _send('GET', 'state');
    return (reply['state'] ?? reply['status'] ?? reply) as Map;
  }

  Future<Map> devices() => _send('GET', 'devices');

  Future<Map> attempt(String action, [Map args = const {}]) => _send(
    'POST',
    'command',
    {'request_id': 'lab-${_requests++}', 'action': action, 'args': args},
  );

  Future<void> run(String action, [Map args = const {}]) async {
    final reply = await attempt(action, args);
    require(reply['ok'] == true, '$action failed: ${reply['error']}');
  }

  Future<String> refused(String action, [Map args = const {}]) async {
    final reply = await attempt(action, args);
    require(reply['ok'] != true, '$action was accepted');
    return '${reply['error']}';
  }

  Future<Map> becomes(bool Function(Map) ready, String what) async {
    final end = DateTime.now().add(const Duration(seconds: 15));
    while (true) {
      final now = await state();
      if (ready(now)) return now;
      require(DateTime.now().isBefore(end), '$what; last state $now');
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
  }

  void close() => _http.close(force: true);
}

/// Twenty seconds of silence on every track.
Uint8List _wav() {
  const block = _tracks * 3, size = _rate * 20 * block;
  final header = ByteData(44);
  void text(int at, String value) {
    for (var i = 0; i < 4; i++) header.setUint8(at + i, value.codeUnitAt(i));
  }

  text(0, 'RIFF');
  header.setUint32(4, size + 36, Endian.little);
  text(8, 'WAVE');
  text(12, 'fmt ');
  header.setUint32(16, 16, Endian.little);
  header.setUint16(20, 1, Endian.little);
  header.setUint16(22, _tracks, Endian.little);
  header.setUint32(24, _rate, Endian.little);
  header.setUint32(28, _rate * block, Endian.little);
  header.setUint16(32, block, Endian.little);
  header.setUint16(34, 24, Endian.little);
  text(36, 'data');
  header.setUint32(40, size, Endian.little);
  return Uint8List(size + 44)..setAll(0, header.buffer.asUint8List());
}

String _ch(int n) => '/ch/${'$n'.padLeft(2, '0')}';
String _send(int n) => '/routing/usb/${'$n'.padLeft(2, '0')}';

/// Every selector that a soundcheck reads or changes.
final _selectors = [
  for (var n = 1; n <= 16; n++) ...[
    '${_ch(n)}/config/insrc',
    '${_ch(n)}/config/rtnsrc',
    '${_ch(n)}/preamp/rtnsw',
  ],
  for (final root in ['/rtn/aux', for (var n = 1; n <= 4; n++) '/rtn/$n']) ...[
    '$root/config/rtnsrc',
    '$root/preamp/rtnsw',
  ],
  for (var n = 1; n <= _tracks; n++) ...['${_send(n)}/src', '${_send(n)}/pos'],
];

extension XairSoundcheck on XairProbe {
  Future<Map<String, Object>> _routing() async => {
    for (final path in _selectors) path: await native.read(path),
  };

  Future<void> _unchanged(Map<String, Object> before, String when) async {
    final now = await _routing();
    final moved = [
      for (final path in _selectors)
        if (!same(now[path], before[path]))
          '$path ${before[path]} -> ${now[path]}',
    ];
    require(moved.isEmpty, 'Routing differs $when: $moved');
  }

  Future<void> soundcheckPass() async {
    final token = Platform.environment['OPENFADER_RECORDER_TOKEN'];
    final data = Platform.environment['OPENFADER_DATA_DIR'];
    if (token == null || data == null) {
      await check('Soundcheck routing', () async {
        throw Blocked('The virtual audio interface needs Linux');
      });
      return;
    }
    final recorder = _Recorder(
      uri.replace(scheme: 'http'),
      token,
      Directory(data),
    );
    try {
      await check('Soundcheck interface and take', () => _prepare(recorder));
      if (_reviewed.contains(console.name)) {
        await check('Soundcheck routing', () => _playback(recorder));
        await check(
          'Soundcheck routing changed at the mixer',
          () => _conflict(recorder),
        );
      } else {
        await check('Soundcheck routing is refused', () => _refused(recorder));
      }
    } finally {
      await recorder.attempt('delete_take', {'take_id': 'lab'});
      recorder.close();
    }
  }

  Future<void> _prepare(_Recorder recorder) async {
    final end = DateTime.now().add(const Duration(seconds: 15));
    while (true) {
      final reply = await recorder.devices();
      final found = ((reply['devices'] as List?) ?? const []).cast<Map>();
      if (found.any((d) => d['id'] == _interface)) break;
      require(DateTime.now().isBefore(end), 'No virtual interface: $reply');
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    final transfers = Directory('${recorder.data.path}/transfers');
    await transfers.create(recursive: true);
    await File('${transfers.path}/lab.wav').writeAsBytes(_wav());
    await recorder.run('select_device', {'device_id': _interface});
    await recorder.run('import_take', {
      'take_id': 'lab',
      'transfer_name': 'lab.wav',
      'format': 'wav',
    });
    await File('${transfers.path}/lab.wav').delete();
  }

  /// Playback request for a reviewed track mapping, as the app sends it.
  Map _request(List sources, List outputs) => {
    'take_id': 'lab',
    'expected_device_id': _interface,
    'mapping_confirmed': true,
    'expected_capture_sources': sources,
    'capture_mapping': [
      for (var i = 0; i < _tracks; i++) outputs[i] == null ? null : i,
    ],
  };

  Future<void> _refused(_Recorder recorder) async {
    final expected = console.usbInterface
        ? 'not tested on this model'
        : 'USB audio interface';
    final before = await _routing();
    await recorder.run('prepare_soundcheck');
    final state = await recorder.becomes(
      (s) => '${s['soundcheck_reason']}'.contains(expected),
      'No reason for the missing soundcheck',
    );
    require(state['soundcheck_mapping'] == null, 'Offered a track mapping');
    final error = await recorder.refused(
      'enter_soundcheck',
      _request(List.filled(_tracks, ''), List.generate(_tracks, (i) => i)),
    );
    require(error.contains(expected), 'Unclear refusal: $error');
    require(
      (await recorder.state())['input_mode'] == 'live',
      'Left live inputs after a refusal',
    );
    await _unchanged(before, 'after the refusal');
  }

  Future<Map> _enter(_Recorder recorder) async {
    await recorder.run('prepare_soundcheck');
    final state = await recorder.becomes(
      (s) => s['soundcheck_mapping'] != null,
      'No track mapping offered',
    );
    final mapping = state['soundcheck_mapping'] as Map;
    final sources = mapping['capture_sources'] as List;
    final outputs = mapping['output_mapping'] as List;
    require(
      sources.length == _tracks && outputs.length == _tracks,
      'Expected $_tracks tracks, found $mapping',
    );
    await recorder.run('enter_soundcheck', _request(sources, outputs));
    await recorder.becomes(
      (s) => s['input_mode'] == 'soundcheck' && s['transport'] == 'playing',
      'Playback did not start',
    );
    return mapping;
  }

  Future<void> _set(String path, int value) async {
    await remember(path);
    await native.write(path, value);
    await settles(path, value);
  }

  /// Record every input on its own track, then change the input patch so that
  /// each rule of the plan shows.
  Future<void> _patchInputs() async {
    for (var n = 1; n <= _tracks; n++) {
      await _set('${_send(n)}/src', n - 1);
      await _set('${_send(n)}/pos', 0);
    }
    for (var n = 1; n <= 16; n++) {
      await _set('${_ch(n)}/config/insrc', n - 1);
      await _set('${_ch(n)}/config/rtnsrc', n - 1);
      await _set('${_ch(n)}/preamp/rtnsw', 0);
    }
    for (final root in ['/rtn/aux', '/rtn/1', '/rtn/2', '/rtn/3', '/rtn/4']) {
      await _set('$root/config/rtnsrc', 8);
      await _set('$root/preamp/rtnsw', 0);
    }
    await _set('${_ch(3)}/config/rtnsrc', 9);
    await _set('${_ch(4)}/config/insrc', 0); // the same input as channel 1
    await _set('${_ch(5)}/config/insrc', 18); // no input
    await _set('${_ch(7)}/preamp/rtnsw', 1); // already plays USB 7
  }

  /// A track that is not a plain input recording cannot be played back.
  Future<void> _wrongTap(_Recorder recorder) async {
    await _set('${_send(2)}/pos', 4);
    await recorder.run('prepare_soundcheck');
    await recorder.becomes(
      (s) =>
          '${s['soundcheck_reason']}'.contains('capture routing') &&
          s['soundcheck_mapping'] == null,
      'No reason for an unusable USB tap',
    );
    await _set('${_send(2)}/pos', 0);
  }

  Future<void> _playback(_Recorder recorder) async {
    await _patchInputs();
    await _wrongTap(recorder);
    final before = await _routing();
    final outputs = (await _enter(recorder))['output_mapping'] as List;
    final during = await _routing();
    // Track that records each mixer input, read from the mixer itself.
    final track = {
      for (var n = _tracks; n >= 1; n--) before['${_send(n)}/src']: n - 1,
    };
    for (var n = 1; n <= 16; n++) {
      final usb = '${_ch(n)}/config/rtnsrc', bank = '${_ch(n)}/preamp/rtnsw';
      final input = before['${_ch(n)}/config/insrc'];
      final live = before[bank] == 1 || input == 18;
      final expected = live ? before[usb] : outputs[track[input]!];
      require(
        same(during[usb], expected) &&
            same(during[bank], live ? before[bank] : 1),
        'Channel $n plays USB ${during[usb]} in mode ${during[bank]}, '
        'expected $expected',
      );
    }
    require(
      same(during['/rtn/aux/preamp/rtnsw'], 1) &&
          same(during['/rtn/aux/config/rtnsrc'], (outputs[16] as int) ~/ 2),
      'The aux return does not play its tracks',
    );
    final changed = RegExp(r'^/ch/.*(rtnsrc|rtnsw)$|^/rtn/aux/');
    for (final path in _selectors.where((p) => !changed.hasMatch(p))) {
      require(same(during[path], before[path]), 'Soundcheck changed $path');
    }

    await recorder.becomes(
      (s) => (s['position_frames'] as num? ?? 0) > _rate ~/ 2,
      'Playback does not advance',
    );
    await recorder.refused('enter_soundcheck', _request([], outputs));
    await recorder.run('pause');
    await recorder.becomes((s) => s['transport'] == 'paused', 'Not paused');
    await recorder.run('play');
    await recorder.becomes((s) => s['transport'] == 'playing', 'Not resumed');
    await recorder.run('stop');
    await recorder.becomes(
      (s) => s['transport'] == 'stopped' && s['input_mode'] == 'soundcheck',
      'Stopping left soundcheck',
    );
    await recorder.run('return_live');
    await recorder.becomes((s) => s['input_mode'] == 'live', 'Not live');
    await _unchanged(before, 'after returning to live');
  }

  /// A selector moved at the mixer belongs to the operator. Never overwrite
  /// it: ask for recovery, and restore once the routing matches again.
  Future<void> _conflict(_Recorder recorder) async {
    final before = await _routing();
    await _enter(recorder);
    final path = '${_ch(1)}/config/rtnsrc';
    final playing = await native.read(path) as int;
    final moved = (playing + 1) % _tracks;
    await native.write(path, moved);
    await settles(path, moved);
    await recorder.attempt('stop');
    await recorder.refused('return_live');
    await recorder.becomes(
      (s) => s['input_mode'] == 'recovery_required',
      'No recovery after a conflict',
    );
    await settles(path, moved);
    await native.write(path, playing);
    await settles(path, playing);
    await recorder.run('rebind_recovery');
    await recorder.run('return_live');
    await recorder.becomes((s) => s['input_mode'] == 'live', 'Not live');
    await _unchanged(before, 'after recovery');
  }
}
