import 'plain_error.dart';

/// What a transfer that was cancelled answers.
const transferCancelled = 'Cancelled.';

/// Nothing is known of what became of the command, so it can be tried again.
const recorderSlow = 'The recorder took too long. Try again.';
const recorderLost =
    'The connection to the recorder computer was lost. Try again.';

/// Why something in the recorder failed, as one short sentence. [action] is
/// the command that failed; it says what happened when the reason is unknown.
String recorderError(Object? error, String action) {
  final text = '$error'.replaceFirst(RegExp(r'^(Exception|Bad state): '), '');
  final low = text.toLowerCase();
  if (_ended(low)) return recordingProblem(text);
  if (_known(low) case final known?) return known;
  bool has(List<String> words) => words.any(low.contains);
  // The recorder puts the step before a sentence of its own.
  final said = text.replaceFirst(
    RegExp(r'^capture failed: (capture \w+( at \w+)?: )?'),
    '',
  );
  // Two people can press Record at the same time.
  if (action == 'start_recording' && low.contains('capture active')) {
    return 'Another recording has just begun.';
  }
  final plain = plainError(said, fallback: '');
  if (said.isNotEmpty && plain == said) return said;
  if (_known(low, _reasons) case final reason?) return reason;
  if (action == 'start_recording' && has(const ['timeout', 'timed out'])) {
    return 'The audio interface did not answer. Check its cable.';
  }
  if (action == 'import_take' && has(const ['no such file', 'os error 2)'])) {
    return 'That folder holds no take.';
  }
  if (_onTake.contains(action) &&
      has(const ['no such file', 'os error 2)', 'os error 3)'])) {
    return 'The files of this take are gone.';
  }
  return plain.isEmpty ? _failed(action) : plain;
}

/// Commands that need only the files of a take, no audio interface.
const _onTake = {
  'export_take',
  'delete_take',
  'rename_take',
  'annotate',
  'rename_marker',
  'move_marker',
  'delete_marker',
  'restore_marker',
  'recover_take',
  'set_take_gain',
};

/// What the recorder says about its setup, in words that need no knowledge of
/// how it works. Null for no reason, [fallback] for one that says nothing here.
String? recorderReason(
  Object? reason, {
  String fallback = 'The recorder is not ready. Try again.',
}) {
  if (reason == null) return null;
  final text = '$reason'.trim();
  return _known(text.toLowerCase()) ?? plainError(text, fallback: fallback);
}

String? _known(String low, [List<(List<String>, String)> among = _setup]) {
  for (final (words, reason) in among) {
    if (words.any(low.contains)) return reason;
  }
  return null;
}

const _reinstall =
    'Part of OpenFader is missing. Install it again on that computer.';

