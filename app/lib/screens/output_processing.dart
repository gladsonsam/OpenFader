import '../widgets/inline_feedback.dart';
import '../core/control_reset.dart';
import '../ui/console.dart';
import 'dart:math' as math;
import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/output_processing.dart';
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
  final VoidCallback onClose;
  final bool embedded;
  final String? initialSurface;
  const OutputProcessingPage({
    super.key,
    required this.store,
    this.stripStore,
    this.controlFocus,
    required this.onClose,
    this.embedded = false,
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
      _clearFocus();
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
    setState(() {
      _clearFocus();
      _modePending = true;
    });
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

  Widget _modePicker(BuildContext context, OutputEqSelector selector) {
    final mode = selector.control;
    final store = widget.store;
    final access = store.controlAccessEpoch;
    final palette = ConsolePalette.of(context);
    final linked = mode.members.length > 1;
    return PopupMenuButton<double>(
      tooltip: linked
          ? mode.members.map((m) => store.outputTargets[m] ?? m).join(' + ')
          : mode.label,
      enabled: !_modePending &&
          selector.active != null &&
          store.destinationControlIsCurrent(mode),
      initialValue: mode.value,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      onOpened: () => _modeEdit = store.captureOutputEqEdit(mode),
      onCanceled: () => _modeEdit = null,
      onSelected: (value) => _setMode(context, mode, value, access),
      itemBuilder: (_) => [
        for (final choice in mode.choices)
          CheckedPopupMenuItem(
              checked: choice.value == mode.value,
              value: choice.value,
              child: Text(choice.label))
      ],
      child: Container(
        constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        decoration: BoxDecoration(
            color: palette.selectionFill, borderRadius: AppDesign.radius),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          if (linked) ...[
            Icon(Icons.link, size: 16, color: palette.accent),
            const SizedBox(width: AppDesign.spaceXs),
          ],
          Text(mode.valueLabel ?? 'EQ',
              style: AppDesign.type(AppDesign.body,
                  color: palette.accent, weight: FontWeight.w600)),
          const SizedBox(width: AppDesign.spaceXs),
          if (_modePending)
            const SizedBox.square(
                dimension: 16, child: CircularProgressIndicator(strokeWidth: 2))
          else
            Icon(Icons.arrow_drop_down, size: 18, color: palette.accent)
        ]),
      ),
    );
  }

  String? _focusTarget, _focusSurface, _focusId;
  double? _focusDraft;
  DestinationControlVm? _focusCaptured;
  bool _focusPending = false;
  void _focus(DestinationControlVm control, double? draft, bool pending) {
    setState(() {
      _focusTarget = control.target;
      _focusSurface = control.surface;
      _focusId = control.id;
      _focusDraft = draft;
      _focusCaptured = control;
      _focusPending = pending;
    });
  }

  bool _isFocused(DestinationControlVm control) =>
      _focusTarget == control.target &&
      _focusSurface == control.surface &&
      _focusId == control.id;

  void _complete(DestinationControlVm control) {
    if (_isFocused(control)) {
      setState(() {
        _focusPending = false;
        _focusDraft = null;
      });
    }
  }

  void _clearFocus() {
    _focusTarget = _focusSurface = _focusId = null;
    _focusDraft = null;
    _focusCaptured = null;
    _focusPending = false;
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: widget.store,
        builder: (context, _) {
          final store = widget.store;
          final palette = ConsolePalette.of(context);
          final controls = store.outputProcessingControls;
          final targets = store.outputTargets;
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
            'output_peq': 'PEQ',
            'output_geq': selector == null ? 'Graphic EQ' : 'EQ',
            'output_comp': stripCompressor ? 'Comp' : 'Comp / Limit',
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
          final showDestination =
              tab == null && (eq == null || eq.active == OutputEqKind.graphic);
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
          if (!showDestination ||
              _focusTarget != target ||
              _focusSurface != surface ||
              !processor.any((c) => c.id == _focusId)) {
            _clearFocus();
          }
          if (_focusDraft != null &&
              _focusCaptured != null &&
              !store.destinationControlIsCurrent(_focusCaptured!)) {
            _focusDraft = null;
          }
          final focused = processor.where((c) => c.id == _focusId).firstOrNull;
          bool isGain(DestinationControlVm c) =>
              RegExp(r'^geq\d+_gain$').hasMatch(c.id);
          Widget tile(DestinationControlVm control, {bool vertical = false}) =>
              _ControlTile(
                key: ValueKey((control.target, control.id)),
                store: store,
                control: control,
                onFocus: _focus,
                onComplete: _complete,
                vertical: vertical,
              );
          return InlineFeedbackScope(
              key: ValueKey((target, surface)),
              expand: true,
              builder: (context) => Scaffold(
                    backgroundColor: palette.page,
                    appBar: widget.embedded && focused == null
                        ? null
                        : AppBar(
                            toolbarHeight: widget.embedded ? 48 : null,
                            automaticallyImplyLeading: false,
                            backgroundColor: palette.panel,
                            leading: widget.embedded
                                ? null
                                : ConsoleIconButton(
                                    onPressed: widget.onClose,
                                    label: 'Mixer',
                                    child: const Icon(Icons.arrow_back),
                                  ),
                            title: focused == null
                                ? const Text('Output processing')
                                : ConsoleButton(
                                    variant: ConsoleButtonVariant.quiet,
                                    onPressed: !_focusPending &&
                                            focused.activeIn(selected) == true &&
                                            store.destinationControlIsCurrent(
                                                focused)
                                        ? () {
                                            final captured = focused;
                                            showConsoleDialog<void>(
                                                context,
                                                builder: (_) =>
                                                    DestinationControlEditor(
                                                      accessEpoch: () => store
                                                          .controlAccessEpoch,
                                                      control: captured,
                                                      changes: store,
                                                      isCurrent: (control) =>
                                                          mounted &&
                                                          _isFocused(control) &&
                                                          store.outputProcessingTarget ==
                                                              control.target &&
                                                          store
                                                              .destinationControlIsCurrent(
                                                                  control),
                                                      apply: store
                                                          .setDestinationControl,
                                                    ));
                                          }
                                        : null,
                                    label:
                                        '${focused.label}: ${_focusPending ? 'Sending…' : _focusDraft != null ? '${_focusDraft!.toStringAsFixed(focused.decimals)} ${focused.unit}' : focused.id == 'comp_ratio' && focused.value == 101 ? '∞:1' : focused.valueLabel ?? 'Unavailable'}${!_focusPending && _focusDraft == null && focused.authority == 'accepted' ? ' (unconfirmed)' : ''}',
                                  ),
                          ),
                    body: SafeArea(
                      top: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: AppDesign.spaceMd,
                                vertical: AppDesign.spaceXs),
                            child: Row(children: [
                              Flexible(
                                flex: 2,
                                child: DropdownButtonHideUnderline(
                                  child: DropdownButton<String>(
                                    isExpanded: true,
                                    itemHeight: null,
                                    value: targets.containsKey(target)
                                        ? target
                                        : null,
                                    hint: const Text('Output'),
                                    items: [
                                      for (final entry in targets.entries)
                                        DropdownMenuItem(
                                          value: entry.key,
                                          child: Text(entry.value,
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis),
                                        ),
                                    ],
                                    onChanged: _modePending
                                        ? null
                                        : (value) {
                                            if (value == null ||
                                                target == value) {
                                              return;
                                            }
                                            widget.controlFocus?.value = null;
                                            setState(_clearFocus);
                                            store.openOutputProcessing(value);
                                          },
                                  ),
                                ),
                              ),
                              const SizedBox(width: AppDesign.spaceMd),
                              Flexible(
                                flex: 3,
                                child: SingleChildScrollView(
                                  scrollDirection: Axis.horizontal,
                                  child: Row(children: [
                                    for (final item in surfaces)
                                      if (item == surface && eq != null)
                                        _modePicker(context, eq)
                                      else
                                        TextButton(
                                          style: TextButton.styleFrom(
                                            minimumSize: const Size(
                                                48, AppDesign.touchTarget),
                                            padding: const EdgeInsets.symmetric(
                                                horizontal: AppDesign.spaceMd),
                                            foregroundColor: item == surface
                                                ? palette.accent
                                                : palette.textSecondary,
                                            backgroundColor: item == surface
                                                ? palette.selectionFill
                                                : null,
                                          ),
                                          onPressed: () => _selectSurface(item),
                                          child: Text(labels[item] ?? item),
                                        ),
                                  ]),
                                ),
                              ),
                            ]),
                          ),
                          if (target != null)
                            OutputLevelMeter(
                              meter: store.outputMeterFor(target),
                              compact: selector != null,
                              showCompressorGr:
                                  surface == 'output_comp' && !stripCompressor,
                            ),
                          if (showDestination &&
                              surface != null &&
                              surface != 'output_controls')
                            Padding(
                              padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
                              child: ConsoleActionGroup(children: [
                                if (eq?.active == OutputEqKind.graphic &&
                                    strip != null)
                                  IconButton(
                                    tooltip: strip.paramBool('eq_on') == true
                                        ? 'Bypass EQ'
                                        : 'Enable EQ',
                                    color: strip.paramBool('eq_on') == true
                                        ? palette.accent
                                        : palette.mutedText,
                                    onPressed: !_modePending &&
                                            strip.supports('eq_on') &&
                                            strip.paramBool('eq_on') != null
                                        ? () => strip.setEqOn(
                                            strip.paramBool('eq_on') != true)
                                        : null,
                                    icon: const Icon(Icons.power_settings_new),
                                  ),
                                OutputProcessorPresetActions(
                                    store: store, surface: surface),
                                if (surface == 'output_geq' &&
                                    outputGeqBands(processor).isNotEmpty)
                                  OutputGeqDraftActions(store: store),
                              ]),
                            ),
                          Expanded(
                            child: eq != null && eq.active == null
                                ? const Center(
                                    child: Text('Waiting for EQ mode'))
                                : graphic
                                    ? IgnorePointer(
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
                                      )
                                : tab != null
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
                                          onFocus: (focus) => widget
                                              .controlFocus?.value = focus,
                                        ))
                                    : processor.isEmpty
                                        ? const Center(
                                            child: Text(
                                                'Output processing is unavailable.'),
                                          )
                                        : ListView(
                                            padding: const EdgeInsets.all(
                                                AppDesign.spaceMd),
                                            children: [
                                              if (surface == 'output_peq' ||
                                                  surface == 'output_geq' ||
                                                  surface == 'output_comp')
                                                OutputProcessingGraph(
                                                  controls: processor,
                                                  surface: surface!,
                                                ),
                                              const SizedBox(
                                                  height: AppDesign.spaceMd),
                                              if (surface == 'output_geq') ...[
                                                for (final control in processor
                                                    .where((c) => !isGain(c)))
                                                  tile(control),
                                                const SizedBox(
                                                    height: AppDesign.spaceMd),
                                                SizedBox(
                                                  height: 310,
                                                  child: SingleChildScrollView(
                                                    scrollDirection:
                                                        Axis.horizontal,
                                                    child: Row(
                                                      crossAxisAlignment:
                                                          CrossAxisAlignment
                                                              .stretch,
                                                      children: [
                                                        for (final control
                                                            in processor
                                                                .where(isGain))
                                                          SizedBox(
                                                            width: 74,
                                                            child: tile(control,
                                                                vertical: true),
                                                          ),
                                                      ],
                                                    ),
                                                  ),
                                                ),
                                              ] else
                                                for (final control in processor)
                                                  tile(control),
                                            ],
                                          ),
                          ),
                        ],
                      ),
                    ),
                  ));
        },
      );
}

