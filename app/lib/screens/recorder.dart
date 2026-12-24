import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart' show Clipboard, ClipboardData;

import '../core/file_dialog.dart';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../widgets/inline_feedback.dart';

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:crypto/crypto.dart' show sha256;
import 'package:file_picker/file_picker.dart';
import 'package:path/path.dart' as path;
import 'package:shared_preferences/shared_preferences.dart';

import '../core/native_library.dart';
import '../core/native_library_policy.dart';
import '../core/native_library_store.dart';
import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../core/remote_access.dart';

import '../ui/console.dart';
import '../widgets/remote_client_access.dart';
import '../mixer/components/stop_inserts.dart' show insertsStopped;
import 'recorder_arrangement.dart';
import 'recorder_header.dart';
import 'recorder_keys.dart';
import 'recorder_monitor.dart';
import 'recorder_setup.dart';
import 'recorder_takes.dart';
import 'recorder_undo.dart';

export 'recorder_undo.dart';

part 'recorder_snapshot.dart';

/// What of a take is exported: the marked part, all of it, or all of it with a
/// new file at each marker.
enum _ExportPart { marked, whole, split }

/// A place in a take, such as the start of a song. The [label] can be empty.
class RecorderMarker {
  const RecorderMarker({
    required this.id,
    required this.frame,
    required this.label,
  });
  final String id, label;
  final int frame;
}

/// The parts of an import or export that this app copies itself. They go on
/// when the page is left.
class RecorderCopy extends ChangeNotifier {
  bool _running = false, _stopped = false, _closed = false;
  String? _label;
  (String, bool)? _result;

  bool get running => _running;

  /// Whether the user cancelled it.
  bool get stopped => _stopped;

  /// Whether the app no longer follows the recorder.
  bool get closed => _closed;
  String? get label => _label;

  void begin(String label) {
    _running = true;
    _stopped = false;
    _result = null;
    show(label);
  }

  void show(String label) {
    _label = label;
    _changed();
  }

  void stop() {
    _stopped = true;
    _changed();
  }

  void end() {
    _running = _stopped = false;
    _label = null;
    _changed();
  }

  /// Keeps how it ended for the next page that is opened.
  void tell(String text, {required bool problem}) {
    _result = (text, problem);
    _changed();
  }

  /// How a copy ended after its page was left, once.
  (String, bool)? takeResult() {
    final result = _result;
    _result = null;
    return result;
  }

  void _changed() {
    if (!_closed) notifyListeners();
  }

  @override
  void dispose() {
    _closed = true;
    super.dispose();
  }
}

/// Recorder data and commands are supplied by the shell's host adapter.
abstract class RecorderStore extends ChangeNotifier {
  bool get canAdminRemote;

  /// Whether the user of this computer may choose who joins it.
  bool get canShareMixer;
  bool get canOperate;
  Object? get automaticOwner;
  int get playbackEpoch;
  Map<String, dynamic> get remoteStatus;
  List<String> get remoteClients;
  RemoteAccessView? get remoteAccess;
  Future<void> setRemoteAccess(RemoteAccessEdit edit);
  String? get remoteError;
  bool get remotePending;
  Future<void> remoteAction(String action, [String? value]);
  bool get connected;
  bool get pending;

  /// Whether a recording that was asked for takes long to begin.
  bool get startIsSlow;
  String? get error;
  String? get recordingAccessHint => null;

  /// The computer that records and plays, when it is not this one.
  String? get recorderComputer => null;

  /// The part of a take that was marked, as its first frame and the one after
  /// its last. It repeats while the take plays, and is kept until the app quits.
  final Map<String, (int, int)> ranges = {};

  /// Takes whose marked part does not repeat now.
  final Set<String> rangesOff = {};

  /// The frame that a take which is not loaded will play from, where that is
  /// not its start. Forgotten once it is loaded: the recorder has it then.
  final Map<String, int> places = {};

  /// Whether the recorder keeps markers.
  bool get hasMarkers => state['markers'] is Map;

  /// Of a take, in order, as they were read last.
  List<RecorderMarker> markersOf(String? takeId);

  /// Reads them if the recorder tells of a change.
  Future<void> readMarkers(String takeId);

  /// What to say once about markers that could not be read. Null when there is
  /// nothing, or it was said before.
  String? takeMarkerNotice() => null;

  /// Adds, renames, moves or deletes one, beside whatever else the recorder
  /// does. Null when it is done, and why not otherwise. It is kept in [undo]
  /// unless it [undoes] something itself, which it only does while the marker is
  /// as that change left it.
  Future<String?> changeMarkers(
    String action,
    Map<String, dynamic> args, {
    RecorderMarkerUndo? undoes,
  });

  /// The changes of markers and loops here that can be taken back.
  final undo = RecorderUndoSteps();
  Map<String, dynamic> get state;

  /// Fires when only levels and positions in [state] moved. The store itself
  /// stays quiet then, so a widget that shows one of them listens to this.
  Listenable get live;
  List<Map<String, dynamic>> get devices;
  List<Map<String, dynamic>> get takes;

  /// The takes that were seen on a disk that is not connected now.
  List<Map<String, dynamic>> get takesAway;
  Map<int, String> get channelNames;
  Future<void> command(String action, [Map<String, dynamic> args = const {}]);

  /// The import or export that this app is busy with.
  final copy = RecorderCopy();

  /// Copies a take into or out of the recordings, which can take minutes. The
  /// recorder goes on meanwhile and tells how far it is in `state['transfer']`.
  /// Null when it is done, and why not otherwise.
  Future<String?> transferTake(String action, Map<String, dynamic> args);

  /// What is not as expected in the last one that is done.
  String? get transferNote;

  /// Ends the running transfer, which then says [transferCancelled]. False when
  /// the recorder could not be told.
  Future<bool> cancelTransfer();

  /// Waits for what was asked for just before, such as another position. False
  /// when that takes too long. A [command] sent before is not carried out.
  Future<bool> whenFree() async {
    final waited = Stopwatch()..start();
    const limit = Duration(seconds: 2);
    // Each answer can be followed by the next thing that was asked for.
    while (pending && waited.elapsed < limit) {
      final free = Completer<void>();
      void look() {
        if (!pending && !free.isCompleted) free.complete();
      }

      addListener(look);
      await free.future.timeout(limit - waited.elapsed, onTimeout: () {});
      removeListener(look);
    }
    return !pending;
  }

  /// Asks the host for live input levels in `state['live_peaks']` while a
  /// setup view shows them. Best effort: never sets [error] or [pending].
  void setInputMeter(bool wanted);
  Future<bool> quitHost();
  Future<bool> refreshDevices();

  /// Reads how the recorder is now.
  Future<bool> refresh();

  /// The extrema between two frames. `channels` holds a [Float32List] for each
  /// one, with the lowest and highest value of each step in turn.
  Future<Map<String, dynamic>> waveform(
    String takeId,
    int start,
    int end,
    int buckets,
  );
}

/// What to say while there is nothing to record from, and nothing recorded.
const noRecorderInterface = 'No interface found. Connect one to the computer.';
const noRecorderComputer =
    'No connection to the recorder computer. Check that it is on.';

/// Why nothing answers: on the computer that records it is no connection.
String recorderGone(RecorderStore store) => store.recorderComputer == null
    ? 'The recorder does not answer. Reopen OpenFader.'
    : noRecorderComputer;

/// What helps against gaps in the sound.
String dropoutsHelp(RecorderStore store) => store.recorderComputer == null
    ? 'Close other programs, or raise the buffer size of the interface.'
    : 'On the recorder computer, close programs or raise the buffer.';
const recorderViewOnly = 'View only. Access is given on the recorder computer.';
const monitoringStopped = 'Monitoring stopped. Start it again.';
const recorderWaits = 'Waiting for the recorder…';
const recorderStillBusy = 'The recorder is busy. Try again.';
const _transferRuns = 'Wait for the import or export to finish.';

/// Why nothing can be changed in the recorder now, or null.
String? recorderBusy(RecorderStore store) {
  final s = store.state;
  final mode = '${s['input_mode']}';
  return !store.connected
      ? recorderGone(store)
      : s['available'] != true
      ? recorderReason(s['unavailable_reason']) ??
            (store.recorderComputer == null
                ? 'The recorder does not run. Reopen OpenFader.'
                : 'The recorder does not run. Reopen OpenFader on its computer.')
      : s['transport'] == 'recording'
      ? 'Stop recording first.'
      : s['listening'] == true
      ? 'Close playback first.'
      : mode == 'soundcheck'
      ? 'End the soundcheck first.'
      : mode != 'live'
      ? 'Bring back the live inputs first.'
      : !store.canOperate
      ? recorderViewOnly
      : store.pending || s['transport'] != 'stopped'
      ? recorderWaits
      : null;
}

/// Why nothing can be recorded now, or null. That a recording runs is no reason.
/// Without [interface] the list of interfaces, which can be old, does not count.
String? recordUnavailable(
  RecorderStore store, {
  bool starting = false,
  bool interfaceChanged = false,
  bool interface = true,
}) {
  final s = store.state;
  final mode = '${s['input_mode'] ?? 'live'}';
  final caps = s['capabilities'];
  final device = store.devices
      .where((d) => d['id'] == s['selected_device_id'])
      .firstOrNull;
  return !store.connected
      ? recorderGone(store)
      : !store.canOperate
      ? recorderViewOnly
      : s['available'] != true
      ? recorderBusy(store) ?? recorderWaits
      : mode.toLowerCase().contains('recovery')
      ? 'Bring back the live inputs first.'
      : mode == 'soundcheck'
      ? recorderBusy(store) ?? recorderWaits
      : starting
      ? 'Starting…'
      : store.pending
      ? recorderWaits
      : s['transport'] == 'recording'
      ? null
      : caps is! Map || caps['recording'] != true
      ? recorderReason(s['recording_reason']) ??
            'Recording is not possible. Check the interface.'
      : store.recordingAccessHint ??
            (interfaceChanged
                ? 'The interface changed. Tap New take in More again.'
                : !interface
                ? null
                : device == null
                ? recorderReason(s['device_restore_reason']) ??
                      (store.devices.isEmpty
                          ? noRecorderInterface
                          : 'Choose an audio interface first.')
                : (device['input_channels'] as num? ?? 0) <= 0
                ? 'This interface has no inputs. Choose another.'
                : null);
}

String newTakeId() => 'take-${DateTime.now().toUtc().microsecondsSinceEpoch}';

/// Adds a marker to a take: while it is recorded at this moment, and otherwise
/// at the play position, or [at] another one that a page shows. What went wrong
/// comes back.
Future<String?> addRecorderMarker(
  RecorderStore store,
  String takeId, [
  double? at,
]) async {
  final s = store.state;
  if (s['transport'] == 'recording') {
    return store.changeMarkers('annotate', {'take_id': takeId, 'label': ''});
  }
  final loaded =
      s['input_mode'] == 'soundcheck' && s['selected_take_id'] == takeId;
  final position = at ?? (loaded ? s['position_frames'] as num? : null) ?? 0;
  // The place after the last sound belongs to the take, but holds nothing.
  final frames = store.takes
      .where((take) => take['id'] == takeId)
      .firstOrNull?['duration_frames'];
  final frame = frames is num && frames > 0
      ? position.round().clamp(0, frames.toInt() - 1)
      : position.round();
  // A second tap adds nothing in the same place.
  if (store.markersOf(takeId).any((marker) => marker.frame == frame)) {
    return null;
  }
  return store.changeMarkers('annotate', {
    'take_id': takeId,
    'label': '',
    'frame': frame,
  });
}

/// The marker after or before the frame [now]. Just after a marker the one
/// before it is meant, not that one again.
RecorderMarker? markerBeside(
  List<RecorderMarker> markers,
  double now,
  double rate, {
  required bool next,
}) {
  final here = rate / 20;
  var to = next
      ? markers.indexWhere((marker) => marker.frame > now + here)
      : markers.lastIndexWhere((marker) => marker.frame < now - here);
  if (!next &&
      to >= 0 &&
      now - markers[to].frame < rate &&
      !markers.any((marker) => (marker.frame - now).abs() <= here)) {
    to--;
  }
  return to < 0 ? null : markers[to];
}

const noRecorderTakes = 'No takes yet. Each recording is a take.';

String? _inputWarning(Object? value) {
  if (value is! Map) return null;
  return switch (value['kind']) {
    'no_frames' => 'No sound arrives from the interface. Check its cable.',
    'digital_zero' =>
      'All inputs are silent. Check what the mixer sends to the interface.',
    'low_level' => 'All inputs are very quiet. Check the gain.',
    _ => null,
  };
}

// Host supplies state.channels and take.channels (or manifest.channels), 1..64.
// Optional channel_names is ordered; soundcheck_reason explains unavailable VSC.
int recorderChannelCount(dynamic value) {
  if (value is Map) {
    return recorderChannelCount(value['channels'] ?? value['manifest']);
  }
  if (value is List) return value.length.clamp(0, 64);
  if (value is num &&
      value == value.roundToDouble() &&
      value >= 1 &&
      value <= 64) {
    return value.toInt();
  }
  return 0;
}

/// What the interface delivered, from the host's `capture_sample_format` of a
/// running recording or a take. Null where nobody noted it.
String? recorderBits(dynamic format) => switch (format) {
  'I8' || 'U8' => '8-bit',
  'I16' || 'U16' => '16-bit',
  // The file holds 24 bits of the larger ones.
  String() => '24-bit',
  _ => null,
};

/// A name that no take has yet, also after some were deleted.
String nextTakeName(List<Map<String, dynamic>> takes) {
  var last = takes.length;
  for (final take in takes) {
    final match = RegExp(r'^Take (\d{1,9})$').firstMatch('${take['name']}');
    if (match != null) last = max(last, int.parse(match[1]!));
  }
  return 'Take ${last + 1}';
}

Map<int, String> recorderChannelNames(Map source) {
  final manifest = source['manifest'];
  final names =
      source['channel_names'] ??
      (manifest is Map ? manifest['channel_names'] : null);
  final channels =
      source['channels'] ?? (manifest is Map ? manifest['channels'] : null);
  final list = names is List
      ? names
      : channels is List
      ? channels
      : null;
  return {
    // A connected network mixer's strips do not establish the audio interface's
    // USB send mapping. Only names carried by this capture/take are authoritative.
    if (list != null)
      for (var i = 0; i < list.length && i < 64; i++)
        if (list[i] is String && (list[i] as String).trim().isNotEmpty)
          i: list[i] as String
        else if (list[i] is Map &&
            list[i]['name'] is String &&
            (list[i]['name'] as String).trim().isNotEmpty)
          i: list[i]['name'] as String,
  };
}

/// Track-to-destination mapping; conflicts are shown on the affected rows.
class _TrackMappingDialog extends StatefulWidget {
  const _TrackMappingDialog({
    required this.title,
    required this.trackNames,
    required this.options,
    required this.mapping,
    required this.confirmLabel,
    required this.destination,
    this.header = const [],
    this.confirmation,
  });

  final String title, confirmLabel;

  /// Singular noun for a mapping target, such as "output".
  final String destination;
  final List<Widget> header;
  final String? confirmation;
  final Map<int, String> trackNames;
  final List<(int, String)> options;
  final List<int?> mapping;

  @override
  State<_TrackMappingDialog> createState() => _TrackMappingDialogState();
}

class _TrackMappingDialogState extends State<_TrackMappingDialog> {
  late final _mapping = List<int?>.of(widget.mapping);
  late final _options = [(-1, 'None'), ...widget.options];
  bool _submitted = false;

  static String _article(String word) => 'an $word';

  String _track(int track) => widget.trackNames[track] == null
      ? 'Track ${track + 1}'
      : '${track + 1}, ${widget.trackNames[track]}';

  String _option(int value) =>
      _options.where((o) => o.$1 == value).firstOrNull?.$2 ?? '$value';

  @override
  Widget build(BuildContext context) {
    final assigned = _mapping.whereType<int>().toList();
    final shared = <int, List<int>>{};
    for (var track = 0; track < _mapping.length; track++) {
      final value = _mapping[track];
      if (value != null) (shared[value] ??= []).add(track);
    }
    shared.removeWhere((_, tracks) => tracks.length < 2);
    final conflicts = shared.values.fold(0, (n, tracks) => n + tracks.length);
    final error = assigned.isEmpty
        ? 'Choose ${_article(widget.destination)} for at least one track.'
        : conflicts > 0
        ? 'Give each track its own ${widget.destination}.'
        : null;
    return ConsoleDialog(
      title: widget.title,
      content: SizedBox(
        width: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final (index, line) in widget.header.indexed) ...[
              if (index > 0) const SizedBox(height: AppDesign.spaceXs),
              line,
            ],
            if (widget.header.isNotEmpty)
              const SizedBox(height: AppDesign.spaceMd),
            Text.rich(
              TextSpan(
                text: '${assigned.length} of ${_mapping.length} tracks play',
                children: [
                  if (conflicts > 0)
                    TextSpan(
                      text:
                          ', $conflicts share ${_article(widget.destination)}',
                      style: TextStyle(
                        color: consoleTextColor(
                          context,
                          ConsoleTextTone.warning,
                        ),
                      ),
                    ),
                ],
              ),
              style: consoleTextStyle(
                context,
                ConsoleTextRole.controlLabel,
              ).copyWith(fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: AppDesign.spaceSm),
            for (var track = 0; track < _mapping.length; track++)
              Padding(
                padding: const EdgeInsets.only(bottom: AppDesign.spaceXs),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: ConsoleText(
                            _track(track),
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        const SizedBox(width: AppDesign.spaceSm),
                        Expanded(
                          child: ConsoleSelect<int>(
                            label: '${_track(track)}, ${widget.destination}',
                            value: _mapping[track] ?? -1,
                            options: _options,
                            onChanged: (value) => setState(
                              () => _mapping[track] = value < 0 ? null : value,
                            ),
                          ),
                        ),
                      ],
                    ),
                    if (shared[_mapping[track]] case final tracks?)
                      Semantics(
                        liveRegion: true,
                        child: ConsoleText(
                          '${_option(_mapping[track]!)} is also used by '
                          '${tracks.where((t) => t != track).map(_track).join(', ')}',
                          role: ConsoleTextRole.caption,
                          tone: ConsoleTextTone.warning,
                        ),
                      ),
                  ],
                ),
              ),
            if (_submitted && error != null)
              Semantics(
                liveRegion: true,
                child: ConsoleText(
                  error,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.warning,
                ),
              ),
            if (widget.confirmation case final text?) ...[
              const SizedBox(height: AppDesign.spaceSm),
              ConsoleText(text, weight: FontWeight.w600),
            ],
          ],
        ),
      ),
      actions: consoleDialogActions(
        context,
        confirmLabel: widget.confirmLabel,
        onConfirm: () {
          if (error == null) {
            Navigator.pop(context, List<int?>.of(_mapping));
          } else {
            setState(() => _submitted = true);
          }
        },
      ),
    );
  }
}

