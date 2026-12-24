// Effects: a key for each slot, and the open effect with its settings below.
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

/// The least a setting gets where several stand side by side.
const _settingWidth = 300.0;

/// The least width of a slot key in one row, and in two.
const _slotKeyWidth = 84.0;
const _slotKeyNarrow = 72.0;

/// The least height of the open effect. Below it the page scrolls.
const _leastEffect = AppDesign.touchTarget * 6;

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
            if (targets.isEmpty) {
              return const ConsoleStatus(label: 'No effects on this mixer');
            }
            // Types the value of the control in use.
            void typeValue() {
              if (selected == null || _focusedId == null) return;
              _selectedReadout(context, selected).onEdit?.call();
            }

            // What one effect has keeps its place for the others.
            final frame = _FxFrame(
              switches:
                  store.stateControlsSupported ||
                  targets.any(
                    (t) =>
                        t.slot?.effect != null ||
                        _headSwitch(t.controls) != null,
                  ),
              levels: store.slots.any((s) => s.processorMeters.isNotEmpty),
              contentKey: ValueKey((selected?.key, selected?.slot?.type)),
            );
            Widget detail(double height) => switch (selected) {
              _FxTarget(:final slot?) => _SlotDetail(
                store: store,
                slot: slot,
                frame: frame,
                height: height,
                onFocus: focusOn,
                onType: typeValue,
              ),
              final target? => _NativeFxDetail(
                store: store,
                controls: target.controls,
                frame: frame,
                height: height,
                onFocus: focusOn,
              ),
              null => const SizedBox.shrink(),
            };
            final keys = _FxKeys(
              store: store,
              targets: targets,
              selected: selected,
              onSelect: (target) {
                setState(() => _selection = target.key);
                _focusedId = null;
                _focusedTarget = null;
                if (target.slot case final slot?) {
                  store.selectSlot(slot.slot);
                }
              },
            );
            return ValueEntry(
              type: typeValue,
              child: LayoutBuilder(
                builder: (context, bounds) {
                  final height = bounds.maxHeight - 2 * AppDesign.spaceMd;
                  if (targets.length > 1 &&
                      AppDesign.landscapePhone(MediaQuery.sizeOf(context))) {
                    return Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                      ),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        spacing: AppDesign.spaceSm,
                        children: [
                          SizedBox(
                            width: AppDesign.touchTarget * 3.5,
                            height: bounds.maxHeight,
                            child: keys.column(context, height),
                          ),
                          Expanded(
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                vertical: AppDesign.spaceMd,
                              ),
                              child: detail(math.max(0, height)),
                            ),
                          ),
                        ],
                      ),
                    );
                  }
                  final width = math.max(
                    0.0,
                    bounds.maxWidth - 2 * AppDesign.spaceMd,
                  );
                  final rows = keys.rows(context, width);
                  return SingleChildScrollView(
                    padding: const EdgeInsets.all(AppDesign.spaceMd),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceMd,
                      children: [
                        SizedBox(height: rows.height, child: rows.child),
                        detail(
                          math.max(
                            _leastEffect,
                            height - rows.height - AppDesign.spaceMd,
                          ),
                        ),
                      ],
                    ),
                  );
                },
              ),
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

/// The switch of an effect the mixer describes itself.
DestinationControlVm? _headSwitch(List<DestinationControlVm> controls) =>
    controls
        .where((c) => c.isSwitch && !c.isMute && !c.readOnly)
        .firstOrNull;

/// A key for each effect, always in the same place.
class _FxKeys {
  final FxStore store;
  final List<_FxTarget> targets;
  final _FxTarget? selected;
  final ValueChanged<_FxTarget> onSelect;
  const _FxKeys({
    required this.store,
    required this.targets,
    required this.selected,
    required this.onSelect,
  });

  static const _gap = AppDesign.spaceSm;

  bool get _metered => targets.any((t) => t.slot?.meter != null);

