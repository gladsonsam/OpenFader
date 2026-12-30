import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/left_alone.dart';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/take_report.dart';
import '../ui/console.dart';
import '../widgets/report_timeline.dart';
import '../widgets/track_pictures.dart';
import 'recorder.dart';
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
  ({String name, List<ReportChange> changes})? _compared;

  /// The one whose report is made for that now.
  String? _comparing;

  ReportPlace? _heard;
  bool _busy = false, _copied = false;

  /// What more is told about.
  final _open = <(int, String)>{};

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

  bool _isHeard(ReportPlace place) =>
      _heard == place && _store.state['listening'] == true;

  VoidCallback? _press(ReportPlace place) =>
      _busy || !_isHeard(place) && _hearWaits != null
      ? null
      : _isHeard(place)
      ? _stop
      : () => _hear(place);

  Widget _placeKey(ReportNote note, ReportPlace place) {
    final heard = _isHeard(place);
    final at = _report!.placeOf(place.frame);
    return Expanded(
      child: ConsoleKey(
        label: reportTime(place.frame / _report!.rate),
        semanticLabel: heard ? 'Stop' : 'Play ${_nameOf(note.track)} from $at',
        icon: heard ? Icons.stop : Icons.play_arrow,
        section: true,
        horizontalPadding: AppDesign.spaceXs,
        onPressed: _press(place),
        unavailableReason: heard ? null : _hearWaits,
      ),
    );
  }

  /// In a [group] the title and the curve are told once for all.
  List<Widget> _note(ReportNote note, {bool group = false}) {
    final name = _nameOf(note.track), look = TrackLook.named(name);
    final open = _open.contains((note.track, note.title));
    final filters = note.finding?.filters ?? const [];
    final heard = note.places.where(_isHeard).firstOrNull;
    final first = heard ?? note.places.firstOrNull;
    return [
      TrackRow(
        look: look,
        title: name,
        detail: group ? null : note.title,
        detailTone: note.urgent
            ? ConsoleTextTone.warning
            : ConsoleTextTone.muted,
        open: open,
        semanticLabel: '$name, ${note.title}. ${note.advice}',
        onTap: () => setState(() {
          final key = (note.track, note.title);
          open ? _open.remove(key) : _open.add(key);
        }),
        pictures: [
          if (note.urgent && note.places.isNotEmpty) _pins(note.places.length),
          if (filters.isNotEmpty && !open && !group)
            TrackEqPicture(checkEqResponse(filters), look),
        ],
        keys: [
          if (first != null)
            ConsoleKey(
              label: heard != null ? 'Stop $name' : 'Hear $name',
              width: AppDesign.controlHeight,
              height: TrackRow.heightOf(context),
              horizontalPadding: 0,
              section: true,
              glyph: Icon(
                heard != null ? Icons.stop : Icons.play_arrow,
                size: AppDesign.iconSize,
              ),
              onPressed: _press(first),
              unavailableReason: heard != null ? null : _hearWaits,
            ),
        ],
      ),
      if (open) ...[
        ConsoleSectionBody(
          children: [
            if (filters.isNotEmpty)
              TrackEqPicture(checkEqResponse(filters), look, large: true),
            ConsoleText(note.advice),
          ],
        ),
        if (note.places.length > 1)
          ConsoleSectionRow(
            children: [for (final place in note.places) _placeKey(note, place)],
          ),
      ],
    ];
  }

  /// How many pins of the timeline belong to it.
  Widget _pins(int count) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceXs,
    children: [
      DecoratedBox(
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: ConsolePalette.of(context).warningInk,
        ),
        child: const SizedBox.square(dimension: AppDesign.spaceMd),
      ),
      ConsoleText('$count', role: ConsoleTextRole.compactParameterValue),
    ],
  );

  /// A small thing that several tracks have, in one row that opens.
  List<Widget> _same(String title, List<ReportNote> notes) {
    final key = (-1, title), open = _open.contains((-1, title));
    final look = TrackLook.named(_nameOf(notes.first.track));
    final filters = notes.first.finding?.filters ?? const [];
    return [
      TrackRow(
        look: look,
        title: title,
        detail: open
            ? null
            : notes.map((note) => _nameOf(note.track)).join(', '),
        icon: Icons.graphic_eq,
        open: open,
        onTap: () =>
            setState(() => open ? _open.remove(key) : _open.add(key)),
        pictures: [
          if (filters.isNotEmpty && !open)
            TrackEqPicture(checkEqResponse(filters), look),
          Icon(
            open ? Icons.expand_less : Icons.expand_more,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).mutedText,
          ),
        ],
      ),
      if (open)
        for (final note in notes) ..._note(note, group: true),
    ];
  }

  Widget _group(
    String title,
    IconData icon,
    Iterable<(int, Widget?)> tracks, {
    bool good = false,
  }) => TrackGroup(
    title: title,
    icon: icon,
    good: good,
    tracks: [
      for (final (track, value) in tracks)
        (
          name: _nameOf(track),
          look: TrackLook.named(_nameOf(track)),
          value: value,
        ),
    ],
  );

  Widget _change(int by) {
    final p = ConsolePalette.of(context);
    return Semantics(
      label: reportChangeText(by),
      excludeSemantics: true,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            by < 0 ? Icons.south : Icons.north,
            size: AppDesign.removeIconSize,
            color: p.warningInk,
          ),
          ConsoleText('${by.abs()} dB', tone: ConsoleTextTone.muted),
        ],
      ),
    );
  }

  List<Widget> _sections(TakeReport report) {
    final left = _leftTracks;
    final notes = report.notes(left);
    final (:fine, :silent) = report.others(notes, left);
    final alone = [...left]..sort();
    final same = <String, List<ReportNote>>{};
    for (final note in notes) {
      if (!note.urgent) (same[note.title] ??= []).add(note);
    }
    same.removeWhere((_, all) => all.length < 2);
    final changes = [
      for (final change in _compared?.changes ?? const <ReportChange>[])
        if (!left.contains(change.track)) change,
    ];
    return [
      if (report.frames > 0)
        ReportTimeline(
          report: report,
          notes: notes,
          heard: _store.state['listening'] == true ? _heard : null,
          onPlace: _busy || _hearWaits != null ? null : _hear,
        ),
      ConsoleSections(
        children: [
          if (notes.isEmpty)
            _group(
              reportNothing(notes),
              Icons.check_circle_outline,
              const [],
              good: true,
            ),
          for (final note in notes)
            if (!same.containsKey(note.title)) ..._note(note),
          for (final MapEntry(key: title, value: all) in same.entries)
            ..._same(title, all),
          if (fine.isNotEmpty)
            _group('Good', Icons.check_circle_outline, [
              for (final track in fine) (track, null),
            ], good: true),
          if (_comparing != null || _compared != null)
            _group(
              _comparing != null
                  ? 'Comparing…'
                  : changes.isEmpty
                  ? 'As loud as last time'
                  : 'Loudness since last time',
              Icons.history,
              [for (final change in changes) (change.track, _change(change.by))],
            ),
          if (silent.isNotEmpty)
            _group('No sound', Icons.volume_off_outlined, [
              for (final track in silent) (track, null),
            ]),
          if (alone.isNotEmpty)
            _group('Skipped', Icons.block, [
              for (final track in alone) (track, null),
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
      final pins = report == null
          ? 0
          : report
                .notes(_leftTracks)
                .where((note) => note.urgent)
                .fold(0, (sum, note) => sum + note.places.length);
      return ConsoleToolPanel(
        title: 'Report',
        maxWidth: AppDesign.widePanelMaxWidth,
        header: MarkedTitle(
          title: 'Report',
          detail: widget.name,
          marks: [
            if (pins > 0)
              (
                ring: false,
                color: ConsolePalette.of(context).warningInk,
                name: 'Problem',
              ),
          ],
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
                        label: 'Report after each recording',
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
