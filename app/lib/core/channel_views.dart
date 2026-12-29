// Channel DSP view-models (EQ, dynamics, sends, source).
//
// Pure Dart: no Flutter, no Area A store. This file never imports
// lib/core/store.

import 'dart:math' as math;
import 'dart:typed_data' show Float32List;
import 'destination_controls.dart';

/// Finite engineering-unit limits advertised by the active driver.
List<double>? parameterRange(Map<String, dynamic>? metadata) {
  final min = metadata?['min'];
  final max = metadata?['max'];
  if (min is! num ||
      max is! num ||
      !min.isFinite ||
      !max.isFinite ||
      min >= max) {
    return null;
  }
  return [min.toDouble(), max.toDouble()];
}

typedef ParameterChoice = ({double value, String label});

/// Resolve a nonuniform native grid. Each successive run begins where the
/// preceding run ended. Require the whole descriptor to cover the range.
double? parameterDetent(Map<String, dynamic>? metadata, double value) {
  if (!value.isFinite) return null;
  if (metadata == null || !metadata.containsKey('detents')) return value;
  final runs = metadata['detents'];
  final range = parameterRange(metadata);
  if (range == null || runs is! List || runs.isEmpty ||
      value < range.first || value > range.last) {
    return null;
  }
  var start = range.first;
  double? result;
  for (final run in runs) {
    if (run is! Map) return null;
    final end = run['end'], count = run['intervals'];
    if (end is! num || !end.isFinite || end <= start || end > range.last ||
        count is! int || count <= 0 || count > 65535) {
      return null;
    }
    final step = (end - start) / count;
    if (!step.isFinite || step <= 0) return null;
    if (result == null && value <= end) {
      final index = ((value - start) / step).round();
      result = index == count ? end.toDouble() : start + index * step;
    }
    start = end.toDouble();
  }
  return start == range.last ? result : null;
}

/// Move to the neighbouring native detent, including across a run boundary.
/// A missing or incomplete grid never supplies a made-up increment.
double? adjacentParameterDetent(
    Map<String, dynamic>? metadata, double value, bool increase) {
  final runs = metadata?['detents'];
  final current = parameterDetent(metadata, value);
  if (runs is! List || current == null) return null;
  var start = parameterRange(metadata)!.first;
  for (final run in runs) {
    final end = (run['end'] as num).toDouble();
    if (increase ? current < end : current <= end) {
      final count = run['intervals'] as int;
      final step = (end - start) / count;
      final index = ((current - start) / step).round() + (increase ? 1 : -1);
      if (index <= 0) return start;
      return index >= count ? end : start + index * step;
    }
    start = end;
  }
  return current;
}

/// Native control positions in ascending engineering units. The driver
/// owns the interval count and the encoding on the wire.
class ParameterGrid {
  final double min, max;
  final int intervals;
  final bool logarithmic;

  /// The mixer takes any value. The steps are those of a common change, and
  /// each input keeps its place between them.
  final bool free;
  const ParameterGrid._(this.min, this.max, this.intervals, this.logarithmic, {this.free = false});

  /// What a threshold has when several inputs move together.
  static ParameterGrid? forGroup(Map<String, dynamic>? metadata) {
    final step = metadata?['group_step'];
    if (step is! num) return fromMetadata(metadata);
    final range = parameterRange(metadata);
    if (range == null || step <= 0) return null;
    final intervals = ((range.last - range.first) / step).round();
    return intervals <= 0 ? null : ParameterGrid._(range.first, range.last, intervals, false, free: true);
  }

  static ParameterGrid? fromMetadata(Map<String, dynamic>? metadata) {
    final grid = metadata?['grid'];
    final range = parameterRange(metadata);
    if (grid is! Map || range == null) return null;
    final intervals = grid['intervals'];
    final log = grid['log'];
    if (intervals is! int ||
        intervals <= 0 ||
        log is! bool ||
        (log && range.first <= 0)) {
      return null;
    }
    return ParameterGrid._(range.first, range.last, intervals, log);
  }

  double position(double value) {
    final v = value.clamp(min, max);
    return logarithmic
        ? math.log(v / min) / math.log(max / min)
        : (v - min) / (max - min);
  }

  double at(double fraction) {
    if (fraction <= 0) return min;
    if (fraction >= 1) return max;
    return logarithmic
        ? min * math.exp(math.log(max / min) * fraction)
        : min + (max - min) * fraction;
  }

  double snap(double value) =>
      at((position(value) * intervals).round() / intervals);

  bool includes(double value) => free
      ? value >= min - _near && value <= max + _near
      : value.isFinite &&
            (snap(value) - value).abs() <= .000002 * math.max(1, value.abs());

  /// Whether two readings are the same value of the mixer.
  bool same(double a, double b) => free ? (a - b).abs() <= _near : snap(a) == snap(b);
  static const _near = .02;
}

/// One normalized fader step on the attached provider. Both rounding
/// operations use the wire precision, including at a detent boundary.
class FaderQuantization {
  final int intervals;

  /// Truncating f32 multiplier. Null when the mixer rounds to the nearest step.
  final double? _scale;
  const FaderQuantization._(this.intervals, this._scale);

  static FaderQuantization? fromMetadata(Map<String, dynamic>? metadata) =>
      _named(metadata, 'fader_quantization');

  /// The steps of a mix draft. A mixer can have them only there.
  static FaderQuantization? forDrafts(Map<String, dynamic>? metadata) =>
      _named(metadata, 'draft_quantization') ?? fromMetadata(metadata);