/// Parses seconds, m:ss(.fff) or h:mm:ss(.fff); null when the text is not a time.
double? _parseTime(String value) {
  final parts = value.trim().split(':');
  if (parts.length == 1) {
    final seconds = double.tryParse(parts[0]);
    return seconds != null && seconds.isFinite ? seconds : null;
  }
  final whole = parts.sublist(0, parts.length - 1);
  if (whole.length > 2 ||
      whole.any((part) => !RegExp(r'^\d+$').hasMatch(part))) {
    return null;
  }
  final minutes = int.tryParse(whole.last);
  final hours = whole.length == 2 ? int.tryParse(whole.first) : 0;
  final seconds = double.tryParse(parts.last);
  if (minutes == null ||
      hours == null ||
      whole.length == 2 && minutes >= 60 ||
      seconds == null ||
      seconds < 0 ||
      seconds >= 60) {
    return null;
  }
  return (hours * 60 + minutes) * 60 + seconds;
}

/// Formats seconds as m:ss with up to [decimals] fractional digits.
String _formatTime(double seconds, {int decimals = 2}) {
  final scale = pow(10, decimals).toInt();
  final units = (seconds * scale).round();
  final minutes = units ~/ (60 * scale);
  final rest = units - minutes * 60 * scale;
  final fraction = (rest % scale)
      .toString()
      .padLeft(decimals, '0')
      .replaceFirst(RegExp(r'0+$'), '');
  return '$minutes:${(rest ~/ scale).toString().padLeft(2, '0')}'
      '${fraction.isEmpty ? '' : '.$fraction'}';
}

Future<Object?> _readJsonPref(String key) async {
  final prefs = await SharedPreferences.getInstance();
  return jsonDecode(prefs.getString(key) ?? '{}');
}

/// Throws when the platform store rejects the write.
Future<void> _writeJsonPref(String key, Object value) async {
  final prefs = await SharedPreferences.getInstance();
  if (!await prefs.setString(key, jsonEncode(value))) {
    throw StateError('Could not save the setting');
  }
}

const _timeFormatHint = 'Use seconds or m:ss, for example 0:12.5.';

class _GoToTimeDialog extends StatefulWidget {
  const _GoToTimeDialog({required this.duration, required this.rate});
  final double duration;
  final double rate;
  @override
  State<_GoToTimeDialog> createState() => _GoToTimeDialogState();
}

class _GoToTimeDialogState extends State<_GoToTimeDialog> {
  final controller = TextEditingController();
  String? error;
  @override
  void dispose() {
    controller.dispose();
    super.dispose();
  }

  String get _length => _formatTime(widget.duration / widget.rate);

  void submit() {
    final seconds = _parseTime(controller.text);
    if (seconds == null) {
      setState(() => error = _timeFormatHint);
      return;
    }
    if (seconds < 0 || seconds * widget.rate > widget.duration) {
      setState(() => error = 'Enter a time from 0:00 to $_length.');
      return;
    }
    Navigator.pop(context, (seconds * widget.rate).round());
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return ConsoleDialog(
      title: 'Go to time',
      content: SizedBox(
        width: 280,
        child: TextField(
          controller: controller,
          autofocus: true,
          style: TextStyle(color: p.text),
          decoration: InputDecoration(
            labelText: 'Position',
            hintText: 'm:ss or seconds',
            helperText: 'Take length $_length',
            errorText: error,
            errorMaxLines: 2,
          ),
          onChanged: (_) {
            if (error != null) setState(() => error = null);
          },
          onSubmitted: (_) => submit(),
        ),
      ),
      actions: consoleDialogActions(
        context,
        confirmLabel: 'Go',
        onConfirm: submit,
      ),
    );
  }
}

class _LoopDialog extends StatefulWidget {
  const _LoopDialog({
    required this.frames,
    required this.rate,
    this.start,
    this.end,
  });
  final int frames;
  final double rate;
  final int? start, end;
  @override
  State<_LoopDialog> createState() => _LoopDialogState();
}

class _LoopDialogState extends State<_LoopDialog> {
  late final TextEditingController start, end;
  late final String _initialStart, _initialEnd;
  String? startError, endError;
  @override
  void initState() {
    super.initState();
    _initialStart = _formatTime((widget.start ?? 0) / widget.rate, decimals: 3);
    _initialEnd = _formatTime(
      (widget.end ?? widget.frames) / widget.rate,
      decimals: 3,
    );
    start = TextEditingController(text: _initialStart);
    end = TextEditingController(text: _initialEnd);
  }

  @override
  void dispose() {
    start.dispose();
    end.dispose();
    super.dispose();
  }

  String get _length => _formatTime(widget.frames / widget.rate);

  /// Unedited fields keep their exact frame; edited ones are parsed.
  int? _frame(TextEditingController field, String initial, int? exact) {
    if (field.text.trim() == initial && exact != null) return exact;
    final seconds = _parseTime(field.text);
    return seconds == null ? null : (seconds * widget.rate).round();
  }

  void submit() {
    final a = _frame(start, _initialStart, widget.start ?? 0);
    final b = _frame(end, _initialEnd, widget.end ?? widget.frames);
    String? range(int? frame) => frame == null
        ? _timeFormatHint
        : frame < 0 || frame > widget.frames
        ? 'Enter a time from 0:00 to $_length.'
        : null;
    var startMessage = range(a), endMessage = range(b);
    if (startMessage == null && endMessage == null && a! >= b!) {
      endMessage = 'End must be after the start.';
    }
    if (startMessage != null || endMessage != null) {
      setState(() {
        startError = startMessage;
        endError = endMessage;
      });
      return;
    }
    Navigator.pop(context, [a!, b!]);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    InputDecoration field(String label, String? error) => InputDecoration(
      labelText: label,
      hintText: 'm:ss or seconds',
      errorText: error,
      errorMaxLines: 2,
    );
    return ConsoleDialog(
      title: 'Loop range',
      content: SizedBox(
        width: 280,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ConsoleText(
              'Take length $_length',
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
            const SizedBox(height: AppDesign.spaceMd),
            TextField(
              controller: start,
              autofocus: true,
              style: TextStyle(color: p.text),
              decoration: field('Start', startError),
              onChanged: (_) {
                if (startError != null) setState(() => startError = null);
              },
              onSubmitted: (_) => submit(),
            ),
            const SizedBox(height: AppDesign.spaceSm),
            TextField(
              controller: end,
              style: TextStyle(color: p.text),
              decoration: field('End', endError),
              onChanged: (_) {
                if (endError != null) setState(() => endError = null);
              },
              onSubmitted: (_) => submit(),
            ),
          ],
        ),
      ),
      actions: consoleDialogActions(
        context,
        confirmLabel: 'Set loop',
        onConfirm: submit,
      ),
    );
  }
}

/// Tells every running copy of the app that files in the folder [transfers] are
/// in use, until the result is closed or this program ends. With [alone] it is
/// null while another one uses them. Null too where files cannot be locked.
Future<RandomAccessFile?> holdTransfers(
  String transfers, {
  bool alone = false,
}) async {
  RandomAccessFile? file;
  try {
    // Beside the folder, which holds nothing but the transfers.
    file = await File(path.join(path.dirname(transfers), 'transfers.lock'))
        .open(mode: FileMode.append);
    return await file.lock(
      alone ? FileLock.exclusive : FileLock.blockingShared,
    );
  } on FileSystemException {
    await file?.close();
    return null;
  }
}

/// Ends a copy that this app makes itself.
class _TransferStopped implements Exception {
  const _TransferStopped();
}

/// What the recorder showed last. It stays while other pages are open.
class RecorderPlace extends ChangeNotifier {
  bool playback = false;

  /// Shows the plugins of the take, or of the inputs, in place of the tracks.
  bool get plugins => _plugins;
  bool _plugins = false;
  set plugins(bool on) {
    if (on == _plugins) return;
    _plugins = on;
    notifyListeners();
  }

  /// They really are on screen, not only asked for.
  bool pluginsShown = false;
  final pluginPlace = PluginPlace();

  /// One step back inside the recorder. False where only leaving it is left.
  bool back() {
    if (!pluginsShown) return false;
    if (!pluginPlace.back()) plugins = false;
    return true;
  }

  @override
  void dispose() {
    pluginPlace.dispose();
    super.dispose();
  }
}

class RecorderPage extends StatefulWidget {
  const RecorderPage({
    super.key,
    required this.place,
    required this.store,
    required this.nativeStore,
    required this.onMixer,
    required this.mixerName,
    this.mixerTrouble,
    this.plugins,
    this.insertStop,
  });
  final RecorderPlace place;
  /// Whether the way to stop live inserts has a place beside the other keys.
  /// Large text needs that place for the other keys.
  static bool hasStopKey(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    return !AppDesign.landscapePhone(size) &&
        size.width >=
            MediaQuery.textScalerOf(context).scale(AppDesign.phoneBreakpoint);
  }

  /// Null where this device has no plugin screens.
  final PluginAccess? plugins;
  final InsertStop? insertStop;
  final VoidCallback onMixer;
  final String mixerName;

  /// Why nothing is known of the mixer now, in a few words.
  final String? mixerTrouble;
  final RecorderStore store;
  final NativeLibraryStore nativeStore;

  @override
  State<RecorderPage> createState() => _RecorderPageState();
}

class _RecorderPageState extends State<RecorderPage> {
  final _feedback = InlineFeedbackController();
  final _problem = InlineFeedbackController();
  String? _capturePreviewId;
  RecorderStore get store => widget.store;
  String? _draftId, _draftName, _draftDeviceId;
  bool _startingRecord = false, _stoppingRecord = false;
  String? _startingId;
  bool _cancelledStart = false;
  String? _previewTakeId;
  bool _startingPlay = false;
  bool _enlargeWaveforms = false;
  int _fitTimelineRequest = 0, _followTimelineRequest = 0;

  RecorderTakeGain? _gainOf(Map<String, dynamic>? take) {
    if (take == null || take['complete'] != true) return null;
    final manifest = take['manifest'];
    final s = store.state;
    return RecorderTakeGain(
      takeId: take['id'] as String,
      db: manifest is Map ? manifest['audio_gain_db'] as num? ?? 0 : 0,
      onAdjust:
          store.connected &&
              s['input_mode'] == 'live' &&
              s['transport'] == 'stopped' &&
              !store.pending &&
              !_transferBusy
          ? () => _adjustGain(take)
          : null,
    );
  }

  /// Raises or lowers the selected take's playback and WAV export gain. The
  /// raw recording is unchanged; high gain can clip.
  Future<void> _adjustGain(Map<String, dynamic> take) async {
    final gain = await showConsoleSelection<double>(
      context,
      title: 'Take gain',
      message: 'For playback and export. The recording itself stays as it is.',
      options: [
        for (final db in [-24, -12, -6, 0, 6, 12, 18, 24, 30, 36])
          ConsoleSelectionOption(
            label: '${db > 0 ? '+' : ''}$db dB',
            detail: db > 0 ? 'Loud places can distort.' : null,
            value: db.toDouble(),
          ),
      ],
    );
    if (!mounted || gain == null) return;
    await _send('set_take_gain', {
      'take_id': take['id'],
      'gain_db': gain,
    });
  }

  /// Record and Playback share the arrangement with their own transport controls.
  bool get _playbackView => widget.place.playback;
  set _playbackView(bool on) => widget.place.playback = on;

  /// The keys while the plugins are shown.
  late final RecorderKeys _pluginKeys;

  void _openPlugins([int? track]) {
    final place = widget.place.pluginPlace;
    track == null ? place.opened.value = false : place.open(track);
    widget.place.plugins = true;
  }

  void _onPluginKey(RecorderAction action, {required bool fine}) {
    switch (action) {
      case RecorderAction.playPause:
        _pauseOrResume();
      case RecorderAction.trackUp:
        widget.place.pluginPlace.step?.call(-1);
      case RecorderAction.trackDown:
        widget.place.pluginPlace.step?.call(1);
      case RecorderAction.plugins:
        widget.place.plugins = false;
      case RecorderAction.undo:
        unawaited(widget.plugins?.undo(context));
      case RecorderAction.redo:
        unawaited(widget.plugins?.redo(context));
      default:
    }
  }

  Map<String, dynamic> _snapshotLinks = {};
  late final Future<bool> _linksLoaded, _namesLoaded;
  bool _editingLink = false;
  Map<String, String> _importNames = {};
  static const _snapshotKey = 'recorder.native_snapshot_links.v1';
  static const _importNamesKey = 'recorder.import_names.v1';
  static const _manualMappingKey = 'recorder.manual_mapping.v1';

  @override
  void initState() {
    super.initState();
    store.addListener(_observeCapture);
    store.copy.addListener(_copyMoved);
    _linksLoaded = _loadSnapshotLinks();
    _namesLoaded = _loadImportNames();
    _showCopyResult();
    _pluginKeys = RecorderKeys(
      allowed: () =>
          mounted &&
          widget.place.pluginsShown &&
          ModalRoute.of(context)?.isCurrent != false,
      onAction: _onPluginKey,
    );
  }

  void _copyMoved() {
    if (!mounted) return;
    setState(() {});
    if (_showCopyResult()) unawaited(_loadImportNames());
  }

  /// A copy that ended while no page was open, or the one before this.
  bool _showCopyResult() {
    final result = store.copy.takeResult();
    if (result == null) return false;
    final (text, problem) = result;
    problem ? _fail(text) : _snapshotMessage(text);
    return true;
  }

  /// Tells how an import or export ended, on the next page if this one was
  /// left.
  void _tellCopy(String text, {bool problem = false}) {
    if (!mounted) {
      store.copy.tell(text, problem: problem);
    } else {
      problem ? _fail(text) : _snapshotMessage(text);
    }
  }

  void _observeCapture() {
    if (!mounted) return;
    if (store.takeMarkerNotice() case final notice?) {
      showConsoleNotice(context, ConsoleNotice(notice, problem: true));
    }
    final id = _draftId;
    if (!mounted || id == null) return;
    if (store.state['selected_take_id'] == id || _takeAvailable(id)) {
      setState(() {
        _previewTakeId = id;
        _draftId = _draftName = _draftDeviceId = null;
      });
    }
  }

  @override
  void dispose() {
    store.removeListener(_observeCapture);
    store.copy.removeListener(_copyMoved);
    _pluginKeys.dispose();
    widget.place.pluginsShown = false;
    _feedback.dispose();
    _problem.dispose();
    super.dispose();
  }

  Future<bool> _loadImportNames() async {
    try {
      final value = await _readJsonPref(_importNamesKey);
      if (mounted && value is Map) {
        setState(
          () => _importNames = {
            for (final entry in value.entries)
              if (entry.key is String && entry.value is String)
                entry.key as String: entry.value as String,
            ..._importNames,
          },
        );
        return true;
      }
    } catch (_) {
      _fail('Could not read imported take names on this device.');
    }
    return false;
  }

  Future<void> _selectImportedTake(
    String id,
    String source,
    String format,
  ) async {
    final name = format == 'wav'
        ? path.basenameWithoutExtension(source)
        : path.basename(path.normalize(source));
    if (mounted) {
      setState(() {
        // A recording or playback that began meanwhile stays in view.
        if (_canPrepare) {
          _previewTakeId = id;
          _draftId = _draftName = _draftDeviceId = null;
        }
        _importNames = {..._importNames, id: name};
      });
    }
    try {
      var names = _importNames;
      if (!mounted) {
        // A page opened after this one can have changed them.
        final saved = await _readJsonPref(_importNamesKey);
        names = {
          if (saved is Map)
            for (final entry in saved.entries)
              if (entry.key is String && entry.value is String)
                entry.key as String: entry.value as String,
          id: name,
        };
      }
      await _writeJsonPref(_importNamesKey, names);
      _tellCopy('Imported "$name". Ready to play.');
    } catch (_) {
      _tellCopy(
        'Take imported. Its name could not be saved on this device.',
        problem: true,
      );
    }
  }

  Future<bool> _loadSnapshotLinks() async {
    try {
      final value = await _readJsonPref(_snapshotKey);
      if (mounted && value is Map) {
        setState(() => _snapshotLinks = Map<String, dynamic>.from(value));
        return true;
      }
    } catch (_) {
      _fail('Could not read snapshot links on this device.');
    }
    return false;
  }

  void _snapshotMessage(String text) {
    if (mounted) {
      _problem.clear();
      _feedback.show(text);
    }
  }

  /// Shows a failure beside the transport, where the action started.
  void _fail(String text) {
    if (mounted) {
      _feedback.clear();
      _problem.show(text);
    }
  }

  bool _takeAvailable(String id) =>
      store.takes.any((t) => t['id'] == id && t['complete'] == true);

  Future<void> _editSnapshot(String takeId, {bool remove = false}) async {
    if (_startingPlay || _editingLink) return;
    setState(() => _editingLink = true);
    try {
      if (!await _linksLoaded || !mounted) return;
      final updated = Map<String, dynamic>.from(_snapshotLinks);
      if (remove) {
        updated.remove(takeId);
      } else {
        final picked = await _pickSnapshot(takeId);
        if (!mounted || picked == null || !picked.current()) return;
        updated[takeId] = picked.link;
      }
      await _writeJsonPref(_snapshotKey, updated);
      if (mounted) setState(() => _snapshotLinks = updated);
    } catch (_) {
      _fail('Could not update this snapshot link.');
    } finally {
      if (mounted) setState(() => _editingLink = false);
    }
  }

