import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

String _decibels(double level) => '${level.toStringAsFixed(1)} dB';

/// The live insert of one input, or of both inputs of a pair: what it does
/// now, its level, and the way to turn it on or off.
class LiveInsertPanel extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final List<int> inputs;
  const LiveInsertPanel({
    super.key,
    required this.store,
    required this.target,
    required this.inputs,
  });

  @override
  State<LiveInsertPanel> createState() => _LiveInsertPanelState();
}

class _LiveInsertPanelState extends State<LiveInsertPanel> {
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

  /// Asks for the outputs and the level, and then whether that is right.
  Future<void> _turnOn(List<int> inputs) async {
    final device = inserts.device;
    if (device == null) return;
    final setup = await showConsoleDialog<_Setup>(
      context,
      builder: (_) => _InsertSetup(
        inserts: inserts,
        device: device,
        target: widget.target,
        inputs: inputs,
      ),
    );
    if (setup == null || !mounted) return;
    final (outputs, level) = setup;
    final routes = [
      for (final MapEntry(key: input, value: output) in outputs.entries)
        '${widget.target.nameOf(input)} will be heard on output ${output + 1}',
    ].join(', and ');
    final place = device.name.isEmpty ? 'the interface' : device.name;
    final several = outputs.length > 1;
    final sure = await showConsoleConfirmation(
      context,
      title: several ? 'Turn on live inserts?' : 'Turn on live insert?',
      message:
          '$routes of $place, starting at ${_decibels(level)}.\n\n'
          'Nothing on the mixer was checked or changed. '
          '${several ? 'These outputs must not come back into the same inputs, or they' : 'This output must not come back into the same input, or it'} '
          'will feed back. Start low.',
      confirmLabel: 'Turn on',
    );
    if (!sure || !mounted) return;
    await changePlugins(context, () => inserts.turnOn(device, outputs, level));
  }

  Future<void> _turnOff(List<int> inputs) async {
    for (final input in inputs) {
      await changePlugins(context, () => inserts.turnOff(input));
      if (!mounted) return;
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) {
      final state = inserts.state;
      if (state == null) return const SizedBox.shrink();
      final known = [for (final input in widget.inputs) ?state.on(input)];
      final on = [
        for (final insert in known)
          if (insert.on) insert,
      ];
      final off = [
        for (final input in widget.inputs)
          if (state.on(input)?.on != true) input,
      ];
      final starting = widget.inputs.any(inserts.isStarting);
      final reason = starting
          ? 'It is being turned on.'
          : !state.available
          ? state.reason ?? 'Live inserts are not available now.'
          : inserts.device == null
          ? 'Select an audio interface first.'
          : null;
      final may = widget.store.mayChange;
      return Padding(
        padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ConstrainedBox(
              constraints: const BoxConstraints(
                minHeight: AppDesign.touchTarget,
              ),
              child: Row(
                spacing: AppDesign.spaceSm,
                children: [
                  Expanded(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const ConsoleText(
                          'Live insert',
                          role: ConsoleTextRole.controlLabel,
                          weight: FontWeight.w600,
                          maxLines: 1,
                        ),
                        Semantics(
                          liveRegion: true,
                          child: ConsoleText(
                            starting
                                ? 'Turning on. This can take half a minute.'
                                : on.isNotEmpty
                                ? off.isEmpty
                                      ? 'On'
                                      : 'Only one of the two is on'
                                : reason ??
                                      'Off. Sends the input through its '
                                          'plugins to an output.',
                            role: ConsoleTextRole.smallLabel,
                            tone: ConsoleTextTone.muted,
                            maxLines: 3,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ],
                    ),
                  ),
                  if (may && on.isNotEmpty)
                    ConsoleKey(
                      label: 'Turn off',
                      semanticLabel: 'Turn off the live insert',
                      onPressed: () =>
                          _turnOff([for (final insert in on) insert.input]),
                    ),
                  if (may && off.isNotEmpty && known.length == on.length)
                    ConsoleKey(
                      label: 'Turn on',
                      semanticLabel: 'Turn on the live insert',
                      onPressed: reason == null ? () => _turnOn(off) : null,
                      unavailableReason: reason,
                    ),
                ],
              ),
            ),
            for (final insert in on)
              _InsertLevel(
                key: ValueKey(insert.input),
                inserts: inserts,
                insert: insert,
                name: widget.target.nameOf(insert.input),
                delay: state.delayOf(insert),
                enabled: may,
              ),
            for (final insert in known)
              if (!insert.on)
                PluginNote(
                  title: '${widget.target.nameOf(insert.input)} is off',
                  text: insert.muted ?? 'Its live insert ended.',
                  action: !may
                      ? null
                      : Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            ConsoleKey(
                              label: 'Turn on again',
                              onPressed: reason == null
                                  ? () => _turnOn(off)
                                  : null,
                              unavailableReason: reason,
                            ),
                            ConsoleIconButton(
                              label: 'Remove this note',
                              onPressed: () => _turnOff([insert.input]),
                              child: const Icon(Icons.close),
                            ),
                          ],
                        ),
                ),
          ],
        ),
      );
    },
  );
}