  static FaderQuantization? _named(Map<String, dynamic>? metadata, String name) {
    final rows = metadata?['presentations'];
    if (rows is! List) return null;
    final rule = rows.whereType<Map>()
        .where((row) => row.containsKey(name))
        .singleOrNull?[name];
    return fromRule(rule);
  }

  /// Preserve the actual provider descriptor for detached mix editing.
  /// Zero marks nearest rounding; it is never a valid scale.
  int get truncateScaleBits =>
      (Float32List(1)..[0] = _scale ?? 0).buffer.asUint32List().single;

  static FaderQuantization? fromRule(Object? rule) {
    if (rule is! Map) return null;
    final count = rule['intervals'];
    final scale = rule['truncate_scale'];
    if (count is! int || count <= 0 || count > 65535) return null;
    if (rule['nearest'] == true) {
      return scale == null ? FaderQuantization._(count, null) : null;
    }
    if (scale is! num || !scale.isFinite || scale < count || scale >= count + 1) {
      return null;
    }
    return FaderQuantization._(count, scale.toDouble());
  }

  double readback(double position) {
    final wire = Float32List(1)..[0] = position;
    final scale = _scale;
    if (scale == null) {
      return (wire[0] * intervals).round().clamp(0, intervals) / intervals;
    }
    wire[0] *= scale;
    return wire[0].truncate().clamp(0, intervals) / intervals;
  }
}

/// A uniform increment in native units, measured from the provider minimum.
typedef ParameterStep = ({double min, double max, double size});

ParameterStep? parameterStep(Map<String, dynamic>? metadata) {
  final size = metadata?['step'];
  final range = parameterRange(metadata);
  if (range == null || size is! num || !size.isFinite || size <= 0) return null;
  final count = (range.last - range.first) / size;
  if (!count.isFinite || count < 1 || (count - count.round()).abs() > .0001) {
    return null;
  }
  // A step can come from an f32 fraction such as 1/48. Reconstruct the
  // exact interval so the last step lands on the advertised endpoint.
  return (
    min: range.first,
    max: range.last,
    size: (range.last - range.first) / count.round(),
  );
}

extension ParameterStepValues on ParameterStep {
  int get decimals =>
      size.toStringAsFixed(6).split('.').last.replaceFirst(RegExp(r'0+$'), '').length;

  double snap(double value) =>
      (min + ((value - min) / size).round() * size).clamp(min, max);

  double? resolve(double value) {
    if (!value.isFinite || value < min || value > max) return null;
    final native = snap(value);
    return (native - value).abs() < size * .000001 ? native : null;
  }
}

/// Native steps travel as f32. A decimal such as 1.1 may arrive as
/// 1.100000023841858. Match that representation without snapping to neighbors.
int parameterStepIndex(List<ParameterChoice> steps, double? value) {
  if (steps.isEmpty || value == null || !value.isFinite) return -1;
  final exact = steps.indexWhere((step) => step.value == value);
  if (exact >= 0) return exact;
  final pair = Float32List(2)..[0] = value;
  return steps.indexWhere((step) {
    pair[1] = step.value;
    return pair[0].isFinite && pair[0] == pair[1];
  });
}

/// Provider-declared linear presentation; commands remain in native units.
class ParameterNumericDisplay {
  final double nativeMin, nativeMax, min, max;
  final String unit;
  const ParameterNumericDisplay(
      this.nativeMin, this.nativeMax, this.min, this.max, this.unit);

  static ParameterNumericDisplay? fromMetadata(Map<String, dynamic>? metadata) {
    final native = parameterRange(metadata);
    final display = metadata?['numeric_display'];
    if (native == null || display is! Map) return null;
    final min = display['min'], max = display['max'], unit = display['unit'];
    if (min is! num ||
        max is! num ||
        unit is! String ||
        !min.isFinite ||
        !max.isFinite ||
        min >= max) {
      return null;
    }
    return ParameterNumericDisplay(
        native.first, native.last, min.toDouble(), max.toDouble(), unit);
  }

  double toDisplay(double value) =>
      min + (value - nativeMin) / (nativeMax - nativeMin) * (max - min);
  double toNative(double value) =>
      nativeMin + (value - min) / (max - min) * (nativeMax - nativeMin);
  String label(double value) {
    final display = toDisplay(value);
    return '${display >= 0 ? '+' : ''}${display.toStringAsFixed(1)} $unit';
  }
}

List<ParameterChoice> parameterChoices(Map<String, dynamic>? metadata) {
  final rows = metadata?['choices'];
  if (rows is! List) return const [];
  return [
    for (final row in rows)
      if (row is Map &&
          row['value'] is num &&
          (row['value'] as num).isFinite &&
          row['label'] is String)
        (
          value: (row['value'] as num).toDouble(),
          label: row['label'] as String
        ),
  ];
}

enum AutomixGainState { unavailable, off, disabled, metering }

/// A group of the automix by the id of the setting that turns it on.
typedef AutomixGroup = ({String id, String label});

/// An incomplete option table cannot safely identify a live assignment.
List<ParameterChoice> automixGroupChoices(Map<String, dynamic>? metadata) {
  final range = parameterRange(metadata);
  final rows = metadata?['choices'];
  if (range == null ||
      rows is! List ||
      metadata?['available'] == false ||
      metadata?['hidden'] == true) {
    return const [];
  }
  final choices = parameterChoices(metadata);
  final values = <double>{};
  if (choices.length != rows.length ||
      choices.any((option) =>
          option.label.trim().isEmpty ||
          option.value < range.first ||
          option.value > range.last ||
          !values.add(option.value))) {
    return const [];
  }
  return choices;
}