  bool get _safeToRecall =>
      store.canOperate &&
      store.state['input_mode'] == 'live' &&
      store.state['transport'] == 'stopped' &&
      !store.pending &&
      store.connected;

  /// Recall is a separate take action; playback never recalls a snapshot.
  Future<void> _recallLinkedSnapshot(String takeId) async {
    if (_startingPlay || _editingLink || !_safeToRecall) return;
    setState(() => _editingLink = true);
    try {
      if (await _offerSnapshotRecall(takeId) && mounted) {
        _snapshotMessage('Snapshot recalled. Check the mixer.');
      }
    } finally {
      if (mounted) setState(() => _editingLink = false);
    }
  }

  bool _openingExport = false;

  /// The copy may have been started before this page was opened.
  bool get _transferBusy =>
      store.copy.running ||
      _localTransferAvailable && store.state['transfer'] is Map;

  Future<void> _cancelTransfer() async {
    // The parts that this app copies itself look at this.
    if (store.copy.running) store.copy.stop();
    if (await store.cancelTransfer()) return;
    if (mounted && store.state['transfer'] is Map) {
      _fail('The recorder did not answer. Tap Cancel again.');
    }
  }

  String _transferText() {
    if (store.copy.stopped) return 'Cancelling…';
    final transfer = store.state['transfer'];
    if (transfer is! Map) {
      final label = store.copy.label ?? 'Copying take…';
      // [_copyTransfer] waits for this.
      return store.state['transport'] == 'stopped'
          ? label
          : store.connected
          ? '$label · Waits until the recorder stops'
          : '$label · Waits for the recorder computer';
    }
    final importing = transfer['action'] == 'import_take';
    final done = transfer['done_bytes'], total = transfer['total_bytes'];
    final share = done is num && total is num && total > 0
        ? ' ${(done * 100 / total).floor()}%'
        : '';
    if (transfer['waiting'] == true) {
      return '${importing ? 'Import' : 'Export'} paused$share';
    }
    return '${importing ? 'Importing' : 'Exporting'} take…$share';
  }

  /// Copies [source] and counts up the label, for the parts of a transfer that
  /// this app does itself.
  Future<void> _copyCounted(
    String source,
    String destination,
    String label,
  ) async {
    var total = 0, done = 0, shown = -1;
    if (await FileSystemEntity.isDirectory(source)) {
      await for (final child in Directory(
        source,
      ).list(recursive: true, followLinks: false)) {
        if (child is File) total += await child.length();
      }
    } else if (await FileSystemEntity.isFile(source)) {
      total = await File(source).length();
    }
    await _copyTransfer(source, destination, (bytes) {
      done += bytes;
      final share = total == 0 ? 0 : (done * 100 / total).floor().clamp(0, 100);
      if (share == shown) return;
      shown = share;
      store.copy.show('$label $share%');
    });
  }

  /// Puts a finished export where it belongs. On the same disk that is a new
  /// name for it. Anywhere else it is copied. Returns the place, which gets a
  /// number if something took the name of [wanted] during the export.
  Future<String> _placeExport(String staged, String wanted) async {
    final folder = path.dirname(wanted), name = path.basename(wanted);
    var destination = await _freeName(folder, name);
    try {
      switch (await FileSystemEntity.type(staged, followLinks: false)) {
        case FileSystemEntityType.file:
          await File(staged).rename(destination);
          return destination;
        case FileSystemEntityType.directory:
          await Directory(staged).rename(destination);
          return destination;
        default:
      }
    } on FileSystemException {
      // Another disk.
    }
    // It gets its name when it is whole: a stick can be pulled out before.
    final part = await _freeName(folder, '$name.part');
    await _copyCounted(staged, part, 'Saving export to destination…');
    destination = await _freeName(folder, name);
    await (await FileSystemEntity.isDirectory(part)
        ? Directory(part).rename(destination)
        : File(part).rename(destination));
    return destination;
  }

  bool get _localTransferAvailable =>
      !kIsWeb &&
      store.canAdminRemote &&
      (Platform.isMacOS || Platform.isWindows || Platform.isLinux);

  /// The place itself where a folder on the way to [value] is a link, as the
  /// home folder is on some systems.
  Future<String> _withoutLinks(String value) async {
    final place = path.absolute(value);
    var current = place;
    while (true) {
      if (await FileSystemEntity.type(current, followLinks: false) ==
          FileSystemEntityType.link) {
        return File(place).resolveSymbolicLinks();
      }
      final parent = path.dirname(current);
      if (parent == current) return place;
      current = parent;
    }
  }

  /// [name] in [folder], with a number when that is taken already.
  Future<String> _freeName(String folder, String name) async {
    final stem = path.basenameWithoutExtension(name);
    final end = path.extension(name);
    for (var n = 1; ; n++) {
      final place = path.join(folder, n == 1 ? name : '$stem $n$end');
      if (await FileSystemEntity.type(place, followLinks: false) ==
          FileSystemEntityType.notFound) {
        return place;
      }
    }
  }

  Future<void> _copyTransfer(
    String source,
    String destination,
    void Function(int bytes) copied,
  ) async {
    final type = await FileSystemEntity.type(source, followLinks: false);
    if (type == FileSystemEntityType.link ||
        type == FileSystemEntityType.notFound) {
      throw StateError(
        type == FileSystemEntityType.link
            ? 'Symbolic links cannot be transferred ($source).'
            : 'The file or folder is missing ($source).',
      );
    }
    if (await FileSystemEntity.type(destination, followLinks: false) !=
        FileSystemEntityType.notFound) {
      throw StateError('$destination already exists. Choose another folder.');
    }
    if (type == FileSystemEntityType.file) {
      final target = File(destination);
      await target.create(exclusive: true);
      try {
        final output = await target.open(mode: FileMode.writeOnly);
        try {
          await for (final part in File(source).openRead()) {
            // A recording and playback have the disk to themselves.
            while (!store.copy.closed &&
                !store.copy.stopped &&
                store.state['transport'] != 'stopped') {
              await Future<void>.delayed(const Duration(milliseconds: 200));
            }
            if (store.copy.stopped) throw const _TransferStopped();
            await output.writeFrom(part);
            copied(part.length);
          }
          // On the disk itself: a stick may be pulled out right after this.
          await output.flush();
        } finally {
          await output.close();
        }
      } catch (_) {
        await _deleteCopy(target);
        rethrow;
      }
    } else if (type == FileSystemEntityType.directory) {
      await Directory(destination).create();
      try {
        await for (final child in Directory(source).list(followLinks: false)) {
          await _copyTransfer(
            child.path,
            path.join(destination, path.basename(child.path)),
            copied,
          );
        }
      } catch (_) {
        await _deleteCopy(Directory(destination));
        rethrow;
      }
    } else {
      throw StateError('Only files and folders can be transferred ($source).');
    }
  }

  /// What ended the copy is told, not that its disk is gone as well.
  Future<void> _deleteCopy(FileSystemEntity copy) async {
    try {
      await copy.delete(recursive: true);
    } on FileSystemException catch (e) {
      debugPrint('A part of the copy remains: $e');
    }
  }

