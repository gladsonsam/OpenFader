// FX rack: slot cards, type choices and rotary parameter controls.
// Screens stay constructor-injected so Area A can implement the store.
import '../widgets/inline_feedback.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart' show ValueListenable, listEquals;

import '../ui/console.dart';
import '../core/output_meters.dart';
import '../core/selected_control_readout.dart';
import '../core/destination_controls.dart';
import '../widgets/number_entry.dart';
import '../widgets/compact_choice_picker.dart';
import '../core/control_reset.dart';
import '../core/fx_preset_store.dart';
import '../widgets/fx_presets.dart';

/// Meter label thresholds, in logical pixels.
const _tinyMeterWidth = 86.0;
const _narrowMeterWidth = 132.0;

/// The least a value row gets where several stand side by side.
const _valueColumnWidth = 150.0;

/// More columns than this make a row hard to follow.
const _widestValueColumn = 300.0;

class FxKnobVm {
  final String id;
  final String label;

  /// What the mixer calls it on its own screen, where that is not [label].
  final String? nativeLabel;
  final String? entryTitle;
  final double min;
  final double max;
  final double value;
  final String text;

  /// The same for another position between 0 and 1, while it is dragged.
  final String Function(double)? textAt;
  final double entryMin;
  final double entryMax;
  final double entryValue;
  final ({String initial, String range}) Function()? numericEntry;
  final double Function(double)? normalize;
  final List<String> choices;
  final double increment;
  final double? resetFraction;
  final bool enabled;
  final Object? revision;
  final Future<String?> Function(double)? edit;

  const FxKnobVm({
    required this.id,
    required this.label,
    this.nativeLabel,
    this.entryTitle,
    required this.min,
    required this.max,
    required this.value,
    required this.text,
    this.textAt,
    this.entryMin = 0,
    this.entryMax = 1,
    this.entryValue = 0,
    this.numericEntry,
    this.normalize,
    this.choices = const [],
    this.increment = 0.01,
    this.resetFraction,
    this.enabled = true,
    this.revision,
    this.edit,
  });
}

/// What takes an effect out of the sound and brings it back.
class FxEffectSwitch {
  /// Null while the mixer has not told it.
  final bool? on;

  /// The strips whose insert it switches. Null for the switch in the effect.
  final String? inserts;

  /// Why it cannot be used now.
  final String? reason;
  final Future<String?> Function(bool on) set;
  const FxEffectSwitch({
    required this.on,
    this.inserts,
    this.reason,
    required this.set,
  });
}

class FxSlotVm {
  final int slot;
  final String name; // `FX 1`..
  final String type; // display name / desk code
  final bool on;
  final bool bypass;
  final String ret; // return label, e.g. `FX 1`
  final ValueListenable<OutputMeterVm>? meter;
  final Map<FxMeterTap, ValueListenable<OutputMeterVm>> processorMeters;
  final DestinationControlVm? mode;

  /// Null where the mixer has no such switch for this effect.
  final FxEffectSwitch? effect;
  final Object? revision;
  final String? presetTarget; // null when the slot takes no presets

  const FxSlotVm({
    required this.slot,
    required this.name,
    required this.type,
    this.on = true,
    this.bypass = false,
    this.ret = '',
    this.meter,
    this.processorMeters = const {},
    this.mode,
    this.effect,
    this.revision,
    this.presetTarget,
  });
}

// Implemented by the shell over the engine or a fixture sim.
abstract class FxStore extends ChangeNotifier implements FxPresetStore {
  int get controlAccessEpoch => 0;
  Object? get controlSession => null;
  bool get stateControlsSupported => false;
  List<DestinationControlVm> get destinationControls => const [];
  bool destinationControlIsCurrent(DestinationControlVm control) => false;
  Future<String?> setDestinationControl(
    DestinationControlVm control,
    double value,
  ) => Future.value('This FX control is unavailable.');
  Future<String?> tapDestinationControl(DestinationControlVm control) =>
      Future.value('Tap tempo is unavailable.');
  List<FxSlotVm> get slots;
  int get selected;
  List<String> get typeOptions;

  /// Whether the open slot has a choice of effects, also while it cannot be
  /// used for a moment.
  bool get typeShown;
  String typeLabel(String type);
  List<FxKnobVm> get knobs;
  List<String> get banks;
  String? get bank;
  bool get canLinkBanks;
  bool get banksLinked;
  void toggleBankLink();
  void selectBank(String name);
  void closeEditor();
  bool get tapVisible;
  String? get tapTarget;
  String get tapLabel;
  ValueNotifier<double> meterOf(int slot);

  void selectSlot(int slot);

  /// The effect on screen, null when there is none. The mixer is asked for
  /// its values first.
  void showSlot(int? slot);
  String? get typeGuard;
  Future<String?> setType(String type, String? guard);
  void setParam(String id, double value);
  void setOn(bool on);
  void setBypass(bool bypass);
  Future<String?> tap();
}

class U4FxPage extends StatefulWidget {
  final FxStore store;
  final ValueChanged<SelectedControlReadoutData?> onReadout;
  const U4FxPage({super.key, required this.store, required this.onReadout});
  @override
  State<U4FxPage> createState() => _U4FxPageState();
}

class _FxTarget {
  final String key;
  final FxSlotVm? slot;
  final List<DestinationControlVm> controls;
  const _FxTarget(this.key, {this.slot, this.controls = const []});
}

class _U4FxPageState extends State<U4FxPage> {
  String? _selection;
  String? _focusedId;
  String? _focusedTarget;
  Object? _focusContext;

