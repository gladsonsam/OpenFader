import 'dart:async' show unawaited;
import '../widgets/inline_feedback.dart';
import '../core/control_reset.dart';
import '../ui/console.dart';
import 'dart:math' as math;
import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/output_processing.dart';
import '../core/store.dart' show confirmTimeoutMs;
import '../core/output_geq.dart';
import '../widgets/destination_control_editor.dart';
import '../widgets/output_processor_presets.dart';
import '../widgets/output_geq_bank.dart';
import '../widgets/output_geq_editor.dart';
import '../widgets/output_level_meter.dart';
import 'output_processing_graph.dart';
import 'channel.dart'
    show ChannelFocus, ChannelStore, ChannelTab, StripProcessorPanel;

/// Output topology and controls come entirely from provider descriptors.
/// No strip-count, provider-name or send-slot assumptions live in this page.
class OutputProcessingPage extends StatefulWidget {
  final OutputProcessingStore store;
  final ChannelStore? stripStore;
  final ValueNotifier<ChannelFocus?>? controlFocus;
  final String? initialSurface;
  const OutputProcessingPage({
    super.key,
    required this.store,
    this.stripStore,
    this.controlFocus,
    this.initialSurface,
  });

  @override
  State<OutputProcessingPage> createState() => _OutputProcessingPageState();
}

class _OutputProcessingPageState extends State<OutputProcessingPage> {
  late String? _surface = widget.initialSurface;
  bool _modePending = false;
  OutputEqEdit? _modeEdit;

  void _selectSurface(String value) {
    widget.controlFocus?.value = null;
    setState(() {
      _surface = value;
    });
  }

  Future<void> _setMode(BuildContext context, DestinationControlVm captured,
      double value, int accessEpoch) async {
    final store = widget.store;
    final edit = _modeEdit;
    _modeEdit = null;
    if (_modePending || captured.value == value) return;
    if (edit == null ||
        accessEpoch != store.controlAccessEpoch ||
        store.outputProcessingTarget != captured.target ||
        store.outputEqSelector?.control != captured ||
        !store.destinationControlIsCurrent(captured)) {
      InlineFeedbackScope.show(context, 'EQ mode changed. Select again.');
      return;
    }
    final settled = InlineFeedbackScope.clearOnSuccess(context);
    widget.controlFocus?.value = null;
    setState(() => _modePending = true);
    try {
      final error = await edit(value);
      if (context.mounted && store.outputProcessingTarget == captured.target) {
        if (error == null) {
          settled();
        } else {
          InlineFeedbackScope.show(context, error);
        }
      }
    } finally {
      if (mounted) setState(() => _modePending = false);
    }
  }

  /// Which equalizer this output has.
  Widget _modePicker(BuildContext context, OutputEqSelector selector) {
    final mode = selector.control;
    final store = widget.store;
    final access = store.controlAccessEpoch;
    final linked = mode.members.length > 1;
    return Builder(
      builder: (anchor) => ConsoleChoiceRow(
        label: 'EQ type',
        semanticLabel: linked
            ? 'EQ type of ${mode.members.map((m) => store.outputTargets[m] ?? m).join(' and ')}'
            : mode.label,
        value: _modePending ? 'Changing…' : mode.valueLabel ?? '–',
        onTap: _modePending ||
                selector.active == null ||
                !store.destinationControlIsCurrent(mode)
            ? null
            : () async {
                _modeEdit = store.captureOutputEqEdit(mode);
                final value = await showAnchoredMenu<double>(anchor, [
                  for (final choice in mode.choices)
                    CheckedPopupMenuItem(
                        checked: choice.value == mode.value,
                        value: choice.value,
                        child: Text(choice.label))
                ]);
                if (!context.mounted || value == null) {
                  _modeEdit = null;
                  return;
                }
                await _setMode(context, mode, value, access);
              },
      ),
    );
  }