  /// When the take was recorded and its name, as a file name on any system.
  String _exportStem(String id) {
    final take = store.takes.where((take) => take['id'] == id).firstOrNull;
    final name = String.fromCharCodes(
      (take == null ? id : _takeName(take))
          .replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1f\x7f]'), '-')
          .trim()
          .runes
          .take(50),
    ).replaceAll(RegExp(r'[. ]+$'), '');
    return [
      _takeDay(id).replaceAll(':', '-'),
      name,
    ].where((part) => part.isNotEmpty).join(' ');
  }

  /// The tracks of a take that are not muted, counted from zero, and what to
  /// say when these are not all of them.
  (List<int>, String?) _heardTracks(String id) {
    final all = store.state['track_mix'];
    final mix = all is Map ? all[id] : null;
    List<Object?> of(String kind) => switch (mix is Map ? mix[kind] : null) {
      final List<Object?> tracks => tracks,
      _ => const [],
    };
    final muted = of('muted'), solo = of('solo');
    final count = recorderChannelCount(
      store.takes.where((take) => take['id'] == id).firstOrNull,
    );
    final heard = [
      for (var track = 0; track < count; track++)
        if (!muted.contains(track) && (solo.isEmpty || solo.contains(track)))
          track,
    ];
    final silent = count - heard.length;
    return (
      heard,
      silent == 0
          ? null
          : heard.isEmpty
          ? 'All tracks are muted.'
          : solo.isNotEmpty
          ? 'Only ${heard.length} soloed track${heard.length == 1 ? '' : 's'}, '
                'at equal level.'
          : 'Without $silent muted track${silent == 1 ? '' : 's'}, '
                'at equal level.',
    );
  }

  Future<void> _transferTake({required bool importing, String? takeId}) async {
    if (_transferBusy || store.pending) return;
    if (store.state['input_mode'] != 'live' ||
        store.state['transport'] != 'stopped') {
      _fail(_liveFirst);
      return;
    }
    if (!_localTransferAvailable) {
      _fail('Import and export work only on the recorder computer.');
      return;
    }
    final caps = store.state['capabilities'];
    final exportsPart =
        !importing && caps is Map && caps['export_part'] == true;
    final (heard, unheard) = exportsPart
        ? _heardTracks(takeId!)
        : (const <int>[], null);
    final marked = exportsPart ? store.ranges[takeId] : null;
    // The recorder reads them itself. This only tells whether there are any.
    final canSplit = exportsPart && caps['export_split'] == true;
    if (canSplit) {
      if (_openingExport) return;
      _openingExport = true;
      try {
        await store.readMarkers(takeId!);
      } finally {
        _openingExport = false;
      }
      if (!mounted) return;
    }
    final splits = canSplit && store.markersOf(takeId).isNotEmpty;
    var part = marked == null ? _ExportPart.whole : _ExportPart.marked;
    String? times;
    if (marked != null) {
      final take = store.takes.where((t) => t['id'] == takeId).firstOrNull;
      final rate = (take?['sample_rate'] as num?)?.toDouble() ?? 0;
      if (rate > 0) {
        times =
            '${_formatTime(marked.$1 / rate, decimals: 0)} to '
            '${_formatTime(marked.$2 / rate, decimals: 0)}';
      } else {
        part = _ExportPart.whole;
      }
    }
    // The host says it of a take whose sound alone is not all.
    final more =
        !importing &&
        store.takes.any((t) => t['id'] == takeId && t['more'] == true);
    // What was heard with plugins is saved as it was recorded.
    final dry =
        takeId != null &&
            widget.plugins?.overview.value
                    .marksOf(PluginScope.recording(takeId))
                    .isNotEmpty ==
                true
        ? ', without plugins'
        : '';
    final format = await showConsoleSelection<String>(
      context,
      title: importing ? 'Import take' : 'Export take',
      header: times == null && !splits
          ? null
          : StatefulBuilder(
              builder: (context, setPart) => ConsoleChoicesRow<_ExportPart>(
                label: 'Part',
                options: [
                  if (times != null) (_ExportPart.marked, times),
                  (_ExportPart.whole, 'Whole take'),
                  if (splits) (_ExportPart.split, 'By marker'),
                ],
                selected: part,
                onSelected: (chosen) => setPart(() => part = chosen),
              ),
            ),
      options: importing
          ? const [
              ConsoleSelectionOption(
                label: 'Multichannel WAV file',
                value: 'wav',
              ),
              ConsoleSelectionOption(
                label: 'OpenFader take folder',
                detail: 'Exported with “To another computer”.',
                value: 'native',
              ),
              ConsoleSelectionOption(
                label: 'Folder of separate tracks',
                value: 'tracks',
              ),
            ]
          : [
              ConsoleSelectionOption(
                label: 'Separate tracks',
                // Mute and solo are for the mix.
                detail: unheard == null
                    ? 'One WAV file per track$dry.'
                    : 'All tracks, one WAV file each.',
                value: 'tracks',
              ),
              ConsoleSelectionOption(
                label: 'Stereo mix',
                detail:
                    unheard ??
                    (dry.isEmpty
                        ? 'All tracks at equal level, without mixer processing.'
                        : 'All tracks at equal level$dry.'),
                value: 'mix',
                enabled: unheard == null || heard.isNotEmpty,
              ),
              if (more)
                const ConsoleSelectionOption(
                  label: 'To another computer',
                  detail: 'Keeps plugins, marks and gain, for OpenFader.',
                  value: 'native',
                ),
            ],
    );
    if (!mounted || format == null) return;
    final range = part == _ExportPart.marked ? marked : null;
    final split = part == _ExportPart.split;
    String? selected;
    try {
      if (importing && format == 'wav') {
        selected = (await openDialog(
          () => FilePicker.pickFiles(
            type: FileType.custom,
            allowedExtensions: ['wav'],
          ),
        )).firstOrNull?.path;
      } else {
        selected =
            (importing
                    ? await openDialog(
                        () => FilePicker.pickDirectory(
                          dialogTitle: 'Choose take folder',
                        ),
                      )
                    : await saveDialog(
                        () => FilePicker.pickDirectory(
                          dialogTitle: 'Choose export destination',
                        ),
                      ))
                ?.toFilePath();
      }
    } catch (error) {
      _fail(plainError(error));
      return;
    }
    if (!mounted || selected == null) return;
    store.copy.begin(importing ? 'Importing take…' : 'Exporting take…');
    String? staged;
    String? exportDestination;
    RandomAccessFile? inUse;
    var safeToClean = false, failed = false;
    final cancelled = importing ? 'Import cancelled' : 'Export cancelled';
    try {
      final hostRoot = store.state['transfer_directory'];
      if (hostRoot is! String || !path.isAbsolute(hostRoot)) {
        throw StateError(
          'No transfer folder. Restart OpenFader on that computer.',
        );
      }
      if (!importing) {
        final stem = [
          _exportStem(takeId!),
          if (range != null) times!.replaceAll(':', '-'),
        ].join(' ');
        final filename = switch (format) {
          'wav' => '$stem.wav',
          'mix' => split ? '$stem mix' : '$stem mix.wav',
          'tracks' => '$stem tracks',
          _ => '$stem take',
        };
        exportDestination = await _freeName(
          await _withoutLinks(selected),
          filename,
        );
      }
      await Directory(hostRoot).create(recursive: true);
      final root = await _withoutLinks(hostRoot);
      if (await FileSystemEntity.type(root, followLinks: false) !=
          FileSystemEntityType.directory) {
        throw StateError(
          'The recorder transfer folder is not a folder ($root).',
        );
      }
      inUse = await holdTransfers(root);
      final nonce = List.generate(
        16,
        (_) => Random.secure().nextInt(256).toRadixString(16).padLeft(2, '0'),
      ).join();
      final name = 'transfer-$nonce';
      staged = path.join(root, name);
      if (importing) {
        await _copyCounted(
          await _withoutLinks(selected),
          staged,
          'Reading take…',
        );
        safeToClean = true;
      }
      final id = importing
          ? 'take-${DateTime.now().toUtc().microsecondsSinceEpoch}-$nonce'
          : takeId!;
      if (!importing && !_takeAvailable(id)) {
        throw StateError('The take is no longer on the recorder.');
      }
      if (store.pending ||
          !store.connected ||
          store.state['transport'] != 'stopped') {
        throw StateError(
          store.connected
              ? 'Stop the recorder, then try again.'
              : recorderGone(store),
        );
      }
      if (store.copy.stopped) throw const _TransferStopped();
      safeToClean = false;
      final problem = await store.transferTake(
        importing ? 'import_take' : 'export_take',
        {
          'take_id': id,
          'transfer_name': name,
          'format': format,
          if (range case (final start, final end)?) ...{
            'start_frame': start,
            'end_frame': end,
          },
          if (split) 'split': true,
          if (format == 'mix' && unheard != null) 'tracks': heard,
        },
      );
      // A take can come in without its plugins. The error says so.
      if (problem != null && !(importing && _takeAvailable(id))) {
        failed = true;
        // Once the recorder is heard again and copies nothing, it is done with
        // this file. What it was made from stays. A copy of another take, which
        // this one was refused for, does not use the file either.
        final running = store.state['transfer'];
        safeToClean =
            store.connected && (running is! Map || running['take_id'] != id);
        problem == transferCancelled
            ? _tellCopy(cancelled)
            : _tellCopy(problem, problem: true);
        return;
      }
      // The host acknowledged the transfer. A failed destination copy can
      // discard staging; the source take and import source remain intact.
      safeToClean = true;
      if (!importing) {
        if (store.copy.stopped) throw const _TransferStopped();
        store.copy.show('Saving export to destination…');
        final destination = await _placeExport(staged, exportDestination!);
        // The name first: a narrow notice cuts off the end.
        final name = path.basename(destination);
        final size = mounted ? MediaQuery.sizeOf(context) : Size.zero;
        final roomy =
            size.width >= AppDesign.phoneBreakpoint &&
            !AppDesign.landscapePhone(size);
        final note = store.transferNote;
        _tellCopy(
          note ??
              (roomy
                  ? 'Exported $name to ${path.dirname(destination)}'
                  : 'Exported $name'),
          problem: note != null,
        );
      } else {
        await _selectImportedTake(id, selected, format);
      }
    } on _TransferStopped {
      failed = true;
      _tellCopy(cancelled);
    } catch (e) {
      failed = true;
      debugPrint('Take transfer failed: $e; staging: $staged');
      final reason = switch (e) {
        StateError(:final message) => message,
        // Sticks are often sold with a file system that ends at 4 GB.
        FileSystemException(:final osError?)
            when osError.errorCode == (Platform.isWindows ? 223 : 27) =>
          'The file is too large for that disk. Export the tracks instead.',
        FileSystemException(:final path?, :final osError?) =>
          '${osError.message} ($path).',
        FileSystemException(:final message) => message,
        _ => plainError(e),
      };
      _tellCopy(
        '${importing ? 'Import' : 'Export'} failed. $reason',
        problem: true,
      );
    } finally {
      if (safeToClean && staged != null) {
        try {
          final entity = await FileSystemEntity.type(
            staged,
            followLinks: false,
          );
          if (entity == FileSystemEntityType.directory) {
            await Directory(staged).delete(recursive: true);
          }
          if (entity == FileSystemEntityType.file) await File(staged).delete();
        } catch (e) {
          debugPrint('Transfer files remain at $staged: $e');
          // A transfer that failed has said why.
          if (!failed) {
            _tellCopy(
              'Transfer finished, but temporary files remain at $staged.',
              problem: true,
            );
          }
        }
      }
      // Closing it lets go of it.
      await inUse?.close();
      store.copy.end();
    }
  }

  /// The arguments, and how many tracks have no input to play through that
  /// nobody left out on purpose.
  Future<(Map<String, dynamic>, int)?> _soundcheckArguments(
    String takeId,
    Map<String, dynamic> take,
    String deviceId,
  ) async {
    final options = store.state['soundcheck_mapping'];
    final rawSources = options is Map ? options['capture_sources'] : null;
    final rawOutputs = options is Map ? options['output_mapping'] : null;
    if (rawSources is! List ||
        rawOutputs is! List ||
        rawSources.length != rawOutputs.length) {
      _fail('The mixer is still being checked. Tap Play again in a moment.');
      return null;
    }
    final sources = rawSources.map((source) => '$source').toList();
    final available = [
      for (var lane = 0; lane < sources.length; lane++)
        if (sources[lane].isNotEmpty && rawOutputs[lane] is int) lane,
    ];
    if (available.isEmpty) {
      _fail('The mixer reports no inputs that can play back the take.');
      return null;
    }
    final manifest = take['manifest'];
    final saved =
        take['playback_sources'] ??
        (manifest is Map ? manifest['playback_sources'] : null);
    final recorded =
        saved ??
        take['capture_sources'] ??
        (manifest is Map ? manifest['capture_sources'] : null);
    final channels = recorderChannelCount(take);
    final hasMapping = recorded is List && recorded.length == channels;
    final coversInputs =
        hasMapping &&
        available.every(
          (lane) =>
              recorded.where((source) => source == sources[lane]).length == 1,
        );
    final coversSavedSubset =
        saved is List &&
        hasMapping &&
        recorded.any((source) => source is String && source.isNotEmpty) &&
        recorded
            .where((source) => source != '')
            .every(
              (source) =>
                  available.where((lane) => sources[lane] == source).length ==
                      1 &&
                  recorded.where((other) => other == source).length == 1,
            );
    if (coversInputs || coversSavedSubset) {
      final silent = saved is List
          ? 0
          : recorded
                .where(
                  (source) =>
                      source != '' &&
                      !available.any((lane) => sources[lane] == source),
                )
                .length;
      return ({'take_id': takeId, 'expected_device_id': deviceId}, silent);
    }
    final names = recorderChannelNames(take);
    final sourceNames = store.state['capture_source_names'];
    final mapping = List<int?>.generate(
      channels,
      (track) => hasMapping
          ? available
                .where((lane) => sources[lane] == recorded[track])
                .firstOrNull
          : null,
    );
    // The rest by position, where that input is still free.
    final taken = mapping.whereType<int>().toSet();
    for (var track = 0; track < channels; track++) {
      if (mapping[track] == null &&
          // Left out on purpose the last time.
          !(saved is List && hasMapping && recorded[track] == '') &&
          track < available.length &&
          taken.add(available[track])) {
        mapping[track] = available[track];
      }
    }
    if (!mounted) return null;
    final confirmed = await showConsoleDialog<List<int?>>(
      context,
      builder: (_) => _TrackMappingDialog(
        title: 'An input for each track',
        header: const [
          ConsoleText(
            'These mixer inputs play the take until you tap Return to live. '
            'Tracks without an input and inputs without a track are silent.',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ],
        trackNames: names,
        options: [
          for (final lane in available)
            (
              lane,
              sourceNames is List &&
                      lane < sourceNames.length &&
                      '${sourceNames[lane]}'.trim().isNotEmpty
                  ? '${sourceNames[lane]}'
                  : 'USB return ${(rawOutputs[lane] as int) + 1}',
            ),
        ],
        mapping: mapping,
        confirmLabel: 'Play',
        destination: 'input',
      ),
    );
    if (confirmed == null ||
        !mounted ||
        store.pending ||
        !store.connected ||
        store.state['selected_device_id'] != deviceId ||
        !_takeAvailable(takeId)) {
      return null;
    }
    return (
      {
        'take_id': takeId,
        'expected_device_id': deviceId,
        'mapping_confirmed': true,
        'capture_mapping': confirmed,
        'expected_capture_sources': sources,
      },
      0,
    );
  }

  /// Whether takes can be tied to snapshots of the connected mixer from here.
  bool get _linksSnapshots {
    final native = widget.nativeStore;
    final view = native.nativeLibrary;
    return store.canAdminRemote &&
        native.nativeWritable &&
        (view?.connected != true || view!.supports('recall'));
  }

  /// A take is heard on the outputs of the recorder computer and the mixer has
  /// no part in it.
  bool get _listening => store.state['listening'] == true;

  /// What has to be done before the takes or the inputs can change.
  String get _liveFirst => recorderBusy(store) ?? recorderWaits;

  void _refuseRate(List<Map<String, dynamic>> devices, Object? takeRate) =>
      _fail(
        devices.length == 1
            ? 'Set the interface to $takeRate Hz for this take, then tap Play.'
            : 'This take needs an interface at $takeRate Hz. Set one, then tap Play.',
      );

  /// Where a take begins to play: where the user went, or at the part that
  /// repeats. Null for its start.
  int? _startOf(String id) {
    final place = store.places[id];
    final range = store.rangesOff.contains(id) ? null : store.ranges[id];
    if (range case (final start, final end)
        when place == null || place < start || place >= end) {
      return start;
    }
    final take = store.takes.where((take) => take['id'] == id).firstOrNull;
    final frames = take?['duration_frames'] as num? ?? 0;
    // From its end it plays again.
    return place != null && place < frames ? place : null;
  }

  /// Loads a take with [action], which plays it.
  Future<void> _load(
    String action,
    String takeId,
    Map<String, dynamic> args,
  ) async {
    final caps = store.state['capabilities'];
    final asked = caps is Map && caps['start_at'] == true
        ? _startOf(takeId)
        : null;
    await store.command(action, {
      ...args,
      'take_id': takeId,
      'start_frame': ?asked,
    });
    if (!mounted || store.error != null || !_loaded(takeId)) return;
    // The user can go elsewhere while it loads, and an older recorder always
    // begins at the start.
    final start = _startOf(takeId);
    if (start != asked && (asked != null || store.places.containsKey(takeId))) {
      await store.command('seek', {'position_frames': start ?? 0});
    }
    await _repeatMarked(takeId);
  }

  Future<void> _listen(String takeId, String deviceId) async {
    await _load('listen_take', takeId, {'expected_device_id': deviceId});
    final computer = store.recorderComputer;
    if (mounted && store.error == null && computer != null) {
      _snapshotMessage('Playing on $computer.');
    }
  }

  /// False once the recorder computer says that it cannot play takes.
  bool get _playbackOffered {
    final caps = store.state['capabilities'];
    return caps is! Map || caps['prepare_playback'] != false;
  }

  String? get _playbackUnavailableReason {
    final caps = store.state['capabilities'];
    if (caps is Map && caps['prepare_playback'] == true) return null;
    return caps is Map && caps['prepare_playback'] == false
        ? 'This recorder computer cannot play takes.'
        : recorderOutdated;
  }

  /// Whether this page is still open and the recorder can be asked again.
  Future<bool> _whenFree() async {
    final asked = store;
    final free = await asked.whenFree();
    return free && mounted && identical(asked, store);
  }

  /// Sends what was confirmed in a dialog. The recorder can have begun
  /// something else while that was open. False when it was not sent.
  Future<bool> _send(String action, Map<String, dynamic> args) async {
    if (!await _whenFree()) {
      _fail(recorderStillBusy);
      return false;
    }
    await store.command(action, args);
    return true;
  }

  /// The space bar was pressed and waits. Once more takes it back.
  bool _spaceWaits = false;

  /// For the space bar, which starts nothing: only a take that is loaded, and
  /// never beside a recording.
  Future<void> _pauseOrResume() async {
    if (_spaceWaits) {
      _spaceWaits = false;
      return;
    }
    if (store.pending) {
      _spaceWaits = true;
      final free = await _whenFree();
      if (!_spaceWaits) return;
      _spaceWaits = false;
      if (!free) return;
    }
    final s = store.state;
    if (!mounted ||
        !store.connected ||
        !store.canOperate ||
        s['available'] != true ||
        s['input_mode'] != 'soundcheck' ||
        s['transport'] == 'recording' ||
        _startingRecord ||
        _transferBusy) {
      return;
    }
    _playSelected(null, context);
  }

  /// Plays the take, [throughMixer] if that was asked for.
  Future<void> _playSelected(
    String? takeId,
    BuildContext anchor, {
    bool throughMixer = false,
  }) async {
    if (_startingPlay || store.pending) return;
    _problem.clear();

    final mode = '${store.state['input_mode']}';
    if (mode == 'soundcheck') {
      await store.command(
        store.state['transport'] == 'playing' ? 'pause' : 'play',
      );
      return;
    }
    if (_playbackUnavailableReason != null) {
      _fail(_playbackUnavailableReason!);
      return;
    }
    if (_editingLink) return;
    if (takeId == null) {
      _fail('Open a take first.');
      return;
    }
    final take = store.takes.where((t) => t['id'] == takeId).firstOrNull;
    final takeChannels = recorderChannelCount(take);
    final takeNames = recorderChannelNames(take ?? {});
    if (takeChannels < 1 || takeChannels > 64) {
      _fail('This take has $takeChannels tracks. Playback supports 1 to 64.');
      return;
    }
    if (!await insertsStopped(context, widget.insertStop) || !mounted) return;
    if (_startingPlay || store.pending) return;
    final offered = store.state['capabilities'];
    final listens =
        !throughMixer && offered is Map && offered['listen'] == true;
    setState(() => _startingPlay = true);
    try {
      // The monitor owns the input stream. Use the host's current device list;
      // re-enumerating an active ASIO interface is intentionally unavailable.
      final monitor = store.state['monitor'];
      if (monitor is! Map || monitor['active'] != true) {
        await store.refreshDevices();
      }
      if (!mounted) return;
      final devices = store.devices
          .where(
            (d) =>
                (d['output_channels'] as num? ?? 0) > 0 &&
                (d['output_channels'] as num? ?? 0) <= 64,
          )
          .toList();
      if (devices.isEmpty) {
        _fail(
          store.state['needs_asio'] == true
              ? 'No ASIO output found. Connect such an interface, then tap Play.'
              : 'No outputs found. Connect an interface, then tap Play again.',
        );
        return;
      }
      final takeRate = take?['sample_rate'];
      bool matchesRate(Map<String, dynamic> device) =>
          device['sample_rate'] == takeRate;
      // Listening converts the rate.
      bool usable(Map<String, dynamic> device) =>
          listens || matchesRate(device);
      if (!devices.any(usable)) {
        _refuseRate(devices, takeRate);
        return;
      }
      var deviceId = store.state['selected_device_id'] as String?;
      if (!devices.any((d) => d['id'] == deviceId && usable(d))) {
        deviceId = listens && devices.length == 1
            ? '${devices.single['id']}'
            : await showConsoleSelection<String>(
                context,
                title: 'Choose an audio interface',
                message: 'The take is $takeRate Hz.',
                options: [
                  for (final d in devices)
                    ConsoleSelectionOption(
                      label: '${d['name']}',
                      detail: usable(d)
                          ? '${d['output_channels']} outputs, '
                                '${d['sample_rate']} Hz'
                          : '${d['sample_rate']} Hz, set it to $takeRate Hz to '
                                'use it',
                      value: '${d['id']}',
                      enabled: usable(d),
                    ),
                ],
              );
        if (deviceId == null ||
            !mounted ||
            !_canPrepare ||
            !_takeAvailable(takeId)) {
          return;
        }
        await store.command('select_device', {'device_id': deviceId});
        if (store.error != null) return;
      }
      if (!mounted) return;
      final selected = devices.firstWhere((d) => d['id'] == deviceId);
      final outputs = (selected['output_channels'] as num).toInt();
      await store.command('prepare_soundcheck');
      if (!mounted || store.error != null) return;
      final caps = store.state['capabilities'] as Map? ?? {};
      if (caps['soundcheck'] == true) {
        if (!matchesRate(selected)) {
          _refuseRate([selected], takeRate);
          return;
        }
        // The provider revalidates its routing profile and physical state on
        // every entry. Playback never recalls a mixer scene or processing.
        final entry = await _soundcheckArguments(takeId, take ?? {}, deviceId!);
        if (entry == null || !mounted) return;
        final (args, silent) = entry;
        // Whoever has just mapped the tracks was told what happens.
        if (args['mapping_confirmed'] != true) {
          final confirmed = await showConsoleConfirmation(
            context,
            title: 'Replace the live inputs?',
            message:
                'The mixer plays “${_takeName(take ?? {})}” instead of its '
                'live inputs until you tap Return to live.'
                '${silent == 0
                    ? ''
                    : silent == 1
                    ? ' One track has no input here and stays silent.'
                    : ' $silent tracks have no input here and stay silent.'}',
            confirmLabel: 'Play take',
            danger: true,
          );
          if (!confirmed ||
              !mounted ||
              !_canPrepare ||
              !_takeAvailable(takeId) ||
              store.state['selected_device_id'] != deviceId) {
            return;
          }
        }
        await _load('enter_soundcheck', takeId, args);
      } else {
        if (listens) {
          var listen = true;
          // Each track through the mixer needs outputs enough and no conversion.
          if (outputs > 2 && matchesRate(selected)) {
            if (!anchor.mounted) return;
            final computer = store.recorderComputer;
            final choice = await showAnchoredMenu<bool>(anchor, [
              _menuItem(
                true,
                computer == null ? 'Listen here' : 'Listen',
                detail: computer == null
                    ? '${selected['name']}'
                    : '${selected['name']} on $computer',
              ),
              _menuItem(
                false,
                'Through the mixer',
                detail: 'An output for each track',
              ),
            ]);
            if (choice == null ||
                !mounted ||
                !_canPrepare ||
                !_takeAvailable(takeId) ||
                store.state['selected_device_id'] != deviceId) {
              return;
            }
            listen = choice;
          }
          if (listen) {
            await _listen(takeId, deviceId!);
            return;
          }
        }
        var mapping = List<int?>.generate(
          takeChannels,
          (i) => i < outputs ? i : null,
        );
        final mappingContext = {
          'device_id': deviceId,
          'sample_rate': selected['sample_rate'],
          'output_channels': outputs,
          'take_channels': takeChannels,
        };
        try {
          final saved = await _readJsonPref(_manualMappingKey);
          final entries = saved is Map ? saved['mapping'] : null;
          if (saved is Map &&
              mappingContext.entries.every((e) => saved[e.key] == e.value) &&
              entries is List &&
              entries.length == takeChannels &&
              entries.every(
                (v) => v == null || v is int && v >= 0 && v < outputs,
              )) {
            final assigned = entries.whereType<int>().toList();
            if (assigned.isNotEmpty &&
                assigned.toSet().length == assigned.length) {
              mapping = List<int?>.from(entries);
            }
          }
        } catch (_) {
          _fail('Your last choice could not be read. Check each output.');
        }
        if (!mounted) return;
        final chosen = await showConsoleDialog<List<int?>>(
          context,
          builder: (_) => _TrackMappingDialog(
            title: 'Through the mixer',
            header: [
              ConsoleText(
                '${selected['name']}, $takeRate Hz, $outputs outputs',
                weight: FontWeight.w600,
              ),
              ConsoleText(
                '${store.state['soundcheck_reason']}'.contains('does not match')
                    ? 'OpenFader can switch the mixer inputs only with the '
                          'mixer’s own audio interface.'
                    : 'OpenFader cannot switch the mixer inputs here.',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
            ],
            trackNames: takeNames,
            options: [for (var n = 0; n < outputs; n++) (n, 'Output ${n + 1}')],
            mapping: mapping,
            confirmation:
                'Turn the mixer down and set its inputs to these outputs '
                'before you play.',
            confirmLabel: 'Play',
            destination: 'output',
          ),
        );
        if (chosen == null ||
            !mounted ||
            store.pending ||
            !store.connected ||
            !_takeAvailable(takeId) ||
            store.state['selected_device_id'] != deviceId) {
          return;
        }
        await _load('enter_manual_soundcheck', takeId, {
          'output_mapping': chosen,
          'routing_confirmed': true,
          'expected_device_id': deviceId,
        });
        if (store.error == null) {
          try {
            await _writeJsonPref(_manualMappingKey, {
              ...mappingContext,
              'mapping': chosen,
            });
          } catch (_) {
            _fail('Playing. The outputs could not be saved for the next time.');
          }
        }
      }
    } catch (error) {
      _fail(failed('Playback could not start.', error));
    } finally {
      if (mounted) setState(() => _startingPlay = false);
    }
  }

  Future<void> _returnManualLive() async {
    if (store.pending) return;
    await store.command('stop_manual_output');
    if (!mounted || store.error != null || store.pending) return;
    final restored = await showConsoleDialog<bool>(
      context,
      builder: (context) => ConsoleDialog(
        title: 'Restore live inputs',
        message:
            'Playback has stopped. Switch the mixer back to its live '
            'inputs, then confirm.',
        actions: [
          ConsoleButton(
            variant: ConsoleButtonVariant.quiet,
            size: ConsoleButtonSize.regular,
            onPressed: () => Navigator.pop(context, false),
            label: 'Not yet',
          ),
          ConsoleButton(
            variant: ConsoleButtonVariant.primary,
            size: ConsoleButtonSize.regular,
            onPressed: () => Navigator.pop(context, true),
            label: 'Live inputs restored',
          ),
        ],
      ),
    );
    if (restored == true && mounted) {
      await _send('return_manual_live', {'routing_restored': true});
    }
  }

  static int? _takeMicros(dynamic id) =>
      int.tryParse(RegExp(r'^take-(\d+)').firstMatch('$id')?.group(1) ?? '');

  /// The day of the week too: a service is found by it.
  static String _takeDate(dynamic id) {
    final day = _takeDay(id);
    if (day.isEmpty) return '';
    const names = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
    return '${names[DateTime.parse(day).weekday - 1]} $day';
  }

  static String _takeDay(dynamic id) {
    final micros = _takeMicros(id);
    if (micros == null) return '';
    try {
      final d = DateTime.fromMicrosecondsSinceEpoch(
        micros,
        isUtc: true,
      ).toLocal();
      return '${d.year}-${d.month.toString().padLeft(2, '0')}-${d.day.toString().padLeft(2, '0')} ${d.hour.toString().padLeft(2, '0')}:${d.minute.toString().padLeft(2, '0')}';
    } catch (_) {
      return '';
    }
  }

  static int _takeTimestamp(Map<String, dynamic> take) =>
      _takeMicros(take['id']) ?? 0;

  String _takeName(Map<String, dynamic> take) {
    final manifest = take['manifest'];
    final value = take['name'] ?? (manifest is Map ? manifest['name'] : null);
    if (value is String && value.trim().isNotEmpty) return value;
    final place = store.takes.indexWhere((t) => t['id'] == take['id']);
    return _importNames[take['id']] ?? (place < 0 ? 'Take' : 'Take ${place + 1}');
  }

  bool get _canPrepare =>
      store.canOperate &&
      store.connected &&
      !store.pending &&
      store.state['available'] == true &&
      store.state['input_mode'] == 'live' &&
      store.state['transport'] == 'stopped';

  Future<void> _newTake() async {
    if (!_canPrepare) return;
    final draft = await showConsoleDialog<({String name, String deviceId})>(
      context,
      builder: (_) => _PrepareTakeDialog(store: store),
    );
    if (!mounted || draft == null || !_canPrepare) return;
    setState(() {
      _draftId = newTakeId();
      _draftName = draft.name;
      _draftDeviceId = draft.deviceId;
      _previewTakeId = null;
    });
  }

  Future<void> _record() async {
    if (!_canPrepare || _startingRecord) return;
    final deviceId = store.state['selected_device_id'] as String?;
    if (deviceId == null) {
      showRecorderSetup(context, store, insertStop: widget.insertStop);
      _snapshotMessage('Choose an audio interface, then tap Record.');
      return;
    }
    if (_draftId != null && _draftDeviceId != deviceId) {
      _fail('The interface changed. Tap New take in More again.');
      return;
    }
    final named = _draftId != null;
    final id = _draftId ?? newTakeId();
    final name = _draftName ?? nextTakeName(store.takes);
    setState(() {
      _startingRecord = true;
      _startingId = id;
      _cancelledStart = false;
      _draftId = id;
      _draftName = name;
      _draftDeviceId = deviceId;
    });
    await store.command('start_recording', {'take_id': id, 'name': name});
    if (!mounted) return;
    setState(() {
      _startingRecord = false;
      if (_cancelledStart && _previewTakeId == id && !_takeAvailable(id)) {
        _previewTakeId = null;
      }
      // Somebody else may have been faster, and then that take runs.
      if ((_cancelledStart || store.error != null && !store.pending) &&
          (store.state['transport'] == 'stopped' ||
              store.state['selected_take_id'] != id)) {
        // What was begun of this take may lie on the disk already.
        if (named) {
          _draftId = newTakeId();
        } else {
          _draftId = _draftName = _draftDeviceId = null;
        }
      }
    });
    _observeCapture();
  }

  /// Gives up a start that hangs. Only that take ends with it.
  Future<void> _cancelStart() async {
    if (!_startingRecord || _cancelledStart) return;
    setState(() => _cancelledStart = true);
    await store.command('stop', {'only_take': _startingId});
  }

  Future<void> _stopRecord() async {
    if (_stoppingRecord) return;
    setState(() => _stoppingRecord = true);
    await store.command('stop');
    if (mounted) setState(() => _stoppingRecord = false);
  }

  Future<void> _returnLive() async {
    if (store.state['manual_routing'] == true) {
      await _returnManualLive();
      return;
    }
    final listened = _listening;
    await store.command('return_live');
    if (mounted &&
        !listened &&
        store.error == null &&
        store.state['input_mode'] == 'live') {
      _snapshotMessage(
        'Live inputs restored. Your mixer adjustments are kept.',
      );
    }
  }

  /// Whoever goes to Recording is done listening.
  Future<void> _closeForRecording() async {
    await _returnLive();
    if (mounted && store.state['input_mode'] == 'live') {
      setState(() => _playbackView = false);
    }
  }

  Future<void> _goToTime(Map<String, dynamic> take) async {
    final id = take['id'];
    final rate = (take['sample_rate'] as num?)?.toDouble() ?? 0;
    final duration = (take['duration_frames'] as num?)?.toDouble() ?? 0;
    if (rate <= 0 || duration <= 0) return;
    final frames = await showConsoleDialog<int>(
      context,
      builder: (_) => _GoToTimeDialog(duration: duration, rate: rate),
    );
    if (frames != null &&
        store.connected &&
        !store.pending &&
        store.state['selected_take_id'] == id &&
        (store.state['capabilities'] as Map?)?['seek'] == true) {
      await store.command('seek', {'position_frames': frames});
    }
  }

  Future<void> _setLoop(Map<String, dynamic> take) async {
    final id = take['id'] as String;
    final frames = (take['duration_frames'] as num?)?.toInt() ?? 0;
    final rate = (take['sample_rate'] as num?)?.toDouble() ?? 0;
    if (frames <= 0 || rate <= 0) return;
    final range = await showConsoleDialog<List<int>>(
      context,
      builder: (_) => _LoopDialog(
        frames: frames,
        rate: rate,
        start: store.ranges[id]?.$1,
        end: store.ranges[id]?.$2,
      ),
    );
    if (range == null || !mounted || !_takeAvailable(id)) return;
    await _keepRange(id, (range[0], range[1]), frames);
  }

  /// Marks [range] of a take with [frames], or nothing of it. A take that is
  /// loaded repeats it at once, any other one when it is played.
  Future<void> _keepRange(String id, (int, int)? range, int frames) =>
      _changeLoop(id, range, off: false, frames: frames);

  /// Plays past the marked part, or repeats it again. It stays marked.
  Future<void> _toggleLoop(String id) async {
    if (!await _whenFree()) return;
    final range = store.ranges[id];
    if (range == null) return;
    await _changeLoop(
      id,
      range,
      off: !store.rangesOff.contains(id),
      frames: range.$2,
    );
  }

  /// Whether it is so now.
  Future<bool> _changeLoop(
    String id,
    (int, int)? range, {
    required bool off,
    required int frames,
    bool undoes = false,
  }) async {
    void keep((int, int)? value, bool off) => setState(() {
      value == null ? store.ranges.remove(id) : store.ranges[id] = value;
      off ? store.rangesOff.add(id) : store.rangesOff.remove(id);
    });
    if (_loaded(id) &&
        (!await _whenFree() || !store.connected || !store.canOperate)) {
      return false;
    }
    if (!mounted) return false;
    final before = store.ranges[id], wasOff = store.rangesOff.contains(id);
    keep(range, off);
    if (_loaded(id)) {
      await _repeat(off ? null : range, frames);
      if (!mounted) return false;
      if (store.error != null) {
        keep(before, wasOff);
        return false;
      }
    }
    if (!undoes && (before != range || wasOff != off)) {
      store.undo.add(
        RecorderLoopUndo(
          id,
          'Undo loop change',
          range: before,
          off: wasOff,
          newRange: range,
          newOff: off,
          frames: frames,
        ),
      );
    }
    return true;
  }

  bool _undoing = false;

  /// Takes back the last change of the markers or the loop of a take.
  Future<void> _undo(String takeId) async {
    final step = store.undo.last(takeId);
    if (step == null || _undoing || !store.connected || !store.canOperate) {
      return;
    }
    _undoing = true;
    try {
      switch (step) {
        case RecorderLoopUndo():
          // Only a loaded take shares its loop with other devices.
          if (_loaded(takeId)) {
            if (!await _whenFree()) return;
            await store.refresh();
            if (!mounted || !store.connected) return;
          }
          if (store.ranges[takeId] != step.newRange ||
              store.rangesOff.contains(takeId) != step.newOff) {
            _fail('The loop was changed again on another device.');
          } else if (!await _changeLoop(
            takeId,
            step.range,
            off: step.off,
            frames: step.frames,
            undoes: true,
          )) {
            return;
          }
        case RecorderMarkerUndo():
          final problem = await store.changeMarkers(
            step.action,
            step.args,
            undoes: step,
          );
          if (problem != null) {
            _fail(problem);
            // It can still be done later.
            if (!store.connected ||
                problem == recorderSlow ||
                problem == recorderLost) {
              return;
            }
          }
      }
      store.undo.remove(step);
    } finally {
      _undoing = false;
    }
  }

  bool _addingMarker = false;

  /// At [at] when the page shows another position than the recorder has.
  Future<void> _addMarker(String takeId, [double? at]) async {
    final recording = store.state['transport'] == 'recording';
    if (!recording && _addingMarker) return;
    if (!recording) _addingMarker = true;
    final problem = await addRecorderMarker(store, takeId, at);
    if (!recording) _addingMarker = false;
    if (problem != null) _fail(problem);
  }

  Future<void> _changeMarkers(String action, Map<String, dynamic> args) async {
    if (await store.changeMarkers(action, args) case final problem?) {
      _fail(problem);
    }
  }

  /// The choices for a marker. With the [frames] of a take that can repeat, the
  /// part up to the next marker is one.
  Future<void> _openMarker(
    BuildContext flag,
    String takeId,
    RecorderMarker marker, {
    int? frames,
    Offset? at,
  }) async {
    final end = frames == null
        ? marker.frame
        : store
                  .markersOf(takeId)
                  .where((other) => other.frame > marker.frame)
                  .firstOrNull
                  ?.frame ??
              frames;
    final action = await showAnchoredMenu<String>(flag, [
      if (end > marker.frame) _menuItem('loop', 'Loop', icon: Icons.repeat),
      _menuItem('rename', 'Rename', icon: Icons.edit_outlined),
      _menuItem('delete', 'Delete', icon: Icons.delete_outline),
    ], at: at);
    if (!mounted) return;
    final args = {'take_id': takeId, 'id': marker.id};
    switch (action) {
      case 'loop':
        await _keepRange(takeId, (marker.frame, end), frames!);
      case 'rename':
        await _renameMarker(takeId, marker);
      case 'delete':
        await _changeMarkers('delete_marker', args);
    }
  }

  Future<void> _renameMarker(String takeId, RecorderMarker marker) async {
    final entered = await showConsoleNameDialog(
      context,
      title: 'Rename marker',
      confirmLabel: 'Rename',
      initialValue: marker.label,
      maxLength: 120,
      typeOver: true,
    );
    final label = entered?.trim();
    if (label == null || label == marker.label || !mounted) return;
    await _changeMarkers('rename_marker', {
      'take_id': takeId,
      'id': marker.id,
      'label': label,
    });
  }

  bool _loaded(String id) =>
      store.state['input_mode'] == 'soundcheck' &&
      store.state['selected_take_id'] == id;

  Future<void> _repeat((int, int)? range, int frames) =>
      store.command('set_loop', {
        'start_frame': range?.$1 ?? 0,
        'end_frame': range?.$2 ?? frames,
        'enabled': range != null,
      });

  /// Once a take is loaded, only what was marked of it plays.
  Future<void> _repeatMarked(String id) async {
    final range = store.ranges[id];
    if (range == null ||
        store.rangesOff.contains(id) ||
        !mounted ||
        store.error != null ||
        !_loaded(id)) {
      return;
    }
    await _repeat(range, range.$2);
  }

  Future<void> _clearLoop(Map<String, dynamic> take) async {
    final frames = (take['duration_frames'] as num?)?.toInt();
    if (frames == null || frames <= 0) return;
    await _keepRange(take['id'] as String, null, frames);
  }

  @override
  Widget build(BuildContext context) => _workspace(context);

  /// Of the keys that record or play, whatever they say.
  static const double _transportWidth = 112;

  /// One width for each key whose word changes.
  static const double _modesWidth = 176;
  static const double _soundcheckKeyWidth = 120;

  /// From here the bar has room for the name of the interface.
  static const double _deviceBreakpoint = 1100;
  static const double _shortWindowHeight = 720;

  /// From here a phone has room for the key that adds a marker.
  static const double _markerBreakpoint = 360;

  static String _hms(dynamic frames, dynamic rate) {
    final seconds = (frames is num && rate is num && rate > 0)
        ? (frames / rate).floor()
        : 0;
    final h = seconds ~/ 3600;
    return '$h:${((seconds ~/ 60) % 60).toString().padLeft(2, '0')}:'
        '${(seconds % 60).toString().padLeft(2, '0')}';
  }

  PopupMenuItem<T> _menuItem<T>(
    T value,
    String label, {
    bool enabled = true,
    String? reason,
    String? detail,
    IconData? icon,
  }) => PopupMenuItem<T>(
    value: value,
    enabled: enabled,
    child: Row(
      spacing: AppDesign.spaceMd,
      children: [
        if (icon != null)
          Icon(
            icon,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).mutedText,
          ),
        Expanded(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(label),
              if ((enabled ? detail : reason) case final note?)
                ConsoleText(
                  note,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                ),
            ],
          ),
        ),
      ],
    ),
  );

  /// Opens Takes on the take that a failed recording left behind.
  void _openFailedTake() {
    final id = store.state['selected_take_id'];
    final unfinished = store.takes.where((t) => t['complete'] != true).toList()
      ..sort((a, b) => _takeTimestamp(b).compareTo(_takeTimestamp(a)));
    // The list of takes can be older than the failure.
    _openTakes(
      id is String && !_takeAvailable(id)
          ? id
          : unfinished.firstOrNull?['id'] as String?,
    );
  }

  Future<void> _openTakes(String? currentId) async {
    final s = store.state;
    final live = s['input_mode'] == 'live' && s['transport'] == 'stopped';
    final choice = await showRecorderTakes(
      context,
      store: store,
      currentId: currentId,
      nameOf: _takeName,
      dateOf: (take) => _takeDate(take['id']),
      durationOf: (take) => _hms(take['duration_frames'], take['sample_rate']),
      transfers: _localTransferAvailable,
      snapshots: _linksSnapshots,
      recovers: store.canAdminRemote,
      reasons: RecorderTakeReasons(
        open: store.pending
            ? recorderWaits
            : s['transport'] == 'recording'
            ? 'Stop recording to open another take.'
            : !live
            ? _liveFirst
            : null,
        importTake: _transferBusy
            ? _transferRuns
            : !live || store.pending
            ? _liveFirst
            : null,
        export: _transferBusy
            ? _transferRuns
            : !live || store.pending
            ? _liveFirst
            : null,
        linkSnapshot: _editingLink || _startingPlay || store.pending || !live
            ? _liveFirst
            : null,
        recover: _canPrepare ? null : _liveFirst,
        rename: _transferBusy
            ? _transferRuns
            : _canPrepare
            ? null
            : _liveFirst,
      ),
    );
    if (!mounted || choice == null) return;
    final id = choice.id;
    switch (choice.action) {
      case RecorderTakeAction.open:
        if (id == null) return;
        // Switching the viewed take never changes active playback or routing.
        if (store.state['input_mode'] != 'live' ||
            store.state['transport'] != 'stopped' ||
            store.pending) {
          _fail(_liveFirst);
          return;
        }
        setState(() {
          _playbackView = true;
          _previewTakeId = id;
          _draftId = _draftName = _draftDeviceId = null;
        });
      case RecorderTakeAction.importTake:
        await _transferTake(importing: true);
      case RecorderTakeAction.export:
        if (id != null) await _transferTake(importing: false, takeId: id);
      case RecorderTakeAction.linkSnapshot:
        if (id != null) await _editSnapshot(id);
      case RecorderTakeAction.recover:
        if (id != null) await _recoverTake(id);
      case RecorderTakeAction.rename:
        if (id != null) await _renameTake(id);
    }
  }

  void _switchWaveforms() =>
      setState(() => _enlargeWaveforms = !_enlargeWaveforms);

  /// The menu of the page, or only what is for the take: [ofTakeAt] is where
  /// its name was clicked.
  Future<void> _openTools(
    BuildContext anchor, {
    Offset? ofTakeAt,
    required Map<String, dynamic>? take,
    required bool prepared,
    required bool enabled,
    required bool recording,
    required bool soundcheck,
    required bool canSeek,
    required bool loops,
    required bool canExport,
    required int dropouts,

    /// Set where the page has no room for its key.
    required VoidCallback? onSoundcheck,
    required String? soundcheckReason,

    /// Set where the page has no room for their rows.
    required VoidCallback? onDevice,
    required VoidCallback? onMonitor,
    required VoidCallback? onMarker,

    /// Null where there are none.
    required VoidCallback? onPlugins,
  }) async {
    final s0 = store.state;
    final caps = s0['capabilities'] is Map
        ? s0['capabilities'] as Map
        : const {};
    final complete = take?['complete'] == true;
    final linked = take != null && _snapshotLinks.containsKey(take['id']);
    final editing = _startingPlay || _editingLink;
    final onlyTake = ofTakeAt != null;
    final undo = store.canOperate && store.connected
        ? store.undo.last(take?['id'] as String?)
        : null;
    final ofTake = [
      if (take != null && !recording) ...[
        if (onlyTake && store.canOperate)
          _menuItem(
            'rename',
            'Rename take',
            icon: Icons.edit_outlined,
            enabled: _canPrepare && !_transferBusy,
            reason: _transferBusy ? _transferRuns : _liveFirst,
          ),
        if (prepared && store.canOperate && caps['seek'] == true)
          _menuItem(
            'goto',
            'Go to time',
            icon: Icons.schedule,
            enabled: canSeek,
          ),
        if (loops)
          _menuItem('loop', 'Loop range', icon: Icons.repeat, enabled: enabled),
        if (loops && store.ranges.containsKey(take['id']))
          _menuItem(
            'clear_loop',
            'Clear loop',
            icon: Icons.clear,
            enabled: enabled,
          ),
        if (complete) ...[
          if (_localTransferAvailable)
            _menuItem(
              'export',
              'Export take',
              icon: Icons.file_download_outlined,
              enabled: canExport,
              reason: _transferBusy ? _transferRuns : _liveFirst,
            ),
          if (_linksSnapshots)
            _menuItem(
              'snapshot',
              linked ? 'Change linked snapshot' : 'Link mixer snapshot',
              icon: Icons.link,
              enabled: enabled && !editing && !soundcheck,
              reason: _liveFirst,
            ),
          if (linked && _linksSnapshots)
            _menuItem(
              'recall',
              'Recall linked snapshot…',
              icon: Icons.restore,
              enabled: _safeToRecall && !editing,
              reason: _liveFirst,
            ),
          if (linked && store.canAdminRemote)
            _menuItem(
              'unlink',
              'Remove snapshot link',
              icon: Icons.link_off,
              enabled: !editing,
            ),
        ],
        if (store.canOperate)
          _menuItem(
            'delete',
            'Delete take…',
            icon: Icons.delete_outline,
            enabled: _canPrepare && !_transferBusy,
            reason: _transferBusy ? _transferRuns : _liveFirst,
          ),
      ],
    ];
    if (onlyTake && ofTake.isEmpty) return;
    final action = await showAnchoredMenu<String>(
      anchor,
      onlyTake
          ? ofTake
          : [
              // The first line even for whoever may only look, before the first take.
              if (store.canOperate || !recording && take == null)
                _menuItem(
                  'new',
                  'New take',
                  icon: Icons.add,
                  enabled: _canPrepare,
                  reason: _liveFirst,
                ),
              if (onSoundcheck != null)
                _menuItem(
                  'soundcheck',
                  'Start soundcheck',
                  icon: Icons.graphic_eq,
                  enabled: soundcheckReason == null,
                  reason: soundcheckReason,
                ),
              if (store.canShareMixer)
                _menuItem(
                  'web_access',
                  'Web access',
                  icon: Icons.phonelink_outlined,
                ),
              if (onPlugins != null)
                _menuItem(
                  'plugins',
                  'Plugins',
                  icon: Icons.extension_outlined,
                ),
              if (onDevice != null)
                _menuItem(
                  'device',
                  'Audio interface',
                  icon: Icons.settings_input_component,
                ),
              if (onMonitor != null)
                _menuItem('monitor', 'Input monitor', icon: Icons.headphones),
              if (dropouts > 0)
                _menuItem(
                  'dropouts',
                  'Dropouts $dropouts',
                  icon: Icons.warning_amber_rounded,
                ),
              if (recording || take != null) ...[
                if (store.canOperate ||
                    store.canShareMixer ||
                    onDevice != null ||
                    onMonitor != null ||
                    dropouts > 0)
                  const PopupMenuDivider(),
                if (undo != null)
                  _menuItem('undo', undo.label, icon: Icons.undo),
                if (onMarker != null)
                  _menuItem('marker', 'Add marker', icon: Icons.outlined_flag),
                _menuItem(
                  'fit',
                  'Show whole take',
                  icon: Icons.fit_screen_outlined,
                ),
                if (recording || prepared)
                  _menuItem(
                    'follow',
                    recording ? 'Follow recording' : 'Follow playback',
                    icon: Icons.keyboard_tab,
                  ),
                _menuItem(
                  'waveforms',
                  _enlargeWaveforms
                      ? 'Normal waveforms'
                      : 'Enlarge quiet waveforms',
                  icon: Icons.graphic_eq,
                ),
              ],
              if (ofTake.isNotEmpty) ...[const PopupMenuDivider(), ...ofTake],
            ],
      at: ofTakeAt,
    );
    if (!mounted || action == null) return;
    switch (action) {
      case 'new':
        await _newTake();
      case 'web_access':
        await showConsoleDialog<void>(
          context,
          builder: (_) => ListenableBuilder(
            listenable: store,
            builder: (context, _) => ConsolePanelDialog(
              title: 'Web access',
              sections: [_WebHostingSettings(store: store)],
            ),
          ),
        );
      case 'soundcheck':
        onSoundcheck?.call();
      case 'plugins':
        onPlugins?.call();
      case 'device':
        onDevice?.call();
      case 'monitor':
        onMonitor?.call();
      case 'dropouts':
        showConsoleNotice(context, ConsoleNotice(dropoutsHelp(store)));
      case 'undo':
        if (undo != null) await _undo(undo.takeId);
      case 'marker':
        onMarker?.call();
      case 'fit':
        setState(() => _fitTimelineRequest++);
      case 'waveforms':
        _switchWaveforms();
      case 'follow':
        setState(() => _followTimelineRequest++);
      case 'rename':
        if (take != null) await _renameTake(take['id'] as String);
      case 'goto':
        if (take != null) await _goToTime(take);
      case 'loop':
        if (take != null) await _setLoop(take);
      case 'clear_loop':
        if (take != null) await _clearLoop(take);
      case 'export':
        if (take != null) {
          await _transferTake(importing: false, takeId: take['id'] as String);
        }
      case 'snapshot':
        if (take != null) await _editSnapshot(take['id'] as String);
      case 'recall':
        if (take != null) await _recallLinkedSnapshot(take['id'] as String);
      case 'unlink':
        if (take != null) {
          await _editSnapshot(take['id'] as String, remove: true);
        }
      case 'delete':
        if (take != null) {
          await _deleteTake(store, take['id'] as String, _takeName(take));
        }
    }
  }

  Widget _workspace(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([
      store,
      widget.place,
      widget.plugins?.overview,
      widget.insertStop?.changes,
    ]),
    builder: (context, _) {
      final p = ConsolePalette.of(context);
      final s = store.state;
      final transport = '${s['transport'] ?? 'stopped'}';
      final mode = '${s['input_mode'] ?? 'live'}';
      final soundcheck = mode == 'soundcheck';
      final recovery = mode.toLowerCase().contains('recovery');
      // The restore panel owns the only return action while manual routing is out.
      final manualRestore = recovery && s['manual_routing'] == true;
      final recording = transport == 'recording';
      // Record is the default transport mode. Both modes share the track
      // arrangement; soundcheck and recovery imply Playback controls.
      final playbackView =
          !recording && (soundcheck || recovery || _playbackView);
      final selectedTake = s['selected_take_id'];
      if (recording && selectedTake is String) {
        _capturePreviewId = selectedTake;
        _previewTakeId = selectedTake;
      } else if (_capturePreviewId != null) {
        _previewTakeId = _capturePreviewId;
        if (store.takes.any((take) => take['id'] == _capturePreviewId)) {
          _capturePreviewId = null;
        }
      }
      final completed = store.takes.where((t) => t['complete'] == true).toList()
        ..sort((a, b) => _takeTimestamp(b).compareTo(_takeTimestamp(a)));
      final previewId = recording || soundcheck
          ? selectedTake as String?
          : _draftId != null && !playbackView
          ? null
          : _previewTakeId ??
                (completed.any((t) => t['id'] == selectedTake)
                    ? selectedTake as String?
                    : completed.firstOrNull?['id'] as String?);
      final take = store.takes.where((t) => t['id'] == previewId).firstOrNull;
      final prepared = soundcheck && previewId == selectedTake;
      if (soundcheck && !_startingPlay) store.places.remove(selectedTake);
      final enabled =
          store.canOperate &&
          store.connected &&
          !store.pending &&
          s['available'] == true;
      final caps = s['capabilities'] is Map
          ? s['capabilities'] as Map
          : const {};
      final device = store.devices
          .where((d) => d['id'] == s['selected_device_id'])
          .firstOrNull;
      final rate = recording
          ? s['sample_rate']
          : take?['sample_rate'] ?? s['sample_rate'] ?? device?['sample_rate'];
      final recordReason = recordUnavailable(
        store,
        starting: _startingRecord,
        interfaceChanged:
            _draftId != null && _draftDeviceId != s['selected_device_id'],
      );
      final canExport =
          take?['complete'] == true &&
          _localTransferAvailable &&
          store.connected &&
          s['input_mode'] == 'live' &&
          transport == 'stopped' &&
          !store.pending &&
          !_transferBusy;
      final canRecord =
          _canPrepare &&
          caps['recording'] == true &&
          store.recordingAccessHint == null &&
          !_startingRecord &&
          device != null &&
          (device['input_channels'] as num? ?? 0) > 0 &&
          (_draftId == null || _draftDeviceId == s['selected_device_id']);
      final canPlay =
          enabled &&
          !recording &&
          !recovery &&
          !_startingPlay &&
          (!_editingLink || soundcheck) &&
          !_transferBusy &&
          (soundcheck || _playbackUnavailableReason == null) &&
          (take?['complete'] == true || soundcheck);
      final canSeek =
          enabled && prepared && caps['seek'] == true && take != null;
      // A part can be marked before the take plays.
      final loops =
          caps['loop'] == true &&
          take?['complete'] == true &&
          store.canOperate &&
          (prepared || playbackView && !soundcheck && !recovery);
      final marked = loops ? store.ranges[previewId] : null;
      // And it can be told where to play from.
      final waits =
          take?['complete'] == true &&
          store.canOperate &&
          _playbackUnavailableReason == null &&
          playbackView &&
          !soundcheck &&
          !recovery;
      final place = waits ? store.places[previewId] : null;
      final keepsMarkers =
          store.hasMarkers && store.canOperate && store.connected;
      final addMarker =
          keepsMarkers &&
              previewId != null &&
              (recording || playbackView && take?['complete'] == true)
          ? ([double? at]) => _addMarker(previewId, at ?? place?.toDouble())
          : null;
      final playReason = !store.connected
          ? recorderGone(store)
          : !store.canOperate
          ? recorderViewOnly
          : recovery
          ? 'Bring back the live inputs first.'
          : store.pending || _startingPlay || _editingLink
          ? recorderWaits
          : _transferBusy
          ? _transferRuns
          : s['available'] != true
          ? _liveFirst
          : _playbackUnavailableReason != null && !soundcheck
          ? _playbackUnavailableReason
          : take?['complete'] != true && !soundcheck
          ? 'Open a take first.'
          : null;

      // Channel layout for the Record view comes from the host, never from a
      // mixer model: the capture interface's input count and capture names.
      final peaks = s['live_peaks'] is List
          ? s['live_peaks'] as List
          : const [];
      final deviceInputs = (device?['input_channels'] as num?)?.toInt() ?? 0;
      final stateChannels = recorderChannelCount(s);
      final channels =
          (recording
                  ? (stateChannels > 0 ? stateChannels : peaks.length)
                  : (deviceInputs > 0 ? deviceInputs : stateChannels))
              .clamp(0, 64);
      final captureNames =
          s['capture_channel_names'] is List &&
              (s['capture_channel_names'] as List).isNotEmpty
          ? s['capture_channel_names']
          : s['channel_names'];
      final names = recorderChannelNames({'channel_names': captureNames});
      final nextName = nextTakeName(store.takes);
      final recordTitle = recording && take != null
          ? _takeName(take)
          : _draftName ?? nextName;
      final kHz = rate is num && rate > 0
          ? '${(rate / 1000).toStringAsFixed(rate % 1000 == 0 ? 0 : 1)} kHz'
          : null;
      final format = [
        ?kHz,
        ?recorderBits(s['capture_sample_format']),
        if (channels > 0) '$channels ch',
      ].join(', ');
      final remaining = recorderRemainingLabel(
        s['disk_free_bytes'],
        channels,
        s['sample_rate'] ?? device?['sample_rate'],
      );
      // A phone on its side has room for one row of keys and one surface over
      // the tracks.
      final size = MediaQuery.sizeOf(context);
      final low = AppDesign.landscapePhone(size);
      final wordless =
          size.width < AppDesign.phoneBreakpoint && consoleLargeText(context);
      final tight = size.width < AppDesign.phoneBreakpoint && !low;
      // A small phone with large text. Lines give way there, so that a few
      // tracks stay in view.
      final cramped = tight && wordless && size.height < _shortWindowHeight;
      // All keys fit in the bar, and what stands under the tracks is in More.
      final oneBar = size.width >= AppDesign.compactToolbarBreakpoint;
      final roomy = oneBar || low;
      final openDevice = store.connected
          ? () => showRecorderSetup(
              context,
              store,
              tab: RecorderSetupTab.interface,
              insertStop: widget.insertStop,
              takeGain: _gainOf(take),
            )
          : null;
      final openMonitor = store.connected
          ? () =>
                showRecorderSetup(
                  context,
                  store,
                  tab: RecorderSetupTab.monitor,
                  insertStop: widget.insertStop,
                )
          : null;
      final dropouts = (s['xruns'] as num?)?.toInt() ?? 0;
      final monitorState = !playbackView && recorderMonitorSupported(s)
          ? RecorderMonitorSummary.fromState(s)
          : null;
      final monitorError = playbackView
          ? null
          : RecorderMonitorSummary.fromState(s).error;
      final note = playbackView
          ? null
          : monitorError != null
          ? recorderReason(monitorError, fallback: monitoringStopped)
          : recording
          ? _inputWarning(s['capture_warning'])
          // Without an interface the place of the tracks has the key for it.
          : store.connected &&
                (take != null ||
                    device != null ||
                    s['device_restore_reason'] != null)
          ? recordReason
          : null;
      // One line under the name, which has its place at all times.
      final warning = [
        if (dropouts > 0) 'Dropouts $dropouts',
        ?note,
      ].join('. ');

      final listening = soundcheck && _listening;
      final soundcheckKey = Builder(
        builder: (anchor) => RecorderKey(
          label: listening
              ? 'Close'
              : soundcheck
              ? 'Return to live'
              : roomy
              ? 'Soundcheck'
              : 'Start',
          semanticLabel: listening
              ? 'Close playback'
              : soundcheck
              ? 'Return to live inputs'
              : 'Start soundcheck',
          width: _soundcheckKeyWidth,
          onPressed: soundcheck
              ? (enabled && !manualRestore ? _returnLive : null)
              : canPlay
              ? () => _playSelected(previewId, anchor, throughMixer: true)
              : null,
          unavailableReason: soundcheck ? recorderWaits : playReason,
        ),
      );
      final offersSoundcheck = soundcheck || _playbackOffered;
      // Inputs while recording is set up, a saved take in playback.
      final hasPlugins =
          widget.plugins?.overview.value.available == true &&
          store.connected &&
          s['available'] == true &&
          !recovery &&
          (playbackView ? (take?['complete'] == true) : channels > 0);
      final pluginsShown = hasPlugins && widget.place.plugins;
      widget.place.pluginsShown = pluginsShown;
      final modes = !playbackView && !_playbackOffered
          ? null
          : RecorderModes(
              children: [
                RecorderMode(
                  label: 'Recording',
                  selected: !playbackView,
                  onPressed: !playbackView
                      ? () {}
                      : listening
                      ? (enabled ? _closeForRecording : null)
                      : soundcheck || recovery
                      ? null
                      : () => setState(() => _playbackView = false),
                  unavailableReason: listening ? recorderWaits : _liveFirst,
                ),
                RecorderMode(
                  label: 'Playback',
                  selected: playbackView,
                  onPressed: playbackView
                      ? () {}
                      : recording
                      ? null
                      : () => setState(() => _playbackView = true),
                  unavailableReason: 'Stop recording to open playback.',
                ),
              ],
            );
      // Next to a name that would be cut off it starts from More.
      final barSoundcheck =
          roomy &&
          playbackView &&
          offersSoundcheck &&
          (soundcheck ||
              !oneBar ||
              size.width >= AppDesign.settingsSidebarBreakpoint);
      // A narrow phone has no room for it beside the words, only More has.
      // On a small tablet the key that ends a soundcheck takes its place.
      final barMarker = tight
          ? modes == null || !wordless && size.width >= _markerBreakpoint
          : !(oneBar &&
                barSoundcheck &&
                size.width < AppDesign.settingsSidebarBreakpoint);
      void openTools(BuildContext anchor, [Offset? ofTakeAt]) => _openTools(
        anchor,
        ofTakeAt: ofTakeAt,
        take: take,
        prepared: prepared,
        enabled: enabled,
        recording: recording,
        soundcheck: soundcheck,
        canSeek: canSeek,
        loops: loops,
        canExport: canExport,
        dropouts: dropouts,
        soundcheckReason: playReason,
        onSoundcheck:
            roomy && playbackView && offersSoundcheck && !barSoundcheck
            ? () => _playSelected(previewId, anchor, throughMixer: true)
            : null,
        onDevice: roomy ? openDevice : null,
        onMonitor: roomy && monitorState != null ? openMonitor : null,
        onMarker: barMarker ? null : addMarker,
        onPlugins: hasPlugins && !pluginsShown ? _openPlugins : null,
      );
      // For who has some. On a small tablet the keys that sound go first.
      final barPlugins =
          hasPlugins &&
          widget.plugins!.overview.value.found &&
          !wordless &&
          size.width >= AppDesign.narrowBreakpoint &&
          (!oneBar ||
              !barSoundcheck ||
              size.width >=
                  (widget.insertStop?.shown == true
                      ? _deviceBreakpoint
                      : AppDesign.settingsSidebarBreakpoint));
      final more = Builder(
        builder: (anchor) => ConsoleIconButton(
          label: 'More recorder actions',
          onPressed: () => openTools(anchor),
          child: Icon(
            Icons.more_vert,
            size: AppDesign.spaceXl + AppDesign.spaceXs,
            color: p.mutedText,
          ),
        ),
      );
      // The time and the keys keep their places when the page goes from
      // recording to playback.
      Widget desk(
        Widget Function({required bool words}) title,
        Widget clock,
        Widget transport, {
        double leastTitle = 0,
      }) {
        final keys = [
          if (widget.insertStop?.shown == true &&
              RecorderPage.hasStopKey(context))
            widget.insertStop!.stopKey(),
          if (barSoundcheck) soundcheckKey,
          if (barPlugins)
            SizedBox(
              width: AppDesign.touchTarget,
              child: RecorderKey(
                label: 'Plugins',
                icon: Icons.extension_outlined,
                iconOnly: true,
                expand: true,
                selected: pluginsShown,
                onPressed: () => widget.place.plugins = !pluginsShown,
              ),
            ),
          if (store.hasMarkers && barMarker)
            SizedBox(
              width: AppDesign.touchTarget,
              child: RecorderKey(
                label: 'Add marker',
                icon: Icons.outlined_flag,
                iconOnly: true,
                expand: true,
                onPressed: addMarker,
                unavailableReason: !store.connected
                    ? recorderGone(store)
                    : !store.canOperate
                    ? recorderViewOnly
                    : playbackView
                    ? 'Open a take first.'
                    : 'Start recording first.',
              ),
            ),
          SizedBox(width: _transportWidth, child: transport),
        ];
        return RecorderHeader(
          onMixer: widget.onMixer,
          clock: clock,
          title: title,
          leastTitle: leastTitle,
          device: size.width < _deviceBreakpoint
              ? null
              : ConsoleButton(
                  variant: ConsoleButtonVariant.quiet,
                  accent: p.mutedText,
                  alignment: MainAxisAlignment.end,
                  padding: ConsoleButtonPadding.none,
                  label: device == null ? 'No interface' : '${device['name']}',
                  onPressed: openDevice,
                ),
          keys: [
            if (oneBar) ...[
              ...keys,
              if (modes != null) SizedBox(width: _modesWidth, child: modes),
            ],
            more,
          ],
          under: oneBar
              ? const []
              : [
                  if (modes == null)
                    const Spacer()
                  else if (tight)
                    Expanded(child: modes)
                  else ...[
                    SizedBox(width: _modesWidth, child: modes),
                    const Spacer(),
                  ],
                  ...keys,
                ],
        );
      }

      final Widget header;
      if (!playbackView) {
        final clock = ListenableBuilder(
          listenable: store.live,
          builder: (context, _) => RecorderClockWell(
            text: _hms(recording ? store.state['recorded_frames'] : 0, rate),
            danger: recording,
            dim: !recording,
          ),
        );
        // A warning can be tapped, however little of it shows.
        Widget title({required bool words}) => !words && warning.isEmpty
            ? const SizedBox.shrink()
            : RecorderHelpTap(
          help: warning.isEmpty
              ? null
              : [?note, if (dropouts > 0) dropoutsHelp(store)].join(' '),
          child: RecorderTitle(
            title: recordTitle,
            warning: dropouts > 0 || recorderLastMinutes(s) != null,
            detail: _startingRecord && store.startIsSlow
                ? 'Waiting for the interface…'
                : warning.isNotEmpty
                ? warning
                : switch ([
                    if (remaining != null) '$remaining left',
                    if (format.isNotEmpty) format,
                  ].join(', ')) {
                    '' => null,
                    final detail => detail,
                  },
          ),
        );
        // While it starts or stops the key says so. A second tap does nothing,
        // so tapping twice never ends a take that was just begun.
        final record = _startingRecord && store.startIsSlow && !_cancelledStart
            ? ConsoleKey(
                label: 'Cancel',
                semanticLabel: 'Cancel recording start',
                height: AppDesign.touchTarget,
                horizontalPadding: AppDesign.spaceSm,
                expand: true,
                onPressed: store.canOperate ? _cancelStart : null,
                unavailableReason: recorderViewOnly,
              )
            : _startingRecord || _stoppingRecord
            ? ConsoleKey(
                label: _cancelledStart && _startingRecord
                    ? 'Cancelling…'
                    : _startingRecord
                    ? 'Starting…'
                    : 'Stopping…',
                height: AppDesign.touchTarget,
                horizontalPadding: AppDesign.spaceSm,
                expand: true,
                onPressed: null,
              )
            : recording
            ? ConsoleKey(
                label: 'Stop',
                icon: Icons.stop,
                height: AppDesign.touchTarget,
                horizontalPadding: AppDesign.spaceSm,
                tone: ConsoleKeyTone.danger,
                on: true,
                expand: true,
                onPressed: store.pending || !store.canOperate
                    ? null
                    : _stopRecord,
                unavailableReason: recorderWaits,
              )
            : ConsoleKey(
                label: 'Record',
                icon: Icons.fiber_manual_record,
                height: AppDesign.touchTarget,
                horizontalPadding: AppDesign.spaceSm,
                foreground: p.readable(p.mute),
                expand: true,
                onPressed: canRecord ? _record : null,
                unavailableReason: recordReason,
              );
        header = desk(title, clock, record);
      } else {
        final playLabel = _startingPlay
            ? 'Preparing…'
            : transport == 'playing'
            ? 'Pause'
            : transport == 'paused'
            ? 'Resume'
            : 'Play';
        final duration = take == null
            ? null
            : _hms(take['duration_frames'], take['sample_rate']);
        final playing = transport == 'playing';
        final play = Builder(
          builder: (anchor) => ConsoleKey(
            label: playLabel,
            glyph: _startingPlay
                ? const SizedBox.square(
                    dimension: AppDesign.iconSize,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : Icon(
                    playing ? Icons.pause : Icons.play_arrow,
                    size: AppDesign.spaceXl,
                  ),
            height: AppDesign.touchTarget,
            horizontalPadding: 0,
            expand: true,
            onPressed: canPlay ? () => _playSelected(previewId, anchor) : null,
            unavailableReason: playReason,
          ),
        );
        final stop = ConsoleKey(
          label: 'Stop playback',
          glyph: const Icon(Icons.stop, size: AppDesign.spaceXl),
          height: AppDesign.touchTarget,
          horizontalPadding: 0,
          expand: true,
          onPressed: soundcheck && enabled ? () => store.command('stop') : null,
          unavailableReason: soundcheck ? recorderWaits : 'Nothing is playing',
        );
        final clock = ListenableBuilder(
          listenable: store.live,
          builder: (context, _) => RecorderClockWell(
            text: _hms(
              prepared ? store.state['position_frames'] : place ?? 0,
              rate,
            ),
            dim: !prepared && place == null,
          ),
        );
        // The name of the take is the choice of another one.
        final takeName = take != null
            ? _takeName(take)
            : store.takes.isEmpty
            ? 'No takes'
            : 'Choose take';
        final trouble = roomy && soundcheck && !listening
            ? widget.mixerTrouble
            : null;
        final state = !roomy
            ? null
            : listening
            ? 'Listening on ${device?['name'] ?? 'this device'}'
            : recovery
            ? 'Live inputs not back yet'
            : soundcheck
            ? trouble ?? 'The mixer hears the take'
            : null;
        Widget title({required bool words}) => RecorderFieldKey(
          label: take == null ? 'Choose take' : 'Choose take, $takeName',
          onPressed: store.pending ? null : () => _openTakes(previewId),
          unavailableReason: recorderWaits,
          onMenu: take == null ? null : openTools,
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              if (words)
              Flexible(
                child: RecorderTitle(
                  title: takeName,
                  warning: dropouts > 0 || trouble != null,
                  detail: trouble == null && dropouts > 0
                      ? warning
                      : state ??
                            switch ([
                              ?duration,
                              _takeDate(take?['id']),
                            ].where((part) => part.isNotEmpty).join(', ')) {
                              '' => null,
                              final detail => detail,
                            },
                ),
              ),
              const ConsoleSelectArrow(),
            ],
          ),
        );
        header = desk(
          title,
          clock,
          Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(child: play),
              Expanded(child: stop),
            ],
          ),
          leastTitle: AppDesign.touchTarget,
        );
      }

      final pluginScope = !hasPlugins
          ? null
          : playbackView
          ? PluginScope.recording(take!['id'] as String)
          : const PluginScope.inputs();
      final tracks = ConsoleSections(
        children: [
          Expanded(
            child: playbackView && take == null && !soundcheck && !recovery
                ? _emptyWorkspace()
                : !playbackView &&
                      !recording &&
                      take == null &&
                      device == null &&
                      openDevice != null
                ? ConsoleStatus(
                    label: 'No audio interface',
                    icon: Icons.graphic_eq,
                    framed: false,
                    action: ConsoleButton(
                      label: 'Choose interface',
                      variant: ConsoleButtonVariant.primary,
                      size: ConsoleButtonSize.large,
                      onPressed: openDevice,
                    ),
                  )
                : RecorderArrangement(
                    store: store,
                    previewTakeId: previewId,
                    inputChannels: playbackView ? 0 : channels,
                    inputNames: playbackView ? const {} : names,
                    inputSampleRate: playbackView
                        ? null
                        : (device?['sample_rate'] as num?)?.toDouble(),
                    enlargeWaveforms: _enlargeWaveforms,
                    fitRequest: _fitTimelineRequest,
                    followRequest: _followTimelineRequest,
                    loopStartFrame: marked?.$1,
                    loopEndFrame: marked?.$2,
                    loopOn: !store.rangesOff.contains(previewId),
                    onLoopToggle: marked != null && previewId != null
                        ? () => _toggleLoop(previewId)
                        : null,
                    onLoopClear: marked != null && take != null
                        ? () => _clearLoop(take)
                        : null,
                    onEnlarge: _switchWaveforms,
                    place: place,
                    onPlace: waits && previewId != null
                        ? (frame) => setState(
                            () => frame == 0
                                ? store.places.remove(previewId)
                                : store.places[previewId] = frame,
                          )
                        : null,
                    onMarker: addMarker,
                    onMarkerMenu: keepsMarkers && previewId != null
                        ? (flag, marker, {at}) => _openMarker(
                            flag,
                            previewId,
                            marker,
                            at: at,
                            frames: loops
                                ? (take?['duration_frames'] as num?)?.toInt()
                                : null,
                          )
                        : null,
                    onMarkerRename: keepsMarkers && previewId != null
                        ? (marker) => _renameMarker(previewId, marker)
                        : null,
                    onMarkerMove:
                        keepsMarkers &&
                            !recording &&
                            previewId != null &&
                            take?['complete'] == true
                        ? (marker, frame) => _changeMarkers('move_marker', {
                            'take_id': previewId,
                            'id': marker.id,
                            'frame': frame,
                          })
                        : null,
                    onUndo: previewId == null ? null : () => _undo(previewId),
                    inUse: !pluginsShown,
                    plugins: pluginScope == null
                        ? const {}
                        : widget.plugins!.overview.value.marksOf(pluginScope),
                    offersPlugins:
                        hasPlugins && widget.plugins!.overview.value.found,
                    onPlugins: hasPlugins ? _openPlugins : null,
                    onPlayPause: _pauseOrResume,
                    // Also while the recorder is busy: a drag can follow a click.
                    onLoopSelection:
                        store.connected && loops && previewId != null
                        ? (start, end, frames) =>
                              _keepRange(previewId, (start, end), frames)
                        : null,
                  ),
          ),
        ],
      );
      final interface = ConsoleLinkRow(
        label: 'Audio interface',
        value: device == null ? 'None' : '${device['name']}',
        onPressed: openDevice == null ? null : (_) => openDevice(),
      );
      final rows = ConsoleSections(
        children: [
          if (!roomy && playbackView && offersSoundcheck)
            SizedBox(
              height: ConsoleLinkRow.heightOf(context),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Expanded(
                      child: RecorderTitle(
                        title: listening ? 'Listening' : 'Soundcheck',
                        warning:
                            soundcheck &&
                            !listening &&
                            widget.mixerTrouble != null,
                        detail:
                            cramped &&
                                !recovery &&
                                (listening ||
                                    !soundcheck ||
                                    widget.mixerTrouble == null)
                            ? null
                            : listening
                            ? [
                                '${device?['name'] ?? 'Audio output'}',
                                ?store.recorderComputer,
                              ].join(', ')
                            : recovery
                            ? 'Live inputs not back yet'
                            : soundcheck
                            ? widget.mixerTrouble ?? 'The mixer hears the take'
                            : null,
                      ),
                    ),
                    soundcheckKey,
                  ],
                ),
              ),
            ),
          if (monitorState != null)
            ListenableBuilder(
              listenable: store.live,
              builder: (context, _) => RecorderMonitorRow(
                monitor: RecorderMonitorSummary.fromState(store.state),
                onPressed: openMonitor,
              ),
            ),
          if (!roomy) interface,
        ],
      );
      final plugins = !pluginsShown
          ? null
          : widget.plugins!.view(
              place: widget.place.pluginPlace,
              onClose: () => widget.place.plugins = false,
              PluginTarget(
                scope: pluginScope!,
                title: playbackView ? _takeName(take!) : 'Inputs',
                channels: playbackView ? recorderChannelCount(take) : channels,
                names: playbackView ? recorderChannelNames(take!) : names,
                others: [
                  if (playbackView) (const PluginScope.inputs(), 'Inputs'),
                  for (final other in completed)
                    if (!playbackView || other['id'] != previewId)
                      (
                        PluginScope.recording(other['id'] as String),
                        _takeName(other),
                      ),
                ],
              ),
            );
      // The tracks stay as they were left while the plugins lie over them.
      final body = Stack(
        fit: StackFit.expand,
        children: [
          Offstage(
            offstage: pluginsShown,
            child: ExcludeFocus(
              excluding: pluginsShown,
              child: Padding(
                padding: const EdgeInsets.all(AppDesign.spaceMd),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceMd,
                  children: [
                    Expanded(child: tracks),
                    // In the bar and in More. Only what sounds now keeps its
                    // row.
                    if (!roomy || !low && monitorState?.active == true) rows,
                  ],
                ),
              ),
            ),
          ),
          ?plugins,
        ],
      );

      // Only the recorder computer can recover a take, and only once.
      final canRecover =
          store.connected &&
          store.canAdminRemote &&
          (store.error == null ||
              store.error == recordingProblem('${s['capture_error']}')) &&
          s['control_error'] == null &&
          !_takeAvailable('${s['selected_take_id']}') &&
          '${s['capture_error']}'.toLowerCase().contains('recover take');

      // The program or the computer ended in the middle of the newest take.
      // Nothing else tells of it after the next start.
      final newest = store.takes.isEmpty
          ? null
          : store.takes.reduce(
              (a, b) => _takeTimestamp(b) > _takeTimestamp(a) ? b : a,
            );
      final cutShort =
          newest != null &&
          newest['complete'] == false &&
          newest['duration_frames'] is num &&
          (newest['duration_frames'] as num) > 0 &&
          newest['id'] != s['selected_take_id'] &&
          store.canAdminRemote &&
          store.error == null &&
          s['capture_error'] == null &&
          !_startingRecord &&
          _canPrepare;

      final problem = ConsoleFeedback(
        problem: true,
        action: canRecover || cutShort ? 'Recover' : null,
        onAction: canRecover || cutShort ? _openFailedTake : null,
        message: !store.connected
            ? recorderGone(store)
            // The last failure is no news while the next try runs.
            : _startingRecord
            ? null
            : store.error ??
                  (s['control_error'] != null
                      ? 'The recorder does not answer. Audio may still be running.'
                      : s['capture_error'] != null
                      ? recordingProblem('${s['capture_error']}')
                      : s['playback_error'] != null
                      ? recorderReason(
                          s['playback_error'],
                          fallback: 'Playback stopped. Check the interface.',
                        )
                      : s['error'] != null
                      ? recordingProblem('${s['error']}')
                      : cutShort
                      ? 'The last recording was cut short.'
                      : null),
      );

      // What comes and goes lies over the tracks and moves nothing.
      final notes = <Widget>[
        if (_transferBusy)
          RecorderSurface(
            child: Row(
              spacing: AppDesign.spaceMd,
              children: [
                const SizedBox.square(
                  dimension: AppDesign.iconSize,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
                Expanded(
                  child: ListenableBuilder(
                    listenable: store.live,
                    builder: (_, _) => ConsoleText(_transferText()),
                  ),
                ),
                ConsoleKey(
                  label: 'Cancel',
                  semanticLabel: 'Cancel import or export',
                  onPressed: _cancelTransfer,
                ),
              ],
            ),
          ),
      ];
      // This one stays until it is done, so it has a place of its own.
      final restore = <Widget>[
        if (manualRestore)
          ConsoleGroup(
            title: 'Restore live inputs',
            children: [
              const ConsoleText(
                'Switch the mixer back to its live inputs, then confirm. '
                'Recording and playback wait for this.',
              ),
              ConsoleKey(
                label: 'Confirm live inputs',
                expand: true,
                onPressed: enabled ? _returnManualLive : null,
                unavailableReason: recorderWaits,
              ),
            ],
          ),
        if (recovery && s['manual_routing'] != true)
          ConsoleGroup(
            title: 'Restore live inputs',
            children: [
              const ConsoleText(
                'The mixer may still play a take instead of its inputs. '
                'Recording and playback wait for this.',
              ),
              ConsoleKeys(
                children: [
                  ConsoleKey(
                    label: 'Return to live',
                    expand: true,
                    onPressed: enabled && transport == 'stopped'
                        ? _rebindRecovery
                        : null,
                    unavailableReason: recorderWaits,
                  ),
                  ConsoleKey(
                    label: 'Already restored',
                    expand: true,
                    onPressed: enabled && transport == 'stopped'
                        ? _keepRouting
                        : null,
                    unavailableReason: recorderWaits,
                  ),
                ],
              ),
            ],
          ),
      ];
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          header,
          problem,
          InlineFeedbackView(controller: _problem),
          InlineFeedbackView(controller: _feedback),
          Expanded(
            child: LayoutBuilder(
              builder: (context, box) {
                // The ruler, a track and the rows under it stay in view.
                final kept =
                    AppDesign.spaceMd * 3 +
                    AppDesign.touchTarget * 2 +
                    (roomy ? 0 : ConsoleLinkRow.heightOf(context) * 2);
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (restore.isNotEmpty)
                      ConstrainedBox(
                        constraints: BoxConstraints(
                          maxHeight: max(
                            box.maxHeight / 3,
                            box.maxHeight - kept,
                          ),
                        ),
                        child: SingleChildScrollView(
                          padding: const EdgeInsets.fromLTRB(
                            AppDesign.spaceMd,
                            AppDesign.spaceMd,
                            AppDesign.spaceMd,
                            0,
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            spacing: AppDesign.spaceMd,
                            children: restore,
                          ),
                        ),
                      ),
                    Expanded(
                      child: Stack(
                        fit: StackFit.expand,
                        children: [
                          body,
                          if (notes.isNotEmpty)
                            Align(
                              alignment: Alignment.topCenter,
                              child: SingleChildScrollView(
                                padding: const EdgeInsets.all(
                                  AppDesign.spaceMd,
                                ),
                                child: Column(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  spacing: AppDesign.spaceMd,
                                  children: notes,
                                ),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ],
      );
    },
  );

  Future<void> _rebindRecovery() async {
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Is this the same mixer?',
      message:
          'OpenFader sets its inputs back to what they were before playback, '
          'on this mixer.',
      confirmLabel: 'Same mixer, return to live',
    );
    if (!confirmed || !mounted) return;
    final sent = await _send('rebind_recovery', const {});
    // It has compared the inputs and changed nothing so far.
    if (sent && mounted && store.error == null) await _returnLive();
  }

  Future<void> _keepRouting() async {
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Are the live inputs back?',
      message:
          'For when you set them back on the mixer yourself. OpenFader '
          'compares them with those before playback and changes nothing.',
      confirmLabel: 'Live inputs restored',
    );
    if (!confirmed || !mounted) return;
    final sent = await _send('accept_current_routing', {
      'accept_current': true,
    });
    if (!sent ||
        !mounted ||
        store.error == null ||
        !store.connected ||
        store.state['input_mode'] != 'recovery_required' ||
        store.state['transport'] != 'stopped') {
      return;
    }
    // The mixer may be gone for good, or its inputs were meant to change.
    final unchecked = await showConsoleConfirmation(
      context,
      title: 'Continue without the check?',
      message:
          '${store.error} OpenFader then forgets how the inputs were before '
          'playback. Check on the mixer that every channel has its live input.',
      confirmLabel: 'Inputs checked, continue',
      danger: true,
    );
    if (!unchecked || !mounted) return;
    await _send('accept_current_routing', {
      'accept_current': true,
      'unchecked': true,
    });
  }

  /// The name above opens the takes, and importing one is there too.
  Widget _emptyWorkspace() {
    final imports = store.takes.isEmpty && _localTransferAvailable;
    return ConsoleStatus(
      label: store.takes.isEmpty ? 'No takes yet' : 'No take open',
      icon: Icons.graphic_eq,
      framed: false,
      action: store.takes.isEmpty && !imports
          ? null
          : ConsoleReasonTap(
              reason: imports
                  ? _transferBusy
                        ? _transferRuns
                        : _canPrepare
                        ? null
                        : _liveFirst
                  : store.pending
                  ? recorderWaits
                  : null,
              child: ConsoleButton(
                label: imports ? 'Import take' : 'Choose take',
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.large,
                onPressed: imports
                    ? _canPrepare && !_transferBusy
                          ? () => _transferTake(importing: true)
                          : null
                    : store.pending
                    ? null
                    : () => _openTakes(null),
              ),
            ),
    );
  }

  Future<void> _recoverTake(String id) async {
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Recover take?',
      message: 'Keeps the recording up to where it was last saved.',
      confirmLabel: 'Recover take',
    );
    if (confirmed && mounted) {
      await _send('recover_take', {'take_id': id, 'confirm': true});
    }
  }

  Future<void> _renameTake(String id) async {
    final take = store.takes.where((take) => take['id'] == id).firstOrNull;
    if (take == null) return;
    final old = _takeName(take);
    final entered = await showConsoleNameDialog(
      context,
      title: 'Rename take',
      confirmLabel: 'Rename',
      initialValue: old,
      maxLength: 120,
      typeOver: true,
    );
    final name = entered?.trim() ?? '';
    if (name.isEmpty || name == old || !mounted) return;
    if (!await insertsStopped(context, widget.insertStop) || !mounted) return;
    await _send('rename_take', {'take_id': id, 'name': name});
  }

  Future<void> _deleteTake(RecorderStore store, String id, String name) async {
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Delete take?',
      message:
          '“$name” and its audio are removed from the recorder computer. '
          'This cannot be undone.',
      confirmLabel: 'Delete take',
      danger: true,
    );
    if (!confirmed || !mounted) return;
    if (!await _send('delete_take', {'take_id': id, 'confirm': true})) return;
    if (!mounted || store.takes.any((take) => take['id'] == id)) return;
    setState(() {
      if (_previewTakeId == id) _previewTakeId = null;
      if (_capturePreviewId == id) _capturePreviewId = null;
      store.ranges.remove(id);
      store.rangesOff.remove(id);
      store.places.remove(id);
      store.undo.forget(id);
    });
    await _forgetTake(id);
  }

  /// Removes what this device keeps for a take that was deleted.
  Future<void> _forgetTake(String id) async {
    try {
      if (await _namesLoaded && mounted && _importNames.containsKey(id)) {
        setState(() => _importNames = {..._importNames}..remove(id));
        await _writeJsonPref(_importNamesKey, _importNames);
      }
      if (await _linksLoaded && mounted && _snapshotLinks.containsKey(id)) {
        setState(() => _snapshotLinks = {..._snapshotLinks}..remove(id));
        await _writeJsonPref(_snapshotKey, _snapshotLinks);
      }
    } catch (_) {
      _fail('Take deleted. Its name or snapshot link is still on this device.');
    }
  }
}

