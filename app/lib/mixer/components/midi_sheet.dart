import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../musician_layout.dart';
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
  const MidiStatusButton(this.controller, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller.midi,
    builder: (context, _) {
      final pickup = controller.midi.pickup;
      if (pickup == null) return const SizedBox.shrink();
      return ConsoleIconButton(
        label: 'Move ${pickup.name} ${pickup.up ? 'up' : 'down'}',
        filled: true,
        onPressed: () => showMidiControls(context, controller),
        child: Icon(
          pickup.up ? Icons.arrow_upward : Icons.arrow_downward,
          size: AppDesign.iconSize,
          color: ConsolePalette.of(context).amber,
        ),
      );
    },
  );
}

enum _Tab { screen, channels, buttons }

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
      if (_part != MidiPart.solo || controller.store.showMasterSolo)
        (MidiTarget.main(_part), 'Main'),
    ],
    _Tab.channels => [
      if (_part == MidiPart.level || _part == MidiPart.mute)
        for (final tile
            in controller.musicianLayout?.tiles ?? const <MusicianTile>[])
          if (tile.control == MusicianControl.group)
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

  Widget _key(MidiTarget target, String name) {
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
      on: learning || address != null,
      onColor: learning ? p.meterAmber : null,
      tone: ConsoleKeyTone.accent,
      expand: true,
      horizontalPadding: AppDesign.spaceSm,
      height: AppDesign.touchTarget,
      unavailableReason: 'Choose a control surface',
      onPressed: midi.status == MidiStatus.off ? null : () => _learn(target),
      glyph: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          ConsoleFitText(
            [name],
            leastSize: AppDesign.microText,
            style: AppDesign.text(
              size: AppDesign.body,
              weight: FontWeight.w600,
            ),
          ),
          if (learning || address != null)
            ConsoleFitText([
              learning ? 'Move it now' : midiAddressLabel(address!),
            ], style: AppDesign.text(size: AppDesign.minorText)),
        ],
      ),
    );
  }

  Widget _grid(List<(MidiTarget, String)> targets) => LayoutBuilder(
    builder: (context, box) {
      const least = AppDesign.touchTarget * 2, gap = AppDesign.spaceSm;
      final columns = ((box.maxWidth + gap) ~/ (least + gap)).clamp(1, 8);
      final width = (box.maxWidth - gap * (columns - 1)) / columns;
      return Wrap(
        spacing: gap,
        runSpacing: gap,
        children: [
          for (final (target, name) in targets)
            SizedBox(
              key: ValueKey(target),
              width: width,
              child: _key(target, name),
            ),
        ],
      );
    },
  );

  Widget _port(
    String label,
    String none,
    List<MidiPort> ports,
    MidiPort? chosen,
    ValueChanged<MidiPort?> choose,
  ) {
    final p = ConsolePalette.of(context);
    return Row(
      spacing: AppDesign.spaceSm,
      children: [
        SizedBox(
          width: AppDesign.touchTarget * 1.5,
          child: ConsoleText(label, maxLines: 1),
        ),
        Expanded(
          child: ConsoleSelect<MidiPort?>(
            label: label,
            expand: true,
            maxWidth: double.infinity,
            value: chosen,
            options: [
              (null, none),
              for (final port in ports) (port, port.name),
              // One that is not plugged in now stays chosen.
              if (chosen != null && !ports.contains(chosen))
                (chosen, chosen.name),
            ],
            onChanged: choose,
          ),
        ),
        if (label == 'Input')
          ConsoleIconButton(
            label: 'Look for devices',
            onPressed: () => unawaited(midi.look()),
            child: Icon(Icons.refresh, color: p.mutedText),
          )
        else
          const SizedBox(width: AppDesign.touchTarget),
      ],
    );
  }

  /// Always as high, so nothing below it moves.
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
                  : midi.problem ??
                        (midi.status == MidiStatus.off
                            ? 'Choose a control surface'
                            : 'Tap what to control'),
              tone: learning != null || midi.problem != null
                  ? ConsoleTextTone.warning
                  : ConsoleTextTone.muted,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (learning != null) ...[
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

  List<Widget> _buttons() => [
    for (final (label, actions) in buttonChoices(controller)) ...[
      Padding(
        padding: const EdgeInsets.only(
          top: AppDesign.spaceMd,
          bottom: AppDesign.spaceXs,
        ),
        child: ConsoleText(
          label,
          tone: ConsoleTextTone.muted,
          weight: FontWeight.w600,
        ),
      ),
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
            spacing: AppDesign.spaceSm,
            children: [
              Row(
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
              _port(
                'Input',
                'No device',
                midi.inputs,
                input,
                (port) => midi.choose(input: port),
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
                Row(
                  children: [
                    const Expanded(child: ConsoleText('Motor faders')),
                    ConsoleSwitch(
                      label: 'Motor faders',
                      value: midi.motor,
                      onChanged: midi.setMotor,
                    ),
                  ],
                ),
              _status(),
              ConsoleTabStrip<_Tab>(
                tabs: const [
                  (_Tab.screen, 'On screen'),
                  (_Tab.channels, 'Channels'),
                  (_Tab.buttons, 'Buttons'),
                ],
                selected: _tab,
                onSelected: (tab) => setState(() => _tab = tab),
              ),
              if (_tab == _Tab.buttons)
                ..._buttons()
              else ...[
                ConsoleTabStrip<MidiPart>(
                  tabs: [
                    for (final part in MidiPart.values)
                      if (part != MidiPart.action) (part, part.label),
                  ],
                  selected: _part,
                  onSelected: (part) => setState(() => _part = part),
                ),
                _grid(_targets),
              ],
            ],
          ),
        ),
      );
    },
  );
}