/// Sentences of the recorder that name its own parts.
const _setup = [
  (
    [
      'recording helper missing',
      'capture helper unavailable',
      'playback helper unavailable',
    ],
    _reinstall,
  ),
  (
    [
      'live inputs not restored',
      'could not restore the live inputs',
    ],
    'The live inputs are not back yet. Tap Return to live again.',
  ),
  (
    [
      'playback stop failed',
      'did not confirm silence',
      'output may still be active',
      'playback helper has not exited',
    ],
    'Playback may still be running. Turn the mixer down, then try again.',
  ),
  (
    [
      'user signal',
      'user inputs',
      'usb lane',
      'usb capture',
      'usb channel',
      'free usb return',
      'expansion card does not',
      'is captured for soundcheck',
      'available for soundcheck',
      'linked preamps on stereo pairs',
      'mode override',
    ],
    'OpenFader cannot switch the inputs of this mixer as they are set.',
  ),
  (
    ['routing changed', 'routing conflict', 'soundcheck routing'],
    'The inputs were changed on the mixer. Check them, then try again.',
  ),
  (
    [
      'interface configuration changed',
      'selected interface changed',
      'output layout changed',
      'input layout changed',
    ],
    'The audio interface changed. Choose it again.',
  ),
  (
    ['saved audio interface is unavailable'],
    'The last interface is not connected. Connect it or choose another.',
  ),
  (
    ['saved audio interface', 'saved input labels'],
    'The last audio interface could not be used. Choose one.',
  ),
  (
    [
      'mixer usb patch has',
      'matched to the mixer',
      'to use names from its usb patch',
      'does not match the connected mixer',
    ],
    'Choose the mixer’s own audio interface for this.',
  ),
  (
    ["checking the connected provider's"],
    'The mixer is still being asked. Try again in a moment.',
  ),
  (
    ['no verified capture naming', 'readable usb patch'],
    'This mixer gives no names. Type your own.',
  ),
  (
    [
      'capture mapping unavailable',
      'auto names unavailable',
      'mixer connection unavailable',
      'capture mapping could not be verified',
    ],
    'The mixer gave no names. Check that it is connected.',
  ),
  (
    ['no usable asio'],
    'No ASIO driver found. Install the one of your interface.',
  ),
  (
    ['before refreshing audio interfaces'],
    'End the recording or playback first, then tap Refresh.',
  ),
  (
    [
      'device scan failed',
      'interface scan timed out',
      'audio scan unavailable',
    ],
    'The search for interfaces failed. Tap Refresh.',
  ),
  (
    ['monitor routing was saved for', 'monitor channel layout'],
    'Monitoring was set up for another interface. Set it up again.',
  ),
  (['scanning monitor output'], 'Searching for outputs…'),
  (
    ['output devices require windows'],
    'Monitoring works only when the recorder computer runs Windows.',
  ),
  (
    ['monitor output device is unavailable'],
    'The monitor output is not connected. Choose another.',
  ),
  (
    ['saved monitor configuration'],
    'The monitor settings could not be read. Set them again.',
  ),
  (
    ['unavailable on this recorder host'],
    'This recorder computer cannot play takes.',
  ),
  (['access changed. review playback'], 'Your access changed. Try again.'),
  (
    ['before accepting routing recovery'],
    'Stop recording and monitoring first.',
  ),
  (
    ['another mixer model'],
    'This is another mixer. Connect the one that played the take.',
  ),
  (
    ['requires explicit rebind', 'stale selector session'],
    'The connection to the mixer changed. Return to live.',
  ),
  (
    ['playback helper terminated', 'playback cancelled or terminated'],
    'Playback ended by itself. Check the audio interface.',
  ),
  (['select an audio interface'], 'Choose an audio interface first.'),
  (['insufficient playback outputs'], 'The interface has too few outputs.'),
];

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
  final low = reason.toLowerCase();
  if (_known(low) ?? _known(low, _reasons) case final known?) {
    return '$said $known';
  }
  return _said.hasMatch(reason) && !_raw.hasMatch(reason)
      ? '$said $reason'
      : said;
}

final _step = RegExp(r'^(Th(?:e|is) [^":]+): (.+)$', dotAll: true);
final _said = RegExp('^["“A-Z0-9]');
final _raw = RegExp(
  r'\bos error\b|\berrno\b|\w(Exception|Error)\b|^Bad state|[{}\n]',
);

/// Whether [low] is about a take that was already being recorded.
bool _ended(String low) =>
    low.contains('recover take') ||
    low.contains('take saved') ||
    low.contains('capture interrupted');

/// Whether [error] tells that a running recording ended by itself.
bool recordingEnded(Object? error) =>
    error != null && _ended('$error'.toLowerCase());

