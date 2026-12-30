import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/left_alone.dart';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/take_report.dart';
import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_header.dart';
import 'recorder_track_source.dart';

/// How a take went, for the time after a service. The caller ends what [hear]
/// plays. [previous] are the earlier takes, the last one first.
Future<void> showRecorderReport(
  BuildContext context, {
  required RecorderStore store,
  required Map<String, dynamic> take,
  required String name,
  required List<({Map<String, dynamic> take, String name})> previous,
  required Future<String?> Function(ReportPlace place) hear,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _RecorderReport(
    store: store,
    take: take,
    name: name,
    previous: previous,
    hear: hear,
  ),
);

class _RecorderReport extends StatefulWidget {
  const _RecorderReport({
    required this.store,
    required this.take,
    required this.name,
    required this.previous,
    required this.hear,
  });
  final RecorderStore store;
  final Map<String, dynamic> take;
  final String name;
  final List<({Map<String, dynamic> take, String name})> previous;
  final Future<String?> Function(ReportPlace place) hear;

  @override
  State<_RecorderReport> createState() => _RecorderReportState();
}

class _RecorderReportState extends State<_RecorderReport> {
  RecorderStore get _store => widget.store;
  String get _id => widget.take['id'] as String;
  late final _names = recorderChannelNames(widget.take);
  late final _changes = Listenable.merge([
    _store,
    _store.live,
    LeftAlone.instance,
  ]);

  TakeReport? _report;
  bool _prepare = false;
  double? _progress = 0;
  String? _problem;
  Set<String> get _left => LeftAlone.instance.keys;

  /// The earlier take that this one is compared with.
  ({String name, List<({int track, String text})> changes})? _compared;

  /// The one whose report is made for that now.
  String? _comparing;

  ReportPlace? _heard;
  bool _busy = false, _copied = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Set<int> get _leftTracks => {
    for (final track in _report?.tracks ?? const <ReportTrack>[])
      if (_left.contains(leftAloneKey(widget.take, track.track))) track.track,
  };

  String _nameOf(int track) => _names[track] ?? 'Track ${track + 1}';

  Future<void> _load() async {
    setState(() {
      _progress = 0;
      _problem = null;
    });
    try {
      if (!await LeftAlone.instance.load()) {
        throw StateError('Could not read what is left alone');
      }
      final answer = await _store.reportTake(
        _id,
        onProgress: (progress) => setState(() => _progress = progress),
        wanted: () => mounted,
      );
      if (answer == null || !mounted) return;
      _report = answer.report;
      _prepare = answer.prepare;
    } catch (error) {
      final text = plainError(error);
      _problem = recorderReason(text) ?? text;
    }
    if (!mounted) return;
    setState(() => _progress = null);
    if (_report != null) await _compare();
  }

  /// Looks for the last take that has the same inputs. Its report can still
  /// have to be made.
  Future<void> _compare() async {
    final sources = {
      for (final track in _report!.tracks)
        if (!_report!.mixes.contains(track.track))
          track.track: _input(widget.take, _names, track.track),
    };
    for (final (:take, :name) in widget.previous) {
      final rate = take['sample_rate'] as num? ?? 1;
      if ((take['duration_frames'] as num? ?? 0) < rate * 60) continue;
      final names = recorderChannelNames(take);
      final then = {
        for (var track = 0; track < recorderChannelCount(take); track++)
          _input(take, names, track): track,
      };
      final same = sources.values.where(then.containsKey).length;
      if (same == 0 || same * 2 < sources.length) continue;
      setState(() => _comparing = name);
      try {
        final answer = await _store.reportTake(
          take['id'] as String,
          onProgress: (_) {},
          wanted: () => mounted,
        );
        if (answer == null || !mounted) return;
        final changes = reportChanges(
          _report!,
          answer.report,
          (track) => then[sources[track]],
          const {},
        );
        if (changes != null) {
          _compared = (name: name, changes: changes);
          _copied = false;
        }
      } catch (error) {
        // The report is complete without it.
        debugPrint('Could not compare the takes: $error');
      }
      if (mounted) setState(() => _comparing = null);
      return;
    }
  }

  /// The same input has the same name too, or it is another person's now.
  static String _input(
    Map<String, dynamic> take,
    Map<int, String> names,
    int track,
  ) => '${leftAloneKey(take, track)} ${names[track]?.trim().toLowerCase()}';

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

  Future<void> _hear(ReportPlace place) => _do(() async {
    _heard = null;
    final problem = await widget.hear(place);
    if (_store.state['listening'] == true) _heard = place;
    return problem;
  });

  Future<void> _stop() => _do(() async {
    await _store.command('return_live');
    _heard = null;
    return _store.error;
  });

  Future<void> _share() => _do(() async {
    final left = _leftTracks;
    await Clipboard.setData(
      ClipboardData(
        text: reportText(
          report: _report!,
          name: widget.name,
          nameOf: _nameOf,
          leftAlone: left,
          previousName: _compared?.name,
          changes: _compared?.changes
              .where((change) => !left.contains(change.track))
              .toList(),
        ),
      ),
    );
    _copied = true;
    return null;
  });

  Future<void> _setPrepare(bool on) => _do(() async {
    await _store.prepareReports(on);
    _prepare = on;
    return null;
  });

  /// Why nothing can be played now, or null.
  String? get _hearWaits {
    if (_store.state['listening'] == true && _heard != null) {
      return _store.canOperate ? null : recorderViewOnly;
    }
    return recorderBusy(_store);
  }

  Widget _place(ReportNote note, ReportPlace place) {
    final heard = _heard == place && _store.state['listening'] == true;
    final waits = heard ? null : _hearWaits;
    final at = _report!.placeOf(place.frame);
    return Expanded(
      child: ConsoleKey(
        label: heard ? 'Stop' : at,
        semanticLabel: heard ? 'Stop' : 'Play ${_nameOf(note.track)} from $at',
        icon: heard ? Icons.stop : Icons.play_arrow,
        section: true,
        horizontalPadding: AppDesign.spaceXs,
        onPressed: _busy || waits != null
            ? null
            : heard
            ? _stop
            : () => _hear(place),
        unavailableReason: waits,
      ),
    );
  }

  Widget _text(List<Widget> children) => Padding(
    padding: AppDesign.panelPadding,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: children,
    ),
  );

  Widget _first(List<ReportNote> notes) => ConsoleSections(
    children: [
      if (reportFirst(notes).isEmpty)
        _text([ConsoleText(reportNothing(notes))]),
      for (final (:title, :tracks) in reportFirst(notes))
        _text([
          ConsoleText(title, tone: ConsoleTextTone.warning),
          ConsoleText(tracks.map(_nameOf).join(', ')),
        ]),
    ],
  );

  Widget _track(int track, Iterable<ReportNote> notes) => ConsoleSections(
    children: [
      for (final (index, note) in notes.indexed) ...[
        _text([
          if (index == 0) RecorderTitle(title: _nameOf(track)),
          ConsoleText(note.title, tone: ConsoleTextTone.warning),
          ConsoleText(note.advice, tone: ConsoleTextTone.muted),
        ]),
        if (note.places.isNotEmpty)
          ConsoleSectionRow(
            children: [for (final place in note.places) _place(note, place)],
          ),
      ],
    ],
  );

  Widget _others(String title, List<int> tracks) => _text([
    RecorderTitle(title: title),
    ConsoleText(tracks.map(_nameOf).join(', '), tone: ConsoleTextTone.muted),
  ]);

  List<Widget> _sections(TakeReport report) {
    final left = _leftTracks;
    final notes = report.notes(left);
    final (:fine, :silent) = report.others(notes, left);
    final alone = [...left]..sort();
    return [
      _first(notes),
      if (notes.isNotEmpty)
        for (final track in reportTracks(notes))
          _track(track, notes.where((note) => note.track == track)),
      if (fine.isNotEmpty || silent.isNotEmpty || alone.isNotEmpty)
        ConsoleSections(
          children: [
            if (fine.isNotEmpty) _others('Nothing to change', fine),
            if (silent.isNotEmpty) _others('No sound', silent),
            if (alone.isNotEmpty) _others('Left alone', alone),
          ],
        ),
      if (_comparing case final name?)
        ConsoleText(
          'Comparing with $name…',
          tone: ConsoleTextTone.muted,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      if (_compared case (:final name, :final changes))
        ConsoleSections(
          children: [
            _text([
              RecorderTitle(title: 'Last time', detail: name),
              if (changes.every((change) => left.contains(change.track)))
                const ConsoleText(
                  'As loud as last time',
                  tone: ConsoleTextTone.muted,
                ),
              for (final change in changes)
                if (!left.contains(change.track))
                  ConsoleText(
                    '${_nameOf(change.track)}: ${change.text}',
                    tone: ConsoleTextTone.muted,
                  ),
            ]),
          ],
        ),
    ];
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _changes,
    builder: (context, _) {
      final report = _report;
      return ConsoleToolPanel(
        title: 'Report',
        header: Semantics(
          header: true,
          child: RecorderTitle(title: 'Report', detail: widget.name),
        ),
        busy: _progress != null || _busy,
        keys: [
          if (report != null)
            ConsoleButton(
              label: _copied ? 'Copied' : 'Share',
              icon: _copied ? Icons.check : Icons.copy,
              onPressed: _busy ? null : _share,
            )
          else if (_progress == null)
            ConsoleButton(label: 'Try again', onPressed: _load),
        ],
        children: [
          if (_problem case final problem?)
            ConsoleText(problem, tone: ConsoleTextTone.danger),
          if (_progress case final progress?)
            ConsoleText(
              _store.state['transport'] == 'recording'
                  ? 'Goes on after the recording.'
                  : 'Listening to the take, ${(progress * 100).floor()}%',
              tone: ConsoleTextTone.muted,
            ),
          if (report != null)
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: [
                  for (final (index, section) in _sections(report).indexed)
                    Padding(
                      padding: EdgeInsets.only(
                        top: index == 0 ? 0 : AppDesign.spaceMd,
                      ),
                      child: section,
                    ),
                  if (_store.canOperate)
                    Padding(
                      padding: const EdgeInsets.only(top: AppDesign.spaceMd),
                      child: ConsoleSwitchRow(
                        label: 'Prepare after recording',
                        value: _prepare,
                        onChanged: _busy ? null : _setPrepare,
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