class _PrepareTakeDialog extends StatefulWidget {
  const _PrepareTakeDialog({required this.store});
  final RecorderStore store;
  @override
  State<_PrepareTakeDialog> createState() => _PrepareTakeDialogState();
}

class _PrepareTakeDialogState extends State<_PrepareTakeDialog> {
  final _name = TextEditingController();
  String? _deviceId, _error;
  bool _preparing = false;
  @override
  void initState() {
    super.initState();
    _deviceId = widget.store.state['selected_device_id'] as String?;
    _name.text = nextTakeName(widget.store.takes);
    widget.store.refreshDevices();
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _prepare() async {
    final store = widget.store;
    final name = _name.text.trim();
    if (name.isEmpty ||
        name.runes.length > 120 ||
        utf8.encode(name).length > 512 ||
        name.runes.any((c) => c < 32 || (c >= 127 && c <= 159))) {
      setState(
        () => _error = name.isEmpty
            ? 'Enter a take name.'
            : 'Use a shorter name, at most 120 characters.',
      );
      return;
    }
    final id = _deviceId;
    if (id == null || _preparing || store.pending) return;
    setState(() {
      _preparing = true;
      _error = null;
    });
    if (store.state['selected_device_id'] != id) {
      await store.command('select_device', {'device_id': id});
    }
    if (!mounted) return;
    final device = store.devices.where((d) => d['id'] == id).firstOrNull;
    if (store.error != null ||
        store.state['selected_device_id'] != id ||
        store.state['input_mode'] != 'live' ||
        store.state['transport'] != 'stopped' ||
        device == null ||
        (device['input_channels'] as num? ?? 0) <= 0) {
      setState(() {
        _preparing = false;
        _error =
            store.error ??
            (device == null || (device['input_channels'] as num? ?? 0) <= 0
                ? 'This interface has no inputs. Choose another.'
                : recorderBusy(store) ?? recorderWaits);
      });
      return;
    }
    Navigator.pop(context, (name: name, deviceId: id));
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final store = widget.store;
      final devices = store.devices
          .where((d) => (d['input_channels'] as num? ?? 0) > 0)
          .toList();
      final device = devices.where((d) => d['id'] == _deviceId).firstOrNull;
      final busy = _preparing || store.pending;
      return ConsoleDialog(
        title: 'New take',
        scrollable: false,
        content: SizedBox(
          width: 440,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                TextField(
                  controller: _name,
                  autofocus: true,
                  enabled: !busy,
                  textCapitalization: TextCapitalization.sentences,
                  maxLength: 120,
                  decoration: InputDecoration(
                    labelText: 'Take name',
                    errorText: _error,
                  ),
                  onSubmitted: (_) {
                    if (device != null) _prepare();
                  },
                ),
                const SizedBox(height: AppDesign.spaceMd),
                ConsoleSelect<String?>(
                  label: 'Audio interface',
                  displayLabel: device == null ? 'Choose an interface' : null,
                  value: device == null ? null : _deviceId,
                  expand: true,
                  maxWidth: double.infinity,
                  options: [
                    for (final d in devices) ('${d['id']}', '${d['name']}'),
                  ],
                  onChanged: busy || devices.isEmpty
                      ? null
                      : (id) => setState(() => _deviceId = id),
                ),
                const SizedBox(height: AppDesign.spaceSm),
                Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Expanded(
                      child: ConsoleText(
                        device != null
                            ? 'Records all ${device['input_channels']} inputs'
                            : devices.isNotEmpty
                            ? ''
                            : store.state['device_scan_pending'] == true
                            ? 'Searching for interfaces'
                            : recorderReason(
                                    store.state['device_scan_error'],
                                  ) ??
                                  noRecorderInterface,
                        tone: ConsoleTextTone.muted,
                      ),
                    ),
                    ConsoleKey(
                      label: 'Refresh',
                      semanticLabel: 'Refresh interfaces',
                      icon: Icons.refresh,
                      horizontalPadding: AppDesign.spaceSm,
                      onPressed:
                          busy || store.state['device_scan_pending'] == true
                          ? null
                          : store.refreshDevices,
                      unavailableReason: recorderWaits,
                    ),
                  ],
                ),
                const SizedBox(height: AppDesign.spaceSm),
                ConsoleText(
                  'Recording starts when you tap Record.',
                  tone: ConsoleTextTone.muted,
                ),
              ],
            ),
          ),
        ),
        actions: consoleDialogActions(
          context,
          canCancel: !busy,
          confirmLabel: _preparing ? 'Preparing…' : 'Create take',
          onConfirm: !busy && store.connected && device != null
              ? _prepare
              : null,
        ),
      );
    },
  );
}

