// FX rack: slot cards, type choices and rotary parameter controls.
// Screens stay constructor-injected so Area A can implement the store.
import '../widgets/inline_feedback.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart' show ValueListenable, listEquals;
import 'package:flutter/semantics.dart' show CustomSemanticsAction;

import '../ui/console.dart';
import '../core/output_meters.dart';
import '../core/selected_control_readout.dart';
import '../core/destination_controls.dart';
import '../widgets/number_entry.dart';
import '../widgets/compact_choice_picker.dart';
import '../core/control_reset.dart';
import '../core/fx_preset_store.dart';
import '../widgets/fx_presets.dart';

/// Meter label and bank layout thresholds, in logical pixels.
const _tinyMeterWidth = 86.0;
const _narrowMeterWidth = 132.0;
const _compactBankWidth = 550.0;

/// Two toggles side by side on a phone.
const _widestToggle = 240.0;

class FxKnobVm {
  final String id;
  final String label;
  final String? entryTitle;
  final double min;
  final double max;
  final double value;
  final String text;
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
    this.entryTitle,
    required this.min,
    required this.max,
    required this.value,
    required this.text,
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

class FxSlotVm {
  final int slot;
  final String name; // `FX 1`..
  final String type; // display name / desk code
  final bool on;
  final bool bypass;
  final String ret; // return label, e.g. `FxRet 1`
  final ValueListenable<OutputMeterVm>? meter;
  final Map<FxMeterTap, ValueListenable<OutputMeterVm>> processorMeters;
  final DestinationControlVm? mode;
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
                final palette = ConsolePalette.of(context);
                final width = math.max(
                  0.0,
                  bounds.maxWidth - 2 * AppDesign.spaceMd,
                );
                final scale = MediaQuery.textScalerOf(context);
                final minWidth = math.max(85.0, 7 * scale.scale(12));
                final cardWidth = targets.isEmpty
                    ? 180.0
                    : ((width - (targets.length - 1)) / targets.length).clamp(
                        minWidth,
                        double.infinity,
                      );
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
                  return _SidewaysFx(
                    height: bounds.maxHeight - 2 * AppDesign.spaceMd,
                    cards: [for (final target in targets) card(target)],
                    detailKey: ValueKey(selected?.key),
                    detail: detail,
                  );
                }
                return Column(
                  children: [
                    Expanded(
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.all(AppDesign.spaceMd),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            if (targets.isEmpty)
                              Text(
                                'No FX controls are available for this mixer.',
                                style: TextStyle(color: palette.textSecondary),
                              ),
                            if (targets.isNotEmpty)
                              ConsoleSections(
                                children: [
                                  SizedBox(
                                    height: math.max(
                                      94.0,
                                      30 + 5 * scale.scale(13),
                                    ),
                                    child: ListView.separated(
                                      scrollDirection: Axis.horizontal,
                                      itemCount: targets.length,
                                      separatorBuilder: (context, index) =>
                                          ColoredBox(
                                            color: palette.line,
                                            child: const SizedBox(width: 1),
                                          ),
                                      itemBuilder: (context, index) {
                                        final target = targets[index];
                                        return SizedBox(
                                          width: cardWidth,
                                          child: card(target),
                                        );
                                      },
                                    ),
                                  ),
                                  ?detail,
                                ],
                              ),
                          ],
                        ),
                      ),
                    ),
                  ],
                );
              },
            );
          },
        ),
      ),
    ),
  );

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
          ? null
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
      (height - (cards.length - 1)) / cards.length,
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
              child: ConsoleSections(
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
              child: ConstrainedBox(
                constraints: BoxConstraints(minHeight: height),
                child: ConsoleSections(children: [?detail]),
              ),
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
    final status = slot != null
        ? !store.stateControlsSupported
              ? slot.mode?.valueLabel ?? ''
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
      child: InkWell(
        onTap: onSelect,
        child: Ink(
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd,
            vertical: AppDesign.spaceSm,
          ),
          decoration: BoxDecoration(
            color: selected ? palette.selected : null,
            border: Border(
              bottom: BorderSide(
                color: selected
                    ? palette.readable(palette.processingPurple)
                    : Colors.transparent,
                width: 3,
              ),
            ),
          ),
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
                            color: status == 'On' || status == 'Live'
                                ? palette.success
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
    final style = consoleTextStyle(
      context,
      ConsoleTextRole.micro,
    ).copyWith(color: palette.mutedText);
    Widget unavailable() => Tooltip(
      message: '$label has no level yet',
      child: Text('–', style: style),
    );
    if (source == null) return const SizedBox.shrink();
    return ValueListenableBuilder<OutputMeterVm>(
      valueListenable: source,
      builder: (context, sample, _) {
        if (!sample.available) return unavailable();
        final stereo = sample.levels.length == 2;
        String db(double level) => level > 0
            ? (20 * math.log(level) / math.ln10).toStringAsFixed(1)
            : '−∞';
        return Tooltip(
          message: sample.inferred
              ? '$label · Order unverified'
              : '$label · ${sample.levels.map(db).join(" / ")} dBFS',
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final (i, level) in sample.levels.indexed) ...[
                const SizedBox(height: 2),
                // This is a signal level. A progress bar's semantics
                // accept only a number or percentage, never dBFS.
                Semantics(
                  container: true,
                  excludeSemantics: true,
                  label: stereo ? '$label ${i == 0 ? "left" : "right"}' : label,
                  value: '${db(level)} dBFS',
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
    );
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
                Text(
                  tap.key,
                  style: consoleTextStyle(context, ConsoleTextRole.minor)
                      .copyWith(
                        color: palette.mutedText,
                        fontWeight: FontWeight.w600,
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
    final tapControls = controls
        .where((control) => control.canTapTempo)
        .toList();
    final binaryControls = controls
        .where(
          (control) =>
              !control.readOnly &&
              !control.numeric &&
              control.choices.length == 2,
        )
        .toList();
    final knobControls = [
      for (final control in controls)
        if (control != selector && !binaryControls.contains(control)) control,
    ];
    return _DetailSections(
      children: [
        if (selector != null &&
            (chooses || controls.any((control) => control.preset)))
          _DetailKeys(
            type: !chooses
                ? null
                : Builder(
                    builder: (anchor) => _TypeKey(
                      label: selector.valueLabel ?? 'Choose effect',
                      onPressed: store.destinationControlIsCurrent(selector)
                          ? () => _choose(anchor, selector)
                          : null,
                    ),
                  ),
            actions: [
              if (controls.any((control) => control.preset))
                FxPresetActions(
                  store: store,
                  target: selector.target,
                  section: true,
                ),
            ],
          ),
        if (binaryControls.isNotEmpty)
          LayoutBuilder(
            builder: (context, bounds) => ConsoleSectionGrid(
              columns: ConsoleSectionGrid.columnsFor(
                bounds.maxWidth,
                _widestToggle,
              ),
              height: ConsoleSectionRow.heightOf(context),
              children: [
                for (final control in binaryControls)
                  Tooltip(
                    message: control.description,
                    child: _FxToggle(
                      label:
                          '${control.label}: ${control.valueLabel ?? '–'}'
                          '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}',
                      active: control.value == control.choices.last.value,
                      onTap: store.destinationControlIsCurrent(control)
                          ? () => _report(
                              context,
                              store.setDestinationControl(
                                control,
                                control.value == control.choices.first.value
                                    ? control.choices.last.value
                                    : control.choices.first.value,
                              ),
                            )
                          : null,
                    ),
                  ),
              ],
            ),
          ),
        if (knobControls.isNotEmpty)
          _KnobLayout(
            children: [
              for (final control in knobControls)
                if (control.readOnly)
                  _FxValue(
                    label: control.label,
                    text: control.valueLabel ?? '–',
                  )
                else if (control.choices.isNotEmpty)
                  Builder(
                    builder: (anchor) => _FxChoice(
                      label: control.label,
                      text: control.valueLabel ?? '–',
                      onTap: store.destinationControlIsCurrent(control)
                          ? () => _choose(anchor, control)
                          : null,
                    ),
                  )
                else
                  _FxRotary(
                    key: ValueKey((
                      store.controlSession,
                      store.controlAccessEpoch,
                      control,
                    )),
                    label: control.label,
                    text:
                        '${control.valueLabel ?? '–'}'
                        '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}',
                    fraction: control.numeric && control.value != null
                        ? ((control.value! - control.min!) /
                                  (control.max! - control.min!))
                              .clamp(0, 1)
                        : 0,
                    increment: control.step == null
                        ? 0.01
                        : control.step! / (control.max! - control.min!),
                    enabled: store.destinationControlIsCurrent(control),
                    resetFraction:
                        control.numeric && control.max! > control.min!
                        ? _resetFraction(
                            control.min!,
                            control.max!,
                            nativeDefault: control.descriptor['default'],
                          )
                        : null,
                    onTap: () => onFocus(control.id),
                    onChange: control.numeric
                        ? (fraction) => _apply(
                            context,
                            control,
                            control.min! +
                                fraction * (control.max! - control.min!),
                          )
                        : null,
                  ),
            ],
          ),
        if (tapControls.isNotEmpty)
          ConsoleSectionRow(
            children: [
              for (final control in tapControls)
                Expanded(
                  child: Tooltip(
                    message: 'Tap tempo for ${control.destinationName}',
                    child: ConsoleKey(
                      section: true,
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
                ),
            ],
          ),
      ],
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
  const _LegacyFxDetail({
    required this.store,
    required this.slot,
    required this.onFocus,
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
    final palette = ConsolePalette.of(context);
    final knobs = store.knobs;
    final actions = [
      if (store.tapVisible)
        ConsoleKey(
          section: true,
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
      if (slot.presetTarget case final target?)
        FxPresetActions(store: store, target: target, section: true),
      if (slot.mode case final mode?
          when !mode.readOnly && mode.choices.length == 2)
        _FxToggle(
          label: mode.valueLabel ?? '–',
          active: mode.value == mode.choices.last.value,
          onTap: store.destinationControlIsCurrent(mode)
              ? () => _changeMode(context, mode)
              : null,
        ),
    ];
    return _DetailSections(
      children: [
        if (store.typeOptions.isNotEmpty || actions.isNotEmpty)
          _DetailKeys(
            // The card says the type; here it is the way to change it.
            type: store.typeOptions.isEmpty
                ? null
                : Builder(
                    builder: (anchor) => _TypeKey(
                      label: store.typeLabel(slot.type),
                      onPressed: () => _chooseType(anchor),
                    ),
                  ),
            actions: actions,
          ),
        if (slot.mode?.description case final String owners
            when owners.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceMd,
              vertical: AppDesign.spaceSm,
            ),
            child: Tooltip(
              message: owners,
              child: Text(
                owners,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: AppDesign.text(
                  size: AppDesign.minorText,
                  color: palette.mutedText,
                ),
              ),
            ),
          ),
        if (slot.processorMeters.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceMd,
              vertical: AppDesign.spaceSm,
            ),
            child: _FxSignalPath(slot),
          ),
        if (store.banks.isNotEmpty)
          ConsoleSectionRow(
            children: [
              for (final bank in store.banks)
                Expanded(
                  child: Semantics(
                    selected: bank == store.bank,
                    child: _FxToggle(
                      label: bank,
                      active: bank == store.bank,
                      onTap: () => store.selectBank(bank),
                    ),
                  ),
                ),
              if (store.canLinkBanks)
                Expanded(
                  child: Semantics(
                    toggled: store.banksLinked,
                    hint: 'Apply new edits to both banks',
                    child: _FxToggle(
                      label: 'Link ${store.banks.join('/')}',
                      active: store.banksLinked,
                      onTap: store.toggleBankLink,
                    ),
                  ),
                ),
            ],
          ),
        if (store.stateControlsSupported)
          ConsoleSectionRow(
            children: [
              Expanded(
                child: _FxToggle(
                  label: slot.on ? 'On' : 'Off',
                  active: slot.on,
                  activeColor: palette.meterGreen,
                  onTap: () => store.setOn(!slot.on),
                ),
              ),
              Expanded(
                child: _FxToggle(
                  label: slot.bypass ? 'Bypassed' : 'Bypass',
                  active: slot.bypass,
                  activeColor: palette.meterAmber,
                  onTap: () => store.setBypass(!slot.bypass),
                ),
              ),
            ],
          ),
        if (knobs.isNotEmpty)
          _KnobLayout(
            children: [
              for (final knob in knobs)
                _FxRotary(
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
                  increment: knob.increment,
                  fraction: knob.max > knob.min
                      ? ((knob.value - knob.min) / (knob.max - knob.min)).clamp(
                          0,
                          1,
                        )
                      : 0,
                  enabled: knob.enabled,
                  resetFraction: knob.choices.isEmpty
                      ? knob.resetFraction ?? _resetFraction(knob.min, knob.max)
                      : null,
                  onTap: () => onFocus(knob.id),
                  onChange: (fraction) {
                    onFocus(knob.id);
                    _editKnob(
                      context,
                      store,
                      knob,
                      knob.min + fraction * (knob.max - knob.min),
                    );
                  },
                ),
            ],
          ),
      ],
    );
  }
}

/// The parts of the selected effect, below its card in the same panel.
class _DetailSections extends StatelessWidget {
  final List<Widget> children;
  const _DetailSections({required this.children});

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      for (final (index, child) in children.indexed) ...[
        if (index > 0)
          ColoredBox(
            color: ConsolePalette.of(context).line,
            child: const SizedBox(height: 1),
          ),
        child,
      ],
    ],
  );
}

/// What applies to the whole effect. Where the width is short, the type has a
/// row of its own.
class _DetailKeys extends StatelessWidget {
  final Widget? type;
  final List<Widget> actions;
  const _DetailKeys({required this.type, required this.actions});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      final stacked =
          type != null &&
          actions.length > 1 &&
          bounds.maxWidth < _compactBankWidth;
      final keys = [for (final action in actions) Expanded(child: action)];
      if (!stacked) {
        return ConsoleSectionRow(
          children: [
            if (type case final type?) Expanded(flex: 2, child: type),
            ...keys,
          ],
        );
      }
      return _DetailSections(
        children: [
          ConsoleSectionRow(children: [Expanded(child: type!)]),
          ConsoleSectionRow(children: keys),
        ],
      );
    },
  );
}

class _TypeKey extends StatelessWidget {
  final String label;
  final VoidCallback? onPressed;
  const _TypeKey({required this.label, required this.onPressed});

  @override
  Widget build(BuildContext context) => ConsoleKey(
    section: true,
    label: label,
    semanticLabel: 'Effect type, $label',
    trailing: const Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
    onPressed: onPressed,
  );
}

/// A choice among the knobs, in the same places as a knob: what opens the
/// choices, the name, the value.
class _FxChoice extends StatelessWidget {
  final String label, text;
  final VoidCallback? onTap;
  const _FxChoice({
    required this.label,
    required this.text,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final compact = _onPhone(MediaQuery.sizeOf(context));
    return Semantics(
      container: true,
      button: true,
      excludeSemantics: true,
      enabled: onTap != null,
      onTap: onTap,
      label: '$label, $text',
      child: Opacity(
        opacity: onTap == null ? .45 : 1,
        child: InkWell(
          onTap: onTap,
          child: Column(
            children: [
              SizedBox.square(
                dimension: _knobSize(compact),
                child: Icon(
                  Icons.arrow_drop_down_circle_outlined,
                  size: AppDesign.touchTarget,
                  color: palette.textSecondary,
                ),
              ),
              _KnobText(label: label, text: text, compact: compact),
            ],
          ),
        ),
      ),
    );
  }
}

/// What the mixer only tells, among the knobs.
class _FxValue extends StatelessWidget {
  final String label, text;
  const _FxValue({required this.label, required this.text});

  @override
  Widget build(BuildContext context) {
    final compact = _onPhone(MediaQuery.sizeOf(context));
    return MergeSemantics(
      child: Column(
        children: [
          SizedBox(height: _knobSize(compact)),
          _KnobText(label: label, text: text, compact: compact),
        ],
      ),
    );
  }
}

bool _onPhone(Size size) =>
    size.width < AppDesign.phoneBreakpoint || AppDesign.landscapePhone(size);

double _knobSize(bool compact) => compact ? 66 : 88;

class _KnobText extends StatelessWidget {
  final String label, text;
  final bool compact;
  const _KnobText({
    required this.label,
    required this.text,
    required this.compact,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        SizedBox(height: compact ? 2 : AppDesign.spaceSm),
        Text(
          label,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          textAlign: TextAlign.center,
          style: AppDesign.text(
            size: AppDesign.caption,
            color: palette.mutedText,
          ),
        ),
        SizedBox(height: compact ? 1 : AppDesign.spaceXs),
        ConsoleShrink(child: Text(
          text,
          textAlign: TextAlign.center,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: AppDesign.text(
            size: AppDesign.smallLabel,
            weight: FontWeight.w600,
            color: palette.text,
          ),
        )),
      ],
    );
  }
}

class _FxToggle extends StatelessWidget {
  final String label;
  final bool active;
  final Color? activeColor;
  final VoidCallback? onTap;
  const _FxToggle({
    required this.label,
    required this.active,
    required this.onTap,
    this.activeColor,
  });
  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return ConsoleKey(
      section: true,
      onPressed: onTap,
      on: active,
      onColor: activeColor ?? palette.processingPurple,
      horizontalPadding: AppDesign.spaceSm,
      label: label,
    );
  }
}

class _KnobLayout extends StatelessWidget {
  final List<Widget> children;
  const _KnobLayout({required this.children});
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      if (children.isEmpty) return const SizedBox.shrink();
      final compact =
          bounds.maxWidth < _compactBankWidth ||
          AppDesign.landscapePhone(MediaQuery.sizeOf(context));
      final scale = MediaQuery.textScalerOf(context).scale(13) / 13;
      final minWidth = (compact ? 82.0 : 132.0) * math.max(1.0, scale);
      final capacity = math.max(1, (bounds.maxWidth / minWidth).floor());
      final rows = (children.length / capacity).ceil();
      final columns = (children.length / rows).ceil();
      final cellWidth = bounds.maxWidth / columns;
      // Balance the last few rows so a lone knob never needs a new row.
      final layout = <Widget>[];
      var next = 0;
      for (var remaining = rows; remaining > 0; remaining--) {
        final count = ((children.length - next) / remaining).ceil();
        if (layout.isNotEmpty) layout.add(SizedBox(height: compact ? 8 : 12));
        layout.add(
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              for (var i = 0; i < count; i++)
                SizedBox(
                  width: cellWidth,
                  child: Center(child: children[next + i]),
                ),
            ],
          ),
        );
        next += count;
      }
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
        child: Column(mainAxisSize: MainAxisSize.min, children: layout),
      );
    },
  );
}