  @override
  void dispose() {
    widget.store.closeEditor();
    widget.store.showSlot(null);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => InlineFeedbackScope(
    expand: true,
    builder: (context) => Scaffold(
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final store = widget.store;
            final groups = <String, List<DestinationControlVm>>{};
            for (final control in store.destinationControls) {
              groups.putIfAbsent(control.target, () => []).add(control);
            }
            final targets = [
              for (final entry in groups.entries)
                _FxTarget('destination:${entry.key}', controls: entry.value),
              for (final slot in store.slots)
                _FxTarget('slot:${slot.slot}', slot: slot),
            ];
            final fallback = groups.isNotEmpty || store.slots.isEmpty
                ? targets.firstOrNull
                : targets[store.selected.clamp(0, targets.length - 1)];
            final selected =
                targets.where((t) => t.key == _selection).firstOrNull ??
                fallback;
            final focusContext = (
              store.controlSession,
              store.controlAccessEpoch,
              selected?.key,
              selected?.slot?.revision,
              store.bank,
              store.banksLinked,
              selected?.slot?.type ??
                  selected?.controls.firstOrNull?.targetName,
            );
            if (_focusContext != focusContext) {
              _focusContext = focusContext;
              _focusedTarget = null;
              _focusedId = null;
            }
            final readout = selected == null || _focusedId == null
                ? null
                : _selectedReadout(context, selected);
            void focusOn(String id) => setState(() {
              _focusedTarget = selected!.key;
              _focusedId = id;
            });
            final readoutSession = store.controlSession;
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (mounted && readoutSession == store.controlSession) {
                widget.onReadout(readout);
                store.showSlot(selected?.slot?.slot);
              }
            });
            return LayoutBuilder(
              builder: (context, bounds) {
                final width = math.max(
                  0.0,
                  bounds.maxWidth - 2 * AppDesign.spaceMd,
                );
                final scale = MediaQuery.textScalerOf(context);
                final minWidth = math.max(80.0, 7 * scale.scale(12));
                const gap = AppDesign.spaceSm;
                final fit = math.max(
                  1,
                  ((width + gap) / (minWidth + gap)).floor(),
                );
                final cardHeight = math.max(94.0, 30 + 5 * scale.scale(13));
                // Types the value of the control in use.
                void typeValue() {
                  if (selected == null || _focusedId == null) return;
                  _selectedReadout(context, selected).onEdit?.call();
                }

                Widget card(_FxTarget target) => _FxCard(
                  store: store,
                  target: target,
                  selected: target == selected,
                  onSelect: () {
                    setState(() => _selection = target.key);
                    _focusedId = null;
                    _focusedTarget = null;
                    if (target.slot case final slot?) {
                      store.selectSlot(slot.slot);
                    }
                  },
                );
                final detail = switch (selected) {
                  _FxTarget(:final slot?) => _LegacyFxDetail(
                    store: store,
                    slot: slot,
                    onFocus: focusOn,
                    onType: typeValue,
                  ),
                  final target? => _NativeFxDetail(
                    store: store,
                    controls: target.controls,
                    onFocus: focusOn,
                  ),
                  null => null,
                };
                if (targets.length > 1 &&
                    AppDesign.landscapePhone(MediaQuery.sizeOf(context))) {
                  return ValueEntry(
                    type: typeValue,
                    child: _SidewaysFx(
                      height: bounds.maxHeight - 2 * AppDesign.spaceMd,
                      cards: [for (final target in targets) card(target)],
                      detailKey: ValueKey(selected?.key),
                      detail: detail,
                    ),
                  );
                }
                if (targets.isEmpty) {
                  return const ConsoleStatus(label: 'No effects on this mixer');
                }
                return ValueEntry(
                  type: typeValue,
                  child: SingleChildScrollView(
                    padding: const EdgeInsets.all(AppDesign.spaceMd),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceMd,
                      children: [
                        // All of them are seen, unless they would take the
                        // place of what is set below.
                        if (targets.length <= 2 * fit)
                          _FxCards(
                            columns: (targets.length / fit).ceil() == 1
                                ? targets.length
                                : (targets.length / 2).ceil(),
                            height: cardHeight,
                            children: [
                              for (final target in targets) card(target),
                            ],
                          )
                        else
                          SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            child: SizedBox(
                              width:
                                  (targets.length / 2).ceil() *
                                      (minWidth + gap) -
                                  gap,
                              child: _FxCards(
                                columns: (targets.length / 2).ceil(),
                                height: cardHeight,
                                children: [
                                  for (final target in targets) card(target),
                                ],
                              ),
                            ),
                          ),
                        ?detail,
                      ],
                    ),
                  ),
                );
              },
            );
          },
        ),
      ),
    ),
  );

  /// Types a value the mixer describes itself.
  Future<void> _typeNative(
    BuildContext context,
    DestinationControlVm control,
  ) async {
    final store = widget.store;
    final epoch = store.controlAccessEpoch;
    final session = store.controlSession;
    final typed = await showNumberEntry(
      context: context,
      title: control.unit.isEmpty
          ? control.label
          : '${control.label} (${control.unit})',
      initial: control.value?.toStringAsFixed(control.decimals) ?? '',
      min: control.min!,
      max: control.max!,
    );
    if (typed == null || !context.mounted) return;
    final value = control.wireValue(typed);
    if (value == null ||
        epoch != store.controlAccessEpoch ||
        session != store.controlSession ||
        !store.destinationControlIsCurrent(control)) {
      InlineFeedbackScope.show(context, 'FX control changed.');
      return;
    }
    await _reportFxEdit(
      context,
      () => store.setDestinationControl(control, value),
    );
  }

  SelectedControlReadoutData _selectedReadout(
    BuildContext context,
    _FxTarget target,
  ) {
    final store = widget.store;
    final native = _focusedTarget == target.key
        ? target.controls.where((c) => c.id == _focusedId).firstOrNull
        : null;
    final knob = _focusedTarget == target.key && target.slot != null
        ? store.knobs.where((k) => k.id == _focusedId).firstOrNull
        : null;
    return SelectedControlReadoutData(
      target: target.slot == null
          ? target.controls.first.targetName ??
                target.controls.first.targetLabel
          : target.slot!.name,
      label: native?.label ?? knob?.label ?? '',
      value: native?.valueLabel ?? knob?.text ?? '-',
      unconfirmed:
          native?.valueLabel != null && native?.authority == 'accepted',
      onEdit: native != null
          ? native.numeric && store.destinationControlIsCurrent(native)
                ? () => _typeNative(context, native)
                : null
          : knob == null || !knob.enabled
          ? null
          : () async {
              final slot = target.slot!;
              bool sameKnob() =>
                  mounted &&
                  _focusedTarget == target.key &&
                  _focusedId == knob.id &&
                  store.selected < store.slots.length &&
                  store.slots[store.selected].slot == slot.slot &&
                  store.slots[store.selected].type == slot.type;
              if (!sameKnob()) return;
              final epoch = store.controlAccessEpoch;
              final session = store.controlSession;
              final double? value;
              if (knob.choices.isNotEmpty) {
                final choice = await showCompactChoiceDialog<int>(
                  context: context,
                  title: knob.label,
                  choices: List.generate(knob.choices.length, (index) => index),
                  label: (index) => knob.choices[index],
                  selected: (index) => index.toDouble() == knob.entryValue,
                  changes: store,
                  isCurrent: () =>
                      epoch == store.controlAccessEpoch &&
                      session == store.controlSession &&
                      sameKnob() &&
                      store.knobs.any(
                        (candidate) =>
                            candidate.id == knob.id &&
                            candidate.enabled &&
                            candidate.revision == knob.revision &&
                            listEquals(candidate.choices, knob.choices),
                      ),
                );
                value = choice?.toDouble();
              } else {
                final entry = knob.numericEntry?.call();
                value = await showNumberEntry(
                  context: context,
                  title: knob.entryTitle ?? knob.label,
                  initial: entry?.initial ?? knob.entryValue.toString(),
                  rangeText: entry?.range,
                  min: knob.entryMin,
                  max: knob.entryMax,
                );
                if (entry != null && value == double.tryParse(entry.initial)) {
                  return;
                }
              }
              if (!mounted || value == null) return;
              if (epoch != store.controlAccessEpoch ||
                  session != store.controlSession ||
                  !value.isFinite ||
                  value < knob.entryMin ||
                  value > knob.entryMax ||
                  !sameKnob() ||
                  !store.knobs.any(
                    (k) =>
                        k.id == knob.id &&
                        k.enabled &&
                        k.revision == knob.revision &&
                        listEquals(k.choices, knob.choices) &&
                        k.min == knob.min &&
                        k.max == knob.max &&
                        k.entryMin == knob.entryMin &&
                        k.entryMax == knob.entryMax,
                  )) {
                if (context.mounted) {
                  InlineFeedbackScope.show(context, 'FX control changed.');
                }
                return;
              }
              if (context.mounted) {
                await _editKnob(
                  context,
                  store,
                  knob,
                  knob.normalize?.call(value) ?? value,
                );
              }
            },
    );
  }
}