/// Special numeric labels do not turn a continuous field into an enum.
String? parameterValueLabel(Map<String, dynamic>? metadata, double? value) {
  if (value == null) return null;
  for (final label
      in parameterChoices({'choices': metadata?['value_labels']})) {
    if ((label.value - value).abs() < .0001) return label.label;
  }
  return null;
}

// Three-valued evaluation: an unread dependency never authorizes an edit.
// False branches of All and true branches of Any settle without requiring
// values from inactive source slots.
bool? _presentationCondition(
    Object? condition, double? Function(String) value) {
  if (condition is! Map) return null;
  for (final key in ['all', 'any']) {
    final children = condition[key];
    if (children is! List) continue;
    if (children.isEmpty) return null;
    var unknown = false;
    for (final child in children) {
      final match = _presentationCondition(child, value);
      if (key == 'all' && match == false) return false;
      if (key == 'any' && match == true) return true;
      unknown |= match == null;
    }
    return unknown ? null : key == 'all';
  }
  final id = condition['id'];
  if (id is! String) return null;
  final actual = value(id);
  if (actual == null || !actual.isFinite) return null;
  final expected = condition['value'];
  if (expected is num && expected.isFinite) {
    return (actual - expected).abs() <= .0001;
  }
  final min = condition['min'], max = condition['max'];
  if (min is num && max is num && min.isFinite && max.isFinite && min <= max) {
    return actual >= min && actual <= max;
  }
  return null;
}

/// Resolve provider presentations against this strip's current values.
/// Unknown dependencies disable edits until hydration supplies them.
/// The other main output that this switch sends a strip to, by its key.
String? parameterAssignsTo(Map<String, dynamic>? metadata) {
  final rows = metadata?['presentations'];
  if (rows is! List) return null;
  for (final row in rows) {
    if (row case {'assigns_to': final String key}) return key;
  }
  return null;
}

Map<String, dynamic>? parameterPresentation(
    Map<String, dynamic>? metadata, double? Function(String) value,
    {String? stripKind}) {
  if (metadata == null) return null;
  final rows = metadata['presentations'];
  if (rows is! List || rows.isEmpty) return metadata;
  final result = Map<String, dynamic>.of(metadata);
  for (final row in rows) {
    if (row is! Map) continue;
    final when = row['when'];
    if (when != null) {
      final match = _presentationCondition(when, value);
      if (match == null) {
        result['available'] = false;
        continue;
      }
      if (!match) continue;
    }
    if (row.containsKey('hidden')) result['hidden'] = row['hidden'] == true;
    if (row.containsKey('kind_ranges')) {
      final ranges = row['kind_ranges'];
      if (ranges is List) {
        if (stripKind == null) {
          result['available'] = false;
        } else {
          for (final range in ranges) {
            if (range is Map && range['kind'] == stripKind &&
                range['min'] is num && range['max'] is num) {
              result['min'] = range['min'];
              result['max'] = range['max'];
              break;
            }
          }
        }
      }
    }
    if (row.containsKey('numeric_display')) {
      result['numeric_display'] = row['numeric_display'];
    }
    if (row.containsKey('swatches')) result['swatches'] = row['swatches'];
    if (row.containsKey('symbols')) result['symbols'] = row['symbols'];
    if (row.containsKey('text')) result['text'] = row['text'];
    if (row.containsKey('destination')) {
      result['destination'] = row['destination'];
    }
    if (row['range'] case {'min': final num min, 'max': final num max}) {
      result['min'] = min;
      result['max'] = max;
    }
    if (row.containsKey('step')) result['step'] = row['step'];
    if (row.containsKey('group_step')) result['group_step'] = row['group_step'];
    if (row.containsKey('grid')) result['grid'] = row['grid'];
    if (row.containsKey('detents')) {
      result['detents'] = row['detents'];
      final min = result['min'];
      if (min is! num || parameterDetent(result, min.toDouble()) == null) {
        result['available'] = false;
      }
    }
    for (final field in ['choices', 'value_labels', 'limiter_value', 'curve']) {
      if (row.containsKey(field)) result[field] = row[field];
    }
  }
  return result;
}

Map<String, dynamic>? parameterTextRules(Map<String, dynamic>? metadata) {
  final presentations = metadata?['presentations'];
  final text = metadata?['text'] ??
      (presentations is List
          ? presentations
              .whereType<Map>()
              .map((p) => p['text'])
              .whereType<Map>()
              .firstOrNull
          : null);
  return text is Map ? Map<String, dynamic>.from(text) : null;
}

/// Offline simulator DSP limits, matching crates/core/src/params.rs.
/// These are simulator catalogue values, never a hardware fallback.
List<double>? canonicalSimDspRange(String leaf) {
  if (RegExp(r'^eq[1-6]_freq$').hasMatch(leaf)) return [20, 20000];
  if (RegExp(r'^eq[1-6]_gain$').hasMatch(leaf)) return [-15, 15];
  if (RegExp(r'^eq[1-6]_q$').hasMatch(leaf)) return [.3, 10];
  return switch (leaf) {
    'gain' => [-12, 60],
    'trim' => [-18, 18],
    'hpf_freq' => [20, 400],
    'gate_thr' => [-80, 0],
    'comp_thr' => [-60, 0],
    'gate_range' => [3, 60],
    'gate_att' || 'comp_att' => [0, 120],
    'gate_hold' || 'comp_hold' => [.02, 2000],
    'gate_rel' || 'comp_rel' => [5, 4000],
    'comp_ratio' => [1.1, 100],
    'comp_knee' => [0, 5],
    'comp_makeup' => [0, 24],
    _ => null,
  };
}

