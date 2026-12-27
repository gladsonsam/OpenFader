import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../page_layout.dart';
import 'custom_button.dart';

/// Choose the control surface, and what each of its controls does.
Future<void> showMidiControls(
  BuildContext context,
  MixerController controller,
) {
  unawaited(controller.midi.look());
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    useSafeArea: true,
    backgroundColor: ConsolePalette.of(context).background,
    sheetAnimationStyle: AnimationStyle.noAnimation,
    builder: (_) => _MidiSheet(controller),
  ).whenComplete(controller.midi.stopLearning);
}

/// In the top bar for as long as a control is not where its level is: which
/// way to move it. Nothing otherwise.
class MidiStatusButton extends StatelessWidget {
  final MixerController controller;
  final EdgeInsetsGeometry margin;
  const MidiStatusButton(
    this.controller, {
    super.key,
    this.margin = EdgeInsets.zero,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller.midi,
    builder: (context, _) {
      final pickup = controller.midi.pickup;
      if (pickup == null) return const SizedBox.shrink();
      return Padding(padding: margin, child: ConsoleIconButton(
        label: 'Move ${pickup.name} ${pickup.up ? 'up' : 'down'}',
        filled: true,
        onPressed: () => showMidiControls(context, controller),
        child: Icon(
          pickup.up ? Icons.arrow_upward : Icons.arrow_downward,
          size: AppDesign.iconSize,
          color: ConsolePalette.of(context).amber,
        ),
      ));
    },
  );
}

enum _Tab {
  screen('On screen'),
  channels('Channels'),
  buttons('Buttons');

  final String label;
  const _Tab(this.label);
}

class _MidiSheet extends StatefulWidget {
  final MixerController controller;
  const _MidiSheet(this.controller);

  @override
  State<_MidiSheet> createState() => _MidiSheetState();
}

class _MidiSheetState extends State<_MidiSheet> {
  MixerController get controller => widget.controller;
  MidiControls get midi => controller.midi;

  _Tab _tab = _Tab.screen;
  MidiPart _part = MidiPart.level;

  /// As many strips as the largest surfaces have.
  static const _places = 16;

  String _placeName(int at) {
    final place = midi.places.elementAtOrNull(at);
    if (place?.group case final group?) return controller.groupName(group);
    final key = place?.strip;
    return key == null ? '' : controller.pieceStrip(key)?.name ?? '';
  }

  /// What a tab offers for the chosen part, with a name for each.
  List<(MidiTarget, String)> get _targets => switch (_tab) {
    _Tab.screen => [
      for (var at = 0; at < _places; at++)
        (
          MidiTarget.place(_part, at),
          [
            '${at + 1}',
            if (_placeName(at) case final name when name.isNotEmpty) name,
          ].join(' · '),
        ),
      if (switch (_part) {
        MidiPart.solo => controller.store.showMasterSolo,
        MidiPart.mute => controller.store.showMasterMute,
        _ => true,
      })
        (MidiTarget.main(_part), 'Main'),
    ],
    _Tab.channels => [
      if (_part == MidiPart.level || _part == MidiPart.mute)
        for (final tile in controller.pageLayout?.tiles ?? const <PagePiece>[])
          if (tile.control == PieceKind.group)
            (MidiTarget.group(_part, tile.members), controller.groupName(tile)),
      for (final channel in controller.pageOptions)
        if (channel.channel != null && !channel.master)
          (MidiTarget.strip(_part, channel.key), channel.name),
    ],
    _Tab.buttons => const [],
  };

  void _learn(MidiTarget target) {
    if (midi.learning == target) return midi.stopLearning();
    if (midi.status == MidiStatus.off) return;
    midi.learn(
      target,
      // The next strip that has no control yet, as they are side by side.
      next: target.part == MidiPart.action
          ? null
          : (done) {
              if (!mounted) return null;
              final targets = [for (final (target, _) in _targets) target];
              final at = targets.indexOf(done);
              return at < 0
                  ? null
                  : targets
                        .skip(at + 1)
                        .where((target) => midi.addressOf(target) == null)
                        .firstOrNull;
            },
    );
  }

