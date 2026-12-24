part of 'channel.dart';

class _LinkedEditIcon extends StatelessWidget {
  const _LinkedEditIcon();

  @override
  Widget build(BuildContext context) => Semantics(
      hint: 'Edits the linked pair',
      child: Padding(
          padding: const EdgeInsets.only(left: AppDesign.spaceXs),
          child: Icon(Icons.link,
              size: 18, color: ConsolePalette.of(context).accent)));
}

List<double>? _controlRange(ChannelStore store, String leaf) {
  if (parameterChoices(store.paramMetadata(leaf)).isNotEmpty) return null;
  if (!store.supports(leaf) || store.paramNum(leaf)?.isFinite != true) {
    return null;
  }
  return parameterRange(store.paramMetadata(leaf));
}

/// Captures the strip, connection and access limits; the returned check stays
/// true only while all three are unchanged.
bool Function() _sameStrip(ChannelStore store) {
  final epoch = store.connectionEpoch;
  final accessEpoch = store.controlAccessEpoch;
  final key = store.stripKey;
  return () =>
      store.connectionEpoch == epoch &&
      store.controlAccessEpoch == accessEpoch &&
      store.stripKey == key;
}

// Follows a fresh gain readback for the same routed inputs. The full
// provider revision still belongs to a specific open numeric entry.
Object _sourceContext(ChannelStore store, {bool editing = false}) {
  final source = store.source;
  final scope = store.preampScope;
  return (
    source.sourceA,
    source.sourceB,
    source.selected,
    source.usbReturn,
    source.srcName,
    scope?.source,
    scope?.gainPair,
    scope?.gainMatch.isNotEmpty,
    scope?.linked,
    consumers: scope == null ? null : jsonEncode(scope.consumers),
    editGuard: editing ? scope?.context : null,
  );
}

ChannelFocus _parameterFocus(ChannelStore store, String leaf, String title,
    String label, String Function() text, ValueChanged<double> update,
    {List<ParameterChoice> steps = const [],
    ParameterStep? increment,
    String? fullLabel,
    String? compactLabel}) {
  final sameStrip = _sameStrip(store);
  Object sourceContext({bool editing = false}) =>
      _sourceContext(store, editing: editing);
  final target = leaf == 'gain' || leaf == 'phantom' ? sourceContext() : null;
  final staged = store.inputStageContext(leaf) != null;
  final paired = store.linkedEditContext(leaf)?.paired;
  Object? dynamics() =>
      dynamicsEditContext(leaf, store.paramNum, store.paramBool);
  final processor = dynamics();
  bool current() =>
      sameStrip() &&
      (store.inputStageContext(leaf) != null) == staged &&
      store.linkedEditContext(leaf)?.paired == paired &&
      (processor == null || processor == dynamics()) &&
      (increment == null ||
          parameterStep(store.paramMetadata(leaf)) == increment) &&
      (target == null || sourceContext() == target);
  List<double>? range() {
    if (!current()) return null;
    if (steps.isEmpty) return _controlRange(store, leaf);
    final metadata = store.paramMetadata(leaf);
    if (!store.supports(leaf) ||
        store.paramNum(leaf)?.isFinite != true ||
        !listEquals(steps, parameterChoices(metadata))) {
      return null;
    }
    return parameterRange(metadata);
  }

  double? step(double value) {
    if (increment != null) return increment.resolve(value);
    final index = parameterStepIndex(steps, value);
    return index < 0 ? null : steps[index].value;
  }

  final stepped = increment != null || steps.isNotEmpty;
  return ChannelFocus(
      title: title,
      label: label,
      fullLabel: fullLabel,
      compactLabel: compactLabel,
      matchesTarget: target == null ? null : () => sourceContext() == target,
      valueListenable: leaf.startsWith('eq')
          ? Listenable.merge([store, store.eqChanges])
          : Listenable.merge([store, store.valueChangesOf(leaf)]),
      text: () => current() ? text() : '—',
      editIdentity: () => (
        store.inputStageContext(leaf),
        store.linkedEditContext(leaf),
        store.paramNum(leaf),
        source: target == null ? null : sourceContext(editing: true),
        processor: dynamics(),
      ),
      entryText: () {
        final value = current() ? store.paramNum(leaf) : null;
        if (value == null) return '';
        if (processor != null && leaf.endsWith('_hold')) {
          return _timeAmount(value);
        }
        return steps.isEmpty
            ? _entryNumber(value, increment?.decimals)
            : double.parse(value.toStringAsPrecision(7)).toString();
      },
      min: 0,
      max: 1,
      resolveRange: range,
      resolveChoice: stepped ? step : null,
      choiceError: increment == null
          ? 'Choose a listed value'
          : 'Use ${increment.size.toStringAsFixed(increment.decimals)} steps',
      apply: (v) {
        final bounds = range();
        if (bounds == null || !v.isFinite) return;
        if (!stepped) {
          update(v.clamp(bounds.first, bounds.last));
        } else if (step(v) case final choice?) {
          if (choice >= bounds.first && choice <= bounds.last) update(choice);
        }
      });
}

