import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../design.dart';
import '../musician_layout.dart';

/// Narrowest row that keeps the label beside its controls.
const _minRowWidth = 144.0;

Future<void> showMidiControls(
  BuildContext context,
  MixerController controller,
) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  showDragHandle: true,
  useSafeArea: true,
  backgroundColor: ConsolePalette.of(context).background,
  sheetAnimationStyle: AnimationStyle.noAnimation,
  builder: (_) => _MidiSheet(controller),
);

/// In the top bar while MIDI moves faders, and nothing otherwise. One tap
/// always stops it, even while a physical knob is waiting for pickup.
class MidiStatusButton extends StatelessWidget {
  final MixerController controller;
  const MidiStatusButton(this.controller, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller.midi,
    builder: (context, _) {
      final midi = controller.midi, colors = ConsolePalette.of(context);
      if (!midi.armed && (midi.error == null || midi.routes.isEmpty)) {
        return const SizedBox.shrink();
      }
      final pickup = midi.pickup;
      if (midi.armed && pickup != null && !pickup.captured) {
        return Tooltip(
          message: 'Stop MIDI',
          child: ConsoleButton(
            label: 'CC ${pickup.address.cc} → ${pickup.target}',
            size: ConsoleButtonSize.compact,
            accent: colors.amber,
            icon: Icons.stop_circle_outlined,
            onPressed: midi.disarm,
          ),
        );
      }
      return ConsoleIconButton(
        label: midi.armed ? 'Stop MIDI' : midi.error!,
        filled: true,
        onPressed: midi.armed
            ? midi.disarm
            : () => showMidiControls(context, controller),
        child: Icon(
          midi.armed ? Icons.stop_circle_outlined : Icons.piano_outlined,
          size: AppDesign.iconSize,
          color: midi.armed ? colors.accent : colors.amber,
        ),
      );
    },
  );
}

class _Draft {
  MusicianTile? tile;
  MidiCapture? learned;
  int revision = 0;
  String channel, cc, returnChannel, returnCC;
  _Draft([MidiRoute? route])
    : tile = route?.tile,
      learned = route?.learned,
      channel = route?.input.channel.toString() ?? '1',
      cc = route?.input.cc.toString() ?? '',
      returnChannel = route?.feedback?.channel.toString() ?? '1',
      returnCC = route?.feedback?.cc.toString() ?? '';

  void capture(MidiCapture? value) {
    if (value == null && learned == null) return;
    learned = value;
    channel = value?.address.channel.toString() ?? '1';
    cc = value?.address.cc.toString() ?? '';
    revision++;
  }

  // Reject malformed addresses whole. Filtering or truncating a pasted CC
  // can silently map a different controller to a live fader.
  static final _decimal = RegExp(r'^[0-9]{1,3}$');

  MidiAddress? address(bool output) {
    final channelText = (output ? returnChannel : channel).trim();
    final ccText = (output ? returnCC : cc).trim();
    if (!_decimal.hasMatch(channelText) || !_decimal.hasMatch(ccText)) return null;
    final ch = int.tryParse(channelText, radix: 10);
    final number = int.tryParse(ccText, radix: 10);
    if (ch == null || ch < 1 || ch > 16 || number == null || number < 0 || number > 119) {
      return null;
    }
    return (channel: ch, cc: number);
  }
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
  final drafts = <_Draft>[];
  MidiPort? input, output;
  _Draft? listening;
  String? warning;
  bool get locked => midi.busy || midi.learning;
  late final Object owner;
  bool opening = false;

  Object get _owner => (
    controller.activeLayer.id,
    controller.musicianLayout,
    controller.layoutCatalog(const [])?.owner,
  );