/// What went wrong with a recording, without the words of the recorder itself.
/// Short enough for two lines beside a key on a phone.
String recordingProblem(String error) {
  final low = error.toLowerCase();
  if (!_ended(low) &&
      (low.startsWith('capture failed: ') ||
          low.startsWith('capture commit: '))) {
    return recorderError(error, 'start_recording');
  }
  final saved = low.contains('take saved');
  String ended(String why) => saved
      ? 'Recording ended: $why. The take is saved.'
      : 'Recording stopped: $why.';
  return low.contains('disk full')
      ? low.contains('recover take')
            ? 'Recording stopped: disk full. Recover the take.'
            : 'Recording ended: disk full. The take is saved.'
      : low.contains('disk not writable')
      ? ended('the disk could not be written')
      : low.contains('queue overflow')
      ? ended('computer or disk too slow')
      : low.contains('channel layout')
      ? ended('audio inputs changed')
      : low.contains('sample rate changed')
      ? ended('sample rate of the interface changed')
      : low.contains('requested by the asio driver')
      ? ended('settings of the interface changed')
      : low.contains('device failed')
      ? ended('audio interface lost')
      : low.contains('recorder failed')
      ? ended('recorder failed')
      : low.contains('program ended')
      ? ended('OpenFader or the computer was shut down')
      : saved
      ? 'The recording was cut short. The take is saved.'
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
  'stop' ||
  'stop_recording' => 'The recorder did not confirm the stop. Tap Stop again.',
  'prepare_soundcheck' ||
  'enter_soundcheck' ||
  'enter_manual_soundcheck' ||
  'listen_take' ||
  'play' => 'Playback did not start. Try again.',
  'return_live' ||
  'return_manual_live' ||
  'stop_manual_output' => 'The live inputs are not confirmed. Try again.',
  'rebind_recovery' =>
    'The inputs are not checked. Connect the mixer that played.',
  'accept_current_routing' =>
    'The inputs are not as before playback. Set them back first.',
  'import_take' => 'The take was not imported. Try again.',
  'export_take' => 'The take was not exported. Try again.',
  'delete_take' => 'The take was not deleted. Try again.',
  'rename_take' => 'The take was not renamed. Try again.',
  'annotate' => 'The marker was not added. Try again.',
  'rename_marker' => 'The marker was not renamed. Try again.',
  'move_marker' => 'The marker was not moved. Try again.',
  'delete_marker' => 'The marker was not deleted. Try again.',
  'restore_marker' => 'The marker did not come back. Try again.',
  'recover_take' => 'The take was not recovered. Try again.',
  'set_take_gain' => 'The gain was not changed. Try again.',
  'select_device' => 'That interface was not selected. Try again.',
  'set_recordings_folder' => 'That folder cannot be used. Choose another.',
  'set_capture_channel_names' => 'The names were not saved. Try again.',
  _ => 'That did not work. Try again.',
};

const _reasons = [
  (['unknown action'], recorderOutdated),
  (['no space left', 'os error 28)', 'os error 112)', 'disk full'], _full),
  (
    [
      'permission denied',
      'access is denied',
      'os error 13)',
      'read-only file system',
    ],
    'OpenFader may not write to that folder. Choose another.',
  ),
  (
    [
      'capture active',
      'capture already recording',
      'recording active',
      'stop recording',
      'stop transport',
      'stop capture',
      'stop playback',
      'transport active',
      'capture is active',
    ],
    'Stop recording, playback and monitoring first.',
  ),
  (['monitor starting'], 'Monitoring is starting. Try again in a moment.'),
  (
    ['transition active', 'operation pending', 'operation still active'],
    'Playback is starting or stopping. Try again in a moment.',
  ),
  (
    ['return to live before', 'routing recovery'],
    'Bring back the live inputs first.',
  ),
  (
    ['select an interface', 'select a device', 'selected device and take_id'],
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
    'The interface is not connected. Connect it or choose another.',
  ),
  (['ambiguous audio interface'], 'Two interfaces look the same. Unplug one.'),
  (
    ['rate differs from take', 'at take rate'],
    'The interface does not run at the sample rate of the take.',
  ),
  (
    ['select the interface again'],
    'The interface changed its setup. Tap Refresh, then choose it again.',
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
    ['unsupported wav pcm'],
    'Only WAV files with 16, 24 or 32-bit PCM can be imported.',
  ),
  (
    ['riff', 'rf64', 'wav '],
    'That file is not a complete WAV file.',
  ),
  (
    ['outputs must be unique', 'channels must be unique'],
    'Give each track an output of its own.',
  ),
  (['channel count'], 'A take holds 1 to 64 tracks.'),
  (['transfer cancelled'], transferCancelled),
  (['cancelled'], 'Stopped before it started.'),
];

const _full = 'The disk of the recorder computer is full. Make room on it.';

/// When the app is newer than the recorder that it controls.
const recorderOutdated =
    'Update OpenFader on the recorder computer, then reopen it there.';
