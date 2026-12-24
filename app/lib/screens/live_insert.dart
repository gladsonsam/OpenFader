import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_store.dart';
import '../mixer/components/stop_inserts.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

String _decibels(double level) => '${level.toStringAsFixed(1)} dB';

/// The end of the way of an input, or of both of a pair: whether it goes
/// through its plugins to an output now, how loud and how late.
class LiveInsertLine extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final List<int> inputs;
  const LiveInsertLine({
    super.key,
    required this.store,
    required this.target,
    required this.inputs,
  });

  /// The same whether they are on, off or ended, so that nothing moves.
  static double heightOf(BuildContext context, int inputs) =>
      1 +
      inputs * _rowOf(context) +
      math.max(AppDesign.touchTarget, _noteOf(context)) +
      AppDesign.spaceXs;

  static double _rowOf(BuildContext context) =>
      ConsoleSectionRow.heightOf(context) + AppDesign.spaceSm;

  /// Two lines for a reason.
  static double _noteOf(BuildContext context) =>
      2 * ConsoleStatusLine.heightOf(context, ConsoleTextRole.smallLabel);

  @override
  State<LiveInsertLine> createState() => _LiveInsertLineState();
}

class _LiveInsertLineState extends State<LiveInsertLine> {
  LiveInserts get inserts => widget.store.inserts;
  late final _refused = inserts.refused;

  @override
  void initState() {
    super.initState();
    _refused.addListener(_showRefused);
  }

  @override
  void dispose() {
    _refused.removeListener(_showRefused);
    super.dispose();
  }

  void _showRefused() {
    final message = _refused.value;
    if (message == null || !mounted) return;
    showConsoleFeedback(context, message, problem: true);
  }

  /// Asks where to and how loud. The key in that window is the yes to it.
  Future<void> _turnOn() async {
    final device = inserts.device;
    if (device == null) return;
    final setup = await showConsoleDialog<_Setup>(
      context,
      builder: (_) => _InsertSetup(
        store: widget.store,
        device: device,
        target: widget.target,
        inputs: widget.inputs,
      ),
    );
    if (setup == null || !mounted) return;
    final (outputs, level) = setup;
    await changePlugins(context, () => inserts.turnOn(device, outputs, level));
  }

