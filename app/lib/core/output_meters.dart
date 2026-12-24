import 'package:flutter/foundation.dart';

import 'steady_clock.dart';

/// A measured value that knows whether an open page draws it.
class MeterNote<T> extends ValueNotifier<T> {
  MeterNote(super.value);

  bool get shown => hasListeners;
}

/// Positive reduction in dB. An absent sample is distinct from a live zero.
typedef MeterReduction = ({double gate, double comp});

/// Optional children of a rack control target in output_meter_targets.
/// A return strip may have its own input patch independent of these taps.
enum FxMeterTap {
  input,
  output;

  String? resolve(String? target, List<String> available) {
    if (target == null || target.isEmpty) return null;
    final key = '$target/$name';
    return available.contains(key) ? key : null;
  }
}

/// A measured output level, independent of input-strip indices or DSP controls.
@immutable
class OutputMeterVm {
  final List<double> levels;
  final bool inferred;
  final OutputCompressorGrVm? compressorGr;
  const OutputMeterVm({
    this.levels = const [],
    this.inferred = false,
    this.compressorGr,
  });
  bool get available => levels.isNotEmpty;
  double get peak => levels.fold(0, (a, b) => a > b ? a : b);

  @override
  bool operator ==(Object other) =>
      other is OutputMeterVm &&
      inferred == other.inferred &&
      compressorGr == other.compressorGr &&
      listEquals(levels, other.levels);
  @override
  int get hashCode =>
      Object.hash(inferred, compressorGr, Object.hashAll(levels));
}

/// Optional provider capability. Null samples mean unavailable, never zero.
/// Values are positive attenuation in dB, mono or ordered L/R, independently
/// normalized by the provider only after wire layout/scale/sign are proven.
@immutable
class OutputCompressorGrVm {
  final List<double>? reductionDb;
  final bool inferred;
  const OutputCompressorGrVm({this.reductionDb, this.inferred = false});

  static OutputCompressorGrVm? parse(dynamic value) {
    if (value is! Map) return null;
    final samples = value['reduction_db'];
    if (samples == null) {
      return OutputCompressorGrVm(inferred: value['inferred'] == true);
    }
    if (samples is! List ||
        samples.isEmpty ||
        samples.length > 2 ||
        samples.any((v) => v is! num || !v.toDouble().isFinite || v < 0)) {
      return null;
    }
    return OutputCompressorGrVm(
      reductionDb: List.unmodifiable(samples.map((v) => (v as num).toDouble())),
      inferred: value['inferred'] == true,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is OutputCompressorGrVm &&
      inferred == other.inferred &&
      listEquals(reductionDb, other.reductionDb);
  @override
  int get hashCode => Object.hash(inferred, Object.hashAll(reductionDb ?? []));
}

/// Original sample age survives relays; repeated cached frames do not renew it.
class OutputMeterSample {
  static const maxAge = Duration(seconds: 1);
  final OutputMeterVm meter;
  final DateTime sampledAt;
  const OutputMeterSample(this.meter, this.sampledAt);
  bool get isFresh => isFreshAt(steadyNow());
  bool isFreshAt(DateTime now) => now.difference(sampledAt) < maxAge;
}

/// Validates the optional target-keyed R2 stream independently of widget state.
class OutputMeterTelemetry {
  final Map<String, OutputMeterSample> samples = {};
  int? _generation;

  /// The outputs that the levels of `output_levels` belong to, for one layout.
  int? _layout;
  List<Map<String, dynamic>> _outputs = const [];

  void reset() {
    samples.clear();
    _generation = null;
    _layout = null;
    _outputs = const [];
  }

  /// The rows of `output_levels` with their names. Null until those are known,
  /// which takes a second at most.
  List<Object?>? _named(Map<String, dynamic> event, int? epoch) {
    if (epoch == null || event['epoch'] != epoch) return null;
    final layout = event['layout'];
    final targets = event['targets'];
    final levels = event['levels'];
    if (layout is! int || levels is! List) return null;
    if (targets is List) {
      _layout = layout;
      _outputs = [
        for (final target in targets)
          target is Map<String, dynamic> ? target : {'target': target},
      ];
    }
    if (layout != _layout || levels.length != _outputs.length) return null;
    final reductions = {
      for (final row in event['reduction_db'] as List? ?? const [])
        if (row case [final int index, final List db]) index: db,
    };
    return [
      for (final (i, row) in levels.indexed)
        {
          ..._outputs[i],
          'levels': row,
          if (_outputs[i]['compressor_gr'] case final Map gr)
            'compressor_gr': {...gr, 'reduction_db': reductions[i]},
        },
    ];
  }

  void apply(Map<String, dynamic> event,
      {required int? epoch, required List<String> targets}) {
    final generation = event['source_generation'];
    final age = event['age_ms'];
    final frames = event['type'] == 'output_levels'
        ? _named(event, epoch)
        : event['frames'];
    if (epoch == null ||
        event['epoch'] != epoch ||
        generation is! int ||
        generation < 0 ||
        age is! int ||
        age < 0 ||
        frames is! List) {
      return;
    }
    if (_generation != null && generation < _generation!) return;
    _generation = generation;
    // Explicit unavailability also clears during a suspended provider switch.
    if (frames.isEmpty) {
      samples.clear();
      return;
    }
    samples.clear();
    if (age >= OutputMeterSample.maxAge.inMilliseconds) return;
    final sampledAt = steadyNow().subtract(Duration(milliseconds: age));
    for (final frame in frames) {
      if (frame is! Map || frame['target'] is! String) continue;
      final target = frame['target'] as String;
      final levels = frame['levels'];
      final gr = OutputCompressorGrVm.parse(frame['compressor_gr']);
      if (!targets.contains(target) ||
          levels is! List ||
          (levels.isEmpty && gr == null) ||
          levels.length > 2 ||
          levels.any((v) => v is! num || !v.toDouble().isFinite)) {
        continue;
      }
      samples[target] = OutputMeterSample(
          OutputMeterVm(
            levels: List.unmodifiable(
                levels.map((v) => (v as num).toDouble().clamp(0.0, 1.0))),
            inferred: frame['inferred'] == true,
            compressorGr: gr,
          ),
          sampledAt);
    }
  }
}