/// A drag commits once on release. The captured descriptor is retained so a
/// peer edit or connection change during the gesture rejects the stale write.

class _ControlTile extends StatefulWidget {
  final OutputProcessingStore store;
  final DestinationControlVm control;
  final bool vertical;
  final void Function(DestinationControlVm) onComplete;
  final void Function(DestinationControlVm, double?, bool) onFocus;
  const _ControlTile({
    super.key,
    required this.store,
    required this.control,
    required this.onFocus,
    required this.onComplete,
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
      widget.onComplete(control);
      return;
    }
    setState(() {
      _pending = true;
      _draft = null;
      _dragControl = null;
    });
    widget.onFocus(control, null, true);
    final error = await widget.store.setDestinationControl(control, value);
    if (!mounted) return;
    setState(() => _pending = false);
    widget.onComplete(control);
    if (error != null) {
      InlineFeedbackScope.show(context, error);
    }
  }

  @override
  Widget build(BuildContext context) {
    final control = widget.control;
    final palette = ConsolePalette.of(context);
    final enabled =
        !_pending &&
        control.activeIn(widget.store.outputProcessingControls) == true &&
        widget.store.destinationControlIsCurrent(control);
    if (control.insertSource && control.choices.isNotEmpty) {
      final store = widget.store;
      return TextButton(
        onPressed: enabled
            ? () => showConsoleDialog<void>(context,
                builder: (_) => DestinationControlEditor(
                    quickChoice: true,
                    changes: store,
                    control: control,
                    accessEpoch: () => store.controlAccessEpoch,
                    isCurrent: (row) =>
                        mounted &&
                        widget.store == store &&
                        widget.control == row &&
                        store.destinationControlIsCurrent(row),
                    apply: store.setDestinationControl))
            : null,
        child: Row(children: [
          Text(control.label),
          const SizedBox(width: 8),
          Expanded(
              child: Text(control.valueLabel ?? 'Unavailable',
                  overflow: TextOverflow.ellipsis, textAlign: TextAlign.end)),
          const Icon(Icons.expand_more),
        ]),
      );
    }
    final value = _draft ?? control.value;
    final logarithmic = control.unit == 'Hz' && (control.min ?? 0) > 0;
    double position(double v) => logarithmic
        ? math.log(v / control.min!) / math.log(control.max! / control.min!)
        : v;
    double engineering(double v) => logarithmic
        ? control.min! * math.pow(control.max! / control.min!, v)
        : v;
    final reset = control.numeric
        ? numericResetValue(control.min!, control.max!,
            nativeDefault: control.descriptor['default'])
        : null;
    final slider = control.numeric && value != null
        ? Semantics(
            label: '${control.destinationName}, ${control.label}',
            hint: enabled && reset != null
                ? 'Double-tap to reset to $reset ${control.unit}'
                : null,
            child: GestureDetector(
              onDoubleTap: enabled && reset != null
                  ? () => _commit(control, reset)
                  : null,
              child: Slider(
                min: logarithmic ? 0 : control.min!,
                max: logarithmic ? 1 : control.max!,
                value: position(value.clamp(control.min!, control.max!)),
                label:
                    '${value.toStringAsFixed(control.decimals)} ${control.unit}',
                semanticFormatterCallback: (positionValue) =>
                    '${engineering(positionValue).toStringAsFixed(control.decimals)} ${control.unit}'
                    '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}',
                onChangeStart: enabled
                    ? (_) {
                        widget.onFocus(control, value, false);
                        _dragControl = control;
                        _dragAccessEpoch = widget.store.controlAccessEpoch;
                      }
                    : null,
                onChanged: enabled
                    ? (v) {
                        setState(() => _draft = engineering(v));
                        widget.onFocus(control, engineering(v), false);
                      }
                    : null,
                onChangeEnd: enabled
                    ? (v) {
                        final captured = _dragControl;
                        if (captured != null) {
                          _commit(captured, engineering(v));
                        }
                      }
                    : null,
              ),
            ),
          )
        : null;
    if (widget.vertical) {
      return DecoratedBox(
        decoration: BoxDecoration(
          color: palette.well,
          border: Border.all(color: palette.line),
        ),
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: ConsoleButton(
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: () => widget.onFocus(control, null, _pending),
                  label: control.label),
            ),
            Expanded(
              child: RotatedBox(
                quarterTurns: 3,
                child: slider ?? const SizedBox.shrink(),
              ),
            ),
          ],
        ),
      );
    }
    final label = ConsoleButton(
        variant: ConsoleButtonVariant.quiet,
        alignment: MainAxisAlignment.start,
        onPressed: () => widget.onFocus(control, null, _pending),
        label: control.label);
    return Card(
      color: palette.panel,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (slider != null)
              Row(
                children: [
                  SizedBox(width: AppDesign.inlineLabelWidth, child: label),
                  Expanded(child: slider),
                ],
              )
            else
              Row(children: [Expanded(child: label)]),
            if (!control.numeric)
              ConsoleActionGroup(
                children: [
                  for (final choice in control.choices)
                    ChoiceChip(
                      label: Text('${choice.label}'
                          '${choice.value == control.value && control.authority == 'accepted' ? ' (unconfirmed)' : ''}'),
                      selected:
                          control.available && choice.value == control.value,
                      onSelected: enabled
                          ? (_) => _commit(control, choice.value)
                          : null,
                    ),
                ],
              ),
            if (!control.available)
              Text(
                'Awaiting mixer value',
                style: TextStyle(color: palette.mutedText),
              ),
          ],
        ),
      ),
    );
  }
}