  @override
  void initState() {
    super.initState();
    owner = _owner;
    for (final route in midi.routes) {
      if (midi.faders.contains(route.tile)) drafts.add(_Draft(route));
    }
    if (drafts.isEmpty) {
      drafts.add(_Draft());
    } else {
      if (midi.inputs.contains(midi.input)) input = midi.input;
      if (midi.outputs.contains(midi.output)) output = midi.output;
      for (final draft in drafts) {
        final learned = draft.learned;
        if (learned != null &&
            (learned.port != input ||
                learned.revision != controller.musicianHandle(draft.tile!, midi: true)?.revision)) {
          draft.capture(null);
        }
      }
    }
  }

  @override
  void dispose() {
    if (opening || midi.learning && listening != null) midi.disarm();
    super.dispose();
  }

  void _selectInput(MidiPort? port) {
    if (port == input) return;
    for (final draft in drafts) {
      draft.capture(null);
    }
    input = port;
  }

  void _refresh() {
    if (locked) return;
    setState(() {
      warning = null;
      _selectInput(null);
      output = null;
    });
    midi.refreshPorts();
  }

  void _learn(_Draft row) {
    final route = ModalRoute.of(context);
    if (locked || midi.armed || owner != _owner || route?.isCurrent != true) return;
    final port = input;
    final tile = row.tile;
    if (port == null) {
      setState(() => warning = 'Choose a MIDI input.');
      return;
    }
    if (tile == null || !midi.available(tile)) {
      setState(() => warning = 'Choose an available fader.');
      return;
    }
    final others = <MusicianTile>[];
    final reserved = <MidiAddress>[];
    for (final draft in drafts) {
      if (draft != row) {
        if (draft.tile case final other?) others.add(other);
        if (draft.address(false) case final source?) reserved.add(source);
      }
      if (output != null) {
        if (draft.address(true) case final target?) reserved.add(target);
      }
    }
    FocusManager.instance.primaryFocus?.unfocus();
    final feedback = output;
    final layout = controller.musicianLayout;
    setState(() {
      warning = null;
      listening = row;
    });
    midi.learn(
      input: port,
      tile: tile,
      others: others,
      reserved: reserved,
      current: () =>
          mounted &&
          route!.isCurrent &&
          controller.musicianLayout == layout &&
          listening == row &&
          row.tile == tile &&
          drafts.contains(row) &&
          port == input &&
          feedback == output,
      receive: (value) => setState(() {
        row.capture(value);
        listening = null;
      }),
    );
  }

  Future<void> _arm() async {
    if (opening || locked || midi.armed || owner != _owner) return;
    void fail(String message) => setState(() => warning = message);
    final port = input;
    if (port == null) return fail('Choose a MIDI input.');
    final routes = <MidiRoute>[];
    for (final draft in drafts) {
      final tile = draft.tile;
      if (tile == null || !midi.available(tile)) return fail('Choose an available fader.');
      final source = draft.address(false);
      final feedback = output == null ? null : draft.address(true);
      if (source == null || output != null && feedback == null) {
        return fail('Channel 1–16 · CC 0–119');
      }
      routes.add((tile: tile, input: source, feedback: feedback, learned: draft.learned));
    }
    setState(() {
      warning = null;
      opening = true;
    });
    final armed = await midi.arm(input: port, output: output, routes: routes);
    if (!mounted) return;
    opening = false;
    if (armed) {
      if (ModalRoute.of(context)?.isCurrent != true) {
        midi.disarm();
        return;
      }
      Navigator.pop(context);
    }
  }