/// Independently selected display model; never the mixer's sample rate.
enum EqCutModel { unavailable, xairButterworth96k }

/// Native shape identities, using canonical/XAir presentation values.
/// A selectable shape does not imply that its response model is available.
/// Driver-native values are translated only at the store boundary.
enum EqFilterShape {
  lowCut(0),
  lowShelf(1),
  bell(2),
  veq(3),
  highShelf(4),
  highCut(5);

  const EqFilterShape(this.value);
  final int value;

  bool hasResponseModel(
          {EqCutModel cutModel = EqCutModel.unavailable,
          EqBellModel bellModel = EqBellModel.standard}) =>
      switch (this) {
        lowShelf || bell || highShelf => true,
        lowCut || highCut => cutModel == EqCutModel.xairButterworth96k,
        veq => bellModel == EqBellModel.xair96k,
      };

  static EqFilterShape? fromValue(int? value) {
    for (final shape in values) {
      if (shape.value == value) return shape;
    }
    return null;
  }
}

enum EqShelfModel { standard, xair96k }

/// Provider-qualified bell and VEQ graph response.
enum EqBellModel { standard, xair96k }

/// One EQ band view-model (bands 1..4 parametric; HPF handled separately).
class EqBandVm {
  final int band; // 1..4
  final String name;
  final double f; // Hz
  final double g; // dB
  final double q;

  /// Whether shelf response uses Q. XR18 and DL32S shelves have fixed slope;
  /// their stored bell Q must not change the shelf preview.
  final bool shelfUsesQ;

  /// Provider-qualified shelf display response.
  final EqShelfModel shelfModel;
  final EqBellModel bellModel;

  /// Provider-qualified display model for cut bands, independent of gain/Q.
  final EqCutModel cutModel;
  final bool on;
  final List<ParameterChoice> typeChoices;

  /// Canonical/XAir presentation enum: 1 = low shelf, 2 = bell,
  /// 4 = high shelf. Other canonical values retain their driver meaning;
  /// null means unreported or an unverified native shape. Never a DL32S enum.
  final int? type;

  /// Value in typeChoices. This may be a provider-native enum without a
  /// verified response model; editing it must not depend on curve support.
  final int? typeControlValue;
  final List<double>? fRange;
  final List<double>? gRange;
  final List<double>? qRange;

  bool get fixedCut =>
      cutModel == EqCutModel.xairButterworth96k &&
      (type == EqFilterShape.lowCut.value ||
          type == EqFilterShape.highCut.value);

  const EqBandVm({
    required this.band,
    required this.name,
    required this.f,
    required this.g,
    required this.q,
    this.shelfUsesQ = true,
    this.shelfModel = EqShelfModel.standard,
    this.bellModel = EqBellModel.standard,
    this.cutModel = EqCutModel.unavailable,
    this.on = true,
    this.type,
    this.typeControlValue,
    this.typeChoices = const [],
    this.fRange,
    this.gRange,
    this.qRange,
  });

  EqBandVm copyWith({double? f, double? g, double? q, bool? on}) => EqBandVm(
        band: band,
        name: name,
        f: f ?? this.f,
        g: g ?? this.g,
        q: q ?? this.q,
        shelfUsesQ: shelfUsesQ,
        shelfModel: shelfModel,
        bellModel: bellModel,
        cutModel: cutModel,
        on: on ?? this.on,
        type: type,
        typeControlValue: typeControlValue,
        typeChoices: typeChoices,
        fRange: fRange,
        gRange: gRange,
        qRange: qRange,
      );
}

/// A gesture owns one band until release or cancellation. Its local preview
/// is deliberately separate from confirmed mixer samples.
abstract interface class EqGesture {
  bool get active;
  EqBandVm? move({double? f, double? g, double? q});
  void finish({bool cancel = false});
}

class ChannelEqVm {
  final bool on;
  final double hpfF; // Hz
  final bool hpfOn;
  final List<double>? hpfRange;
  final int hpfSlope;
  final bool hpfInResponse;
  final String? responseNote;
  final List<EqBandVm> bands; // Provider-described parametric bands
  final int selectedBand; // 0 = HPF, then the provider band index

  const ChannelEqVm({
    this.on = true,
    this.hpfF = 80,
    this.hpfOn = false,
    this.hpfRange,
    this.hpfSlope = 12,
    this.hpfInResponse = true,
    this.responseNote,
    this.bands = const [],
    this.selectedBand = 1,
  });

  ChannelEqVm previewHpf(double frequency) => ChannelEqVm(
        on: on,
        hpfF: frequency,
        hpfOn: hpfOn,
        hpfRange: hpfRange,
        hpfSlope: hpfSlope,
        hpfInResponse: hpfInResponse,
        responseNote: responseNote,
        bands: bands,
        selectedBand: selectedBand,
      );

  ChannelEqVm previewBand(EqBandVm preview) => ChannelEqVm(
        on: on,
        hpfF: hpfF,
        hpfOn: hpfOn,
        hpfRange: hpfRange,
        hpfSlope: hpfSlope,
        hpfInResponse: hpfInResponse,
        responseNote: responseNote,
        bands: [for (final b in bands) b.band == preview.band ? preview : b],
        selectedBand: selectedBand,
      );
}

