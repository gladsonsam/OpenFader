import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/take_check.dart';
import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_header.dart';

/// What was found in the takes and what was set on the mixer since. Kept until
/// the app quits.
class RecorderChecks {
  final Map<String, TakeCheck> found = {};

  /// By take, track and place among the findings of that track.
  final Map<(String, int, int), FixReceipt> done = {};
}

/// Problems in the channels of a take, with what helps. True when something
/// was played, which the caller ends.
Future<bool> showRecorderCheck(
  BuildContext context, {
  required RecorderStore store,
  required ChannelFixStore? fixes,
  required RecorderChecks checks,
  required Map<String, dynamic> take,
  required String name,
  required Future<String?> Function(int track, CheckFinding finding) hear,
}) async {
  var played = false;
  await showConsoleDialog<void>(
    context,
    builder: (_) => _RecorderCheck(
      store: store,
      fixes: fixes,
      checks: checks,
      take: take,
      name: name,
      hear: (track, finding) {
        played = true;
        return hear(track, finding);
      },
    ),
  );
  return played;
}

class _RecorderCheck extends StatefulWidget {
  const _RecorderCheck({
    required this.store,
    required this.fixes,
    required this.checks,
    required this.take,
    required this.name,
    required this.hear,
  });
  final RecorderStore store;
  final ChannelFixStore? fixes;
  final RecorderChecks checks;
  final Map<String, dynamic> take;
  final String name;
  final Future<String?> Function(int track, CheckFinding finding) hear;

  @override
  State<_RecorderCheck> createState() => _RecorderCheckState();
}

class _RecorderCheckState extends State<_RecorderCheck> {
  static const _leftKey = 'openfader.recorder.checkLeft.v1';

  RecorderStore get _store => widget.store;
  String get _id => widget.take['id'] as String;
  late final _names = recorderChannelNames(widget.take);
  late final _changes = Listenable.merge([_store, _store.live, ?widget.fixes]);

  TakeCheck? get _check => widget.checks.found[_id];
  bool _checking = false, _busy = false;
  String? _problem;

  /// Inputs that nobody wants to hear about, such as a mic known to be broken.
  Set<String> _left = {};

  /// What is played, and whether with the suggested filters.
  (int, int)? _heard;
  bool _after = true;

  @override
  void initState() {
    super.initState();
    _readLeft();
    _check == null ? _listen() : _follow();
  }

  @override
  void dispose() {
    widget.fixes?.readForFixes(const []);
    super.dispose();
  }

  Future<void> _listen() async {
    setState(() {
      _checking = true;
      _problem = null;
    });
    try {
      final check = await _store.checkTake(_id);
      widget.checks.found[_id] = check;
    } catch (error) {
      final text = plainError(error);
      _problem = recorderReason(text) ?? text;
    }
    if (!mounted) return;
    setState(() => _checking = false);
    _follow();
  }

  /// The mixer channels that a suggestion is for are read first.
  void _follow() => widget.fixes?.readForFixes([
    for (final channel in _check?.channels ?? const <CheckedChannel>[])
      if (channel.findings.any((finding) => finding.filters.isNotEmpty))
        ?_stripOf(channel.track),
  ]);

  Object? _ofTake(String field) {
    final manifest = widget.take['manifest'];
    return widget.take[field] ?? (manifest is Map ? manifest[field] : null);
  }

  /// The input of the mixer that a track was recorded from.
  String? _sourceOf(int track) {
    final sources = _ofTake('playback_sources') ?? _ofTake('capture_sources');
    final source = sources is List && track < sources.length
        ? sources[track]
        : null;
    return source is String && source.isNotEmpty ? source : null;
  }

  /// The mixer channel that carries this input now.
  int? _stripOf(int track) {
    final source = _sourceOf(track);
    final sources = _store.state['capture_sources'];
    final strips = _store.state['capture_strip_ids'];
    if (source == null || sources is! List || strips is! List) return null;
    final lane = sources.indexOf(source);
    if (lane < 0 || lane >= strips.length) return null;
    return switch (strips[lane]) {
      [final int strip] => strip,
      _ => null,
    };
  }