  double _height(BuildContext context) {
    final scale = MediaQuery.textScalerOf(context);
    return 2 * AppDesign.spaceSm +
        scale.scale(AppDesign.smallLabel) * AppDesign.fullHeight +
        AppDesign.spaceXs +
        2 * scale.scale(AppDesign.controlLabel) * AppDesign.textHeight +
        (_metered ? AppDesign.spaceSm + _FxMeter.heightOf(_keyBar) : 0);
  }

  /// In one row or two. Only where even two are too long, they scroll.
  ({double height, Widget child}) rows(BuildContext context, double width) {
    final large = MediaQuery.textScalerOf(context).scale(10) / 10;
    bool fits(int columns, double least) =>
        columns * (least * large + _gap) - _gap <= width;
    final one = fits(targets.length, _slotKeyWidth);
    final columns = one ? targets.length : (targets.length / 2).ceil();
    final scrolls = !one && !fits(columns, _slotKeyNarrow);
    final key = scrolls
        ? _slotKeyWidth * large
        : (width - _gap * (columns - 1)) / columns;
    final height = _height(context);
    final size = _sharedSize(context, key);
    final grid = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: _gap,
      children: [
        for (var from = 0; from < targets.length; from += columns)
          Row(
            mainAxisSize: MainAxisSize.min,
            spacing: _gap,
            children: [
              for (final target in targets.skip(from).take(columns))
                SizedBox(
                  width: key,
                  height: height,
                  child: _key(target, size),
                ),
            ],
          ),
      ],
    );
    final lines = (targets.length / columns).ceil();
    return (
      height: lines * (height + _gap) - _gap,
      child: scrolls
          ? SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: grid,
            )
          : grid,
    );
  }

  /// Under each other, for a phone on its side.
  Widget column(BuildContext context, double height) {
    final key = math.max(
      _height(context),
      (height - _gap * (targets.length - 1)) / targets.length,
    );
    final size = _sharedSize(context, AppDesign.touchTarget * 3.5);
    return SingleChildScrollView(
      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: _gap,
        children: [
          for (final target in targets)
            SizedBox(height: key, child: _key(target, size)),
        ],
      ),
    );
  }

  Widget _key(_FxTarget target, double size) => _FxKey(
    store: store,
    target: target,
    selected: target == selected,
    size: size,
    onSelect: () => onSelect(target),
  );

  /// One size for all names. Only a very long one is smaller.
  double _sharedSize(BuildContext context, double key) => math.max(
    AppDesign.smallLabel,
    targets.fold(
      AppDesign.controlLabel,
      (size, target) => math.min(
        size,
        _FxKey.nameSize(
          context,
          _FxKey.typeOf(store, target),
          key - 2 * AppDesign.spaceSm,
          AppDesign.controlLabel,
        ),
      ),
    ),
  );
}

/// The number of a slot, the name of its effect and what comes back from it.
class _FxKey extends StatelessWidget {
  final FxStore store;
  final _FxTarget target;
  final bool selected;

  /// Of the name, where it fits.
  final double size;
  final VoidCallback onSelect;
  const _FxKey({
    required this.store,
    required this.target,
    required this.selected,
    required this.size,
    required this.onSelect,
  });

  static String typeOf(FxStore store, _FxTarget target) {
    final control = target.controls.firstOrNull;
    return switch (target.slot) {
      final slot? => store.typeLabel(slot.type),
      null => control!.targetName ?? control.targetLabel,
    };
  }

  static TextStyle _style(double size) => AppDesign.text(
    size: size,
    height: AppDesign.textHeight,
    weight: FontWeight.w600,
  );

