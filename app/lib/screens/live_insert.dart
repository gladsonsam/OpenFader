import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_store.dart';
import '../mixer/components/stop_inserts.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

String _decibels(double level) => '${level.toStringAsFixed(1)} dB';

enum _Way { mixer, output }

/// The end of the way of an input, or of both of a pair: whether it goes
/// through its plugins to an output now, how loud and how late. One row like
/// those of the plugins above it.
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
  static double heightOf(BuildContext context) =>
      1 + ConsoleSectionRow.twoLinesOf(context);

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
    if (inserts.state?.byMixer == true) {
      final way = await showConsoleDialog<_Way>(
        context,
        builder: (context) => ConsoleDialog(
          title: 'Turn on plugins?',
          message: widget.inputs.length == 1
              ? 'The mixer channel then plays through this computer.'
              : 'These mixer channels then play through this computer.',
          actions: [
            ConsoleButton(
              label: 'Other output',
              onPressed: () => Navigator.pop(context, _Way.output),
            ),
            ConsoleButton(
              label: 'Cancel',
              onPressed: () => Navigator.pop(context),
            ),
            ConsoleButton(
              label: 'Turn on',
              variant: ConsoleButtonVariant.primary,
              onPressed: () => Navigator.pop(context, _Way.mixer),
            ),
          ],
        ),
      );
      if (way == null || !mounted) return;
      if (way == _Way.mixer) {
        await changePlugins(
          context,
          () => inserts.turnOnMixer(device, widget.inputs),
        );
        return;
      }
    }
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
    listenable: Listenable.merge([
      inserts,
      for (final input in widget.inputs) inserts.levelOf(input),
    ]),
    builder: (context, _) => SizedBox(
      height: LiveInsertLine.heightOf(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const ConsoleSectionLine(),
          if (inserts.state case final state?)
            Expanded(child: _row(context, state)),
        ],
      ),
    ),
  );

  Widget _row(BuildContext context, LiveInsertState state) {
    final known = [for (final input in widget.inputs) ?state.on(input)];
    final on = [
      for (final insert in known)
        if (insert.on) insert,
    ];
    final starting = widget.inputs.any(inserts.isStarting);
    final reason = starting
        ? 'It is being turned on.'
        : !state.available
        ? state.reason ?? 'Live inserts are not available now.'
        : inserts.device == null
        ? 'Choose an audio interface first.'
        : null;
    final (note, tone) = _note(state, known, on, starting, reason);
    return Builder(
      builder: (anchor) {
        final open = on.isEmpty ? null : () => _showLevel(anchor);
        return PluginRow(
          onTap:
              open ??
              // All of a reason that is too long for its line.
              (starting || known.isEmpty && reason == null
                  ? null
                  : () => showConsoleFeedback(context, note)),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: Semantics(
                  // Not while a hand moves the level.
                  liveRegion: on.isEmpty,
                  child: PluginTitle(
                    fixed: true,
                    title: 'Live insert',
                    role: ConsoleTextRole.controlLabel,
                    detail: note,
                    tone: tone,
                  ),
                ),
              ),
              if (open != null)
                ConsoleIconButton(
                  label: 'Level and delay of the live insert',
                  onPressed: open,
                  child: const Icon(Icons.tune),
                ),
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
        );
      },
    );
  }

  (String, ConsoleTextTone) _note(
    LiveInsertState state,
    List<LiveInsert> known,
    List<LiveInsert> on,
    bool starting,
    String? reason,
  ) {
    if (starting) return ('Turning on…', ConsoleTextTone.muted);
    final ended = known.where((insert) => !insert.on).firstOrNull;
    if (ended != null) {
      return (
        'Ended. ${ended.muted ?? 'It stopped by itself.'}',
        ConsoleTextTone.warning,
      );
    }
    if (on.isEmpty) return (reason ?? 'Off', ConsoleTextTone.muted);
    final delay = _longest(state, on);
    final waits = on.any(
      (insert) =>
          insert.plugins != InsertPlugins.active &&
          insert.plugins != InsertPlugins.none,
    );
    return (
      [
        // The first words are the ones that a narrow place keeps.
        if (waits) 'Waiting for the plugins',
        if (on.every((insert) => insert.onMixer))
          'On the mixer'
        else
          '${on.length == 1 ? 'Output' : 'Outputs'} '
              '${on.map((insert) => insert.output + 1).join(' and ')}',
        if (delay != null) _delayText(delay),
        // At 0 dB the mixer alone sets the level.
        if (!on.every((insert) => insert.onMixer)) {
          for (final insert in on)
            _decibels(inserts.levelOf(insert.input).value),
        }.join(' and '),
      ].join(', '),
      waits || delay != null && delay.total >= LiveDelay.long
          ? ConsoleTextTone.warning
          : ConsoleTextTone.muted,
    );
  }

  static LiveDelay? _longest(LiveInsertState state, List<LiveInsert> on) {
    final delays = [for (final insert in on) ?state.delayOf(insert)];
    return delays.isEmpty
        ? null
        : delays.reduce((a, b) => a.total >= b.total ? a : b);
  }

  static String _delayText(LiveDelay delay) {
    final total = '${delay.total.round()} ms';
    return delay.device == null ? 'at least $total' : total;
  }

  void _showLevel(BuildContext anchor) => showAnchoredPopover<void>(
    anchor,
    label: 'Level and delay',
    (_) => _InsertLevel(
      inserts: inserts,
      target: widget.target,
      inputs: widget.inputs,
    ),
  );
}

/// How loud each input is at its output, and what its delay is made of.
class _InsertLevel extends StatelessWidget {
  final LiveInserts inserts;
  final PluginTarget target;
  final List<int> inputs;
  const _InsertLevel({
    required this.inserts,
    required this.target,
    required this.inputs,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) {
      final state = inserts.state;
      final on = [
        for (final input in inputs)
          if (state?.on(input) case final insert? when insert.on) insert,
      ];
      final delay = state == null
          ? null
          : _LiveInsertLineState._longest(state, on);
      final device = delay?.device;
      return Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceMd,
          vertical: AppDesign.spaceXs,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // It can end while this is open.
            if (on.isEmpty)
              const ConsoleReadoutRow(label: 'Live insert', value: 'Off'),
            for (final insert in on) _level(insert),
            if (delay != null)
              for (final (name, value) in [
                (
                  'Interface delay',
                  device == null ? 'Unknown' : milliseconds(device),
                ),
                ('Computer delay', milliseconds(delay.computer)),
                ('Plugin delay', milliseconds(delay.plugins)),
              ])
                ConsoleReadoutRow(label: name, value: value),
          ],
        ),
      );
    },
  );

  Widget _level(LiveInsert insert) {
    final input = insert.input;
    final output = 'Output ${insert.output + 1}';
    return ValueListenableBuilder(
      valueListenable: inserts.levelOf(input),
      builder: (context, level, _) => ConsoleSlider(
        headed: true,
        label: output,
        semanticLabel: '${target.nameOf(input)} on $output',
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

  /// The [LiveInsertKey].
  final Widget action;
  const LiveInsertBar({super.key, required this.inserts, required this.action});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) => InsertsBar(
      text: inserts.active
          ? liveInsertsOn(_count(inserts))
          : 'A live insert ended',
      action: action,
    ),
  );
}
