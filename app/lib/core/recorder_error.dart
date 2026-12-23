import 'plain_error.dart';

/// Why something in the recorder failed, as one short sentence. [action] is
/// the command that failed; it says what happened when the reason is unknown.
String recorderError(Object? error, String action) {
  final text = '$error'.replaceFirst(RegExp(r'^(Exception|Bad state): '), '');
  final low = text.toLowerCase();
  if (_ended(low)) return recordingProblem(text);
  bool has(List<String> words) => words.any(low.contains);
  // The recorder puts the step before a sentence of its own.
  final said = text.replaceFirst(
    RegExp(r'^capture failed: (capture \w+( at \w+)?: )?'),
    '',
  );
  final plain = plainError(said, fallback: '');
  if (said.isNotEmpty && plain == said) return said;
  if (_known(low) case final reason?) return reason;
  if (action == 'start_recording' && has(const ['timeout', 'timed out'])) {
    return 'The audio interface did not answer. Check its cable.';
  }
  if (action == 'import_take' && has(const ['no such file', 'os error 2)'])) {
    return 'That folder holds no take.';
  }
  return plain.isEmpty ? _failed(action) : plain;
}

String? _known(String low) {
  for (final (words, reason) in _reasons) {
    if (words.any(low.contains)) return reason;
  }
  return null;
}

/// Why something with plugins or live inserts failed, as plain sentences. The
/// host says what failed first, and after a colon it may add the words of the
/// system.
String pluginError(
  Object? error, {
  String fallback = 'The plugins did not accept that.',
}) {
  final text = '${error ?? ''}'.trim();
  final step = _step.firstMatch(text);
  if (step == null) {
    // The name of a plugin can look like raw text, so this asks for less.
    if (_said.hasMatch(text) && !_raw.hasMatch(text)) return text;
    final plain = recorderError(text, '');
    return plain == _failed('') ? fallback : plain;
  }
  final said = '${step[1]}.', reason = step[2]!;
  if (_known(reason.toLowerCase()) case final known?) return '$said $known';
  return _said.hasMatch(reason) && !_raw.hasMatch(reason)
      ? '$said $reason'
      : said;
}

final _step = RegExp(r'^(The [^":]+): (.+)$', dotAll: true);
final _said = RegExp('^["“A-Z0-9]');
final _raw = RegExp(
  r'\bos error\b|\berrno\b|\w(Exception|Error)\b|^Bad state|[{}\n]',
);

/// Whether [low] is about a take that was already being recorded.
bool _ended(String low) =>
    low.contains('recover take') ||
    low.contains('take saved') ||
    low.contains('capture interrupted');

/// What went wrong with a recording, without the words of the recorder itself.
/// Short enough for two lines beside a key on a phone.
String recordingProblem(String error) {
  final low = error.toLowerCase();
  if (!_ended(low) &&
      (low.startsWith('capture failed: ') ||
          low.startsWith('capture commit: '))) {
    return recorderError(error, 'start_recording');
  }
  return low.contains('disk full')
      ? low.contains('recover take')
            ? 'Recording stopped: disk full. Recover the take.'
            : 'Recording ended: disk full. The take is saved.'
      : low.contains('queue overflow')
      ? 'Recording stopped: computer too slow.'
      : low.contains('channel layout')
      ? 'Recording stopped: audio inputs changed.'
      : low.contains('device failed')
      ? 'Recording stopped: audio interface lost.'
      : low.contains('interrupted')
      ? 'The recording was interrupted.'
      : low.contains('recover take')
      ? 'Recording stopped: take not saved in full.'
      : plainError(
          error,
          fallback: 'Recording problem. Check the audio interface.',
        );
}

String _failed(String action) => switch (action) {
  'start_recording' => 'Recording did not start. Try again.',
  'stop' || 'stop_recording' => 'The recorder did not confirm the stop.',
  'prepare_soundcheck' ||
  'enter_soundcheck' ||
  'enter_manual_soundcheck' ||
  'play' => 'Playback did not start. Try again.',
  'return_live' ||
  'return_manual_live' ||
  'stop_manual_output' => 'The live inputs are not confirmed. Try again.',
  'rebind_recovery' ||
  'accept_current_routing' => 'The routing of the mixer does not match yet.',
  'import_take' => 'The take was not imported.',
  'export_take' => 'The take was not exported.',
  'delete_take' => 'The take was not deleted.',
  'recover_take' => 'The take was not recovered.',
  'select_device' => 'That interface was not selected.',
  'set_capture_channel_names' => 'The names were not saved.',
  _ => 'That did not work.',
};

const _reasons = [
  (
    ['unknown action'],
    'The recorder service needs an update. Quit OpenFader on the recorder '
        'computer, then reopen the updated app.',
  ),
  (['no space left', 'os error 28)', 'os error 112)', 'disk full'], _full),
  (
    [
      'permission denied',
      'access is denied',
      'os error 13)',
      'read-only file system',
    ],
    'OpenFader may not write to the recordings folder.',
  ),
  (
    [
      'capture active',
      'capture already recording',
      'recording active',
      'stop recording',
      'stop transport',
      'stop capture',
    ],
    'Stop recording, playback and monitoring first.',
  ),
  (['monitor starting'], 'Monitoring is starting. Try again in a moment.'),
  (
    ['transition active', 'operation pending', 'operation still active'],
    'Playback is changing. Try again in a moment.',
  ),
  (
    ['return to live before', 'routing recovery'],
    'Return to live inputs first.',
  ),
  (
    [
      'select an audio interface',
      'select an interface',
      'select a device',
      'selected device and take_id',
    ],
    'Choose an audio interface first.',
  ),
  (
    [
      'device disconnected',
      'device not found',
      'not in the latest scan',
      'device unavailable',
      'device is no longer available',
    ],
    'The audio interface is not connected.',
  ),
  (['ambiguous audio interface'], 'Two interfaces look the same. Unplug one.'),
  (
    ['rate differs from take', 'at take rate'],
    'The interface does not run at the sample rate of the take.',
  ),
  (
    ['does not support capture', 'non-pcm', 'invalid device sample rate'],
    'This interface cannot record at its sample rate.',
  ),
  (
    ['take name', 'channel_names', 'channel names'],
    'A name cannot be used. Check the names of the take and the inputs.',
  ),
  (['take is empty'], 'This take holds no audio.'),
  (['requires recovery'], 'Recover this take first.'),
  (
    ['track rate or length differs'],
    'The tracks differ in length or sample rate.',
  ),
  (
    [
      'tracks manifest',
      'missing tracks',
      'track order',
      'track count',
      'take manifest',
    ],
    'That folder holds no take of OpenFader.',
  ),
  (
    ['wav pcm format', 'riff', 'rf64', 'wav '],
    'That file is no complete PCM WAV file.',
  ),
  (
    ['outputs must be unique', 'channels must be unique'],
    'Give each track an output of its own.',
  ),
  (['channel count'], 'A take holds 1 to 64 tracks.'),
  (['insufficient playback outputs'], 'The interface has too few outputs.'),
  (['cancelled'], 'Stopped before it started.'),
];

const _full = 'There is no storage space left.';