typedef EqPreviewBand = ({int band, List<double> response});

/// EQ graph geometry (eqModel.ts viewBox 1000x300, N = 180 segments).
class EqGraphGeom {
  static const double w = 1000;
  static const double h = 300;
  static const int n = 180;
  static const double fMin = 20;
  static const double fMax = 20000;
  static const double dbTop = 15;
  static const double dbBottom = -15;

  static double xOf(double f) => math.log(f / fMin) / math.log(fMax / fMin) * w;

  static double yOf(double db) => (dbTop - db) / (dbTop - dbBottom) * h;

  static double fOfX(double x) =>
      fMin * math.pow(fMax / fMin, x / w).toDouble();
}

// --- RBJ biquad magnitude response at 48 kHz (designData.ts filters/resp) ---

const double _fs = 48000;

double _biquadDb(
  double b0,
  double b1,
  double b2,
  double a0,
  double a1,
  double a2,
  double f,
) {
  final w = 2 * math.pi * f / _fs;
  final cw = math.cos(w);
  final cw2 = math.cos(2 * w);
  final sw = math.sin(w);
  final sw2 = math.sin(2 * w);
  final numRe = b0 + b1 * cw + b2 * cw2;
  final numIm = -(b1 * sw + b2 * sw2);
  final denRe = a0 + a1 * cw + a2 * cw2;
  final denIm = -(a1 * sw + a2 * sw2);
  final num = numRe * numRe + numIm * numIm;
  final den = denRe * denRe + denIm * denIm;
  if (num <= 0 || den <= 0) return 0;
  return 10 * math.log(num / den) / math.ln10;
}

double _peakingDb(double f0, double gainDb, double q, double f) {
  final a = math.pow(10, gainDb / 40).toDouble();
  final w0 = 2 * math.pi * f0 / _fs;
  final alpha = math.sin(w0) / (2 * q);
  final cw = math.cos(w0);
  return _biquadDb(1 + alpha * a, -2 * cw, 1 - alpha * a, 1 + alpha / a,
      -2 * cw, 1 - alpha / a, f);
}

double _shelfDb(bool high, double f0, double gainDb, double? q, double f) {
  // RBJ shelf response, display only. Q controls transition/resonance where
  // supported; retain the fixed S = 0.9 approximation for fixed-slope desks.
  const s = 0.9;
  final a = math.pow(10, gainDb / 40).toDouble();
  final w0 = 2 * math.pi * f0 / _fs;
  final cw = math.cos(w0);
  final alpha = q == null
      ? math.sin(w0) / 2 * math.sqrt((a + 1 / a) * (1 / s - 1) + 2)
      : math.sin(w0) / (2 * (q.isFinite && q > 0 ? q : 1));
  final sq = 2 * math.sqrt(a) * alpha;
  if (high) {
    return _biquadDb(
        a * ((a + 1) + (a - 1) * cw + sq),
        -2 * a * ((a - 1) + (a + 1) * cw),
        a * ((a + 1) + (a - 1) * cw - sq),
        (a + 1) - (a - 1) * cw + sq,
        2 * ((a - 1) - (a + 1) * cw),
        (a + 1) - (a - 1) * cw - sq,
        f);
  }
  return _biquadDb(
      a * ((a + 1) - (a - 1) * cw + sq),
      2 * a * ((a - 1) - (a + 1) * cw),
      a * ((a + 1) - (a - 1) * cw - sq),
      (a + 1) + (a - 1) * cw + sq,
      -2 * ((a - 1) + (a + 1) * cw),
      (a + 1) + (a - 1) * cw - sq,
      f);
}

// mixer control software's graph uses a 96 kHz bilinear mapping and fixed damping.
double _xairShelfDb(bool high, double f0, double gainDb, double f) {
  if (!f0.isFinite || f0 <= 0 || f0 >= 48000 || !gainDb.isFinite) return 0;
  final ratio = math.tan(math.pi * f / 96000) / math.tan(math.pi * f0 / 96000);
  final t = high ? ratio : 1 / ratio;
  final t2 = t * t;
  final t4 = t2 * t2;
  final gainPower = math.pow(10, gainDb.abs() / 10).toDouble();
  return gainDb.sign *
      10 *
      math.log((1 + gainPower * t4) / (1 + t4)) /
      math.ln10;
}

double _highpassDb(double f0, double f) {
  final w0 = 2 * math.pi * f0 / _fs;
  final alpha = math.sin(w0) / (2 * 0.7071);
  final cw = math.cos(w0);
  return _biquadDb(
      (1 + cw) / 2, -(1 + cw), (1 + cw) / 2, 1 + alpha, -2 * cw, 1 - alpha, f);
}

// Fixed second-order Butterworth cut, using the vendor graph's 96 kHz
// bilinear frequency mapping. This is display maths, not the desk clock rate.
double _xairCutDb(bool highpass, double f0, double f) {
  if (!f0.isFinite || f0 <= 0 || f0 >= 48000) return 0;
  final ratio = math.tan(math.pi * f / 96000) / math.tan(math.pi * f0 / 96000);
  final power4 = ratio * ratio * ratio * ratio;
  final power = highpass ? power4 / (1 + power4) : 1 / (1 + power4);
  return 10 * math.log(power) / math.ln10;
}