  /// The largest size up to [most] at which [name] fits on two lines.
  static double nameSize(
    BuildContext context,
    String name,
    double width,
    double most,
  ) {
    var size = most;
    while (size > AppDesign.microText &&
        consoleTextHeight(context, name, _style(size), width, lines: 2) ==
            null) {
      size--;
    }
    return size;
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final slot = target.slot;
    final title = slot?.name ?? target.controls.first.targetLabel;
    final type = typeOf(store, target);
    final status = slot != null
        ? !store.stateControlsSupported
              ? slot.effect?.on == false
                    ? 'Bypassed'
                    : slot.mode?.valueLabel ?? ''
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
    // Only what is out of the sound is worth a word on the key.
    final out = switch (status) {
      'Bypassed' => slot!.bypass ? 'Bypass' : 'Off',
      'Off' || 'Muted' => status,
      _ => '',
    };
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
      child: _KeySurface(
        selected: selected,
        onTap: onSelect,
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceSm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SizedBox(
                height:
                    MediaQuery.textScalerOf(
                      context,
                    ).scale(AppDesign.smallLabel) *
                    AppDesign.fullHeight,
                child: Row(
                  spacing: AppDesign.spaceXs,
                  children: [
                    Expanded(
                      child: ConsoleShrink(
                        child: ConsoleText(
                          // The name below is enough when it is the same.
                          title == type ? '' : title,
                          role: ConsoleTextRole.smallLabel,
                          tone: ConsoleTextTone.muted,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
                    if (out.isNotEmpty)
                      Text(
                        out,
                        maxLines: 1,
                        style: consoleTextStyle(
                          context,
                          ConsoleTextRole.minor,
                        ).copyWith(color: palette.warningInk),
                      ),
                  ],
                ),
              ),
              const SizedBox(height: AppDesign.spaceXs),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, box) => Align(
                    alignment: Alignment.topLeft,
                    child: Text(
                      type,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: _style(
                        nameSize(context, type, box.maxWidth, size),
                      ).copyWith(color: palette.text),
                    ),
                  ),
                ),
              ),
              if (slot?.meter case final meter?) ...[
                const SizedBox(height: AppDesign.spaceSm),
                SizedBox(
                  height: _FxMeter.heightOf(_keyBar),
                  child: _FxMeter(
                    label: slot!.ret.isEmpty ? 'Return' : slot.ret,
                    meter: meter,
                    bar: _keyBar,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// As tall as its place, unlike the surface of a panel.
class _KeySurface extends StatelessWidget {
  final bool selected;
  final VoidCallback onTap;
  final Widget child;
  const _KeySurface({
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
        // The key has room around its text and its meter, so only the ink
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

/// The height of one level bar, on a slot key and in the open effect.
const _keyBar = 4.0;
const _levelBar = 6.0;

class _FxMeter extends StatelessWidget {
  const _FxMeter({required this.label, required this.meter, required this.bar});
  final String label;
  final ValueListenable<OutputMeterVm> meter;

  /// The height of one side.
  final double bar;

  static const _gap = 2.0;

  /// Of both sides. One alone stands in the middle.
  static double heightOf(double bar) => 2 * bar + _gap;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return RepaintBoundary(child: ValueListenableBuilder<OutputMeterVm>(
      valueListenable: meter,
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
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final (i, level) in levels.indexed) ...[
                if (i > 0) const SizedBox(height: _gap),
                // This is a signal level. A progress bar's semantics
                // accept only a number or percentage, never dBFS.
                Semantics(
                  container: true,
                  excludeSemantics: true,
                  label: stereo ? '$label ${i == 0 ? "left" : "right"}' : label,
                  value: sample.available ? '${db(level)} dBFS' : 'No level',
                  child: LinearProgressIndicator(
                    value: _meterFraction(level),
                    minHeight: bar,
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

/// What goes into the effect and what comes out. The key of the slot shows what
/// returns to the mix.
class _FxLevels extends StatelessWidget {
  const _FxLevels(this.slot);
  final FxSlotVm slot;

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceLg,
    children: [
      for (final MapEntry(key: tap, value: meter)
          in slot.processorMeters.entries)
        Expanded(
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              // The meter tells it.
              ExcludeSemantics(
                child: ConsoleText(
                  _name(tap),
                  role: ConsoleTextRole.smallLabel,
                  tone: ConsoleTextTone.muted,
                ),
              ),
              Expanded(
                child: SizedBox(
                  height: _FxMeter.heightOf(_levelBar),
                  child: _FxMeter(
                    label: '${slot.name} ${_name(tap)}',
                    meter: meter,
                    bar: _levelBar,
                  ),
                ),
              ),
            ],
          ),
        ),
    ],
  );

  static String _name(FxMeterTap tap) => switch (tap) {
    FxMeterTap.input => 'In',
    FxMeterTap.output => 'Out',
  };
}

/// What every effect of a mixer keeps a place for, so that nothing moves from
/// one to the next.
class _FxFrame {
  final bool switches, levels;

  /// Of the open effect. Another one starts at its first setting.
  final Key contentKey;
  const _FxFrame({
    required this.switches,
    required this.levels,
    required this.contentKey,
  });
}

/// The open effect: its name, switch and menu in one row, and its settings
/// below. It is as tall for a few settings as for many.
class _FxSurface extends StatelessWidget {
  final _FxFrame frame;
  final double height;

  /// A key that opens the effects, or only the name.
  final Widget name;
  final Widget? power;
  final List<ConsoleMoreAction> more;
  final Widget? levels;

  /// Stays above the settings, such as the choice of a side.
  final Widget? side;
  final List<Widget> settings;
  const _FxSurface({
    required this.frame,
    required this.height,
    required this.name,
    this.power,
    this.more = const [],
    this.levels,
    this.side,
    required this.settings,
  });

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      SizedBox(
        height: height,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(
                AppDesign.spaceMd,
                AppDesign.spaceXs,
                AppDesign.spaceXs,
                0,
              ),
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  minHeight: ConsolePageRow.height,
                ),
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Expanded(child: name),
                    if (frame.switches)
                      SizedBox(
                        width: AppDesign.toggleWidth,
                        child: power == null ? null : Center(child: power),
                      ),
                    SizedBox(
                      width: AppDesign.touchTarget,
                      child: ConsoleMoreKey(actions: more),
                    ),
                  ],
                ),
              ),
            ),
            if (frame.levels)
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                child: SizedBox(
                  height:
                      MediaQuery.textScalerOf(
                            context,
                          ).scale(AppDesign.smallLabel) *
                          AppDesign.fullHeight +
                      AppDesign.spaceSm,
                  child: levels,
                ),
              ),
            if (side case final side?)
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                child: side,
              ),
            Expanded(
              child: ConsoleMoreBelow(
                surface: ConsolePalette.of(context).well,
                child: SingleChildScrollView(
                  key: frame.contentKey,
                  primary: false,
                  padding: AppDesign.panelPadding,
                  child: _FxSettings(children: settings),
                ),
              ),
            ),
          ],
        ),
      ),
    ],
  );
}