  String _keptAs(int track) => _sourceOf(track) ?? 'track:${track + 1}';
  String _nameOf(int track) => switch (_names[track]) {
    null => 'Track ${track + 1}',
    final name => '${track + 1}, $name',
  };

  Future<void> _readLeft() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final saved = jsonDecode(prefs.getString(_leftKey) ?? '[]');
      if (mounted && saved is List) {
        setState(() => _left = saved.whereType<String>().toSet());
      }
    } catch (_) {
      if (mounted) setState(() => _problem = 'Could not read what is left alone');
    }
  }

  Future<void> _leave(int track, bool leave) async {
    final key = _keptAs(track);
    setState(() {
      _left = leave ? {..._left, key} : ({..._left}..remove(key));
    });
    if (leave && _heard?.$1 == track) await _stop();
    try {
      final prefs = await SharedPreferences.getInstance();
      if (await prefs.setString(_leftKey, jsonEncode([..._left]))) return;
    } catch (_) {
      // Told below.
    }
    if (mounted) setState(() => _problem = 'Not saved on this device');
  }

  /// One thing after the other, and [_problem] tells what went wrong.
  Future<void> _do(Future<String?> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _problem = null;
    });
    String? problem;
    try {
      problem = await action();
    } catch (error) {
      problem = plainError(error);
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      _problem = problem == null || problem.isEmpty ? null : problem;
    });
  }

  Future<void> _hear((int, int) place, CheckFinding finding) => _do(() async {
    _heard = null;
    final problem = await widget.hear(place.$1, finding);
    if (_store.state['listening'] == true) {
      _heard = place;
      _after = true;
    }
    return problem;
  });

  Future<void> _stop() => _do(() async {
    await _store.command('return_live');
    _heard = null;
    return _store.error;
  });

  Future<void> _compare(bool after) => _do(() async {
    await _store.command('set_track_eq', {'on': after});
    if (_store.error == null) _after = after;
    return _store.error;
  });

  Future<void> _apply(
    (int, int) place,
    int strip,
    List<FixValue> values,
  ) => _do(() async {
    final result = await widget.fixes!.applyFix(strip, values);
    if (result.receipt case final receipt?) {
      widget.checks.done[(_id, place.$1, place.$2)] = receipt;
    }
    return result.error;
  });

  Future<void> _undo((int, int) place, FixReceipt receipt) => _do(() async {
    final problem = await widget.fixes!.undoFix(receipt);
    widget.checks.done.remove((_id, place.$1, place.$2));
    return problem;
  });

  Widget _applyKey((int, int) place, CheckFinding finding) {
    final fixes = widget.fixes!;
    final receipt = widget.checks.done[(_id, place.$1, place.$2)];
    if (receipt != null) {
      return ConsoleKey(
        label: 'Undo',
        section: true,
        onPressed: _busy ? null : () => _undo(place, receipt),
      );
    }
    final strip = _stripOf(place.$1);
    final view = strip == null
        ? const FixBlocked('This track has no channel on the mixer now.')
        : fixes.fixView(strip, finding.filters);
    return ConsoleKey(
      label: view is FixIsSet ? 'Already set' : 'Apply',
      section: true,
      onPressed: _busy || view is! FixReady
          ? null
          : () => _apply(place, strip!, view.values),
      unavailableReason: switch (view) {
        FixBlocked(:final reason) => reason,
        FixWaits() => 'The channel is read. Try again.',
        FixIsSet() => 'The mixer has this already.',
        FixReady() => null,
      },
    );
  }

  List<Widget> _finding(int track, int index, CheckFinding finding) {
    final place = (track, index);
    final heard = _heard == place && _store.state['listening'] == true;
    final filters = finding.filters.isNotEmpty;
    final waits = heard ? null : _hearWaits;
    Widget compare(String label, bool after) => Expanded(
      child: ConsoleKey(
        label: label,
        section: true,
        toggle: true,
        on: _after == after,
        onPressed: _busy ? null : () => _compare(after),
      ),
    );
    return [
      Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Padding(
              padding: AppDesign.panelPadding,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: AppDesign.spaceXs,
                children: [
                  if (index == 0) RecorderTitle(title: _nameOf(track)),
                  ConsoleText(finding.title, tone: ConsoleTextTone.warning),
                  ConsoleText(finding.advice, tone: ConsoleTextTone.muted),
                ],
              ),
            ),
          ),
          if (index == 0)
            ConsoleMoreKey(
              label: 'More for ${_nameOf(track)}',
              actions: [
                ConsoleMoreAction(
                  'Leave alone',
                  Icons.notifications_off_outlined,
                  (_) => _leave(track, true),
                ),
              ],
            ),
        ],
      ),
      ConsoleSectionRow(
        children: [
          if (heard && filters) ...[
            compare('Before', false),
            compare('After', true),
          ],
          Expanded(
            child: ConsoleKey(
              label: heard ? 'Stop' : 'Hear it',
              section: true,
              onPressed: _busy || waits != null
                  ? null
                  : heard
                  ? _stop
                  : () => _hear(place, finding),
              unavailableReason: waits,
            ),
          ),
          if (filters && widget.fixes != null)
            Expanded(child: _applyKey(place, finding)),
        ],
      ),
    ];
  }

  /// Why nothing can be played now, or null. What this panel plays can go on
  /// to another channel.
  String? get _hearWaits {
    if (_store.state['listening'] == true && _heard != null) {
      return _store.canOperate ? null : recorderViewOnly;
    }
    return recorderBusy(_store);
  }

  Widget _channel(CheckedChannel channel) => ConsoleSections(
    children: [
      for (final (index, finding) in channel.findings.indexed)
        ..._finding(channel.track, index, finding),
    ],
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _changes,
    builder: (context, _) {
      final check = _check;
      final channels = check?.channels ?? const <CheckedChannel>[];
      bool left(CheckedChannel channel) =>
          _left.contains(_keptAs(channel.track));
      final found = channels
          .where((channel) => channel.findings.isNotEmpty && !left(channel))
          .toList();
      final silent = channels
          .where((channel) => channel.silent && !left(channel))
          .map((channel) => _nameOf(channel.track));
      final alone = channels.where(left).toList();
      return ConsoleToolPanel(
        title: 'Check channels',
        header: Semantics(
          header: true,
          child: RecorderTitle(title: 'Check channels', detail: widget.name),
        ),
        busy: _checking || _busy,
        keys: [
          if (!_checking && check == null)
            ConsoleButton(label: 'Try again', onPressed: _listen),
        ],
        children: [
          if (_problem case final problem?)
            ConsoleText(problem, tone: ConsoleTextTone.danger),
          if (_checking)
            const ConsoleText(
              'Listening to the take…',
              tone: ConsoleTextTone.muted,
            ),
          if (check != null)
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: [
                  if (found.isEmpty)
                    const ConsoleText('No problems found.'),
                  for (final (index, channel) in found.indexed)
                    Padding(
                      padding: EdgeInsets.only(
                        top: index == 0 ? 0 : AppDesign.spaceMd,
                      ),
                      child: _channel(channel),
                    ),
                  if (silent.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.only(top: AppDesign.spaceMd),
                      child: ConsoleText(
                        'No sound: ${silent.join('; ')}',
                        tone: ConsoleTextTone.muted,
                      ),
                    ),
                  if (alone.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.only(top: AppDesign.spaceMd),
                      child: ConsoleSections(
                        children: [
                          for (final channel in alone)
                            ConsoleSectionRow(
                              children: [
                                Expanded(
                                  child: Align(
                                    alignment: Alignment.centerLeft,
                                    child: Padding(
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: AppDesign.spaceMd,
                                      ),
                                      child: ConsoleText(
                                        '${_nameOf(channel.track)}, left alone',
                                        tone: ConsoleTextTone.muted,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                    ),
                                  ),
                                ),
                                ConsoleKey(
                                  label: 'Include',
                                  semanticLabel:
                                      'Include ${_nameOf(channel.track)}',
                                  section: true,
                                  width: AppDesign.touchTarget * 2,
                                  onPressed: () =>
                                      _leave(channel.track, false),
                                ),
                              ],
                            ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
        ],
      );
    },
  );
}
