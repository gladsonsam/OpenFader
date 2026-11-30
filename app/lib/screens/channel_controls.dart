part of 'channel.dart';

List<double>? _controlRange(ChannelStore store, String leaf) {
  if (parameterChoices(store.paramMetadata(leaf)).isNotEmpty) return null;
  if (!store.supports(leaf) || store.paramNum(leaf)?.isFinite != true) {
    return null;
  }
  return parameterRange(store.paramMetadata(leaf));
}

ChannelFocus _parameterFocus(ChannelStore store, String leaf, String title,
    String label, String Function() text, ValueChanged<double> update) {
  final epoch = store.connectionEpoch;
  final accessEpoch = store.controlAccessEpoch;
  final key = store.stripKey;
  Object sourceContext() {
    final source = store.source;
    return (
      source.sourceA,
      source.sourceB,
      source.selected,
      source.usbReturn,
      source.srcName,
      source.srcGroup
    );
  }

  final target = leaf == 'gain' || leaf == 'phantom' ? sourceContext() : null;
  bool current() =>
      store.connectionEpoch == epoch &&
      store.controlAccessEpoch == accessEpoch &&
      store.stripKey == key &&
      (target == null || sourceContext() == target);
  List<double>? range() => current() ? _controlRange(store, leaf) : null;

  return ChannelFocus(
      title: title,
      label: label,
      valueListenable: store,
      text: () => current() ? text() : 'Reopen control',
      entryText: () =>
          current() ? store.paramNum(leaf)?.toStringAsFixed(1) ?? '' : '',
      min: 0,
      max: 1,
      resolveRange: range,
      apply: (v) {
        final bounds = range();
        if (bounds == null || !v.isFinite) return;
        update(v.clamp(bounds.first, bounds.last));
      });
}

ChannelFocus eqFreqFocus(ChannelStore store, int band) {
  final b = band.clamp(0, store.eq.bands.length);
  return _parameterFocus(
      store,
      b == 0 ? 'eq_hpf_f' : 'eq${b}_f',
      b == 0 ? 'EQ HPF' : 'EQ Band $b',
      'Frequency',
      () => _eqFreqText(store, b),
      (v) => store.setEqParam(b, 'f', v));
}

ChannelFocus _eqGainFocus(ChannelStore store, int band) =>
    _parameterFocus(store, 'eq${band}_g', 'EQ Band $band', 'Gain', () {
      final value = store.eq.bands.where((b) => b.band == band).firstOrNull?.g;
      return value == null ? 'Loading…' : '${value.toStringAsFixed(1)} dB';
    }, (v) => store.setEqParam(band, 'g', v));

ChannelFocus _eqQFocus(ChannelStore store, int band) => _parameterFocus(
    store,
    'eq${band}_q',
    'EQ Band $band',
    'Q',
    () =>
        store.eq.bands
            .where((b) => b.band == band)
            .firstOrNull
            ?.q
            .toStringAsFixed(1) ??
        'Loading…',
    (v) => store.setEqParam(band, 'q', v));

String _dynLiveText(ChannelStore store, DynKind kind, String prop) {
  final value = store.paramNum('${kind.name}_$prop');
  final label =
      parameterValueLabel(store.paramMetadata('${kind.name}_$prop'), value);
  if (label != null) return label;
  for (final choice
      in parameterChoices(store.paramMetadata('${kind.name}_$prop'))) {
    if (value != null && (choice.value - value).abs() < .0001) {
      return choice.label;
    }
  }
  final d = kind == DynKind.gate ? store.gate : store.comp;
  switch (prop) {
    case 'thr':
      return '${d.thr.toStringAsFixed(1)} dB';
    case 'range':
      return '${d.range.toStringAsFixed(0)} dB';
    case 'att':
      return '${d.att.toStringAsFixed(1)} ms';
    case 'hold':
      return '${d.hold.toStringAsFixed(0)} ms';
    case 'rel':
      return '${d.rel.toStringAsFixed(0)} ms';
    case 'ratio':
      return '${d.ratio.toStringAsFixed(1)}:1';
    case 'knee':
      return '${d.knee.toStringAsFixed(1)} dB';
    case 'makeup':
      return '${d.makeup.toStringAsFixed(1)} dB';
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

  if (kind == DynKind.gate) {
    return [
      knob('Threshold', 'thr', d.thr, '${d.thr.toStringAsFixed(1)} dB'),
      knob('Range', 'range', d.range, '${d.range.toStringAsFixed(0)} dB'),
      knob('Attack', 'att', d.att, '${d.att.toStringAsFixed(1)} ms'),
      knob('Hold', 'hold', d.hold, '${d.hold.toStringAsFixed(0)} ms'),
      knob('Release', 'rel', d.rel, '${d.rel.toStringAsFixed(0)} ms'),
    ];
  }
  return [
    knob('Threshold', 'thr', d.thr, '${d.thr.toStringAsFixed(1)} dB'),
    knob('Ratio', 'ratio', d.ratio, '${d.ratio.toStringAsFixed(1)}:1'),
    knob('Attack', 'att', d.att, '${d.att.toStringAsFixed(1)} ms'),
    // Match Gate's Hold slot, leaving Release in the same final position.
    knob('Gain', 'makeup', d.makeup, '${d.makeup.toStringAsFixed(1)} dB'),
    knob('Release', 'rel', d.rel, '${d.rel.toStringAsFixed(0)} ms'),
  ];
}