/// The effects in one or two rows, each on a surface of its own.
class _FxCards extends StatelessWidget {
  final int columns;
  final double height;
  final List<Widget> children;
  const _FxCards({
    required this.columns,
    required this.height,
    required this.children,
  });

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceSm,
    children: [
      for (var from = 0; from < children.length; from += columns)
        SizedBox(
          height: height,
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceSm,
            children: [
              for (var i = from; i < from + columns; i++)
                Expanded(
                  child: i < children.length
                      ? children[i]
                      : const SizedBox.shrink(),
                ),
            ],
          ),
        ),
    ],
  );
}

/// The effects under each other and the open one beside them, for a phone on
/// its side.
class _SidewaysFx extends StatelessWidget {
  final double height;
  final List<Widget> cards;
  final Key detailKey;
  final Widget? detail;
  const _SidewaysFx({
    required this.height,
    required this.cards,
    required this.detailKey,
    required this.detail,
  });

  @override
  Widget build(BuildContext context) {
    final least = MediaQuery.textScalerOf(context).scale(AppDesign.smallLabel);
    final card = math.max(
      AppDesign.touchTarget + least * 2,
      (height - AppDesign.spaceSm * (cards.length - 1)) / cards.length,
    );
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          SizedBox(
            width: AppDesign.touchTarget * 3.5,
            child: SingleChildScrollView(
              padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
              child: Column(
                spacing: AppDesign.spaceSm,
                children: [
                  for (final child in cards) SizedBox(height: card, child: child),
                ],
              ),
            ),
          ),
          Expanded(
            child: SingleChildScrollView(
              key: detailKey,
              padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
              child: detail,
            ),
          ),
        ],
      ),
    );
  }
}