  /// The output, its processors and its level.
  Widget _head(
    BuildContext context, {
    required List<Widget> pages,
    required Widget? type,
    required Widget? meter,
  }) {
    final store = widget.store;
    final targets = store.outputTargets;
    final target = store.outputProcessingTarget;
    final output = Builder(
      builder: (anchor) => ConsoleChoiceRow(
        label: 'Output',
        value: targets[target] ?? 'Choose',
        onTap: _modePending
            ? null
            : () async {
                final value = await showAnchoredMenu<String>(anchor, [
                  for (final entry in targets.entries)
                    CheckedPopupMenuItem(
                        checked: entry.key == target,
                        value: entry.key,
                        child: Text(entry.value,
                            maxLines: 1, overflow: TextOverflow.ellipsis)),
                ]);
                if (!mounted ||
                    value == null ||
                    _modePending ||
                    value == store.outputProcessingTarget) {
                  return;
                }
                widget.controlFocus?.value = null;
                store.openOutputProcessing(value);
              },
      ),
    );
    final keys = pages.length < 2
        ? null
        : ConsoleKeys(fill: true, leastWidth: AppDesign.touchTarget * 1.5, children: pages);
    return ConsoleSections(children: [
      Padding(
        padding: AppDesign.panelPadding,
        child: LayoutBuilder(
          builder: (context, box) => Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceSm,
            children: [
              if (box.maxWidth >= AppDesign.narrowBreakpoint)
                Row(spacing: AppDesign.spaceLg, children: [
                  Expanded(child: output),
                  if (keys != null) Expanded(child: keys),
                  if (type != null) Expanded(child: type),
                ])
              else ...[output, ?keys, ?type],
              ?meter,
            ],
          ),
        ),
      ),
    ]);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: widget.store,
        builder: (context, _) {
          final store = widget.store;
          final controls = store.outputProcessingControls;
          final target = store.outputProcessingTarget;
          final selected =
              controls.where((control) => control.target == target).toList();
          final surfaces =
              selected.map((control) => control.surface).toSet().toList();
          final strip = widget.stripStore;
          final selector = strip != null && strip.stripKey == target
              ? store.outputEqSelector
              : null;
          final stripCompressor = selector != null &&
              strip!.paramApplies('comp_on') &&
              !surfaces.contains('output_comp');
          if (stripCompressor) surfaces.add('output_comp');
          final labels = {
            'output_peq': 'Parametric',
            'output_geq': selector == null ? 'Graphic EQ' : 'EQ',
            'output_comp': 'Comp',
            'output_delay': 'Delay',
            'output_controls': 'Output',
          };
          final order = labels.keys.toList();
          surfaces.sort((a, b) => order.indexOf(a).compareTo(order.indexOf(b)));
          final surface =
              surfaces.contains(_surface) ? _surface : surfaces.firstOrNull;
          final eq = surface == 'output_geq' ? selector : null;
          final tab = eq?.active == OutputEqKind.parametric
              ? ChannelTab.eq
              : surface == 'output_comp' && stripCompressor
                  ? ChannelTab.comp
                  : null;
          final processor = selected
              .where((control) =>
                  control.surface == surface &&
                  control != eq?.control &&
                  control.activeIn(selected) != false)
              .toList();
          final bands = eq?.active == OutputEqKind.graphic
              ? outputGeqBands(processor)
              : const <DestinationControlVm>[];
          final graphic = bands.isNotEmpty &&
              bands.length == processor.length &&
              bands.every((band) =>
                  band.numeric &&
                  band.unit == 'dB' &&
                  band.revision != null &&
                  band.generation != null &&
                  band.preset);
          bool isGain(DestinationControlVm c) =>
              RegExp(r'^geq\d+_gain$').hasMatch(c.id);
          Widget tile(DestinationControlVm control, {bool vertical = false}) =>
              _ControlTile(
                key: ValueKey((control.target, control.id)),
                store: store,
                control: control,
                vertical: vertical,
              );
          final title = eq?.active == OutputEqKind.graphic
              ? 'Graphic EQ'
              : labels[surface] ?? 'Output';
          final power = eq?.active == OutputEqKind.graphic &&
                  strip != null &&
                  strip.supports('eq_on')
              ? strip.paramBool('eq_on')
              : null;
          final gains = [
            for (final control in processor)
              if (surface == 'output_geq' && isGain(control)) control
          ];
          final values = [
            for (final control in processor)
              if (!gains.contains(control)) control
          ];
          // The processor by name, its switch and what applies to all of it.
          Widget name() => LayoutBuilder(builder: (context, box) {
                final switchKey = power == null
                    ? null
                    : ConsoleSwitch(
                        label: title,
                        value: power,
                        onChanged:
                            _modePending ? null : (on) => strip!.setEqOn(on),
                      );
                final actions = surface == null || surface == 'output_controls'
                    ? null
                    : OutputProcessorPresetActions(
                        store: store,
                        surface: surface,
                        more: [
                          if (surface == 'output_geq' &&
                              outputGeqBands(processor).isNotEmpty)
                            OutputGeqDraftActions(store: store),
                        ]);
                if (box.maxWidth < AppDesign.narrowBreakpoint) {
                  return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceSm,
                      children: [
                        ConsoleGroupTitle(title, end: switchKey),
                        ?actions,
                      ]);
                }
                return Row(spacing: AppDesign.spaceLg, children: [
                  Expanded(child: ConsoleGroupTitle(title, end: switchKey)),
                  if (actions != null) Expanded(child: actions),
                ]);
              });
          Widget body() {
            if (eq != null && eq.active == null) {
              return const Center(child: Text('Waiting for EQ mode'));
            }
            if (graphic) {
              return ConsoleSections(children: [
                Padding(padding: AppDesign.panelPadding, child: name()),
                Expanded(
                  child: IgnorePointer(
                    ignoring: _modePending,
                    child: OutputGeqBank(
                      key: ValueKey((
                        target,
                        eq!.control.epoch,
                        eq.control.generation,
                        eq.control.revision,
                      )),
                      store: store,
                      bands: bands,
                    ),
                  ),
                ),
              ]);
            }
            if (processor.isEmpty) {
              return const Center(
                child: Text('Output processing is unavailable.'),
              );
            }
            return SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceMd,
                children: [
                  if (surface != 'output_controls')
                    ConsoleSections(children: [
                      Padding(
                        padding: AppDesign.panelPadding,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          spacing: AppDesign.spaceSm,
                          children: [
                            name(),
                            if (OutputProcessingGraph.draws(
                                processor, surface!))
                              OutputProcessingGraph(
                                controls: processor,
                                surface: surface,
                              ),
                          ],
                        ),
                      ),
                    ]),
                  if (values.isNotEmpty)
                    ConsoleGroup(
                      title: surface == 'output_controls' ? title : 'Settings',
                      children: [for (final control in values) tile(control)],
                    ),
                  if (gains.isNotEmpty)
                    ConsoleGroup(title: 'Bands', children: [
                      SizedBox(
                        height: 310,
                        child: ListView(
                          scrollDirection: Axis.horizontal,
                          children: [
                            for (final control in gains)
                              SizedBox(
                                width: 74,
                                child: tile(control, vertical: true),
                              ),
                          ],
                        ),
                      ),
                    ]),
                ],
              ),
            );
          }

          return InlineFeedbackScope(
            key: ValueKey((target, surface)),
            expand: true,
            builder: (context) => Scaffold(
              backgroundColor: ConsolePalette.of(context).page,
              body: SafeArea(
                top: false,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Padding(
                      padding: const EdgeInsets.all(AppDesign.spaceMd),
                      child: _head(
                        context,
                        pages: [
                          for (final item in surfaces)
                            ConsoleKey(
                              expand: true,
                              toggle: true,
                              on: item == surface,
                              outlined: true,
                              horizontalPadding: AppDesign.spaceXs,
                              label: labels[item] ?? item,
                              onPressed: () {
                                if (item != surface) _selectSurface(item);
                              },
                            ),
                        ],
                        type: eq == null ? null : _modePicker(context, eq),
                        meter: target == null
                            ? null
                            : OutputLevelMeter(
                                meter: store.outputMeterFor(target),
                                showCompressorGr:
                                    surface == 'output_comp' &&
                                    !stripCompressor,
                              ),
                      ),
                    ),
                    Expanded(
                      child: tab != null && !(eq != null && eq.active == null)
                          ? IgnorePointer(
                              ignoring: _modePending,
                              child: StripProcessorPanel(
                                key: ValueKey((
                                  strip!.connectionEpoch,
                                  target,
                                  tab,
                                  eq?.control.revision
                                )),
                                store: strip,
                                selectedTab: tab,
                                onFocus: (focus) =>
                                    widget.controlFocus?.value = focus,
                              ))
                          : Padding(
                              padding: const EdgeInsets.fromLTRB(
                                  AppDesign.spaceMd,
                                  0,
                                  AppDesign.spaceMd,
                                  AppDesign.spaceMd),
                              child: body(),
                            ),
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      );
}

/// A drag commits once on release. The captured descriptor is retained so a
/// peer edit or connection change during the gesture rejects the stale write.

class _ControlTile extends StatefulWidget {
  final OutputProcessingStore store;
  final DestinationControlVm control;
  final bool vertical;
  const _ControlTile({
    super.key,
    required this.store,
    required this.control,
    this.vertical = false,
  });
  @override
  State<_ControlTile> createState() => _ControlTileState();
}

class _ControlTileState extends State<_ControlTile> {
  DestinationControlVm? _dragControl;
  int? _dragAccessEpoch;
  double? _draft;
  bool _pending = false;
  Future<String?>? _answer;

  @override
  void didUpdateWidget(covariant _ControlTile oldWidget) {
    super.didUpdateWidget(oldWidget);
    final captured = _dragControl;
    if (captured != null &&
        !widget.store.destinationControlIsCurrent(captured)) {
      _draft = null;
      // Keep the captured descriptor until release: never substitute a new
      // session/value for a gesture that started against an older one.
    }
  }

  Future<void> _commit(DestinationControlVm control, double value) async {
    if (_dragControl != null &&
        _dragAccessEpoch != widget.store.controlAccessEpoch) {
      setState(() {
        _draft = null;
        _dragControl = null;
      });
      return;
    }
    // The cap stays where it was left until the mixer answers.
    setState(() {
      _pending = true;
      _draft = control.numeric ? value : null;
      _dragControl = null;
    });
    final answer = widget.store.setDestinationControl(control, value);
    unawaited(Future<void>.delayed(
      const Duration(milliseconds: confirmTimeoutMs),
      () {
        // No answer in time, so the known value shows again.
        if (mounted && _pending && identical(answer, _answer)) {
          setState(() => _draft = null);
        }
      },
    ));
    _answer = answer;
    final error = await answer;
    if (!mounted) return;
    setState(() {
      _pending = false;
      _draft = null;
    });
    if (error != null) {
      InlineFeedbackScope.show(context, error);
    }
  }

  /// Types a number, or shows the choices.
  void _edit({bool choice = false}) {
    final store = widget.store;
    showConsoleDialog<void>(
      context,
      builder: (_) => DestinationControlEditor(
        quickChoice: choice,
        changes: store,
        control: widget.control,
        accessEpoch: () => store.controlAccessEpoch,
        isCurrent: (row) =>
            mounted &&
            widget.store == store &&
            widget.control == row &&
            store.outputProcessingTarget == row.target &&
            store.destinationControlIsCurrent(row),
        apply: store.setDestinationControl,
      ),
    );
  }

  String _text(DestinationControlVm control, double value) {
    if (control.id == 'comp_ratio' && value == 101) return '∞:1';
    for (final position in control.positions) {
      if (position.value == value) return position.label;
    }
    return '${value.toStringAsFixed(control.decimals)} ${control.unit}'.trim();
  }

  @override
  Widget build(BuildContext context) {
    final control = widget.control;
    final palette = ConsolePalette.of(context);
    final enabled =
        !_pending &&
        control.activeIn(widget.store.outputProcessingControls) == true &&
        widget.store.destinationControlIsCurrent(control);
    final name =
        '${control.label}'
        '${!_pending && control.authority == 'accepted' ? ' (unconfirmed)' : ''}';
    final spoken = '${control.destinationName}, ${control.label}';
    if (!control.numeric) {
      if (control.insertSource || control.choices.length > 3) {
        return ConsoleChoiceRow(
          label: name,
          semanticLabel: spoken,
          value: control.valueLabel ?? '–',
          onTap: enabled && control.value != null
              ? () => _edit(choice: true)
              : null,
        );
      }
      if (control.isOffOn) {
        return ConsoleSwitchRow(
          label: name,
          semanticLabel: spoken,
          value: control.available && control.value == 1,
          onChanged: enabled ? (on) => _commit(control, on ? 1 : 0) : null,
        );
      }
      return ConsoleChoicesRow<double>(
        label: name,
        semanticLabel: spoken,
        options: [
          for (final choice in control.choices) (choice.value, choice.label),
        ],
        selected: control.available ? control.value : null,
        onSelected: enabled ? (value) => _commit(control, value) : null,
      );
    }
    final value = _draft ?? control.value;
    if (value == null) return ConsoleReadoutRow(label: name, value: '–');
    final logarithmic = control.unit == 'Hz' && (control.min ?? 0) > 0;
    double position(double v) => logarithmic
        ? math.log(v / control.min!) / math.log(control.max! / control.min!)
        : v;
    double engineering(double v) => logarithmic
        ? control.min! * math.pow(control.max! / control.min!, v)
        : v;
    final reset = numericResetValue(control.min!, control.max!,
        nativeDefault: control.descriptor['default']);
    void begin() {
      if (_dragControl != null) return;
      _dragControl = control;
      _dragAccessEpoch = widget.store.controlAccessEpoch;
    }

    void finish(double v) {
      final captured = _dragControl;
      if (captured != null) _commit(captured, engineering(v));
    }

    if (widget.vertical) {
      return DecoratedBox(
        decoration: BoxDecoration(
          border: Border(right: BorderSide(color: palette.line)),
        ),
        child: Column(
          children: [
            ConsoleButton(
              variant: ConsoleButtonVariant.quiet,
              onPressed: enabled ? _edit : null,
              label: _text(control, value),
            ),
            Expanded(
              child: Semantics(
                label: spoken,
                customSemanticsActions: enabled && reset != null
                    ? {
                        const CustomSemanticsAction(label: 'Reset'): () =>
                            _commit(control, reset),
                      }
                    : null,
                child: GestureDetector(
                  excludeFromSemantics: true,
                  onDoubleTap: enabled && reset != null
                      ? () => _commit(control, reset)
                      : null,
                  child: RotatedBox(
                    quarterTurns: 3,
                    child: Slider(
                      min: logarithmic ? 0 : control.min!,
                      max: logarithmic ? 1 : control.max!,
                      value: position(value.clamp(control.min!, control.max!)),
                      semanticFormatterCallback: (v) =>
                          _text(control, engineering(v)),
                      onChangeStart: enabled ? (_) => begin() : null,
                      onChanged: enabled
                          ? (v) => setState(() => _draft = engineering(v))
                          : null,
                      onChangeEnd: enabled ? finish : null,
                    ),
                  ),
                ),
              ),
            ),
            ConsoleText(
              name,
              role: ConsoleTextRole.smallLabel,
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      );
    }
    return ValueEntry(
      type: _edit,
      child: ConsoleSlider(
        headed: true,
        label: name,
        semanticLabel: spoken,
        text: _text(control, value),
        format: (v) => _text(control, engineering(v)),
        value: position(value.clamp(control.min!, control.max!)),
        min: logarithmic ? 0 : control.min!,
        max: logarithmic ? 1 : control.max!,
        resetEnabled: reset != null,
        resetValue: reset == null ? null : position(reset),
        sent: _pending,
        enabled: enabled || _pending,
        onFocus: () {},
        onChanged: (v) {
          begin();
          setState(() => _draft = engineering(v));
        },
        onChangeEnd: finish,
      ),
    );
  }
}