  Widget _port(
    String label,
    List<MidiPort> ports,
    MidiPort? selected,
    ValueChanged<MidiPort?> save,
  ) {
    final valid = selected != null && ports.contains(selected);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(label, style: mixerType(context, 13, color: ConsolePalette.of(context).mutedText)),
        const SizedBox(height: 5),
        ConsoleSelect<({MidiPort? port})>(
          label: label,
          value: (port: valid ? selected : null),
          maxWidth: double.infinity,
          options: [
            ((port: null), label == 'Input' ? 'Select port' : 'Off'),
            for (final port in ports)
              (
                (port: port),
                ports.where((p) => p.name == port.name).length == 1
                    ? port.name
                    : '${port.name} · ${port.id ?? 'Virtual'}',
              ),
          ],
          onChanged: ports.isEmpty || locked
              ? null
              : (v) {
                  if (!locked && (v.port == null || ports.contains(v.port))) {
                    setState(() => save(v.port));
                  }
                },
        ),
      ],
    );
  }

  Widget _ports() => LayoutBuilder(
    builder: (context, bounds) {
      final source = _port('Input', midi.inputs, input, _selectInput);
      final feedback = _port('Feedback', midi.outputs, output, (port) => output = port);
      final labelSize = MediaQuery.textScalerOf(context).scale(16);
      if (bounds.maxWidth < _minRowWidth + 12 * labelSize) {
        return Column(children: [source, const SizedBox(height: 8), feedback]);
      }
      return Row(
        children: [
          Expanded(child: source),
          const SizedBox(width: 10),
          Expanded(child: feedback),
        ],
      );
    },
  );

  Widget _number(
    String label,
    String value,
    ValueChanged<String> update, {
    _Draft? source,
    Widget? suffix,
  }) => Expanded(
    child: TextFormField(
      key: ValueKey((label, source?.revision)),
      initialValue: value,
      readOnly: locked,
      onChanged: (value) {
        if (locked) return;
        source?.learned = null;
        update(value);
      },
      keyboardType: TextInputType.number,
      decoration: InputDecoration(
        border: const OutlineInputBorder(),
        labelText: label,
        suffixIcon: suffix,
        contentPadding: const EdgeInsets.symmetric(horizontal: 10, vertical: 14),
      ),
    ),
  );

  Widget _learnButton(_Draft row) {
    final active = midi.learning && listening == row;
    return ConsoleIconButton(label: active ? 'Cancel MIDI Learn' : 'Learn MIDI CC', onPressed: active
          ? midi.disarm
          : locked
          ? null
          : () => _learn(row), child: IconTheme.merge(data: IconThemeData(color: active ? ConsolePalette.of(context).accent : ConsolePalette.of(context).mutedText), child: Icon(active ? Icons.stop_circle_outlined : Icons.hearing_outlined, size: 20)));
  }

  Widget _address(_Draft row, bool feedback) => Padding(
    padding: const EdgeInsets.only(top: 10),
    child: Row(
      children: [
        SizedBox(
          width: 36,
          child: Icon(
            feedback ? Icons.call_made : Icons.call_received,
            color: feedback ? ConsolePalette.of(context).bus : ConsolePalette.of(context).accent,
            semanticLabel: feedback ? 'Feedback' : 'Input',
            size: 20,
          ),
        ),
        _number(
          'Channel',
          feedback ? row.returnChannel : row.channel,
          (s) => feedback ? row.returnChannel = s : row.channel = s,
          source: feedback ? null : row,
        ),
        const SizedBox(width: 8),
        _number(
          feedback ? 'CC out' : 'CC in',
          feedback ? row.returnCC : row.cc,
          (s) => feedback ? row.returnCC = s : row.cc = s,
          source: feedback ? null : row,
          suffix: feedback ? null : _learnButton(row),
        ),
      ],
    ),
  );

  Widget _route(_Draft draft, List<MusicianTile> faders) {
    final tile = draft.tile;
    final colors = ConsolePalette.of(context);
    String label(MusicianTile fader) {
      final name = controller.musicianStripName(fader.strip!);
      final duplicate = faders.any(
        (other) => other.strip != fader.strip && controller.musicianStripName(other.strip!) == name,
      );
      return duplicate ? '$name · ${fader.strip}' : name;
    }

    return Container(
      key: ObjectKey(draft),
      padding: const EdgeInsets.all(12),
      margin: const EdgeInsets.only(top: 10),
      decoration: BoxDecoration(color: colors.panel, borderRadius: AppDesign.radius),
      child: Column(
        children: [
          Row(
            children: [
              Expanded(
                child: ConsoleSelect<({MusicianTile? tile})>(
                  label: 'Fader',
                  value: (tile: faders.contains(tile) ? tile : null),
                  options: [
                    ((tile: null), tile == null ? 'Choose fader' : 'Fader unavailable'),
                    for (final fader in faders) ((tile: fader), label(fader)),
                  ],
                  maxWidth: double.infinity,
                  onChanged: locked
                      ? null
                      : (v) {
                          if (locked ||
                              v.tile == tile ||
                              v.tile != null && !faders.contains(v.tile)) {
                            return;
                          }
                          setState(() {
                            draft.capture(null);
                            draft.tile = v.tile;
                          });
                        },
                ),
              ),
              if (drafts.length > 1)
                ConsoleIconButton(label: 'Remove mapping', onPressed: locked ? null : () => setState(() => drafts.remove(draft)), child: const Icon(Icons.remove_circle_outline, size: 21)),
            ],
          ),
          _address(draft, false),
          if (midi.learning && listening == draft)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text('Move one control…', style: mixerType(context, 14, color: colors.accent)),
            ),
          if (output != null) _address(draft, true),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560),
        child: Padding(
          padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
          child: ListenableBuilder(
            listenable: Listenable.merge([controller, midi]),
            builder: (context, _) {
              final faders = midi.faders.where(midi.available).toList();
              final blocked = !midi.supported
                  ? 'MIDI requires a supported local engine.'
                  : owner != _owner
                  ? 'Mix or access changed. Reopen MIDI.'
                  : faders.isEmpty
                  ? 'No verified faders on this mix.'
                  : null;
              final message = blocked ?? warning ?? midi.error;
              return SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            'MIDI · ${controller.musicianMixName(controller.musicianMix)}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: mixerType(context, 19, weight: FontWeight.w700),
                          ),
                        ),
                        if (midi.busy)
                          const SizedBox.square(
                            dimension: AppDesign.touchTarget,
                            child: Center(
                              child: SizedBox.square(
                                dimension: AppDesign.iconSize,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              ),
                            ),
                          )
                        else if (blocked == null && midi.inputs.isNotEmpty)
                          ConsoleIconButton(
                            label: 'Refresh ports',
                            onPressed: midi.learning ? null : _refresh,
                            child: const Icon(Icons.refresh),
                          ),
                        ConsoleIconButton(label: 'Close MIDI', onPressed: () {
                            if (opening || midi.learning) midi.disarm();
                            Navigator.pop(context);
                          }, child: const Icon(Icons.close)),
                      ],
                    ),
                    if (blocked == null && midi.inputs.isNotEmpty)
                      AbsorbPointer(
                        absorbing: midi.busy && !midi.learning,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [_ports(), for (final draft in drafts) _route(draft, faders)],
                        ),
                      ),
                    ConsoleStatusLine(
                      message ??
                          (midi.inputs.isEmpty
                              ? null
                              : 'Match each fader to take control.'),
                      tone: message == null
                          ? ConsoleTextTone.muted
                          : ConsoleTextTone.warning,
                      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
                    ),
                    if (blocked == null)
                      Row(
                        children: [
                          if (midi.inputs.isNotEmpty && drafts.length < faders.length) ...[
                            Expanded(
                              child: ConsoleButton(
                                icon: Icons.add,
                                label: 'Add fader',
                                onPressed: locked
                                    ? null
                                    : () => setState(() => drafts.add(_Draft())),
                              ),
                            ),
                            const SizedBox(width: 10),
                          ],
                          Expanded(
                            child: ConsoleButton(
                              variant: ConsoleButtonVariant.primary,
                              icon: midi.inputs.isEmpty ? Icons.search : Icons.piano_outlined,
                              label: midi.inputs.isEmpty ? 'Find MIDI ports' : 'Arm MIDI',
                              onPressed: locked
                                  ? null
                                  : midi.inputs.isEmpty
                                  ? _refresh
                                  : _arm,
                            ),
                          ),
                        ],
                      ),
                  ],
                ),
              );
            },
          ),
        ),
      ),
    );
  }
}
