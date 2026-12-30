import 'package:flutter/foundation.dart' show setEquals;
import 'package:material_ui/material_ui.dart';

import '../core/left_alone.dart';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/take_mix.dart';
import '../ui/console.dart';
import '../widgets/channel_symbol.dart';
import '../widgets/track_pictures.dart';
import 'recorder.dart';
import 'recorder_header.dart';
import 'recorder_mix_put.dart';
import 'recorder_tracks.dart';

/// The mixes of the takes and what was put on the mixer since. Kept until the
/// app quits.
class RecorderMixes {
  /// By take, with the tracks that were left out of it.
  final Map<String, (Set<int>, TakeMix)> built = {};

  /// Roles that a person chose, by take and track.
  final Map<String, Map<int, MixRole>> roles = {};

  MixJob? _job;
  MixJob jobOn(ChannelMixStore mixer) => _job ??= MixJob(mixer);
}

/// A mix of a take, to hear and to put on the mixer. The caller ends what
/// [hear] plays.
Future<void> showRecorderMix(
  BuildContext context, {
  required RecorderStore store,
  required ChannelMixStore? fixes,
  required RecorderMixes mixes,
  required Map<String, dynamic> take,
  required String name,
  required Future<String?> Function(TakeMix mix) hear,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _RecorderMix(
    store: store,
    fixes: fixes,
    mixes: mixes,
    take: take,
    name: name,
    hear: hear,
  ),
);

class _RecorderMix extends StatefulWidget {
  const _RecorderMix({
    required this.store,
    required this.fixes,
    required this.mixes,
    required this.take,
    required this.name,
    required this.hear,
  });
  final RecorderStore store;
  final ChannelMixStore? fixes;
  final RecorderMixes mixes;
  final Map<String, dynamic> take;
  final String name;
  final Future<String?> Function(TakeMix mix) hear;

  @override
  State<_RecorderMix> createState() => _RecorderMixState();
}

class _RecorderMixState extends State<_RecorderMix> {
  RecorderStore get _store => widget.store;
  String get _id => widget.take['id'] as String;
  late final _tracks = RecorderTracks(_store, widget.take);
  late final _job = switch (widget.fixes) {
    final fixes? => widget.mixes.jobOn(fixes),
    null => null,
  };
  late final _changes = Listenable.merge([_store, ?_job]);

  TakeMix? get _mix => widget.mixes.built[_id]?.$2;
  Map<int, MixRole> get _roles => widget.mixes.roles[_id] ??= {};
  bool _building = true, _busy = false;
  String? _problem;
  Set<String> get _left => LeftAlone.instance.keys;
  final _open = <int>{};

  /// Whether this mix is played, and whether with its changes.
  bool _heard = false, _after = true;
  bool get _plays => _heard && _store.state['listening'] == true;

  @override
  void initState() {
    super.initState();
    _start();
  }

  Set<int> get _skip => {
    for (var track = 0; track < _count; track++)
      if (_left.contains(_tracks.keptAs(track))) track,
  };
  late final int _count = recorderChannelCount(
    widget.take['channels'] ?? widget.take['manifest'],
  );

  Future<void> _start() async {
    if (!await LeftAlone.instance.load()) {
      // Without the list a broken mic would be in the mix.
      if (!mounted) return;
      setState(() {
        _building = false;
        _problem = 'Could not read what is left alone';
      });
      return;
    }
    if (!mounted) return;
    if (setEquals(widget.mixes.built[_id]?.$1, _skip)) {
      setState(() => _building = false);
    } else {
      await _build();
    }
  }

  /// Asks for the mix again, with the roles and tracks that were chosen.
  Future<void> _build() async {
    setState(() {
      _building = true;
      _problem = null;
    });
    final skip = _skip;
    try {
      final mix = await _store.buildMix(_id, [...skip], _roles);
      widget.mixes.built[_id] = (skip, mix);
    } catch (error) {
      final text = plainError(error);
      _problem = recorderReason(text) ?? text;
      // The mix from before is for other roles or tracks.
      widget.mixes.built.remove(_id);
    }
    if (mounted) setState(() => _building = false);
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

  /// Plays the mix, or the sound as it was recorded.
  Future<void> _hear(TakeMix mix, bool after) => _do(() async {
    if (!_plays) {
      _heard = false;
      final problem = await widget.hear(mix);
      _heard = _store.state['listening'] == true;
      _after = true;
      if (!_heard || problem != null || after) return problem;
    }
    await _store.command('set_mix', {'on': after});
    if (_store.error == null) _after = after;
    return _store.error;
  });

  Future<String?> _end() async {
    await _store.command('return_live');
    _heard = false;
    return _store.error;
  }

  /// A track as something else, or left alone where [role] is null.
  Future<void> _choose(int track, MixRole? role) async {
    if (_building || _busy) return;
    final key = _tracks.keptAs(track);
    final leaves = role == null;
    final kept = _left.contains(key) == leaves;
    var problem = '';
    if (!kept) {
      if (!await LeftAlone.instance.set([key], leaves)) {
        problem = 'Not saved on this device';
      }
    }
    if (role != null) _roles[track] = role;
    if (!mounted) return;
    if (_plays) await _do(_end);
    if (!mounted) return;
    await _build();
    if (mounted && _problem == null && problem.isNotEmpty) {
      setState(() => _problem = problem);
    }
  }

  Future<void> _put(TakeMix mix) => showRecorderMixPut(
    context,
    store: _store,
    fixes: widget.fixes!,
    job: _job!,
    tracks: _tracks,
    mix: mix,
    left: {
      ..._skip,
      for (final track in mix.tracks)
        if (track.skipped == 'left') track.track,
    },
  );

  /// What a track is taken for.
  Future<void> _ask(BuildContext anchor, TrackMix track) => showConsoleMore(
    anchor,
    [
      for (final role in MixRole.values)
        ConsoleMoreAction(
          role.label,
          Icons.music_note,
          (_) => _choose(track.track, role),
          picture: SizedBox.square(
            dimension: AppDesign.iconSize,
            child: ChannelSymbol(
              TrackLook.of(role).symbol,
              color: TrackLook.of(role).color(ConsolePalette.of(anchor)),
            ),
          ),
          on: track.skipped != 'left' && track.role == role ? true : null,
        ),
      ConsoleMoreAction(
        'Always skip',
        Icons.block,
        (_) => _choose(track.track, null),
        on: track.skipped == 'left' ? true : null,
        apart: true,
      ),
    ],
  );

  List<Widget> _track(TrackMix track, bool wide) {
    final name = _tracks.nameOf(track.track);
    final look = TrackLook.of(track.role);
    final skipped = switch (track.skipped) {
      null => null,
      'silent' => 'No sound',
      'left' => 'Skipped',
      'main_mix' => 'Not mixed',
      _ => 'Not in the mix',
    };
    final open = skipped == null && _open.contains(track.track);
    final eq = mixEqResponse(track.filters);
    final asks = skipped == null && !track.sure;
    return [
      TrackRow(
        look: look,
        title: name,
        // The name often says it.
        detail:
            skipped ??
            (asks
                ? '${track.role.label}?'
                : name.toLowerCase().contains(
                    track.role.label.substring(0, 3).toLowerCase(),
                  )
                ? null
                : track.role.label),
        dim: skipped != null,
        asks: asks,
        open: open,
        semanticLabel: skipped != null
            ? '$name, $skipped'
            : '$name, ${track.values.map((v) => '${v.$1} ${v.$2}').join(', ')}',
        badgeLabel: 'Role of $name, ${track.role.label}',
        onBadge: track.skipped == 'silent' || _building || _busy
            ? null
            : (anchor) => _ask(anchor, track),
        onTap: skipped != null
            ? null
            : () => setState(
                () => open ? _open.remove(track.track) : _open.add(track.track),
              ),
        pictures: [
          if (skipped == null) ...[
            if (!open) TrackEqPicture(eq, look, wide: wide),
            TrackPlacePicture.pan(
              track.pan,
              look,
              width: wide ? AppDesign.touchTarget * 2 : null,
            ),
          ],
        ],
      ),
      if (open)
        ConsoleSectionBody(
          children: [
            TrackEqPicture(eq, look, large: true),
            TrackValues(track.values),
          ],
        ),
    ];
  }

  Widget _player(TakeMix mix) {
    final waits = _plays
        ? (_store.canOperate ? null : recorderViewOnly)
        : recorderBusy(_store);
    final free = !_busy && !_building && waits == null;
    return ConsoleSections(
      children: [
        BeforeAfterKeys(
          plays: _plays,
          after: _after,
          onStop: free ? () => _do(_end) : null,
          onHear: free ? (after) => _hear(mix, after) : null,
          reason: waits,
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _changes,
    builder: (context, _) {
      final mix = _mix;
      final job = _job;
      final mixed = mix?.tracks.any((track) => track.skipped == null) == true;
      final wide =
          MediaQuery.sizeOf(context).width >= AppDesign.narrowBreakpoint;
      return ConsoleToolPanel(
        title: 'Build my mix',
        maxWidth: AppDesign.widePanelMaxWidth,
        header: Semantics(
          header: true,
          child: RecorderTitle(title: 'Build my mix', detail: widget.name),
        ),
        busy: _building || _busy || job?.running == true,
        keys: [
          if (!_building && mix == null)
            ConsoleButton(
              label: 'Try again',
              onPressed: _start,
            ),
          if (job != null && job.undoable && !job.running)
            ConsoleButton(
              label: 'Undo on mixer',
              onPressed: _busy
                  ? null
                  : () => _do(() async {
                      await job.undo();
                      return job.problems.firstOrNull?.text;
                    }),
            ),
          if (mix != null && mixed && widget.fixes != null)
            ConsoleButton(
              label: 'Review changes',
              variant: ConsoleButtonVariant.primary,
              onPressed: _building || _busy || job?.running == true
                  ? null
                  : () => _put(mix),
            ),
        ],
        children: [
          if (_problem case final problem?)
            ConsoleText(problem, tone: ConsoleTextTone.danger),
          if (_building)
            const ConsoleText(
              'Listening to the take…',
              tone: ConsoleTextTone.muted,
            ),
          if (mix != null) ...[
            if (mixed)
              _player(mix)
            else if (!_building)
              const ConsoleText('No tracks to mix.'),
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: [
                  ConsoleSections(
                    children: [
                      for (final track in mix.tracks)
                        if (track.skipped == null) ..._track(track, wide),
                      for (final track in mix.tracks)
                        if (track.skipped != null) ..._track(track, wide),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ],
      );
    },
  );
}
