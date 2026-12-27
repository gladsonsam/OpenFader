import 'dart:math' as math;

import 'channel_views.dart';
import 'destination_controls.dart';
import 'mixer_provider_policy.dart';

/// The parametric EQ of an output, from the controls of that one output. Null
/// when the mixer does not tell enough to draw it.
({ChannelEqVm eq, List<double> response})? outputEq(
  Iterable<DestinationControlVm> controls,
  MixerProviderPolicy policy,
) {
  final rows = {
    for (final control in controls)
      if (control.surface == 'output_peq') control.id: control,
  };
  double? number(String id) => rows[id]?.value;
  final on = number('eq_on');
  if (on == null || policy.fixedOutputEqShape == null) return null;
  final bands = <EqBandVm>[];
  for (var b = 1; on != 0 && rows.containsKey('eq${b}_freq'); b++) {
    final shape = rows.containsKey('eq${b}_type')
        ? EqFilterShape.fromValue(
            policy.eqPresentationType(number('eq${b}_type')?.toInt()))
        : policy.fixedOutputEqShape;
    final f = number('eq${b}_freq');
    final g = number('eq${b}_gain');
    final q = number('eq${b}_q');
    if (shape?.hasResponseModel(
                cutModel: policy.cutModel, bellModel: policy.bellModel) !=
            true ||
        f == null ||
        f <= 0 ||
        g == null ||
        q == null ||
        q <= 0) {
      return null;
    }
    bands.add(EqBandVm(
        band: b,
        name: '',
        on: true,
        f: f,
        g: g,
        q: q,
        type: shape!.value,
        cutModel: policy.cutModel,
        bellModel: policy.bellModel,
        shelfModel: policy.shelfModel,
        shelfUsesQ: policy.shelfUsesQ));
  }
  // The frequency and the order of a pass filter that is on.
  ({double f, int order})? pass(String id) {
    if ((number('${id}_on') ?? 0) == 0) return null;
    final f = number('${id}_freq');
    final slope = rows['${id}_slope'];
    final label = slope?.choices
        .where((choice) => choice.value == slope.value)
        .firstOrNull
        ?.label;
    final db = int.tryParse(label?.split(' ').first ?? '') ?? 12;
    return f == null || f <= 0 ? null : (f: f, order: db ~/ 6);
  }

  final high = pass('hpf'), low = pass('lpf');
  final curve = eqResponseDb(ChannelEqVm(on: on != 0, bands: bands));
  final response = [
    for (var i = 0; i < curve.length; i++)
      () {
        final f = EqGraphGeom.fOfX(EqGraphGeom.w * i / EqGraphGeom.n);
        double cut(double ratio, int order) =>
            -10 * math.log(1 + math.pow(ratio, 2 * order)) / math.ln10;
        var db = curve[i];
        if (high != null) db += cut(high.f / f, high.order);
        if (low != null) db += cut(f / low.f, low.order);
        return db.clamp(-18.0, 18.0);
      }(),
  ];
  return (
    eq: ChannelEqVm(
        on: on != 0 || high != null || low != null,
        hpfOn: high != null,
        hpfF: high?.f ?? 80,
        hpfSlope: (high?.order ?? 2) * 6,
        bands: bands),
    response: response,
  );
}