// 96 kHz is the graph calculation rate, not the desk clock rate.
double _xairBellDb(double f0, double gainDb, double q, double f,
    {required bool veq}) {
  if (!f0.isFinite ||
      f0 <= 0 ||
      f0 >= 48000 ||
      !f.isFinite ||
      f < 0 ||
      f > 48000 ||
      !gainDb.isFinite ||
      gainDb.abs() > 100 ||
      !q.isFinite ||
      q <= 0) {
    return 0;
  }
  if (gainDb == 0 || f == 0 || f == 48000) return 0;
  final v = math.pow(10, gainDb / 20).toDouble();
  final k = math.tan(math.pi * f0 / 96000);
  final t = math.tan(math.pi * f / 96000);
  final x = t / k - k / t;
  final width = veq ? math.min(v, 1.0) : math.sqrt(v);
  final a = 1 / (q * width);
  final power = (x * x + v * a * v * a) / (x * x + a * a);
  return power.isFinite && power > 0 ? 10 * math.log(power) / math.ln10 : 0;
}

/// Summed EQ magnitude curve in dB over [EqGraphGeom.n] log-spaced samples.
List<double> eqResponseDb(ChannelEqVm eq) {
  final out = List<double>.filled(EqGraphGeom.n + 1, 0.0);
  if (!eq.on) return out;
  for (var i = 0; i <= EqGraphGeom.n; i++) {
    final f = EqGraphGeom.fOfX(EqGraphGeom.w * i / EqGraphGeom.n);
    var db = 0.0;
    if (eq.hpfOn && eq.hpfInResponse) {
      db += _highpassDb(eq.hpfF, f);
      // A steeper cut is the same filter two or three times.
      if (eq.hpfSlope >= 24) db += _highpassDb(eq.hpfF, f);
      if (eq.hpfSlope >= 36) db += _highpassDb(eq.hpfF, f);
    }
    for (final b in eq.bands) {
      if (!b.on) continue;
      switch (EqFilterShape.fromValue(b.type)) {
        case EqFilterShape.lowShelf:
          db += b.shelfModel == EqShelfModel.xair96k
              ? _xairShelfDb(false, b.f, b.g, f)
              : _shelfDb(false, b.f, b.g, b.shelfUsesQ ? b.q : null, f);
        case EqFilterShape.bell:
          db += b.bellModel == EqBellModel.xair96k
              ? _xairBellDb(b.f, b.g, b.q, f, veq: false)
              : _peakingDb(b.f, b.g, b.q <= 0 ? 1 : b.q, f);
        case EqFilterShape.highShelf:
          db += b.shelfModel == EqShelfModel.xair96k
              ? _xairShelfDb(true, b.f, b.g, f)
              : _shelfDb(true, b.f, b.g, b.shelfUsesQ ? b.q : null, f);
        case EqFilterShape.lowCut:
          if (b.cutModel == EqCutModel.xairButterworth96k) {
            db += _xairCutDb(true, b.f, f);
          }
        case EqFilterShape.highCut:
          if (b.cutModel == EqCutModel.xairButterworth96k) {
            db += _xairCutDb(false, b.f, f);
          }
        case EqFilterShape.veq:
          if (b.bellModel == EqBellModel.xair96k) {
            db += _xairBellDb(b.f, b.g, b.q, f, veq: true);
          }
        case null:
          // No verified response to draw until the shape is known.
          break;
      }
    }
    out[i] = db.clamp(-18.0, 18.0);
  }
  return out;
}

// --- Dynamics (dynModel.ts port) ---

enum DynKind { gate, comp }

/// A mode change can replace a control without changing its field name.
/// A key-filter edit belongs to the source and filter selected at touch-down.
Object? dynamicsEditContext(String leaf, double? Function(String) number,
    bool? Function(String) flag) {
  if (!leaf.startsWith('gate_') && !leaf.startsWith('comp_')) return null;
  final prefix = leaf.substring(0, 4);
  final prop = leaf.substring(5);
  return (
    mode: prop == 'mode' ? null : number('${prefix}_mode'),
    automatic: const {'att', 'hold', 'rel'}.contains(prop)
        ? flag('${prefix}_auto')
        : null,
    key: prop.startsWith('filter_') ? number('${prefix}_key_src') : null,
    filter: prop == 'filter_freq' ? number('${prefix}_filter_type') : null,
  );
}

/// Independent measured processor input/output and positive reduction dB.
class ChannelDynamicsMetersVm {
  final double? gateIn, gateReduction, gateOut, compIn, compReduction, compOut;
  const ChannelDynamicsMetersVm(
      {this.gateIn,
      this.gateReduction,
      this.gateOut,
      this.compIn,
      this.compReduction,
      this.compOut});

  @override
  bool operator ==(Object other) =>
      other is ChannelDynamicsMetersVm &&
      gateIn == other.gateIn &&
      gateReduction == other.gateReduction &&
      gateOut == other.gateOut &&
      compIn == other.compIn &&
      compReduction == other.compReduction &&
      compOut == other.compOut;

  @override
  int get hashCode => Object.hash(
      gateIn, gateReduction, gateOut, compIn, compReduction, compOut);
}

/// Dynamics snapshot for one gate or comp section.
class ChannelDynVm {
  final DynKind kind;
  final String? responseCurve;
  final Map<String, List<double>> ranges;
  final bool on;
  final double thr; // dB
  final double range; // gate only, dB
  final double att; // ms
  final double hold; // ms
  final double rel; // ms
  final bool ratioIsLimit;
  final double ratio; // comp only
  final double knee; // comp only, in native units
  final double makeup; // comp only, dB
  final int? mode;
  final int? detector;
  final int? envelope;
  final double? mix;
  final bool? auto;

