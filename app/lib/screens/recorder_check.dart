import 'package:material_ui/material_ui.dart';

import '../core/left_alone.dart';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/take_check.dart';
import '../ui/console.dart';
import '../widgets/track_pictures.dart';
import 'recorder.dart';
import 'recorder_header.dart';
import 'recorder_tracks.dart';

/// What was found in the takes and what was set on the mixer since. Kept until
/// the app quits.
class RecorderChecks {
  final Map<String, TakeCheck> found = {};

  /// By take, track and place among the findings of that track.
  final Map<(String, int, int), FixReceipt> done = {};
}

/// Problems in the channels of a take, with what helps. The caller ends
/// what [hear] plays.
Future<void> showRecorderCheck(
  BuildContext context, {
  required RecorderStore store,
  required ChannelFixStore? fixes,
  required RecorderChecks checks,
  required Map<String, dynamic> take,
  required String name,
  required Future<String?> Function(int track, CheckFinding finding) hear,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _RecorderCheck(
    store: store,
    fixes: fixes,
    checks: checks,
    take: take,
    name: name,
    hear: hear,
  ),
);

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
  RecorderStore get _store => widget.store;
  String get _id => widget.take['id'] as String;
  late final _tracks = RecorderTracks(_store, widget.take);
  late final _changes = Listenable.merge([
    _store,
    _store.live,
    LeftAlone.instance,
    ?widget.fixes,
  ]);

  TakeCheck? get _check => widget.checks.found[_id];
  bool _checking = false, _busy = false;
  String? _problem;

  Set<String> get _left => LeftAlone.instance.keys;

  /// What is played, and whether with the suggested filters.
  (int, int)? _heard;
  bool _after = true;

  /// What more is told about.
  final _open = <(int, int)>{};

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
        ?_tracks.stripOf(channel.track),
  ]);

  Future<void> _readLeft() async {
    if (!await LeftAlone.instance.load() && mounted) {
      setState(() => _problem = 'Could not read what is left alone');
    }
  }

  Future<void> _leave(int track, bool leave) async {
    final saved = LeftAlone.instance.set([_tracks.keptAs(track)], leave);
    if (leave && _heard?.$1 == track) await _stop();
    if (!await saved && mounted) {
      setState(() => _problem = 'Not saved on this device');
    }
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

  /// Plays a finding, with its filters or as it was recorded.
  Future<void> _hear((int, int) place, CheckFinding finding, bool after) =>
      _do(() async {
        if (_heard != place || _store.state['listening'] != true) {
          _heard = null;
          final problem = await widget.hear(place.$1, finding);
          if (_store.state['listening'] == true) {
            _heard = place;
            _after = true;
          }
          if (_heard == null || problem != null || after) return problem;
        }
        await _store.command('set_track_eq', {'on': after});
        if (_store.error == null) _after = after;
        return _store.error;
      });

  Future<void> _stop() => _do(() async {
    await _store.command('return_live');
    _heard = null;
    return _store.error;
  });

  Future<void> _apply((int, int) place, int strip, List<FixValue> values) =>
      _do(() async {
        final result = await widget.fixes!.applyFix(strip, values);
        if (result.receipt case final receipt?) {
          widget.checks.done[(_id, place.$1, place.$2)] = receipt;
        }
        return result.error;
      });

  Future<void> _undo((int, int) place, FixReceipt receipt) => _do(() async {
    final (:error, :left) = await widget.fixes!.undoFix(receipt);
    final key = (_id, place.$1, place.$2);
    // What was not put back can be tried again.
    left == null
        ? widget.checks.done.remove(key)
        : widget.checks.done[key] = left;
    return error;
  });

  Widget _applyKey((int, int) place, CheckFinding finding) {
    final fixes = widget.fixes!;
    final receipt = widget.checks.done[(_id, place.$1, place.$2)];
    if (receipt != null) {
      return ConsoleKey(
        label: 'Undo',
        width: _applyWidth,
        height: TrackRow.heightOf(context),
        horizontalPadding: AppDesign.spaceXs,
        section: true,
        onPressed: _busy ? null : () => _undo(place, receipt),
      );
    }
    final strip = _tracks.stripOf(place.$1);
    final view = strip == null
        ? FixBlocked(_tracks.noStrip(place.$1))
        : fixes.fixView(strip, finding.filters);
    final light = ConsolePalette.of(context).isLight;
    return ConsoleKey(
      label: 'Apply',
      width: _applyWidth,
      height: TrackRow.heightOf(context),
      horizontalPadding: AppDesign.spaceXs,
      glyph: view is FixIsSet
          ? Icon(
              Icons.check,
              size: AppDesign.iconSize,
              color: ConsolePalette.of(context).success,
            )
          : null,
      foreground: view is FixReady && !light
          ? ConsolePalette.of(context).accent
          : null,
      // Its ink alone does not stand out there.
      on: view is FixReady && light,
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

  static const _applyWidth = AppDesign.touchTarget * 1.6;

  List<Widget> _finding(int track, int index, CheckFinding finding) {
    final place = (track, index);
    final name = _tracks.nameOf(track);
    final look = TrackLook.named(name);
    final heard = _heard == place && _store.state['listening'] == true;
    final filters = finding.filters.isNotEmpty;
    final waits = heard ? null : _hearWaits;
    final free = !_busy && waits == null;
    final open = _open.contains(place);
    return [
      TrackRow(
        look: look,
        title: name,
        detail: finding.title,
        detailTone: ConsoleTextTone.warning,
        open: open,
        semanticLabel: '$name, ${finding.title}. ${finding.advice}',
        onTap: () =>
            setState(() => open ? _open.remove(place) : _open.add(place)),
        pictures: [
          if (filters && !open)
            TrackEqPicture(checkEqResponse(finding.filters), look),
          if (finding.gain case final db?) _GainPicture(db),
        ],
        keys: [
          ConsoleKey(
            label: heard ? 'Stop $name' : 'Hear $name',
            width: AppDesign.controlHeight,
            height: TrackRow.heightOf(context),
            horizontalPadding: 0,
            section: true,
            glyph: Icon(
              heard ? Icons.stop : Icons.play_arrow,
              size: AppDesign.iconSize,
            ),
            onPressed: !free
                ? null
                : heard
                ? _stop
                : () => _hear(place, finding, true),
            unavailableReason: waits,
          ),
          if (filters && widget.fixes != null) _applyKey(place, finding),
        ],
      ),
      if (heard && filters)
        ConsoleSectionRow(
          children: [
            for (final (label, after) in const [
              ('Before', false),
              ('After', true),
            ])
              Expanded(
                child: ConsoleKey(
                  label: label,
                  section: true,
                  toggle: true,
                  on: _after == after,
                  onPressed: free ? () => _hear(place, finding, after) : null,
                ),
              ),
          ],
        ),
      if (open) ...[
        ConsoleSectionBody(
          children: [
            if (filters)
              TrackEqPicture(
                checkEqResponse(finding.filters),
                look,
                large: true,
              ),
            Row(
              spacing: AppDesign.spaceMd,
              children: [
                Expanded(child: ConsoleText(finding.advice)),
                ConsoleKey(
                  label: 'Always skip',
                  semanticLabel: 'Always skip $name',
                  icon: Icons.block,
                  size: ConsoleKeySize.compact,
                  onPressed: () => _leave(track, true),
                ),
              ],
            ),
          ],
        ),
      ],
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

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _changes,
    builder: (context, _) {
      final check = _check;
      final channels = check?.channels ?? const <CheckedChannel>[];
      bool left(CheckedChannel channel) =>
          _left.contains(_tracks.keptAs(channel.track));
      final found = channels
          .where((channel) => channel.findings.isNotEmpty && !left(channel))
          .toList();
      final silent = channels
          .where((channel) => channel.silent && !left(channel))
          .map((channel) => _tracks.nameOf(channel.track))
          .toList();
      final alone = channels.where(left).toList();
      return ConsoleToolPanel(
        title: 'Check channels',
        maxWidth: AppDesign.widePanelMaxWidth,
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
                  ConsoleSections(
                    children: [
                      if (found.isEmpty)
                        const TrackGroup(
                          title: 'No problems found',
                          icon: Icons.check_circle_outline,
                          good: true,
                          tracks: [],
                        ),
                      for (final channel in found)
                        for (final (index, finding) in channel.findings.indexed)
                          ..._finding(channel.track, index, finding),
                      if (silent.isNotEmpty)
                        TrackGroup(
                          title: 'No sound',
                          icon: Icons.volume_off_outlined,
                          tracks: [
                            for (final name in silent)
                              (
                                name: name,
                                look: TrackLook.named(name),
                                value: null,
                              ),
                          ],
                        ),
                      for (final channel in alone)
                        if (_tracks.nameOf(channel.track) case final name)
                          TrackRow(
                            look: TrackLook.named(name),
                            title: name,
                            detail: 'Skipped',
                            dim: true,
                            keys: [
                              ConsoleKey(
                                label: 'Include',
                                semanticLabel: 'Include $name',
                                section: true,
                                width: AppDesign.touchTarget * 2,
                                height: TrackRow.heightOf(context),
                                onPressed: () => _leave(channel.track, false),
                              ),
                            ],
                          ),
                    ],
                  ),
                ],
              ),
            ),
        ],
      );
    },
  );
}

/// A preamp gain that should go up or down.
class _GainPicture extends StatelessWidget {
  const _GainPicture(this.db);
  final double db;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceXs,
    children: [
      Icon(
        db < 0 ? Icons.south : Icons.north,
        size: AppDesign.removeIconSize,
        color: ConsolePalette.of(context).warningInk,
      ),
      ConsoleText(
        'Gain ${checkDb(db.abs())}',
        tone: ConsoleTextTone.muted,
        maxLines: 1,
      ),
    ],
  );
}