class _RemoteAccessOptions extends StatefulWidget {
  const _RemoteAccessOptions({required this.store});
  final RecorderStore store;
  @override
  State<_RemoteAccessOptions> createState() => _RemoteAccessOptionsState();
}

class _RemoteAccessOptionsState extends State<_RemoteAccessOptions> {
  final password = TextEditingController();
  @override
  void dispose() {
    password.dispose();
    super.dispose();
  }

  Future<void> _setPassword() async {
    final store = widget.store;
    if (store.remotePending || password.text.isEmpty) return;
    await store.remoteAction('password', password.text);
    if (mounted && store.remoteError == null) password.clear();
  }

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final busy = store.remotePending;
    final enabled = store.remoteStatus['enabled'] == true;
    final secured = store.remoteStatus['password_required'] == true;
    return ConsoleSectionColumn(
      children: [
        ConsolePreferenceRow(
          label: 'App connections',
          description: enabled ? 'Port ${store.remoteStatus['port']}' : null,
          trailing: ConsoleSwitch(
            label: 'App connections',
            value: enabled,
            onChanged: busy
                ? null
                : (on) => store.remoteAction(on ? 'enable' : 'disable'),
          ),
        ),
        ValueListenableBuilder(
          valueListenable: password,
          builder: (context, value, _) => ConsoleFieldRow(
            label: 'Password',
            hint: secured ? 'Set' : 'None',
            controller: password,
            obscure: true,
            enabled: !busy,
            onSubmitted: (_) => _setPassword(),
            end: ConsoleSectionRow(
              children: [
                // Before the other key, which so keeps its place.
                if (secured)
                  ConsoleKey(
                    label: 'Remove',
                    semanticLabel: 'Remove password',
                    section: true,
                    width: AppDesign.touchTarget * 2,
                    onPressed: busy
                        ? null
                        : () => store.remoteAction('password', ''),
                  ),
                ConsoleKey(
                  label: 'Set',
                  semanticLabel: 'Set password',
                  section: true,
                  width: AppDesign.touchTarget + AppDesign.spaceLg,
                  onPressed: busy || value.text.isEmpty ? null : _setPassword,
                  unavailableReason: busy ? null : 'Type a password first',
                ),
              ],
            ),
          ),
        ),
        const ConsolePanelNote('A new password removes every device.'),
        if (store.recordingAccessHint case final hint?)
          ConsolePanelNote(hint, tone: ConsoleTextTone.warning),
        if (!kIsWeb && Platform.isMacOS)
          ConsoleKey(
            label: 'Allow recording',
            icon: Icons.mic_none,
            section: true,
            onPressed: busy ? null : () => store.remoteAction('allowRecording'),
          ),
        if (store.remoteAccess case final view?)
          RemoteClientAccess(
            view: view,
            busy: busy,
            section: true,
            onApply: store.setRemoteAccess,
            onRevoke: (id) => store.remoteAction('revoke', id),
          )
        else ...[
          if (store.remoteClients.isEmpty)
            const ConsolePanelNote('No joined devices'),
          for (final client in store.remoteClients)
            ConsoleSectionRow(
              children: [
                Expanded(
                  child: Container(
                    alignment: Alignment.centerLeft,
                    padding: const EdgeInsets.symmetric(
                      horizontal: AppDesign.spaceMd,
                    ),
                    child: ConsoleText(
                      client,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
                ConsoleIconKey(
                  label: 'Remove $client',
                  icon: Icons.delete_outline,
                  onPressed: busy
                      ? null
                      : () => store.remoteAction('revoke', client),
                ),
              ],
            ),
        ],
      ],
    );
  }
}

class _WebHostingSettings extends StatefulWidget {
  final RecorderStore store;
  const _WebHostingSettings({required this.store});
  @override
  State<_WebHostingSettings> createState() => _WebHostingSettingsState();
}

class _WebHostingSettingsState extends State<_WebHostingSettings> {
  String? _lastError;
  @override
  void initState() {
    super.initState();
    widget.store.addListener(_onStore);
    _onStore();
  }

  @override
  void didUpdateWidget(_WebHostingSettings oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.store != widget.store) {
      oldWidget.store.removeListener(_onStore);
      widget.store.addListener(_onStore);
      _lastError = null;
      _onStore();
    }
  }

  void _onStore() {
    final status = widget.store.remoteStatus;
    final browser =
        status['web_enabled'] == true || status['web_assets_available'] == true;
    final error =
        widget.store.remoteError ??
        (browser ? status['web_reason'] as String? : null);
    if (error != null && error != _lastError) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) showConsoleFeedback(context, error);
      });
    }
    _lastError = error;
  }

  @override
  void dispose() {
    widget.store.removeListener(_onStore);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final status = store.remoteStatus;
    final enabled = status['web_enabled'] == true;
    final available = status['web_assets_available'] == true;
    final urls =
        (status['web_urls'] as List?)?.whereType<String>().toList() ??
        const <String>[];
    final address = urls.firstOrNull;
    return ConsoleSectionColumn(
      children: [
        // Without the browser app there is nothing to switch on.
        if (enabled || available)
          ConsolePreferenceRow(
            label: 'Browser access',
            trailing: ConsoleSwitch(
              label: 'Browser access',
              value: enabled,
              onChanged: store.remotePending
                  ? null
                  : (on) =>
                        store.remoteAction(on ? 'web_enable' : 'web_disable'),
            ),
          ),
        if (enabled)
          ConsoleSectionRow(
            children: [
              Expanded(
                child: Container(
                  alignment: Alignment.centerLeft,
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceMd,
                  ),
                  child: ConsoleText(
                    address ?? 'No address yet',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    tone: address == null
                        ? ConsoleTextTone.muted
                        : ConsoleTextTone.normal,
                  ),
                ),
              ),
              ConsoleIconKey(
                label: 'Copy browser address',
                icon: Icons.copy,
                onPressed: address == null
                    ? null
                    : () async {
                        await Clipboard.setData(ClipboardData(text: address));
                        if (context.mounted) {
                          showConsoleFeedback(context, 'Address copied');
                        }
                      },
                unavailableReason: 'No address yet',
              ),
            ],
          ),
        ConsoleKey(
          label: 'Access settings',
          icon: Icons.phonelink_lock,
          section: true,
          width: double.infinity,
          trailing: const ConsoleEndIcon(Icons.chevron_right),
          onPressed: () => showConsoleDialog<void>(
            context,
            builder: (_) => ListenableBuilder(
              listenable: store,
              builder: (context, _) => ConsolePanelDialog(
                title: 'Access settings',
                sections: [
                  Flexible(
                    child: ConsoleMoreBelow(
                      child: SingleChildScrollView(
                        child: _RemoteAccessOptions(store: store),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }
}

/// What is wrong with a running recording, short enough for the toolbar of the
/// other pages. Quiet inputs are no news there.
String? recorderTrouble(RecorderStore store) {
  final state = store.state;
  if (state['transport'] != 'recording') return null;
  if (!store.connected || state['control_error'] != null) {
    return 'Recorder does not answer';
  }
  final warning = state['capture_warning'];
  return switch (warning is Map ? warning['kind'] : null) {
    'no_frames' => 'Recording gets no sound',
    'digital_zero' => 'Recording is silent',
    _ => null,
  };
}

/// Remaining capture time on [freeBytes] of disk for 24-bit WAV segments of
/// [channels] at [rate]; null when any input is unknown.
/// How many minutes a running recording still has, once they are few.
int? recorderLastMinutes(Map state) {
  final free = state['disk_free_bytes'], rate = state['sample_rate'];
  final peaks = state['live_peaks'];
  final known = recorderChannelCount(state);
  final channels = known > 0
      ? known
      : peaks is List
      ? peaks.length
      : 0;
  if (state['transport'] != 'recording' ||
      free is! num ||
      rate is! num ||
      rate <= 0 ||
      channels <= 0) {
    return null;
  }
  final minutes = (free / (channels * rate * 3) / 60).floor();
  return minutes < 15 ? minutes : null;
}

String? recorderRemainingLabel(dynamic freeBytes, int channels, dynamic rate) {
  if (freeBytes is! num || rate is! num || rate <= 0 || channels <= 0) {
    return null;
  }
  final seconds = freeBytes / (channels * rate * 3);
  final minutes = (seconds / 60).floor();
  if (minutes >= 60 * 100) return '100+ h';
  return minutes >= 60
      ? '${minutes ~/ 60} h ${(minutes % 60).toString().padLeft(2, '0')} m'
      : '$minutes m';
}