  const ChannelDynVm({
    required this.kind,
    this.responseCurve,
    this.ranges = const {},
    this.on = true,
    this.thr = -50,
    this.range = 40,
    this.att = 0.5,
    this.hold = 50,
    this.rel = 150,
    this.ratioIsLimit = false,
    this.ratio = 3,
    this.knee = 3,
    this.makeup = 0,
    this.mode,
    this.detector,
    this.envelope,
    this.mix,
    this.auto,
  });

  /// False where the mixer has no setting that a curve could start from.
  bool get hasCurve => thr.isFinite;

  /// Low end of the graph: the lowest threshold the mixer offers.
  double get lo => switch (ranges['thr']) {
        [final low, ...] when low < 0 => low,
        _ => kind == DynKind.gate ? -80 : -60,
      };

  /// Top end of the graph. Some mixers count from their working level and
  /// offer thresholds above 0 dB.
  double get hi => switch (ranges['thr']) {
        [..., final high] when high > 0 => high,
        _ => 0,
      };

  // Only a provider's transfer model can give a mode these semantics.
  // The numeric mode itself has different meanings on different mixers.
  int? get expansionRatio => switch (responseCurve) {
        'expansion_2_1' => 2,
        'expansion_3_1' => 3,
        'expansion_4_1' => 4,
        _ => null,
      };
  bool get steppedGate =>
      responseCurve == 'gate_attenuation' || responseCurve == 'duck_attenuation';
  bool get hasGateCurve => steppedGate || expansionRatio != null;

  /// A graph gesture previews one native value without replacing live data.
  ChannelDynVm previewHandle(String prop, double value, num? limiter) =>
      ChannelDynVm(
        kind: kind,
        responseCurve: responseCurve,
        ranges: ranges,
        on: on,
        thr: prop == 'thr' ? value : thr,
        range: prop == 'range' ? value : range,
        ratio: prop == 'ratio' ? value : ratio,
        ratioIsLimit: prop == 'ratio' ? value == limiter : ratioIsLimit,
        makeup: prop == 'makeup' ? value : makeup,
        knee: knee,
        att: att,
        hold: hold,
        rel: rel,
        mode: mode,
        detector: detector,
        envelope: envelope,
        mix: mix,
        auto: auto,
      );
}

/// Configured Gate output for input [x] dB. Providers may advertise a
/// verified attenuation response; otherwise retain the legacy expander preview.
double gateOut(ChannelDynVm p, double x) {
  if (p.responseCurve == 'duck_attenuation') {
    return x >= p.thr ? x - p.range : x;
  }
  if (x >= p.thr) return x;
  if (p.responseCurve == 'gate_attenuation') return x - p.range;
  if (p.expansionRatio case final ratio?) {
    return math.max(x - p.range, p.thr + (x - p.thr) * ratio);
  }
  final floor = (p.thr - p.range).clamp(p.lo, p.hi);
  final t = ((x - p.lo) / (p.thr - p.lo)).clamp(0.0, 1.0);
  return (floor + (p.thr - floor) * t * t).clamp(p.lo, x);
}

/// Comp output level for input [x] dB (soft-knee + makeup).
double compOut(ChannelDynVm p, double x) {
  final k = p.responseCurve == 'hard_knee' || p.knee <= 0 ? 0.0 : p.knee;
  final inverseRatio = p.ratioIsLimit ? 0.0 : 1 / p.ratio;
  final yNoMake = x < p.thr - k / 2
      ? x
      : x < p.thr + k / 2
          ? x +
              (inverseRatio - 1) *
                  (x - p.thr + k / 2) *
                  (x - p.thr + k / 2) /
                  (2 * k)
          : p.thr + (x - p.thr) * inverseRatio;
  return yNoMake + p.makeup;
}

double dynOut(ChannelDynVm p, double x) =>
    p.kind == DynKind.gate ? gateOut(p, x) : compOut(p, x);

/// Transfer curve in dB. Verified step responses preserve the threshold jump;
/// other responses use the existing 81-sample curve.
List<(double, double)> dynCurve(ChannelDynVm p) {
  final lo = p.lo, hi = p.hi;
  if (!p.hasCurve) return const [];
  // How far it closes is not known: only the open part.
  if (p.kind == DynKind.gate && !p.range.isFinite) {
    return [(p.thr, p.thr), (hi, hi)];
  }
  if (p.kind == DynKind.gate && p.responseCurve == 'duck_attenuation') {
    return [
      (lo, lo),
      (p.thr, p.thr),
      (p.thr, math.max(lo, p.thr - p.range)),
      if (p.thr - p.range < lo) (math.min(hi, lo + p.range), lo),
      (hi, hi - p.range),
    ];
  }
  if (p.kind == DynKind.gate && p.expansionRatio != null) {
    final ratio = p.expansionRatio!;
    final start = math.min(lo + p.range, p.thr + (lo - p.thr) / ratio);
    final knee = p.thr - p.range / (ratio - 1);
    return [
      (start, lo),
      if (knee > start) (knee, knee - p.range),
      (p.thr, p.thr),
      (hi, hi),
    ];
  }
  if (p.kind == DynKind.gate && p.responseCurve == 'gate_attenuation') {
    final start = lo + p.range;
    return [
      if (start < p.thr) ...[(start, lo), (p.thr, p.thr - p.range)] else
        (p.thr, lo),
      (p.thr, p.thr),
      (hi, hi),
    ];
  }
  final pts = <(double, double)>[];
  for (var i = 0; i <= 80; i++) {
    final x = lo + (hi - lo) * i / 80;
    final y = dynOut(p, x).clamp(lo - 4, hi + 4);
    pts.add((x, y));
  }
  return pts;
}