class _FxCard extends StatelessWidget {
  final FxStore store;
  final _FxTarget target;
  final bool selected;
  final VoidCallback onSelect;
  const _FxCard({
    required this.store,
    required this.target,
    required this.selected,
    required this.onSelect,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final slot = target.slot;
    final control = target.controls.firstOrNull;
    final title = slot?.name ?? control!.targetLabel;
    final type = slot == null
        ? control!.targetName ?? control.targetLabel
        : store.typeLabel(slot.type);
    final mode = slot?.mode?.valueLabel ?? '';
    final status = slot != null
        ? !store.stateControlsSupported
              ? slot.effect?.on == false
                    ? 'Bypassed'
                    : mode
              : slot.bypass
              ? 'Bypassed'
              : slot.on
              ? 'On'
              : 'Off'
        : target.controls.any((c) => !c.available)
        ? ''
        : target.controls.any((c) => c.authority == 'accepted')
        ? 'Unconfirmed'
        : target.controls.any((c) => c.isMute && c.value == 1)
        ? 'Muted'
        : 'Live';
    return Semantics(
      container: true,
      button: true,
      selected: selected,
      onTap: onSelect,
      excludeSemantics: true,
      label: [
        title,
        if (type != title) type,
        if (status.isNotEmpty) status,
      ].join(', '),
      child: _CardSurface(
        selected: selected,
        onTap: onSelect,
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceSm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: ConsoleShrink(child: Text(
                      // The name below is enough when it is the same.
                      title == type ? '' : title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: AppDesign.text(
                        size: AppDesign.minorText,
                        color: palette.mutedText,
                      ),
                    )),
                  ),
                  Expanded(
                    child: ConsoleShrink(child: Text(
                      status,
                      textAlign: TextAlign.right,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: consoleTextStyle(context, ConsoleTextRole.micro)
                          .copyWith(
                            // Amber is for what is out of the sound.
                            color: status == 'On' || status == 'Live'
                                ? palette.success
                                : status == mode
                                ? palette.mutedText
                                : palette.warningInk,
                          ),
                    )),
                  ),
                ],
              ),
              const SizedBox(height: 2),
              Expanded(
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: _RackTitle(type),
                ),
              ),
              if (slot != null)
                _FxMeter(
                  label: slot.ret.isEmpty ? 'Return' : slot.ret,
                  meter: slot.meter,
                )
              else
                ConsoleShrink(child: Text(
                  control!.valueLabel ?? '–',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.text(
                    size: AppDesign.minorText,
                    color: palette.mutedText,
                  ),
                )),
            ],
          ),
        ),
      ),
    );
  }
}

/// As tall as its place, unlike the surface of a panel.
class _CardSurface extends StatelessWidget {
  final bool selected;
  final VoidCallback onTap;
  final Widget child;
  const _CardSurface({
    required this.selected,
    required this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        borderRadius: ConsoleSections.corners,
        border: Border.all(
          color: selected ? p.selectedLine : p.panelLine,
          width: selected ? p.selectedWidth : 1,
        ),
      ),
      child: Material(
        animationDuration: Duration.zero,
        color: selected ? p.selected : p.well,
        borderRadius: ConsoleSections.corners,
        // The card has room around its text and its meter, so only the ink
        // needs the corners.
        child: InkWell(
          onTap: onTap,
          borderRadius: ConsoleSections.corners,
          child: SizedBox.expand(child: child),
        ),
      ),
    );
  }
}

class _RackTitle extends StatelessWidget {
  const _RackTitle(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    final color = ConsolePalette.of(context).text;
    return LayoutBuilder(
      builder: (context, bounds) {
        // A short card should wrap between words. Fit an unusually long
        // algorithm name to the card.
        final size = bounds.maxWidth < _tinyMeterWidth
            ? 12.0
            : bounds.maxWidth < _narrowMeterWidth
            ? 13.0
            : 16.0;
        final width = math.max(
          bounds.maxWidth,
          6.5 * MediaQuery.textScalerOf(context).scale(size),
        );
        return FittedBox(
          fit: BoxFit.scaleDown,
          alignment: Alignment.centerLeft,
          child: SizedBox(
            width: width,
            child: Text(
              text,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
              style: AppDesign.text(
                height: 1.12,
                size: size,
                weight: FontWeight.w700,
                color: color,
              ),
            ),
          ),
        );
      },
    );
  }
}

class _FxMeter extends StatelessWidget {
  const _FxMeter({required this.label, required this.meter});
  final String label;
  final ValueListenable<OutputMeterVm>? meter;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final source = meter;
    if (source == null) return const SizedBox.shrink();
    return RepaintBoundary(child: ValueListenableBuilder<OutputMeterVm>(
      valueListenable: source,
      builder: (context, sample, _) {
        // Empty meters stand where the levels will be.
        final levels = sample.available ? sample.levels : const [0.0, 0.0];
        final stereo = levels.length == 2;
        String db(double level) => level > 0
            ? (20 * math.log(level) / math.ln10).toStringAsFixed(1)
            : '−∞';
        return Tooltip(
          message: !sample.available
              ? '$label has no level yet'
              : sample.inferred
              ? '$label · Order unverified'
              : '$label · ${sample.levels.map(db).join(" / ")} dBFS',
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final (i, level) in levels.indexed) ...[
                const SizedBox(height: 2),
                // This is a signal level. A progress bar's semantics
                // accept only a number or percentage, never dBFS.
                Semantics(
                  container: true,
                  excludeSemantics: true,
                  label: stereo ? '$label ${i == 0 ? "left" : "right"}' : label,
                  value: sample.available ? '${db(level)} dBFS' : 'No level',
                  child: LinearProgressIndicator(
                    value: _meterFraction(level),
                    minHeight: 3,
                    color: level >= 1
                        ? palette.meterRed
                        : level >= .5
                        ? palette.meterAmber
                        : palette.meterGreen,
                    backgroundColor: palette.groove(palette.control),
                  ),
                ),
              ],
            ],
          ),
        );
      },
    ));
  }

  static double _meterFraction(double level) {
    if (!level.isFinite || level <= 0) return 0;
    return (1 + 20 * math.log(level) / math.ln10 / 90).clamp(0.0, 1.0);
  }
}

class _FxSignalPath extends StatelessWidget {
  const _FxSignalPath(this.slot);
  final FxSlotVm slot;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final taps = <String, ValueListenable<OutputMeterVm>>{
      for (final entry in slot.processorMeters.entries)
        switch (entry.key) {
          FxMeterTap.input => 'In',
          FxMeterTap.output => 'Out',
        }: entry.value,
      // Some mixers report what comes back and what goes out as one level.
      if (!slot.processorMeters.containsValue(slot.meter))
        'Return': ?slot.meter,
    };
    return Row(
      children: [
        for (final tap in taps.entries) ...[
          if (tap.key != taps.keys.first)
            const SizedBox(width: AppDesign.spaceMd),
          Expanded(
            child: Row(
              children: [
                // The meter tells it.
                ExcludeSemantics(
                  child: Text(
                    tap.key,
                    style: consoleTextStyle(context, ConsoleTextRole.minor)
                        .copyWith(
                          color: palette.mutedText,
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                ),
                const SizedBox(width: AppDesign.spaceSm),
                Expanded(
                  child: _FxMeter(
                    label: '${slot.name} ${tap.key}',
                    meter: tap.value,
                  ),
                ),
              ],
            ),
          ),
        ],
      ],
    );
  }
}

class _NativeFxDetail extends StatelessWidget {
  final FxStore store;
  final List<DestinationControlVm> controls;
  final ValueChanged<String> onFocus;
  const _NativeFxDetail({
    required this.store,
    required this.controls,
    required this.onFocus,
  });

