import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/output_meters.dart';
import '../design.dart';
import '../palette.dart';
import '../ui/controls/console_rows.dart';
import '../ui/text/console_text.dart';

/// The level of an output by name, with a bar for each side and the value of
/// the louder one. It only tells, and has no timer or store of its own.
class OutputLevelMeter extends StatelessWidget {
  final ValueListenable<OutputMeterVm> meter;
  final bool showCompressorGr;
  const OutputLevelMeter({
    super.key,
    required this.meter,
    this.showCompressorGr = false,
  });

  static String _db(double level) => level > 0
      ? '${(20 * math.log(level) / math.ln10).toStringAsFixed(1)} dB'
      : '−∞ dB';

  @override
  Widget build(BuildContext context) => RepaintBoundary(
    child: ValueListenableBuilder<OutputMeterVm>(
    valueListenable: meter,
    builder: (context, value, _) {
      final palette = ConsolePalette.of(context);
      final reduction = showCompressorGr
          ? value.compressorGr?.reductionDb
          : null;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (value.available)
            Semantics(
              label: 'Level, ${_db(value.peak)}',
              excludeSemantics: true,
              child: SizedBox(
                height: AppDesign.touchTarget,
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    const SizedBox(
                      width: AppDesign.inlineLabelWidth,
                      child: ConsoleText(
                        'Level',
                        role: ConsoleTextRole.body,
                        tone: ConsoleTextTone.muted,
                        maxLines: 1,
                      ),
                    ),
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
                    SizedBox(
                      width: AppDesign.touchTarget * 1.5,
                      child: ConsoleText(
                        _db(value.peak),
                        role: ConsoleTextRole.controlLabel,
                        weight: FontWeight.w600,
                        textAlign: TextAlign.end,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          if (reduction != null)
            ConsoleReadoutRow(
              label: 'Reduction',
              value: '${reduction.fold(0.0, math.max).toStringAsFixed(1)} dB',
            ),
        ],
      );
    },
  ),
  );
}