  Widget _key(MidiTarget target, String name, double size) {
    final p = ConsolePalette.of(context);
    final address = midi.addressOf(target);
    final learning = midi.learning == target;
    return ConsoleKey(
      label: name,
      semanticLabel: [
        name,
        target.part.label,
        if (learning)
          'waiting for a control'
        else if (address != null)
          midiAddressLabel(address),
      ].join(', '),
      width: double.infinity,
      height: ConsoleSectionRow.heightOf(context),
      // Lit while it waits. One that has a control says which below its name.
      on: learning,
      onColor: learning ? p.meterAmber : null,
      foreground: learning || address != null ? null : p.mutedText,
      horizontalPadding: AppDesign.spaceSm,
      unavailableReason: 'Choose a control surface',
      onPressed: midi.status == MidiStatus.off ? null : () => _learn(target),
      glyph: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          ConsoleFitText(
            [name],
            leastSize: AppDesign.microText,
            style: AppDesign.text(
              size: size,
              weight: FontWeight.w600,
            ),
          ),
          if (learning || address != null)
            ConsoleFitText(
              [learning ? 'Move it now' : midiAddressLabel(address!)],
              style: AppDesign.text(
                size: AppDesign.minorText,
                color: learning ? null : p.mutedText,
              ),
            ),
        ],
      ),
    );
  }

  Widget _grid(List<(MidiTarget, String)> targets) => LayoutBuilder(
    builder: (context, box) {
      const gap = AppDesign.spaceSm;
      final columns = (box.maxWidth ~/ (AppDesign.touchTarget * 2)).clamp(1, 8);
      // All names at one size.
      final size = ConsoleSharedFit({
        for (final (_, name) in targets) name,
      }, leastSize: AppDesign.minorText).size(
        context,
        DefaultTextStyle.of(context).style.merge(
          AppDesign.text(size: AppDesign.body, weight: FontWeight.w600),
        ),
        // A hair less, for the outline of a key.
        (box.maxWidth - (columns - 1) * gap) / columns - 2 * gap - 2,
      );
      return ConsoleKeys(
        columns: columns,
        children: [
          for (final (target, name) in targets) _key(target, name, size),
        ],
      );
    },
  );

  Widget _port(
    String label,
    String none,
    List<MidiPort> ports,
    MidiPort? chosen,
    ValueChanged<MidiPort?> choose, {
    Widget? end,
  }) => ConsoleSelectRow<MidiPort?>(
    section: false,
    label: label,
    value: chosen,
    options: [
      (null, none),
      for (final port in ports) (port, port.name),
      // One that is not plugged in now stays chosen.
      if (chosen != null && !ports.contains(chosen)) (chosen, chosen.name),
    ],
    onChanged: choose,
    end: end,
  );

  /// What the next tap or move does. Always as high, so nothing below it moves.
  Widget _status() {
    final learning = midi.learning;
    return SizedBox(
      height: AppDesign.touchTarget,
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ConsoleText(
              learning != null
                  ? learning.part == MidiPart.level
                        ? 'Move a fader or knob'
                        : 'Press a key'
                  : midi.status == MidiStatus.off
                  ? 'MIDI is off'
                  : 'Tap what to control',
              tone: learning != null
                  ? ConsoleTextTone.warning
                  : ConsoleTextTone.muted,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (learning != null) ...[
            if (midi.learningAsks case final ask?)
              ConsoleKey(
                label: 'Ask first',
                toggle: true,
                on: ask,
                horizontalPadding: AppDesign.spaceSm,
                onPressed: () => midi.setLearningAsks(!ask),
              ),
            if (midi.addressOf(learning) != null)
              ConsoleButton(
                label: 'Clear',
                onPressed: () {
                  midi
                    ..forget(learning)
                    ..stopLearning();
                },
              ),
            ConsoleButton(label: 'Done', onPressed: midi.stopLearning),
          ],
        ],
      ),
    );
  }

  /// Those that have a key first, then the ones the faders show now.
  List<ButtonAction> get _levels {
    final set = midi.levels;
    return [
      ...set,
      for (final action in buttonLevels(controller))
        if (!set.any(
          (other) => other.sameControl(action) && other.level == action.level,
        ))
          action,
    ];
  }

  List<Widget> _buttons() => [
    for (final (label, actions) in buttonChoices(controller))
      ConsoleGroup(
        title: label,
        children: [
          _grid([
            for (final action in actions)
              (
                MidiTarget.action(action),
                action.kind == ButtonKind.muteGroup && action.name.length < 3
                    ? 'Group ${action.name}'
                    : action.name,
              ),
          ]),
        ],
      ),
    if (_levels case final levels when levels.isNotEmpty)
      ConsoleGroup(
        title: 'Levels',
        children: [
          _grid([
            for (final action in levels)
              (
                MidiTarget.action(action),
                '${action.name} ${buttonLevelText(action)}',
              ),
          ]),
        ],
      ),
  ];

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([midi, controller]),
    builder: (context, _) {
      final input = midi.input;
      return SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceMd,
            0,
            AppDesign.spaceMd,
            AppDesign.spaceMd,
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: [
              // As high without a switch.
              Container(
                height: AppDesign.touchTarget,
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                child: Row(
                  children: [
                    const Expanded(
                      child: ConsoleText(
                        'MIDI',
                        role: ConsoleTextRole.sheetTitle,
                      ),
                    ),
                    if (input != null)
                      ConsoleSwitch(
                        label: 'MIDI',
                        value: midi.on,
                        onChanged: midi.setOn,
                      ),
                  ],
                ),
              ),
              ConsoleGroup(
                title: 'Control surface',
                children: [
                  _port(
                    'Input',
                    'No device',
                    midi.inputs,
                    input,
                    (port) => midi.choose(input: port),
                    end: ConsoleIconButton(
                      label: 'Look for devices',
                      filled: true,
                      onPressed: () => unawaited(midi.look()),
                      child: Icon(
                        Icons.refresh,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    ),
                  ),
                  if (midi.problem case final problem?)
                    ConsoleText(
                      problem,
                      tone: ConsoleTextTone.warning,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  if (input != null)
                    _port(
                      'Lights',
                      'Off',
                      midi.outputs,
                      midi.output,
                      midi.chooseOutput,
                    ),
                  if (input != null && midi.output != null)
                    ConsoleSwitchRow(
                      label: 'Motor faders',
                      value: midi.motor,
                      onChanged: midi.setMotor,
                    ),
                ],
              ),
              ConsoleGroup(
                title: 'What it controls',
                children: [
                  ConsoleKeys(
                    columns: _Tab.values.length,
                    children: [
                      for (final tab in _Tab.values)
                        ConsoleKey(
                          label: tab.label,
                          expand: true,
                          toggle: true,
                          on: tab == _tab,
                          outlined: true,
                          horizontalPadding: AppDesign.spaceXs,
                          onPressed: () => setState(() => _tab = tab),
                        ),
                    ],
                  ),
                  if (input != null) _status(),
                ],
              ),
              if (_tab == _Tab.buttons)
                ..._buttons()
              else ...[
                ConsoleGroup(
                  title: _tab == _Tab.screen ? 'Strips on screen' : _tab.label,
                  children: [
                    ConsoleKeys(
                      columns: MidiPart.values.length - 1,
                      children: [
                        for (final part in MidiPart.values)
                          if (part != MidiPart.action)
                            ConsoleKey(
                              label: part.label,
                              expand: true,
                              toggle: true,
                              on: part == _part,
                              outlined: true,
                              horizontalPadding: AppDesign.spaceXs,
                              onPressed: () => setState(() => _part = part),
                            ),
                      ],
                    ),
                    // The strips, apart from what of them is chosen.
                    const SizedBox(height: AppDesign.spaceXs),
                    _grid(_targets),
                  ],
                ),
              ],
            ],
          ),
        ),
      );
    },
  );
}