/// Level, peak and state of one input that is on.
class _InsertLevel extends StatelessWidget {
  final LiveInserts inserts;
  final LiveInsert insert;
  final String name;
  final double? delay;
  final bool enabled;
  const _InsertLevel({
    super.key,
    required this.inserts,
    required this.insert,
    required this.name,
    required this.delay,
    required this.enabled,
  });

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ValueListenableBuilder(
        valueListenable: inserts.levelOf(insert.input),
        builder: (context, level, peak) => ConsoleSlider(
          label: 'Output ${insert.output + 1}',
          text: _decibels(level),
          value: level,
          min: LiveInserts.lowest,
          max: 0,
          inline: true,
          fillFromStart: true,
          // A double tap must not make it louder.
          resetEnabled: false,
          enabled: enabled,
          trailing: peak,
          onChanged: (level) =>
              inserts.setLevel(insert.input, level, done: false),
          onChangeEnd: (level) =>
              inserts.setLevel(insert.input, level, done: true),
        ),
        child: _Peak(peak: inserts.peakOf(insert.input)),
      ),
      ConsoleText(
        [
          name,
          switch (insert.plugins) {
            InsertPlugins.none => 'no plugins, the sound passes as it is',
            InsertPlugins.waiting => 'waiting for the plugins',
            InsertPlugins.active => 'plugins active',
            null => 'state of the plugins unknown',
          },
          if (delay case final delay?) '${delay.toStringAsFixed(1)} ms delay',
        ].join(', '),
        role: ConsoleTextRole.smallLabel,
        tone: insert.plugins == InsertPlugins.waiting
            ? ConsoleTextTone.warning
            : ConsoleTextTone.muted,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
    ],
  );
}

class _Peak extends StatelessWidget {
  final ValueListenable<double> peak;
  const _Peak({required this.peak});

  @override
  Widget build(BuildContext context) => SizedBox(
    width: AppDesign.touchTarget * 2,
    child: ValueListenableBuilder(
      valueListenable: peak,
      builder: (context, peak, _) {
        final p = ConsolePalette.of(context);
        final db = peak <= 0
            ? LiveInserts.lowest
            : (20 * math.log(peak) / math.ln10).clamp(LiveInserts.lowest, 0.0);
        final text = db <= LiveInserts.lowest
            ? 'No signal'
            : 'Peak ${db.round()} dB';
        return Semantics(
          label: text,
          excludeSemantics: true,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [
              ConsoleText(
                text,
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              Container(
                height: AppDesign.spaceSm,
                color: p.well,
                alignment: Alignment.centerLeft,
                child: FractionallySizedBox(
                  widthFactor: 1 - db / LiveInserts.lowest,
                  heightFactor: 1,
                  child: ColoredBox(
                    color: db >= -3
                        ? p.meterRed
                        : db >= -12
                        ? p.amber
                        : p.meter,
                  ),
                ),
              ),
            ],
          ),
        );
      },
    ),
  );
}

/// The output of each input, and the level for all of them.
typedef _Setup = (Map<int, int>, double);

class _InsertSetup extends StatefulWidget {
  final LiveInserts inserts;
  final InsertInterface device;
  final PluginTarget target;
  final List<int> inputs;
  const _InsertSetup({
    required this.inserts,
    required this.device,
    required this.target,
    required this.inputs,
  });

  @override
  State<_InsertSetup> createState() => _InsertSetupState();
}

class _InsertSetupState extends State<_InsertSetup> {
  /// Filled in only for one that ended a moment ago.
  late final _outputs = <int, int>{
    for (final input in widget.inputs)
      if (widget.inserts.state?.on(input) case final insert?
          when insert.output < widget.device.outputs)
        input: insert.output,
  };
  double _level = LiveInserts.startLevel;

  /// The outputs that [input] can have.
  List<int> _free(int input) {
    final used = {
      for (final insert
          in widget.inserts.state?.inserts ?? const <LiveInsert>[])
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
    listenable: widget.inserts,
    builder: (context, _) {
      final ready = widget.inputs.every(
        (input) => _free(input).contains(_outputs[input]),
      );
      return ConsoleDialog(
        title: 'Choose an output',
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceMd,
          children: [
            LiveInsertBar(inserts: widget.inserts),
            if (widget.device.name.isNotEmpty)
              ConsoleText(
                widget.device.name,
                tone: ConsoleTextTone.muted,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
            for (final input in widget.inputs) _route(input),
            ConsoleSlider(
              label: 'Start level',
              text: _decibels(_level),
              value: _level,
              min: LiveInserts.lowest,
              max: 0,
              fillFromStart: true,
              resetValue: LiveInserts.startLevel,
              onChanged: (level) => setState(() => _level = level),
            ),
          ],
        ),
        actions: [
          ConsoleKey(label: 'Cancel', onPressed: () => Navigator.pop(context)),
          ConsoleKey(
            label: 'Continue',
            tone: ConsoleKeyTone.accent,
            on: ready,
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
      );
    },
  );

  Widget _route(int input) {
    final free = _free(input);
    final output = _outputs[input];
    final chosen = output != null && free.contains(output);
    final name = widget.target.nameOf(input);
    return Row(
      spacing: AppDesign.spaceMd,
      children: [
        Expanded(
          child: ConsoleText(
            name,
            role: ConsoleTextRole.controlLabel,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        Builder(
          builder: (anchor) => ConsoleKey(
            label: chosen ? 'Output ${output + 1}' : 'Choose output',
            semanticLabel: chosen
                ? 'Output for $name, output ${output + 1}'
                : 'Choose an output for $name',
            trailing: const Icon(Icons.expand_more, size: AppDesign.iconSize),
            onPressed: free.isEmpty ? null : () => _choose(anchor, input),
            unavailableReason: 'All outputs are in use.',
          ),
        ),
      ],
    );
  }
}