// --- Sends / groups / source ---

/// One provider-described send row (bus, matrix, main or FX).
class ChannelSendVm {
  final List<DestinationControlVm> destinationControls;
  final int slot; // Provider-defined 1-based send slot
  final String destName;

  /// The colour of the destination on the mixer, if it has one.
  final int? destRgb;
  // The provider's current destination mode, if it disables this send.
  final String? inactiveMode;
  final double level; // 0..1 fader pos
  final bool muted;
  final bool canMute;
  final double? pan; // -1..1; null unless a stereo destination is known.
  final bool? grpon; // null = unsupported leaf
  final int? tap; // Provider tap code, null while unknown.
  final List<ParameterChoice> tapOptions;

  const ChannelSendVm({
    this.destinationControls = const [],
    required this.slot,
    required this.destName,
    this.destRgb,
    this.inactiveMode,
    this.level = 0.75,
    this.muted = false,
    this.canMute = false,
    this.pan,
    this.grpon,
    this.tap,
    this.tapOptions = const [],
  });
}

typedef ChannelModeChoice = ({int value, String label});

class ChannelInputSourceChoice {
  final String group, label;
  final int index;
  final bool selected;
  const ChannelInputSourceChoice(
      {required this.group,
      required this.index,
      required this.label,
      required this.selected});
}

/// Provider-described input patch, captured with the current readback guard.
class ChannelInputSourceVm {
  final Object context;
  final String destinationId;
  final String title;
  final String label;
  final String? bankLabel;
  final List<ChannelInputSourceChoice> choices;
  final bool editable;
  final bool? active;
  final bool paired;
  final String? unavailableReason;
  const ChannelInputSourceVm(
      {required this.context,
      required this.destinationId,
      required this.title,
      required this.label,
      this.bankLabel,
      required this.choices,
      required this.editable,
      this.active,
      this.paired = false,
      this.unavailableReason});
}

/// Captured shared source and mode, bound to the current input/connection.
class ChannelSourceModeVm {
  final Object context;
  final String target, sourceLabel;
  final int mode;
  final List<ChannelModeChoice> choices;
  final bool editable;
  const ChannelSourceModeVm(
      {required this.context,
      required this.target,
      required this.sourceLabel,
      required this.mode,
      required this.choices,
      required this.editable});
  String get label =>
      choices.where((choice) => choice.value == mode).firstOrNull?.label ??
      'Unavailable';
}

/// What the mixer keeps with the socket itself, shared by every channel that
/// uses it. A part that is not read yet is null.
class ChannelSourceSettingsVm {
  final Object context;
  final String target, sourceLabel;
  final String? name;
  final double? color;
  final bool? muted;
  final List<(double, String)> colors;
  final bool editable;
  const ChannelSourceSettingsVm(
      {required this.context,
      required this.target,
      required this.sourceLabel,
      required this.name,
      required this.color,
      required this.muted,
      required this.colors,
      required this.editable});
}

/// One coherent native delay snapshot, bound to strip, unit and live domain.
class ChannelDelayVm {
  final Object context;
  final int unit, steps;
  final String unitLabel;
  final int precision;
  final double value, min, max;
  final bool on, editable;
  const ChannelDelayVm(
      {required this.context,
      required this.unit,
      required this.unitLabel,
      required this.precision,
      required this.steps,
      required this.value,
      required this.min,
      required this.max,
      required this.on,
      required this.editable});
}

typedef PreampGainVm = ({String source, double gain});

/// The driver authorizes the complete set of affected strips. Only active
/// consumers appear in the UI, independently of hidden linked endpoints.
class ChannelPreampScopeVm {
  final Object context;
  final String source;
  final String? gainPair;
  final List<PreampGainVm> gainMatch;
  /// The provider verified a dedicated physical gain, including hidden
  /// paths. Access and current gesture identity must still be checked.
  final bool gainIndependent;
  final List<String> consumers;
  final bool linked;
  final bool editable;
  final double? gain;
  final bool? phantom;

  const ChannelPreampScopeVm(
      {required this.context,
      required this.source,
      required this.gainPair,
      this.gainMatch = const [],
      this.gainIndependent = false,
      required this.consumers,
      required this.linked,
      required this.editable,
      required this.gain,
      required this.phantom});
}

class ChannelPreampVm {
  final double gain; // dB
  final double trim; // dB
  final bool phantom;
  final bool invert;

  const ChannelPreampVm({
    this.gain = 30,
    this.trim = 0,
    this.phantom = false,
    this.invert = false,
  });

}

class ChannelSourceVm {
  final int? sourceA; // Opaque native routing IDs; do not infer patch labels.
  final int? sourceB;
  final int? selected; // DL32S: 0 = A, 1 = B.
  final int? usbReturn; // XR18 USB return channel; not an A/B selector.
  final String srcName;
  // False while the mixer has not named the source.
  final bool named;
  final double levelDb;

  const ChannelSourceVm({
    this.sourceA,
    this.sourceB,
    this.selected,
    this.usbReturn,
    this.srcName = '-',
    this.named = true,
    this.levelDb = -90,
  });
}