  Future<void> _apply(
    BuildContext context,
    DestinationControlVm control,
    double candidate,
  ) async {
    if (!store.destinationControlIsCurrent(control)) return;
    final value = control.wireValue(candidate);
    if (value == null) return;
    await _report(context, store.setDestinationControl(control, value));
  }

  /// Shows a rejected write beside the controls.
  static Future<void> _report(
    BuildContext context,
    Future<String?> result,
  ) async {
    final error = await result;
    if (context.mounted && error != null) {
      InlineFeedbackScope.show(context, error);
    }
  }

  Future<void> _choose(
    BuildContext anchor,
    DestinationControlVm control,
  ) async {
    onFocus(control.id);
    final epoch = store.controlAccessEpoch;
    final session = store.controlSession;
    final choice = await showCompactChoiceDialog<DestinationChoiceVm>(
      context: anchor,
      title: '${control.label}, ${control.destinationName}',
      choices: control.choices,
      label: (choice) => choice.label,
      selected: (choice) => choice.value == control.value,
      changes: store,
      isCurrent: () =>
          epoch == store.controlAccessEpoch &&
          session == store.controlSession &&
          store.destinationControlIsCurrent(control),
    );
    final value = choice?.value;
    if (value == null ||
        !anchor.mounted ||
        epoch != store.controlAccessEpoch ||
        session != store.controlSession ||
        !store.destinationControlIsCurrent(control)) {
      return;
    }
    await _apply(anchor, control, value);
  }

  @override
  Widget build(BuildContext context) {
    // The card already says a type that is fixed.
    final selector = controls
        .where((control) => control.id == 'algorithm')
        .firstOrNull;
    final chooses = selector != null && !selector.readOnly;
    final presets =
        selector != null && controls.any((control) => control.preset);
    final tapControls = controls
        .where((control) => control.canTapTempo)
        .toList();
    bool binary(DestinationControlVm control) =>
        !control.readOnly && !control.numeric && control.choices.length == 2;
    final switches = [
      for (final control in controls)
        if (control != selector && binary(control)) control,
    ];
    final values = [
      for (final control in controls)
        if (control != selector && !binary(control)) control,
    ];
    String name(DestinationControlVm control) =>
        '${control.label}'
        '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}';
    final low = _low(context);
    final preset = [
      if (presets) FxPresetActions(store: store, target: selector.target),
    ];
    final taps = [
      for (final control in tapControls)
        Tooltip(
          message: 'Tap tempo for ${control.destinationName}',
          child: ConsoleKey(
            expand: true,
            label: tapControls.length == 1
                ? 'Tap tempo'
                : 'Tap ${control.label}',
            onPressed: store.destinationControlIsCurrent(control)
                ? () => _report(
                    context,
                    store.tapDestinationControl(control),
                  )
                : null,
          ),
        ),
    ];
    final choice = [
      if (chooses)
        Builder(
          builder: (anchor) => ConsoleChoiceRow(
            label: 'Effect',
            semanticLabel: 'Effect type',
            value: selector.valueLabel ?? 'Choose effect',
            onTap: store.destinationControlIsCurrent(selector)
                ? () => _choose(anchor, selector)
                : null,
          ),
        ),
    ];
    final state = [
      for (final control in switches)
        Tooltip(
          message: control.description,
          child: control.isOffOn
              ? ConsoleSwitchRow(
                  label: name(control),
                  value: control.value == control.choices.last.value,
                  onChanged: store.destinationControlIsCurrent(control)
                      ? (on) => _report(
                          context,
                          store.setDestinationControl(
                            control,
                            on
                                ? control.choices.last.value
                                : control.choices.first.value,
                          ),
                        )
                      : null,
                )
              : ConsoleChoicesRow<double>(
                  label: name(control),
                  options: [
                    for (final choice in control.choices)
                      (choice.value, choice.label),
                  ],
                  selected: control.value,
                  onSelected: store.destinationControlIsCurrent(control)
                      ? (value) => _report(
                          context,
                          store.setDestinationControl(control, value),
                        )
                      : null,
                ),
        ),
    ];
    final title = controls.first.targetLabel;
    final setting = values.isEmpty
        ? null
        : ConsoleGroup(
            title: 'Settings',
            children: [
              _FxValues(
                children: [
                  for (final control in values)
                    (
                      name(control),
                      control.readOnly ||
                              !control.numeric && control.choices.isEmpty
                          ? ConsoleReadoutRow(
                              label: control.label,
                              value: control.valueLabel ?? '–',
                            )
                          : control.choices.isNotEmpty
                          ? Builder(
                              builder: (anchor) => _FxPick(
                                label: name(control),
                                text: control.valueLabel ?? '–',
                                onTap: store.destinationControlIsCurrent(control)
                                    ? () => _choose(anchor, control)
                                    : null,
                              ),
                            )
                          : _parameter(context, control, name(control)),
                    ),
                ],
              ),
            ],
          );
    return _FxGroups(
      children: low
          ? [
              _FxHead(title: title, rows: state, keys: taps),
              ?setting,
              _FxHead(title: 'Setup', rows: choice, keys: preset),
            ]
          : [
              _FxHead(
                title: title,
                rows: [...choice, ...state],
                keys: [...preset, ...taps],
              ),
              ?setting,
            ],
    );
  }