  Future<void> _turnOff(Iterable<LiveInsert> known) async {
    for (final insert in [...known]) {
      await changePlugins(context, () => inserts.turnOff(insert.input));
      if (!mounted) return;
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) => SizedBox(
      height: LiveInsertLine.heightOf(context, widget.inputs.length),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const ConsoleSectionLine(),
          if (inserts.state case final state?) ..._lines(context, state),
        ],
      ),
    ),
  );

  List<Widget> _lines(BuildContext context, LiveInsertState state) {
    final known = [for (final input in widget.inputs) ?state.on(input)];
    final on = known.where((insert) => insert.on);
    final starting = widget.inputs.any(inserts.isStarting);
    final reason = starting
        ? 'It is being turned on.'
        : !state.available
        ? state.reason ?? 'Live inserts are not available now.'
        : inserts.device == null
        ? 'Choose an audio interface first.'
        : null;
    final (note, tone) = _note(state, known, starting, reason);
    final delay = _longest([for (final insert in on) ?state.delayOf(insert)]);
    return [
      for (final input in widget.inputs)
        SizedBox(
          height: LiveInsertLine._rowOf(context),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: _way(context, input, state.on(input)),
          ),
        ),
      Expanded(
        child: Padding(
          padding: const EdgeInsets.only(
            left: AppDesign.spaceMd,
            right: AppDesign.spaceXs,
            bottom: AppDesign.spaceXs,
          ),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: Semantics(
                  liveRegion: true,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTap: note.isEmpty
                        ? null
                        : () => showConsoleFeedback(context, note),
                    child: ConsoleText(
                      note,
                      role: ConsoleTextRole.smallLabel,
                      tone: tone,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ),
              if (delay != null) _DelayKey(delay),
              if (on.isNotEmpty)
                ConsoleKey(
                  label: 'Turn off',
                  semanticLabel: 'Turn off the live insert',
                  horizontalPadding: AppDesign.spaceSm,
                  onPressed: () => _turnOff(on),
                )
              else
                ConsoleKey(
                  label: known.isEmpty ? 'Turn on' : 'Turn on again',
                  semanticLabel: 'Turn on the live insert',
                  horizontalPadding: AppDesign.spaceSm,
                  onPressed: reason == null ? _turnOn : null,
                  unavailableReason: reason,
                ),
            ],
          ),
        ),
      ),
    ];
  }

  (String, ConsoleTextTone) _note(
    LiveInsertState state,
    List<LiveInsert> known,
    bool starting,
    String? reason,
  ) {
    if (starting) {
      return ('This can take half a minute.', ConsoleTextTone.muted);
    }
    final ended = known.where((insert) => !insert.on).firstOrNull;
    if (ended != null) {
      return (ended.muted ?? 'It ended by itself.', ConsoleTextTone.warning);
    }
    if (known.isEmpty) return (reason ?? '', ConsoleTextTone.muted);
    final plugins = {for (final insert in known) insert.plugins};
    return plugins.contains(InsertPlugins.waiting)
        ? ('Waiting for the plugins', ConsoleTextTone.warning)
        : plugins.contains(null)
        ? ('State of the plugins unknown', ConsoleTextTone.warning)
        : plugins.contains(InsertPlugins.none)
        ? ('Passes without plugins', ConsoleTextTone.muted)
        : ('Heard with plugins', ConsoleTextTone.muted);
  }

  static LiveDelay? _longest(List<LiveDelay> delays) => delays.isEmpty
      ? null
      : delays.reduce((a, b) => a.total >= b.total ? a : b);

  Widget _way(BuildContext context, int input, LiveInsert? insert) {
    final several = widget.inputs.length > 1;
    if (insert == null || !insert.on) {
      return Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ConsoleText(
              several
                  ? 'Live insert, ${widget.target.nameOf(input)}'
                  : 'Live insert',
              role: ConsoleTextRole.controlLabel,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          ConsoleText(
            inserts.isStarting(input)
                ? 'Turning on…'
                : insert == null
                ? 'Off'
                : 'Ended',
            role: ConsoleTextRole.controlLabel,
            tone: ConsoleTextTone.muted,
          ),
        ],
      );
    }
    final output = 'Output ${insert.output + 1}';
    return ValueListenableBuilder(
      valueListenable: inserts.levelOf(input),
      builder: (context, level, _) => ConsoleSlider(
        bar: true,
        label: output,
        nameWidth: MediaQuery.textScalerOf(context)
            .scale(AppDesign.inlineLabelWidth),
        semanticLabel: '${widget.target.nameOf(input)} on $output',
        text: _decibels(level),
        value: level,
        min: LiveInserts.lowest,
        max: 0,
        fillFromStart: true,
        // A double tap must not make it louder.
        resetEnabled: false,
        onChanged: (level) => inserts.setLevel(input, level, done: false),
        onChangeEnd: (level) => inserts.setLevel(input, level, done: true),
      ),
    );
  }
}

/// How late the sound comes, as one number. What it is made of opens with it.
class _DelayKey extends StatelessWidget {
  final LiveDelay delay;
  const _DelayKey(this.delay);