double? _resetFraction(double min, double max, {Object? nativeDefault}) {
  final reset = numericResetValue(min, max, nativeDefault: nativeDefault);
  return reset == null || max <= min ? null : (reset - min) / (max - min);
}

class _FxRotary extends StatefulWidget {
  final String label;
  final String text;
  final double fraction;
  final double increment;
  final double? resetFraction;
  final bool enabled;
  final ValueChanged<double>? onChange;
  final bool bindGesture;
  final VoidCallback? onTap;
  const _FxRotary({
    super.key,
    required this.label,
    required this.text,
    required this.fraction,
    this.increment = 0.01,
    this.resetFraction,
    required this.enabled,
    this.bindGesture = false,
    this.onChange,
    this.onTap,
  });
  @override
  State<_FxRotary> createState() => _FxRotaryState();
}

class _FxRotaryState extends State<_FxRotary> {
  double? _drag;
  // Bound gestures keep the edit captured at drag start.
  ValueChanged<double>? _change;
  // Native FX edits can be acknowledged transactions. Preview the whole
  // gesture locally and submit a single value against the original control.
  void _finishDrag() {
    final value = _drag;
    final change = _change ?? widget.onChange;
    final bound = _change != null;
    setState(() {
      _drag = null;
      _change = null;
    });
    if ((bound || widget.enabled) &&
        value != null &&
        value != widget.fraction) {
      change?.call(value);
    }
  }