  Widget _parameter(
    BuildContext context,
    DestinationControlVm control,
    String label,
  ) {
    final min = control.min!, max = control.max!;
    return _FxParameter(
      key: ValueKey((store.controlSession, store.controlAccessEpoch, control)),
      label: label,
      text: control.valueLabel ?? '–',
      textAt: (fraction) {
        final value = control.wireValue(min + fraction * (max - min));
        if (value == null) return '–';
        return control.positions
                .where((position) => position.value == value)
                .firstOrNull
                ?.label ??
            '${value.toStringAsFixed(control.decimals)}'
                '${control.unit.isEmpty ? '' : ' ${control.unit}'}';
      },
      fraction: control.value != null && max > min
          ? ((control.value! - min) / (max - min)).clamp(0, 1)
          : 0,
      increment: control.step == null || max <= min
          ? 0.01
          : control.step! / (max - min),
      enabled: store.destinationControlIsCurrent(control),
      resetFraction: max > min
          ? _resetFraction(min, max, nativeDefault: control.descriptor['default'])
          : null,
      onFocus: () => onFocus(control.id),
      onChange: (fraction) =>
          _apply(context, control, min + fraction * (max - min)),
    );
  }
}

Future<void> _editKnob(
  BuildContext context,
  FxStore store,
  FxKnobVm knob,
  double value,
) async {
  final edit = knob.edit;
  if (!knob.enabled) return;
  if (edit == null) {
    store.setParam(knob.id, value);
    return;
  }
  await _reportFxEdit(context, () => edit(value));
}

Future<void> _reportFxEdit(
  BuildContext context,
  Future<String?> Function() operation,
) async {
  final clear = InlineFeedbackScope.clearOnSuccess(context);
  final error = await operation();
  if (!context.mounted) return;
  if (error != null) {
    InlineFeedbackScope.show(context, error);
  } else {
    clear();
  }
}

class _LegacyFxDetail extends StatelessWidget {
  final FxStore store;
  final FxSlotVm slot;
  final ValueChanged<String> onFocus;

  /// Opens the value of the focused control.
  final VoidCallback onType;
  const _LegacyFxDetail({
    required this.store,
    required this.slot,
    required this.onFocus,
    required this.onType,
  });

  Future<void> _changeMode(
    BuildContext context,
    DestinationControlVm mode,
  ) async {
    final epoch = store.controlAccessEpoch;
    final session = store.controlSession;
    final next = mode.choices.where((c) => c.value != mode.value).singleOrNull;
    if (next == null || !store.destinationControlIsCurrent(mode)) return;
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Switch ${slot.name} to ${next.label}?',
      message: mode.description.isEmpty
          ? 'This changes the live signal path.'
          : 'This changes the live signal path.\n${mode.description}',
      confirmLabel: 'Switch',
    );
    if (!context.mounted || !confirmed) return;
    final slots = store.slots;
    if (epoch != store.controlAccessEpoch ||
        session != store.controlSession ||
        store.selected >= slots.length ||
        slots[store.selected].slot != slot.slot ||
        slots[store.selected].type != slot.type ||
        slots[store.selected].mode != mode ||
        !store.destinationControlIsCurrent(mode)) {
      InlineFeedbackScope.show(context, 'FX slot changed. Try again.');
      return;
    }
    await _reportFxEdit(
      context,
      () => store.setDestinationControl(mode, next.value),
    );
  }

  Future<void> _chooseType(BuildContext context) async {
    final epoch = store.controlAccessEpoch;
    final session = store.controlSession;
    final options = List<String>.of(store.typeOptions);
    final guard = store.typeGuard;
    bool current() =>
        epoch == store.controlAccessEpoch &&
        session == store.controlSession &&
        guard == store.typeGuard &&
        store.typeOptions.isNotEmpty &&
        store.selected < store.slots.length &&
        store.slots[store.selected].slot == slot.slot &&
        store.slots[store.selected].revision == slot.revision &&
        store.slots[store.selected].type == slot.type;
    final type = await showCompactChoiceDialog<String>(
      context: context,
      title: guard == null
          ? '${slot.name} · Effect type'
          : 'Switching resets ${slot.name} settings',
      choices: options,
      label: store.typeLabel,
      selected: (type) => type == slot.type,
      changes: store,
      isCurrent: current,
    );
    if (context.mounted &&
        type != null &&
        current() &&
        type != slot.type &&
        store.typeOptions.contains(type)) {
      await _reportFxEdit(context, () => store.setType(type, guard));
    }
  }