  @override
  Widget build(BuildContext context) {
    final device = delay.device;
    final long = delay.total >= LiveDelay.long;
    final total = '${delay.total.round()} ms';
    final text = device == null ? 'At least $total' : total;
    return Builder(
      builder: (anchor) => ConsoleKey(
        label: text,
        semanticLabel: 'Delay, $text${long ? ', long' : ''}',
        foreground: long
            ? consoleTextColor(context, ConsoleTextTone.warning)
            : null,
        horizontalPadding: AppDesign.spaceSm,
        onPressed: () => showAnchoredPopover<void>(
          anchor,
          label: 'Delay',
          width: AppDesign.touchTarget * 5,
          (_) => Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceMd,
              vertical: AppDesign.spaceXs,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final (name, value) in [
                  (
                    'Interface',
                    device == null ? 'Unknown' : milliseconds(device),
                  ),
                  ('Computer', milliseconds(delay.computer)),
                  ('Plugins', milliseconds(delay.plugins)),
                ])
                  ConsoleReadoutRow(label: name, value: value),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The output of each input, and the level for all of them.
typedef _Setup = (Map<int, int>, double);

class _InsertSetup extends StatefulWidget {
  final PluginStore store;
  final InsertInterface device;
  final PluginTarget target;
  final List<int> inputs;
  const _InsertSetup({
    required this.store,
    required this.device,
    required this.target,
    required this.inputs,
  });

  @override
  State<_InsertSetup> createState() => _InsertSetupState();
}

class _InsertSetupState extends State<_InsertSetup> {
  LiveInserts get _inserts => widget.store.inserts;

  /// Filled in only for one that ended a moment ago.
  late final _outputs = <int, int>{
    for (final input in widget.inputs)
      if (_inserts.state?.on(input) case final insert?
          when insert.output < widget.device.outputs)
        input: insert.output,
  };
  double _level = LiveInserts.startLevel;

  /// The outputs that [input] can have.
  List<int> _free(int input) {
    final used = {
      for (final insert in _inserts.state?.inserts ?? const <LiveInsert>[])
        if (insert.on) insert.output,
      for (final MapEntry(key: other, value: output) in _outputs.entries)
        if (other != input) output,
    };
    return [
      for (var output = 0; output < widget.device.outputs; output++)
        if (!used.contains(output)) output,
    ];
  }

  Future<void> _choose(BuildContext anchor, int input) async {
    final output = await showAnchoredMenu(anchor, [
      for (final output in _free(input))
        PopupMenuItem(value: output, child: Text('Output ${output + 1}')),
    ]);
    if (output == null || !mounted) return;
    setState(() => _outputs[input] = output);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _inserts,
    builder: (context, _) {
      final ready = widget.inputs.every(
        (input) => _free(input).contains(_outputs[input]),
      );
      return ConsoleToolPanel(
        title: 'Turn on live insert',
        keys: [
          ConsoleKey(
            label: 'Cancel',
            expand: true,
            onPressed: () => Navigator.pop(context),
          ),
          ConsoleKey(
            label: 'Turn on',
            expand: true,
            onPressed: ready
                ? () => Navigator.pop<_Setup>(context, (
                    {
                      for (final input in widget.inputs)
                        input: _outputs[input]!,
                    },
                    _level,
                  ))
                : null,
            unavailableReason: 'Choose a free output first.',
          ),
        ],
        children: [
          Flexible(
            child: SingleChildScrollView(
              child: ConsoleFormSection(
                widget.device.name.isEmpty
                    ? 'Audio interface'
                    : widget.device.name,
                [
                  for (final input in widget.inputs) _route(input),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: AppDesign.spaceMd,
                    ),
                    child: ConsoleSlider(
                      label: 'Start level',
                      headed: true,
                      text: _decibels(_level),
                      value: _level,
                      min: LiveInserts.lowest,
                      max: 0,
                      fillFromStart: true,
                      resetValue: LiveInserts.startLevel,
                      onChanged: (level) => setState(() => _level = level),
                    ),
                  ),
                ],
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: ConsoleText(
              'Mute the direct channel, or you hear it twice.\n'
              '${widget.inputs.length == 1 ? 'The output' : 'These outputs'} '
              'must not come back into the same input, or it feeds back.',
            ),
          ),
        ],
      );
    },
  );

  Widget _route(int input) {
    final free = _free(input);
    final output = _outputs[input];
    final chosen = output != null && free.contains(output);
    final name = widget.target.nameOf(input);
    return ConsoleFormLine(
      name,
      value: chosen ? 'Output ${output + 1}' : 'Choose output',
      icon: Icons.arrow_drop_down,
      semanticLabel: 'Output for $name',
      unavailableReason: free.isEmpty ? 'All outputs are in use.' : null,
      onPressed: (anchor) => _choose(anchor, input),
    );
  }
}

/// Says why they ended, and takes note of it.
Future<void> _showEnded(BuildContext context, LiveInserts inserts) async {
  final state = inserts.state;
  final reasons = {
    for (final insert in state?.ended ?? const <LiveInsert>[])
      'Input ${insert.input + 1}: ${insert.muted ?? 'ended by itself.'}',
    ?state?.error,
  };
  await showConsoleDialog<void>(
    context,
    builder: (context) => ConsoleDialog(
      title: 'Live insert ended',
      message: reasons.join('\n'),
      actions: [
        ConsoleButton(
          label: 'OK',
          variant: ConsoleButtonVariant.primary,
          onPressed: () => Navigator.pop(context),
        ),
      ],
    ),
  );
  if (context.mounted) await changePlugins(context, inserts.dismiss);
}

/// Turns every live insert off, for as long as one is on or starting. Shows
/// why when they ended by themselves.
class LiveInsertKey extends StatelessWidget {
  final LiveInserts inserts;
  const LiveInsertKey({super.key, required this.inserts});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) => inserts.active
        ? StopInsertsKey(
            text: liveInsertsOn(_count(inserts)),
            onPressed: () => changePlugins(context, inserts.allOff),
          )
        : EndedInsertsKey(onPressed: () => _showEnded(context, inserts)),
  );
}

int _count(LiveInserts inserts) =>
    inserts.state?.inserts.where((insert) => insert.on).length ?? 0;

/// The same as [LiveInsertKey] over a page without room for it.
class LiveInsertBar extends StatelessWidget {
  final LiveInserts inserts;
  const LiveInsertBar({super.key, required this.inserts});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) => InsertsBar(
      text: inserts.active
          ? liveInsertsOn(_count(inserts))
          : 'A live insert ended',
      action: LiveInsertKey(inserts: inserts),
    ),
  );
}