/// The name of an effect that cannot be changed.
class _FxName extends StatelessWidget {
  final String name;
  const _FxName(this.name);

  @override
  Widget build(BuildContext context) => Semantics(
    header: true,
    child: ConsoleText(
      name,
      role: ConsoleTextRole.dialogTitle,
      weight: FontWeight.w500,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    ),
  );
}

/// The name of an effect as the key that opens the others.
class _FxNameKey extends StatelessWidget {
  final String name;
  final VoidCallback? onTap;
  const _FxNameKey({required this.name, required this.onTap});

  @override
  Widget build(BuildContext context) => ConsoleKey(
    expand: true,
    label: name,
    semanticLabel: 'Effect type, $name',
    glyph: ConsoleSelectFace(name),
    onPressed: onTap,
  );
}

/// Settings under each other, all with the same height. A wide page has more
/// than one column.
class _FxSettings extends StatelessWidget {
  final List<Widget> children;
  const _FxSettings({required this.children});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const gap = AppDesign.spaceXl;
      final large = MediaQuery.textScalerOf(context).scale(10) / 10;
      final columns = math.max(
        1,
        ((box.maxWidth + gap) / (_settingWidth * large + gap)).floor(),
      );
      final height = math.max(
        AppDesign.controlHeight,
        ConsoleSlider.rowHeight(context),
      );
      return Column(
        mainAxisSize: MainAxisSize.min,
        spacing: AppDesign.spaceXs,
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
                            child: Align(heightFactor: 1, child: children[i]),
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

/// A setting with a key at its right end, such as the tap of a delay time.
class _WithTap extends StatelessWidget {
  final Widget child;
  final Widget tap;
  const _WithTap({required this.child, required this.tap});

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceMd,
    children: [Expanded(child: child), tap],
  );
}

class _NativeFxDetail extends StatelessWidget {
  final FxStore store;
  final List<DestinationControlVm> controls;
  final _FxFrame frame;
  final double height;
  final ValueChanged<String> onFocus;
  const _NativeFxDetail({
    required this.store,
    required this.controls,
    required this.frame,
    required this.height,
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
    final selector = controls
        .where((control) => control.id == 'algorithm')
        .firstOrNull;
    final chooses = selector != null && !selector.readOnly;
    final presets =
        selector != null && controls.any((control) => control.preset);
    final power = _headSwitch(controls);
    final taps = controls.where((control) => control.canTapTempo).length;
    bool binary(DestinationControlVm control) =>
        !control.readOnly && !control.numeric && control.choices.length == 2;
    String name(DestinationControlVm control) =>
        '${control.label}'
        '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}';
    ValueChanged<bool>? turn(DestinationControlVm control) =>
        store.destinationControlIsCurrent(control)
        ? (on) => _report(
            context,
            store.setDestinationControl(
              control,
              on ? control.choices.last.value : control.choices.first.value,
            ),
          )
        : null;
    bool isOn(DestinationControlVm control) =>
        control.value == control.choices.last.value;

    Widget state(DestinationControlVm control) => Tooltip(
      message: control.description,
      child: control.isOffOn
          ? ConsoleSwitchRow(
              label: name(control),
              value: isOn(control),
              onChanged: turn(control),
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
    );
    Widget value(DestinationControlVm control) =>
        control.readOnly || !control.numeric && control.choices.isEmpty
        ? ConsoleReadoutRow(
            label: control.label,
            value: control.valueLabel ?? '–',
          )
        : control.choices.isNotEmpty
        ? Builder(
            builder: (anchor) => ConsoleChoiceRow(
              label: name(control),
              value: control.valueLabel ?? '–',
              onTap: store.destinationControlIsCurrent(control)
                  ? () => _choose(anchor, control)
                  : null,
            ),
          )
        : _parameter(context, control, name(control));
    Widget tapped(DestinationControlVm control) => _WithTap(
      tap: Tooltip(
        message: 'Tap tempo for ${control.destinationName}',
        child: ConsoleKey(
          label: 'Tap',
          semanticLabel: taps == 1 ? 'Tap tempo' : 'Tap ${control.label}',
          onPressed: store.destinationControlIsCurrent(control)
              ? () => _report(context, store.tapDestinationControl(control))
              : null,
        ),
      ),
      child: value(control),
    );
    final rest = [
      for (final control in controls)
        if (control != selector && control != power) control,
    ];
    return _FxSurface(
      frame: frame,
      height: height,
      name: chooses
          ? Builder(
              builder: (anchor) => _FxNameKey(
                name: selector.valueLabel ?? 'Choose effect',
                onTap: store.destinationControlIsCurrent(selector)
                    ? () => _choose(anchor, selector)
                    : null,
              ),
            )
          : _FxName(controls.first.targetName ?? controls.first.targetLabel),
      power: power == null
          ? null
          : Tooltip(
              message: power.description,
              child: ConsoleSwitch(
                label: name(power),
                value: isOn(power),
                onChanged: turn(power),
              ),
            ),
      more: [if (presets) ...fxPresetActions(store, selector.target)],
      settings: [
        for (final control in rest)
          if (binary(control)) state(control),
        for (final control in rest)
          if (!binary(control))
            control.canTapTempo ? tapped(control) : value(control),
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

class _SlotDetail extends StatelessWidget {
  final FxStore store;
  final FxSlotVm slot;
  final _FxFrame frame;
  final double height;
  final ValueChanged<String> onFocus;

  /// Opens the value of the focused control.
  final VoidCallback onType;
  const _SlotDetail({
    required this.store,
    required this.slot,
    required this.frame,
    required this.height,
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
    if (next == null || !store.destinationControlIsCurrent(mode)) {
      InlineFeedbackScope.show(context, 'Not possible now');
      return;
    }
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

  Future<void> _tap(BuildContext context) async {
    final id = store.tapTarget;
    if (id != null) onFocus(id);
    final error = await store.tap();
    if (context.mounted && error != null) {
      InlineFeedbackScope.show(context, error);
    }
  }

  Widget? _power(BuildContext context) {
    if (slot.effect case final effect?) {
      final on = effect.on;
      return Tooltip(
        message: effect.inserts ?? '',
        child: ConsoleReasonTap(
          reason: effect.reason,
          child: ConsoleSwitch(
            label: '${slot.name} state${on == null ? ', unknown' : ''}',
            value: on ?? false,
            onChanged: effect.reason == null && on != null
                ? (on) => _reportFxEdit(context, () => effect.set(on))
                : null,
          ),
        ),
      );
    }
    return store.stateControlsSupported
        ? ConsoleSwitch(
            label: '${slot.name} on',
            value: slot.on,
            onChanged: store.setOn,
          )
        : null;
  }

  @override
  Widget build(BuildContext context) {
    final knobs = store.knobs;
    final banks = store.banks;
    final mode = slot.mode;
    final next = mode == null || mode.readOnly || mode.choices.length != 2
        ? null
        : mode.choices.where((c) => c.value != mode.value).singleOrNull;
    final tapId = store.tapVisible ? store.tapTarget : null;
    Widget tapKey() => ConsoleKey(
      label: store.tapLabel,
      onPressed: () => _tap(context),
    );
    Widget setting(FxKnobVm knob) {
      final row = _MixerName(
        name: knob.nativeLabel,
        child: knob.choices.isNotEmpty
            ? ConsoleChoiceRow(
                label: knob.label,
                value: knob.text,
                onTap: knob.enabled
                    ? () {
                        onFocus(knob.id);
                        onType();
                      }
                    : null,
              )
            : _parameter(context, knob),
      );
      return knob.id == tapId ? _WithTap(tap: tapKey(), child: row) : row;
    }

    return _FxSurface(
      frame: frame,
      height: height,
      name: store.typeShown
          ? Builder(
              builder: (anchor) => _FxNameKey(
                name: store.typeLabel(slot.type),
                onTap: store.typeOptions.isEmpty
                    ? null
                    : () => _chooseType(anchor),
              ),
            )
          : _FxName(store.typeLabel(slot.type)),
      power: _power(context),
      more: [
        if (slot.presetTarget case final target?)
          ...fxPresetActions(store, target),
        if (mode != null && next != null)
          ConsoleMoreAction(
            'Switch to ${next.label}',
            Icons.swap_horiz,
            (_) => _changeMode(context, mode),
          ),
        if (store.stateControlsSupported)
          ConsoleMoreAction(
            'Bypass ${slot.name}',
            Icons.block,
            (_) => store.setBypass(!slot.bypass),
            on: slot.bypass,
          ),
        if (store.canLinkBanks)
          ConsoleMoreAction(
            'Link ${banks.join('/')}',
            Icons.link,
            (_) => store.toggleBankLink(),
            on: store.banksLinked,
          ),
      ],
      levels: slot.processorMeters.isEmpty ? null : _FxLevels(slot),
      side: banks.isEmpty
          ? null
          : ConsoleChoicesRow<String>(
              label: 'Side',
              options: [for (final bank in banks) (bank, bank)],
              selected: store.bank,
              onSelected: store.selectBank,
            ),
      settings: [
        for (final knob in knobs) setting(knob),
        // The setting it belongs to is on the other side.
        if (store.tapVisible && !knobs.any((knob) => knob.id == tapId))
          tapKey(),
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
