import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/output_meters.dart';
import '../design.dart';
import '../palette.dart';
import '../ui/text/console_text.dart';

/// The level of an output: a bar for each side and the value of the louder
/// one. It only tells, and has no timer or store of its own.
class OutputLevelMeter extends StatelessWidget {
  final ValueListenable<OutputMeterVm> meter;
  const OutputLevelMeter({super.key, required this.meter});

  static String _db(double level) => level > 0
      ? '${(20 * math.log(level) / math.ln10).toStringAsFixed(1)} dB'
      : '−∞ dB';

  @override
  Widget build(BuildContext context) => RepaintBoundary(
    child: ValueListenableBuilder<OutputMeterVm>(
      valueListenable: meter,
      builder: (context, value, _) {
        if (!value.available) return const SizedBox.shrink();
        final palette = ConsolePalette.of(context);
        return Semantics(
          label: 'Level, ${_db(value.peak)}',
          excludeSemantics: true,
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  spacing: AppDesign.spaceXs,
                  children: [
                    for (final level in value.levels)
                      LinearProgressIndicator(
                        value: level,
                        color: palette.meter,
                        backgroundColor: palette.linePanel,
                      ),
                  ],
                ),
              ),
              _Number(_db(value.peak)),
            ],
          ),
        );
      },
    ),
  );
}

/// How much the compressor of an output turns down now. Its place stays empty
/// until the mixer tells.
class OutputReduction extends StatelessWidget {
  final ValueListenable<OutputMeterVm> meter;
  const OutputReduction({super.key, required this.meter});

  @override
  Widget build(BuildContext context) => RepaintBoundary(
    child: ValueListenableBuilder<OutputMeterVm>(
      valueListenable: meter,
      builder: (context, value, _) {
        final sides = value.compressorGr?.reductionDb;
        final text = sides == null
            ? ''
            : '${sides.fold(0.0, math.max).toStringAsFixed(1)} dB';
        return Semantics(
          label: sides == null ? null : 'Reduction, $text',
          excludeSemantics: true,
          child: Tooltip(
            message: 'Reduction',
            excludeFromSemantics: true,
            child: _Number(text),
          ),
        );
      },
    ),
  );
}

/// As wide for every value.
class _Number extends StatelessWidget {
  final String text;
  const _Number(this.text);

  @override
  Widget build(BuildContext context) => SizedBox(
    width: AppDesign.touchTarget * 1.5,
    child: ConsoleText(
      text,
      role: ConsoleTextRole.controlLabel,
      weight: FontWeight.w600,
      textAlign: TextAlign.end,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    ),
  );
}