  @override
  Widget build(BuildContext context) {
    final knobs = store.knobs;
    final presets = [
      if (slot.presetTarget case final target?)
        FxPresetActions(store: store, target: target),
    ];
    final taps = [
      if (store.tapVisible)
        ConsoleKey(
          expand: true,
          label: store.tapLabel,
          onPressed: () async {
            final id = store.tapTarget;
            if (id != null) onFocus(id);
            final error = await store.tap();
            if (context.mounted && error != null) {
              InlineFeedbackScope.show(context, error);
            }
          },
        ),
    ];
    final mode = slot.mode;
    final owners = mode?.description ?? slot.effect?.inserts ?? '';
    final choice = [
      if (store.typeShown)
        Builder(
          builder: (anchor) => ConsoleChoiceRow(
            label: 'Effect',
            semanticLabel: 'Effect type',
            value: store.typeLabel(slot.type),
            onTap: store.typeOptions.isEmpty
                ? null
                : () => _chooseType(anchor),
          ),
        ),
      if (mode != null && !mode.readOnly && mode.choices.length == 2)
        ConsoleChoicesRow<double>(
          label: mode.label,
          options: [
            for (final choice in mode.choices)
              (choice.value, choice.label),
          ],
          selected: mode.value,
          onSelected: store.destinationControlIsCurrent(mode)
              ? (_) => _changeMode(context, mode)
              : null,
        ),
    ];
    final state = [
      if (slot.effect case final effect?)
        ConsoleChoicesRow<bool>(
          label: 'State',
          semanticLabel: '${slot.name} state',
          options: const [(true, 'On'), (false, 'Bypassed')],
          selected: effect.on,
          unavailableReason: effect.reason,
          onSelected: effect.reason == null && effect.on != null
              ? (on) => _reportFxEdit(context, () => effect.set(on))
              : null,
        ),
      if (store.stateControlsSupported) ...[
        ConsoleSwitchRow(
          label: 'On',
          semanticLabel: '${slot.name} on',
          value: slot.on,
          onChanged: store.setOn,
        ),
        ConsoleSwitchRow(
          label: 'Bypass',
          semanticLabel: 'Bypass ${slot.name}',
          value: slot.bypass,
          onChanged: store.setBypass,
        ),
      ],
    ];
    final path = slot.processorMeters.isEmpty ? null : _FxSignalPath(slot);
    final note = owners.isEmpty ? null : owners;
    final setting = knobs.isEmpty && store.banks.isEmpty
        ? null
        : ConsoleGroup(
            title: 'Settings',
            children: [
              if (store.banks.isNotEmpty)
                ConsoleChoicesRow<String>(
                  label: 'Side',
                  options: [for (final bank in store.banks) (bank, bank)],
                  selected: store.bank,
                  onSelected: store.selectBank,
                ),
              if (store.canLinkBanks)
                Semantics(
                  hint: 'Apply new edits to both banks',
                  child: ConsoleSwitchRow(
                    label: 'Link ${store.banks.join('/')}',
                    value: store.banksLinked,
                    onChanged: (_) => store.toggleBankLink(),
                  ),
                ),
              if (knobs.isNotEmpty)
                _FxValues(
                  children: [
                    for (final knob in knobs)
                      (
                        knob.label,
                        _MixerName(
                          name: knob.nativeLabel,
                          child: knob.choices.isNotEmpty
                            ? _FxPick(
                                label: knob.label,
                                text: knob.text,
                                onTap: knob.enabled
                                    ? () {
                                        onFocus(knob.id);
                                        onType();
                                      }
                                    : null,
                              )
                            : _parameter(context, knob),
                        ),
                      ),
                  ],
                ),
            ],
          );
    return _FxGroups(
      children: _low(context)
          ? [
              _FxHead(
                title: slot.name,
                note: note,
                path: path,
                rows: state,
                keys: taps,
              ),
              ?setting,
              _FxHead(title: 'Setup', rows: choice, keys: presets),
            ]
          : [
              _FxHead(
                title: slot.name,
                note: note,
                path: path,
                rows: [...choice, ...state],
                keys: [...presets, ...taps],
              ),
              ?setting,
            ],
    );
  }

  Widget _parameter(BuildContext context, FxKnobVm knob) => _FxParameter(
    key: ValueKey((
      store.controlSession,
      store.controlAccessEpoch,
      slot.slot,
      slot.type,
      slot.revision,
      knob.id,
      knob.min,
      knob.max,
      store.banksLinked,
    )),
    bindGesture: knob.edit != null,
    label: knob.label,
    text: knob.text,
    textAt: knob.textAt,
    increment: knob.increment,
    fraction: knob.max > knob.min
        ? ((knob.value - knob.min) / (knob.max - knob.min)).clamp(0, 1)
        : 0,
    enabled: knob.enabled,
    resetFraction: knob.resetFraction ?? _resetFraction(knob.min, knob.max),
    onFocus: () => onFocus(knob.id),
    onChange: (fraction) => _editKnob(
      context,
      store,
      knob,
      knob.min + fraction * (knob.max - knob.min),
    ),
  );
}

/// Whether a phone lies on its side. What is set during a show then comes
/// first, and what is chosen before it comes last.
bool _low(BuildContext context) =>
    AppDesign.landscapePhone(MediaQuery.sizeOf(context));

/// What an effect has beside its values. Nothing without any of it.
class _FxHead extends StatelessWidget {
  final String title;
  final String? note;
  final Widget? path;
  final List<Widget> rows, keys;
  const _FxHead({
    required this.title,
    required this.rows,
    required this.keys,
    this.note,
    this.path,
  });

  bool get isEmpty =>
      note == null && path == null && rows.isEmpty && keys.isEmpty;

  @override
  Widget build(BuildContext context) => ConsoleGroup(
    title: title,
    note: note,
    children: [
      ?path,
      if (rows.isNotEmpty || keys.isNotEmpty)
        _FxRows(
          children: [
            ...rows,
            if (keys.isNotEmpty) ConsoleKeys(fill: true, children: keys),
          ],
        ),
    ],
  );
}

/// The surfaces of the selected effect.
class _FxGroups extends StatelessWidget {
  final List<Widget> children;
  const _FxGroups({required this.children});

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: AppDesign.spaceMd,
    children: [
      for (final child in children)
        if (child is! _FxHead || !child.isEmpty) child,
    ],
  );
}

/// The rows above the settings of an effect. Two stand beside each other where
/// one alone would be too wide.
class _FxRows extends StatelessWidget {
  final List<Widget> children;
  const _FxRows({required this.children});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final columns =
          box.maxWidth >=
              MediaQuery.textScalerOf(
                context,
              ).scale(AppDesign.twoColumnBreakpoint)
          ? 2
          : 1;
      return Column(
        mainAxisSize: MainAxisSize.min,
        spacing: AppDesign.spaceSm,
        children: [
          for (var from = 0; from < children.length; from += columns)
            // Keys left over at the end share the whole width.
            if (from == children.length - 1 && children[from] is ConsoleKeys)
              children[from]
            else
              Row(
                spacing: AppDesign.spaceLg,
                children: [
                  for (var i = from; i < from + columns; i++)
                    Expanded(
                      child: i < children.length
                          ? children[i]
                          : const SizedBox.shrink(),
                    ),
                ],
              ),
        ],
      );
    },
  );
}

