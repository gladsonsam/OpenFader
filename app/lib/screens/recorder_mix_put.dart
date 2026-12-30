import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/take_mix.dart';
import '../ui/console.dart';
import '../widgets/track_pictures.dart';
import 'recorder.dart';
import 'recorder_tracks.dart';

/// What a mix changes on the mixer, channel by channel. It is set and taken
/// back from here. Closing it stops after the value that is being set.
Future<void> showRecorderMixPut(
  BuildContext context, {
  required RecorderStore store,
  required ChannelMixStore fixes,
  required MixJob job,
  required RecorderTracks tracks,
  required TakeMix mix,
  required Set<int> left,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _MixPut(
    store: store,
    fixes: fixes,
    job: job,
    tracks: tracks,
    mix: mix,
    left: left,
  ),
);

class _MixPut extends StatefulWidget {
  const _MixPut({
    required this.store,
    required this.fixes,
    required this.job,
    required this.tracks,
    required this.mix,
    required this.left,
  });
  final RecorderStore store;
  final ChannelMixStore fixes;
  final MixJob job;
  final RecorderTracks tracks;
  final TakeMix mix;
  final Set<int> left;

  @override
  State<_MixPut> createState() => _MixPutState();
}

typedef _Row = ({
  int track,

  /// The [title] of the track and its [channel], and both in one [name].
  String title,
  String channel,
  String name,
  MixTarget target,
  String? note,
});
typedef _Views = Map<MixPart, MixPartView>;

class _MixPutState extends State<_MixPut> {
  ChannelMixStore get _mixer => widget.fixes;
  MixJob get _job => widget.job;
  late final _changes = Listenable.merge([widget.store, _mixer, _job]);

  /// Channels that are set, and why the others are not.
  final _rows = <_Row>[];
  final _none = <String>[];

  /// The connection that the channels below belong to.
  late final int? _session;
  final _open = <int>{};
  final _off = <(int, MixPart)>{};
  bool _gone = false, _ran = false;

  /// How far all faders move together, as it was when they were set. It is
  /// worked out again when something else is chosen.
  ({double? shift})? _set;

  @override
  void initState() {
    super.initState();
    _session = _mixer.fixSession;
    _list();
    _follow();
  }

  @override
  void dispose() {
    _gone = true;
    _job.running ? _job.cancel() : _mixer.readForFixes(const []);
    super.dispose();
  }

  void _list() {
    final tracks = widget.tracks;
    final alone = {for (final track in widget.left) ?tracks.stripOf(track)};
    for (final mix in widget.mix.tracks) {
      final name = tracks.nameOf(mix.track);
      if (mix.skipped case final skipped?) {
        if (skipped == 'left') _none.add('$name: left alone.');
        continue;
      }
      final strip = tracks.stripOf(mix.track);
      if (strip == null) {
        _none.add('$name: ${tracks.noStrip(mix.track)}');
        continue;
      }
      final same = _rows.where((row) => row.target.channel == strip);
      if (same.isNotEmpty) {
        _none.add('$name: its channel is set for track ${same.first.track + 1}.');
        continue;
      }
      final linked = _mixer.linkedChannels(strip);
      if (alone.contains(strip) || linked.any(alone.contains)) {
        _none.add('$name: its channel is linked with one that is left alone.');
        continue;
      }
      // Both sides of a pair have the same settings.
      final first = _rows
          .where((row) => linked.contains(row.target.channel))
          .firstOrNull;
      final channel = _mixer.channelName(strip);
      _rows.add((
        track: mix.track,
        title: name,
        channel: channel,
        name: channel == name ? name : '$name → $channel',
        target: MixTarget(
          mix.track,
          strip,
          first?.target.mix ?? mix,
          tracks.gainsOf(mix.track),
        ),
        note: first != null
            ? 'Linked, so it gets the same as track ${first.track + 1}.'
            : linked.isEmpty
            ? null
            : 'Linked with ${linked.map(_mixer.channelName).join(', ')}.',
      ));
    }
  }

  /// Reads these channels first and shows them as soon as they are there.
  Future<void> _follow() async {
    _mixer.readForFixes([for (final row in _rows) row.target.channel]);
    for (var tries = 0; tries < 60; tries++) {
      await Future<void>.delayed(const Duration(milliseconds: 250));
      if (_gone || _job.running) return;
      setState(() {});
      final shift = _shift() ?? 0;
      if (_rows.every(
        (row) => _views(row, shift).values.every((v) => !v.waits),
      )) {
        return;
      }
    }
  }

  _Views _views(_Row row, double shift) => {
    for (final part in MixPart.values)
      part: _mixer.mixPart(
        row.target,
        part,
        fader: part == MixPart.level ? _place(row, shift) : null,
      ),
  };

  MixFader? _fader(_Row row) =>
      _mixer.mixFader(row.target, comp: _on(row, MixPart.comp));

  double? _place(_Row row, double shift) => switch (_fader(row)) {
    final fader? => fader.planned + shift,
    _ => null,
  };

  /// Null where no chosen channel is open now.
  double? _shift() {
    if (_set case final set?) return set.shift;
    return mixShift([
      for (final row in _rows)
        if (_on(row, MixPart.level))
          if (_fader(row) case final fader?) (row.target.mix.role, fader),
    ]);
  }

  /// Whether the common shift needs a channel that is still being read.
  bool _reading(Map<_Row, _Views> views) => views.entries.any(
    (entry) =>
        _on(entry.key, MixPart.level) &&
        (entry.value[MixPart.level]!.waits ||
            _on(entry.key, MixPart.comp) && entry.value[MixPart.comp]!.waits),
  );

  bool _on(_Row row, MixPart part) => !_off.contains((row.track, part));

  /// Null where only some of them are on.
  bool? _all(Iterable<(int, MixPart)> places) {
    final off = places.where(_off.contains).length;
    return off == 0
        ? true
        : off == places.length
        ? false
        : null;
  }

  void _switch(Iterable<(int, MixPart)> places) => setState(() {
    final list = places.toList();
    _all(list) == false ? _off.removeAll(list) : _off.addAll(list);
    _set = null;
  });

  Future<void> _put(Map<_Row, _Views> views, double? shift) async {
    final session = _session;
    if (session == null) return;
    final steps = <MixStep>[
      for (final MapEntry(key: row, value: parts) in views.entries)
        if ({
              for (final MapEntry(key: part, value: view) in parts.entries)
                if (_on(row, part) && (view.waits || view.values.isNotEmpty))
                  part,
            }
            case final chosen when chosen.isNotEmpty)
          (
            target: row.target,
            name: row.name,
            parts: chosen,
            fader: switch (_fader(row)) {
              final fader? => math.min(
                fader.planned + (shift ?? 0),
                fader.most,
              ),
              _ => null,
            },
          ),
    ];
    // A fader without a place would miss the common shift.
    if (steps.isEmpty ||
        steps.any(
          (step) => step.fader == null && step.parts.contains(MixPart.level),
        )) {
      return;
    }
    bool recording() => widget.store.state['transport'] == 'recording';
    final records = recording();
    final faders = steps
        .where((step) => step.parts.contains(MixPart.level))
        .length;
    if (faders > 0 || records) {
      final go = await showConsoleConfirmation(
        context,
        title: records ? 'Change the mixer now?' : 'Move the faders now?',
        message: [
          if (records) 'A recording is running.',
          if (faders > 0)
            '${faders == 1 ? 'One fader moves' : '$faders faders move'}. '
                'Turn the speakers down first.',
        ].join(' '),
        confirmLabel: 'Put on mixer',
        danger: records,
      );
      if (!go || _gone) return;
    }
    _ran = true;
    _set = (shift: shift);
    await _job.put(
      steps,
      session,
      (step) => !records && recording()
          ? 'A recording started, so this stopped.'
          : _moved(step)
          ? 'The inputs of the mixer changed, so this stopped.'
          : null,
    );
    if (!_gone) await _follow();
  }

  /// Whether the track belongs to another channel by now.
  bool _moved(MixStep step) {
    final strip = widget.tracks.stripOf(step.target.track);
    return strip != null && strip != step.target.channel;
  }

  Future<void> _undo() async {
    _ran = true;
    await _job.undo();
    _set = null;
    if (!_gone) await _follow();
  }

  Widget _note(String text, ConsoleTextTone tone, IconData icon, Color color) =>
      Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: AppDesign.spaceSm,
        children: [
          Icon(icon, size: AppDesign.removeIconSize, color: color),
          Expanded(child: ConsoleText(text, tone: tone)),
        ],
      );

  /// One part of a channel with its values. A tap leaves it out.
  Widget _part(_Row row, MixPart part, MixPartView view, bool can) {
    final p = ConsolePalette.of(context);
    final on = _on(row, part);
    final tap = can && !_job.running
        ? () => _switch([(row.track, part)])
        : null;
    return Semantics(
      container: true,
      checked: on,
      enabled: tap != null,
      label:
          '${part.label} of ${row.name}, '
          '${view.words.map((word) => '${word.$1} ${word.$2}').join(', ')}',
      excludeSemantics: true,
      onTap: tap,
      child: InkWell(
        onTap: tap,
        child: Container(
          constraints: BoxConstraints(
            minHeight: ConsoleSectionRow.heightOf(context),
          ),
          padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
          child: Row(
            children: [
              SizedBox(
                width: AppDesign.touchTarget,
                child: Icon(
                  !can
                      ? Icons.check
                      : on
                      ? Icons.check_box
                      : Icons.check_box_outline_blank,
                  size: AppDesign.iconSize,
                  color: !can
                      ? p.success
                      : on
                      ? p.accent
                      : p.mutedText,
                ),
              ),
              SizedBox(
                width: AppDesign.touchTarget * 1.5,
                child: ConsoleText(part.label, maxLines: 1),
              ),
              Expanded(
                child: Opacity(
                  opacity: on ? 1 : AppDesign.lastKnownOpacity,
                  child: TrackValues(
                    // The name of the only value is that of the part.
                    part == MixPart.eq || part == MixPart.effects
                        ? view.words
                        : [for (final (_, value) in view.words) ('', value)],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  /// All there is to tell about one channel.
  Widget _details(
    _Row row,
    _Views views,
    List<(int, MixPart)> can,
    List<MixProblem> problems,
  ) {
    final p = ConsolePalette.of(context);
    final told = [
      for (final problem in problems)
        _note(
          [?problem.part?.label, problem.text].join(': '),
          ConsoleTextTone.normal,
          Icons.error_outline,
          p.readable(p.mute),
        ),
      if (views.values.any((view) => view.waits))
        const ConsoleText('Reading…', tone: ConsoleTextTone.muted),
      if (row.note case final note?)
        _note(note, ConsoleTextTone.muted, Icons.link, p.mutedText),
      for (final view in views.values)
        for (final note in view.notes)
          _note(note, ConsoleTextTone.muted, Icons.info_outline, p.warningInk),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final MapEntry(key: part, value: view) in views.entries)
          if (can.contains((row.track, part)) || view.words.isNotEmpty)
            _part(row, part, view, can.contains((row.track, part))),
        if (told.isNotEmpty) ConsoleSectionBody(children: told),
      ],
    );
  }

  List<Widget> _channel(_Row row, _Views views, double? shift) {
    final p = ConsolePalette.of(context);
    final open = _open.contains(row.track);
    final can = [
      for (final MapEntry(key: part, value: view) in views.entries)
        if (view.waits || view.values.isNotEmpty) (row.track, part),
    ];
    final free = !_job.running;
    final look = TrackLook.of(row.target.mix.role);
    final checked = can.isEmpty ? false : _all(can);
    final on = checked != false;
    final problems = free
        ? [
            for (final problem in _job.problems)
              if (problem.channel == row.target.channel) problem,
          ]
        : const <MixProblem>[];
    final (from, to) = switch (_fader(row)) {
      final fader? => (
        fader.now,
        _on(row, MixPart.level)
            ? math.min(fader.planned + (shift ?? 0), fader.most)
            : fader.now,
      ),
      _ => (null, null),
    };
    final wide =
        MediaQuery.sizeOf(context).width >= AppDesign.narrowBreakpoint;
    return [
      TrackRow(
        lead: Semantics(
          container: true,
          button: true,
          checked: checked ?? false,
          mixed: checked == null ? true : null,
          enabled: can.isNotEmpty && free,
          label: row.name,
          excludeSemantics: true,
          onTap: can.isEmpty || !free ? null : () => _switch(can),
          child: InkWell(
            onTap: can.isEmpty || !free ? null : () => _switch(can),
            child: SizedBox(
              width: AppDesign.touchTarget,
              child: Icon(
                can.isEmpty
                    ? Icons.check
                    : switch (checked) {
                        true => Icons.check_box,
                        false => Icons.check_box_outline_blank,
                        null => Icons.indeterminate_check_box,
                      },
                size: AppDesign.iconSize,
                color: can.isEmpty
                    ? p.success
                    : on
                    ? p.accent
                    : p.mutedText,
              ),
            ),
          ),
        ),
        look: look,
        title: row.title,
        detail: row.channel == row.title ? null : row.channel,
        dim: !on && can.isNotEmpty,
        open: open,
        semanticLabel: [
          row.name,
          if (from != null && to != null)
            'fader ${mixDb(from)} to ${mixDb(to)}',
          if (problems.isNotEmpty) '${problems.length} not set',
        ].join(', '),
        onTap: () => setState(
          () => open ? _open.remove(row.track) : _open.add(row.track),
        ),
        pictures: [
          if (problems.isNotEmpty)
            Icon(
              Icons.error_outline,
              size: AppDesign.iconSize,
              color: p.readable(p.mute),
            ),
          if (wide || problems.isEmpty)
            TrackEqPicture(
              mixEqResponse(row.target.mix.filters),
              look,
              dim: !_on(row, MixPart.eq),
              wide: wide,
            ),
          if (from != null && to != null) ...[
            TrackPlacePicture.fader(
              to,
              from,
              look,
              width: wide ? AppDesign.touchTarget * 3 : null,
            ),
            if (wide)
              SizedBox(
                width: AppDesign.touchTarget,
                child: ConsoleText(
                  to.isInfinite ? '−∞' : mixDb(to).replaceAll(' dB', ''),
                  role: ConsoleTextRole.compactParameterValue,
                  textAlign: TextAlign.right,
                  maxLines: 1,
                ),
              ),
          ],
        ],
      ),
      if (open) _details(row, views, can, problems),
    ];
  }

  Widget _groupFace(MixPart part, bool? on) => Flex(
    direction: MediaQuery.sizeOf(context).width < AppDesign.narrowBreakpoint
        ? Axis.vertical
        : Axis.horizontal,
    mainAxisSize: MainAxisSize.min,
    mainAxisAlignment: MainAxisAlignment.center,
    spacing: AppDesign.spaceXs,
    children: [
      Icon(switch (on) {
        true => Icons.check_box,
        false => Icons.check_box_outline_blank,
        null => Icons.indeterminate_check_box,
      }, size: AppDesign.removeIconSize),
      Flexible(
        child: ConsoleShrink(child: Text(part.label, maxLines: 1)),
      ),
    ],
  );

  /// Turns one part on or off for every channel.
  Widget _groups(Map<_Row, _Views> views) => ConsoleSections(
    children: [
      ConsoleSectionRow(
        children: [
          for (final part in MixPart.values)
            if ([
                  for (final MapEntry(key: row, value: parts) in views.entries)
                    if (parts[part]!.waits || parts[part]!.values.isNotEmpty)
                      (row.track, part),
                ]
                case final places)
              Expanded(
                child: ConsoleKey(
                  label: part.label,
                  semanticLabel: '${part.label} of all channels',
                  section: true,
                  toggle: true,
                  horizontalPadding: AppDesign.spaceXs,
                  on: places.isNotEmpty && _all(places) != false,
                  onColor: ConsolePalette.of(context).control,
                  glyph: _groupFace(
                    part,
                    places.isEmpty ? false : _all(places),
                  ),
                  onPressed: places.isEmpty || _job.running
                      ? null
                      : () => _switch(places),
                  unavailableReason: places.isEmpty ? 'Nothing to change.' : null,
                ),
              ),
        ],
      ),
    ],
  );

  /// How the last job went. What is wrong with a channel is told in its row.
  Widget _result() {
    final p = ConsolePalette.of(context);
    final whole = _job.problems.where((problem) => problem.channel == null);
    final failed = {for (final problem in _job.problems) ?problem.channel};
    final good = whole.isEmpty && failed.isEmpty && !_job.cancelled;
    return Semantics(
      liveRegion: true,
      child: _note(
        [
          for (final problem in whole) problem.text,
          if (_job.cancelled) 'Stopped',
          if (failed.isNotEmpty)
            '${failed.length == 1 ? 'One channel is' : '${failed.length} channels are'} '
                'not all ${_job.undoing ? 'put back' : 'set'}'
          else if (good)
            _job.undoing ? 'All put back' : 'All set',
        ].join('. '),
        ConsoleTextTone.normal,
        good ? Icons.check_circle_outline : Icons.error_outline,
        good ? p.success : p.warningInk,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _changes,
    builder: (context, _) {
      final running = _job.running;
      final shift = _shift();
      final views = {for (final row in _rows) row: _views(row, shift ?? 0)};
      final reading = _reading(views);
      final changes = views.entries.any(
        (entry) => entry.value.entries.any(
          (part) => _on(entry.key, part.key) && part.value.values.isNotEmpty,
        ),
      );
      final now = _mixer.fixSession;
      final gone = now == null || now != _session;
      final whole = widget.mix.whole;
      final p = ConsolePalette.of(context);
      return ConsoleToolPanel(
        title: 'Put on mixer',
        maxWidth: AppDesign.widePanelMaxWidth,
        header: MarkedTitle(
          title: 'Put on mixer',
          marks: [
            if (_rows.isNotEmpty) ...[
              (ring: true, color: p.mutedText, name: 'Now'),
              (ring: false, color: p.readable(p.arrangementGold), name: 'New'),
            ],
          ],
        ),
        busy: running,
        keys: [
          if (running) ...[
            if (!_job.undoing)
              ConsoleButton(
                label: _job.cancelled ? 'Stopping…' : 'Cancel',
                onPressed: _job.cancelled ? null : _job.cancel,
              ),
          ] else ...[
            if (_job.undoable)
              ConsoleButton(
                label: 'Undo all',
                onPressed: now == null ? null : _undo,
              ),
            if (_rows.isNotEmpty)
              ConsoleButton(
                label: 'Put on mixer',
                // What a first go left to do is no longer the main thing.
                variant: _ran
                    ? ConsoleButtonVariant.secondary
                    : ConsoleButtonVariant.primary,
                onPressed: gone || !changes || reading
                    ? null
                    : () => _put(views, shift),
              ),
          ],
        ],
        children: [
          if (gone)
            ConsoleText(
              now == null
                  ? 'Connect the mixer first.'
                  : 'The mixer was connected again. Open this again.',
              tone: ConsoleTextTone.warning,
            ),
          if (running) ...[
            ConsoleText(
              '${_job.undoing ? 'Putting back' : 'Setting'} ${_job.now ?? ''}',
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            ConsoleProgressBar(
              value: _job.total == 0 ? null : _job.done / _job.total,
              label: _job.undoing ? 'Putting back' : 'Setting channels',
            ),
          ] else if (_ran)
            _result(),
          if (_rows.isNotEmpty) _groups(views),
          Flexible(
            child: ListView(
              shrinkWrap: true,
              children: [
                if (!running &&
                    !_ran &&
                    !reading &&
                    shift == null &&
                    views.entries.any(
                      (entry) =>
                          _on(entry.key, MixPart.level) &&
                          entry.value[MixPart.level]!.values.isNotEmpty,
                    ))
                  const Padding(
                    padding: EdgeInsets.only(bottom: AppDesign.spaceSm),
                    child: ConsoleText(
                      'No channel is open, so the faders are set anew.',
                      tone: ConsoleTextTone.muted,
                    ),
                  ),
                if (_rows.isEmpty)
                  const ConsoleText('No track has a channel on this mixer now.')
                else
                  ConsoleSections(
                    children: [
                      for (final MapEntry(key: row, value: parts)
                          in views.entries)
                        ..._channel(row, parts, shift),
                    ],
                  ),
                if (_none.isNotEmpty || whole.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: AppDesign.spaceMd),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      spacing: AppDesign.spaceSm,
                      children: [
                        for (final reason in _none)
                          ConsoleText(reason, tone: ConsoleTextTone.muted),
                        if (whole.isNotEmpty)
                          _note(
                            'By hand: ${whole.join(', ')}',
                            ConsoleTextTone.muted,
                            Icons.back_hand_outlined,
                            p.warningInk,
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