  void _cancelDrag() => setState(() {
    _drag = null;
    _change = null;
  });

  @override
  void didUpdateWidget(_FxRotary oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_change == null && (!widget.enabled || widget.onChange == null)) {
      _drag = null;
    }
  }

  void _step(double delta) =>
      widget.onChange?.call((widget.fraction + delta).clamp(0, 1));

  void _reset() {
    widget.onTap?.call();
    widget.onChange!(widget.resetFraction!);
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final adjustable = widget.enabled && widget.onChange != null;
    final canReset = adjustable && widget.resetFraction != null;
    final compact = _onPhone(MediaQuery.sizeOf(context));
    return Semantics(
      container: true,
      excludeSemantics: true,
      onTap: widget.enabled ? widget.onTap : null,
      button: !adjustable && widget.enabled && widget.onTap != null,
      slider: adjustable,
      enabled: widget.enabled,
      label: '${widget.label}, ${widget.text}',
      customSemanticsActions: canReset
          ? {const CustomSemanticsAction(label: 'Reset to default'): _reset}
          : null,
      value: '${(widget.fraction * 100).round()}%',
      increasedValue: adjustable
          ? '${((widget.fraction + widget.increment).clamp(0, 1) * 100).round()}%'
          : null,
      decreasedValue: adjustable
          ? '${((widget.fraction - widget.increment).clamp(0, 1) * 100).round()}%'
          : null,
      onIncrease: adjustable ? () => _step(widget.increment) : null,
      onDecrease: adjustable ? () => _step(-widget.increment) : null,
      child: Opacity(
        opacity: widget.enabled ? 1 : .45,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.enabled ? widget.onTap : null,
          onDoubleTap: canReset ? _reset : null,
          child: ConsoleDragArea(
            axis: Axis.vertical,
            onStart: adjustable
                ? (_) {
                    _drag = widget.fraction;
                    _change = widget.bindGesture ? widget.onChange : null;
                    widget.onTap?.call();
                  }
                : null,
            onUpdate: adjustable
                ? (details) {
                    final value = _drag;
                    if (value == null) return;
                    setState(
                      () => _drag = (value - details.delta.dy / 160).clamp(0, 1),
                    );
                  }
                : null,
            onEnd: adjustable ? (_) => _finishDrag() : null,
            onCancel: adjustable ? _cancelDrag : null,
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                CustomPaint(
                  size: Size.square(_knobSize(compact)),
                  painter: _FxKnobPainter(_drag ?? widget.fraction, palette),
                ),
                _KnobText(
                  label: widget.label,
                  text: _drag == null
                      ? widget.text
                      : '${(_drag! * 100).round()}%',
                  compact: compact,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _FxKnobPainter extends CustomPainter {
  final double fraction;
  final ConsolePalette palette;
  const _FxKnobPainter(this.fraction, this.palette);
  @override
  void paint(Canvas canvas, Size size) {
    final center = size.center(Offset.zero);
    final radius = size.shortestSide * .39;
    final rect = Rect.fromCircle(center: center, radius: radius);
    final arc = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 5
      ..strokeCap = StrokeCap.round
      ..color = palette.groove(palette.lineCtl);
    const start = math.pi * .75;
    const sweep = math.pi * 1.5;
    canvas.drawArc(rect, start, sweep, false, arc);
    arc
      ..color = palette.processingPurple
      ..strokeWidth -= palette.grooveEdge;
    canvas.drawArc(rect, start, sweep * fraction, false, arc);
    canvas.drawCircle(center, radius - 9, Paint()..color = palette.well);
    canvas.drawCircle(
      center,
      radius - 9,
      Paint()
        ..color = palette.control
        ..style = PaintingStyle.stroke
        ..strokeWidth = 3,
    );
    final angle = start + sweep * fraction;
    final needle = Offset(math.cos(angle), math.sin(angle));
    canvas.drawLine(
      center + needle * 7,
      center + needle * (radius - 14),
      Paint()
        ..color = palette.textSecondary
        ..strokeWidth = 2.5
        ..strokeCap = StrokeCap.round,
    );
  }

  @override
  bool shouldRepaint(_FxKnobPainter oldDelegate) =>
      oldDelegate.fraction != fraction || oldDelegate.palette != palette;
}