/// Tells the mixer's own name of a value, which its manual uses. A long press
/// does not show it, as that is how a drag may begin.
class _MixerName extends StatelessWidget {
  final String? name;
  final Widget child;
  const _MixerName({required this.name, required this.child});

  @override
  Widget build(BuildContext context) {
    final name = this.name;
    if (name == null) return child;
    return Semantics(
      hint: 'On the mixer: $name',
      child: Tooltip(
        message: 'On the mixer: $name',
        excludeFromSemantics: true,
        triggerMode: TooltipTriggerMode.manual,
        child: child,
      ),
    );
  }
}

/// Value rows in as many columns as leave each its whole name.
class _FxValues extends StatelessWidget {
  final List<(String name, Widget row)> children;
  const _FxValues({required this.children});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const gap = AppDesign.spaceLg;
      final scaler = MediaQuery.textScalerOf(context);
      final painter = TextPainter(
        textDirection: TextDirection.ltr,
        textScaler: scaler,
        maxLines: 1,
      );
      var widest = 0.0;
      for (final (name, _) in children) {
        painter
          ..text = TextSpan(
            text: name,
            style: consoleTextStyle(context, ConsoleTextRole.body),
          )
          ..layout();
        widest = math.max(widest, painter.width);
      }
      painter.dispose();
      int fitting(double name) {
        final least = math.max(
          _valueColumnWidth,
          // Beside the name stands a value like "1.25 kHz".
          name + AppDesign.spaceSm + scaler.scale(AppDesign.touchTarget * 1.5),
        );
        return ((box.maxWidth + gap) / (least + gap)).floor();
      }

      // Two columns are worth a long name that is a little smaller.
      final fit = math.max(
        fitting(widest),
        math.min(2, fitting(widest * ConsoleShrink.least)),
      );
      final calm = (box.maxWidth / _widestValueColumn).round();
      final columns = math.max(1, math.min(fit, math.max(2, calm)));
      final height = ConsoleSlider.rowHeight(context);
      return Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (var from = 0; from < children.length; from += columns)
            Row(
              spacing: gap,
              children: [
                for (var i = from; i < from + columns; i++)
                  Expanded(
                    child: i < children.length
                        ? ConstrainedBox(
                            constraints: BoxConstraints(minHeight: height),
                            child: Align(child: children[i].$2),
                          )
                        : const SizedBox.shrink(),
                  ),
              ],
            ),
        ],
      );
    },
  );
}

/// A choice among the value rows. The name and the value are at the same ends
/// as those of the others.
class _FxPick extends StatelessWidget {
  final String label, text;
  final VoidCallback? onTap;
  const _FxPick({required this.label, required this.text, required this.onTap});

  @override
  Widget build(BuildContext context) => ConsoleKey(
    expand: true,
    label: text,
    semanticLabel: '$label, $text',
    horizontalPadding: AppDesign.spaceSm,
    glyph: LayoutBuilder(
      builder: (context, box) => Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: Align(
              alignment: Alignment.centerLeft,
              child: ConsoleText(
                label,
                role: ConsoleTextRole.body,
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
          // A short value leaves its room to the name.
          ConstrainedBox(
            constraints: BoxConstraints(maxWidth: box.maxWidth / 2),
            child: ConsoleShrink(
              child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
            ),
          ),
          const ConsoleSelectArrow(),
        ],
      ),
    ),
    onPressed: onTap,
  );
}

double? _resetFraction(double min, double max, {Object? nativeDefault}) {
  final reset = numericResetValue(min, max, nativeDefault: nativeDefault);
  return reset == null || max <= min ? null : (reset - min) / (max - min);
}

/// A value of the effect. The whole drag shows here, and a single value is sent
/// at its end.
class _FxParameter extends StatefulWidget {
  final String label;
  final String text;
  final String Function(double fraction)? textAt;
  final double fraction;
  final double increment;
  final double? resetFraction;
  final bool enabled;

  /// Sends to the control as it was when the drag began.
  final bool bindGesture;
  final Future<void> Function(double fraction) onChange;
  final VoidCallback onFocus;
  const _FxParameter({
    super.key,
    required this.label,
    required this.text,
    this.textAt,
    required this.fraction,
    this.increment = 0.01,
    this.resetFraction,
    required this.enabled,
    this.bindGesture = false,
    required this.onChange,
    required this.onFocus,
  });
  @override
  State<_FxParameter> createState() => _FxParameterState();
}

class _FxParameterState extends State<_FxParameter> {
  Future<void> Function(double)? _change;

  /// Left at the end of a drag, until the mixer has answered.
  double? _left;

  String _textAt(double fraction) =>
      widget.textAt?.call(fraction) ?? '${(fraction * 100).round()}%';

  Future<void> _finish(double value) async {
    final change = _change ?? widget.onChange;
    _change = null;
    if (value == widget.fraction) return;
    setState(() => _left = value);
    await change(value);
    if (mounted && _left == value) setState(() => _left = null);
  }

  @override
  Widget build(BuildContext context) => ConsoleSlider(
    headed: true,
    label: widget.label,
    text: _left == null ? widget.text : _textAt(_left!),
    format: _textAt,
    value: _left ?? widget.fraction,
    min: 0,
    max: 1,
    fillFromStart: true,
    increment: widget.increment,
    enabled: widget.enabled,
    resetEnabled: widget.resetFraction != null,
    resetValue: widget.resetFraction,
    color: ConsolePalette.of(context).processingPurple,
    onFocus: widget.onFocus,
    onChanged: (_) {
      if (widget.bindGesture) _change ??= widget.onChange;
    },
    onChangeEnd: _finish,
    onChangeCancel: () => _change = null,
  );
}