ChannelFocus eqFreqFocus(ChannelStore store, int band) {
  final b = band.clamp(0, store.eq.bands.length);
  return _parameterFocus(
      store,
      b == 0 ? 'eq_hpf_f' : 'eq${b}_f',
      b == 0 ? 'EQ low cut' : 'Band $b',
      'Frequency',
      () => _eqFreqText(store, b),
      (v) => store.setEqParam(b, 'f', v),
      fullLabel: b == 0 ? 'Low cut frequency' : 'Band $b frequency',
      compactLabel: b == 0 ? 'Low cut' : 'Band $b freq');
}

ChannelFocus _eqGainFocus(ChannelStore store, int band) =>
    _parameterFocus(store, 'eq${band}_g', 'Band $band', 'Gain', () {
      final value = store.eq.bands.where((b) => b.band == band).firstOrNull?.g;
      if (value == null) return '–';
      final db = value.abs() < .005 ? 0.0 : value;
      return '${db.toStringAsFixed((db * 10 - (db * 10).round()).abs() < .0001 ? 1 : 2)} dB';
    }, (v) => store.setEqParam(band, 'g', v), fullLabel: 'Band $band gain', compactLabel: 'Band $band gain');

ChannelFocus _eqQFocus(ChannelStore store, int band) => _parameterFocus(
    store,
    'eq${band}_q',
    'Band $band',
    'Q',
    () =>
        store.eq.bands
            .where((b) => b.band == band)
            .firstOrNull
            ?.q
            .toStringAsFixed(2) ??
        '–',
    (v) => store.setEqParam(band, 'q', v),
    fullLabel: 'Band $band Q',
    compactLabel: 'Band $band Q');

/// A value to type over: with a second decimal where the first one is not
/// what the mixer has.
String _entryNumber(double value, int? decimals) {
  final rough = (value * 10).roundToDouble() / 10;
  final digits =
      decimals ?? (value.abs() >= 100 || (rough - value).abs() < .005 ? 1 : 2);
  final text = value.toStringAsFixed(digits);
  // Rounded to nothing, it has no sign.
  return double.parse(text) == 0 ? 0.0.toStringAsFixed(digits) : text;
}

String _signed(double value) {
  final text = _entryNumber(value, 1);
  return double.parse(text) > 0 ? '+$text' : text;
}

// Sub-millisecond holds include distinct native steps at 0.020 and 0.022.
String _timeAmount(double ms) {
  final digits = ms < 1 ? 3 : ms < 10 ? 2 : ms < 100 ? 1 : 0;
  final text = ms.toStringAsFixed(digits);
  return digits == 0 ? text : text.replaceFirst(RegExp(r'\.?0+$'), '');
}

String _dynLiveText(ChannelStore store, DynKind kind, String prop) {
  final leaf = '${kind.name}_$prop';
  final value = store.paramNum(leaf);
  if (value == null || !value.isFinite) return '–';
  return _dynReadout(prop, value, store.paramMetadata(leaf));
}

String _dynReadout(String prop, double value, Map<String, dynamic>? metadata) {
  final label = parameterValueLabel(metadata, value);
  if (label != null) return label;
  final choices = parameterChoices(metadata);
  final index = parameterStepIndex(choices, value);
  if (index >= 0) return choices[index].label;
  switch (prop) {
    case 'thr':
    case 'makeup':
      return '${value.toStringAsFixed(1)} dB';
    case 'range':
      return '${value.toStringAsFixed(0)} dB';
    case 'att':
      return '${value.toStringAsFixed(1)} ms';
    case 'hold':
      return '${_timeAmount(value)} ms';
    case 'rel':
      return '${value.toStringAsFixed(0)} ms';
    case 'ratio':
      return '${value.toStringAsFixed(1)}:1';
    case 'knee':
      final unit = metadata?['unit'];
      return '${value.toStringAsFixed(1)}${unit is String && unit.isNotEmpty ? ' $unit' : ''}';
    default:
      return '';
  }
}

class _KnobDef {
  final String label;
  final String prop;
  final double value;
  final double min;
  final double max;
  final String text;
  const _KnobDef(
      this.label, this.prop, this.value, this.min, this.max, this.text);
}

List<_KnobDef> _dynKnobs(DynKind kind, ChannelDynVm d) {
  _KnobDef knob(String label, String prop, double value, String text) {
    final range = d.ranges[prop];
    return _KnobDef(
        label, prop, value, range?.first ?? 0, range?.last ?? 1, text);
  }

  final gate = kind == DynKind.gate;
  return [
    knob('Threshold', 'thr', d.thr, '${d.thr.toStringAsFixed(1)} dB'),
    if (gate)
      knob('Range', 'range', d.range, '${d.range.toStringAsFixed(0)} dB')
    else
      knob('Ratio', 'ratio', d.ratio, '${d.ratio.toStringAsFixed(1)}:1'),
    knob('Attack', 'att', d.att, '${d.att.toStringAsFixed(1)} ms'),
    // Comp's Gain takes Gate's Hold slot, keeping Release last.
    if (gate)
      knob('Hold', 'hold', d.hold, '${_timeAmount(d.hold)} ms')
    else
      knob('Gain', 'makeup', d.makeup, '${d.makeup.toStringAsFixed(1)} dB'),
    knob('Release', 'rel', d.rel, '${d.rel.toStringAsFixed(0)} ms'),
  ];
}
