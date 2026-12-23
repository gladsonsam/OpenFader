import '../design.dart';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';

import '../core/output_meters.dart';
import '../palette.dart';

/// Read-only level telemetry. No timer or dependency on the application store.
class OutputLevelMeter extends StatelessWidget {
  final ValueListenable<OutputMeterVm> meter;
  final bool showCompressorGr;
  final bool compact;
  final String label;
  const OutputLevelMeter({
    super.key,
    required this.meter,
    this.showCompressorGr = false,
    this.compact = false,
    this.label = 'Output level',
  });

  @override
  Widget build(BuildContext context) => RepaintBoundary(
      child: ValueListenableBuilder<OutputMeterVm>(
        valueListenable: meter,
        builder: (context, value, _) {
          final palette = ConsolePalette.of(context);
          return Padding(
            padding: const EdgeInsets.symmetric(
                vertical: AppDesign.spaceXs),
            child: Tooltip(
              message: 'Output level',
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (!compact) Text(label),
                  if (showCompressorGr && value.compressorGr?.reductionDb != null)
                    Tooltip(
                      message: 'Compressor gain reduction',
                      child: Text(
                        'Compressor GR: ${[
                                for (var i = 0;
                                    i < value.compressorGr!.reductionDb!.length;
                                    i++)
                                  '${value.compressorGr!.reductionDb!.length == 2 ? (i == 0 ? "L " : "R ") : ""}${value.compressorGr!.reductionDb![i].toStringAsFixed(1)} dB',
                              ].join(', ')}',
                      ),
                    ),
                  for (var i = 0; i < value.levels.length; i++)
                    Row(
                      children: [
                        if (!compact && value.levels.length == 2)
                          SizedBox(width: 20, child: Text(i == 0 ? 'L' : 'R')),
                        Expanded(
                          child: LinearProgressIndicator(
                            semanticsLabel: value.levels.length == 2
                                ? '$label ${i == 0 ? "L" : "R"}'
                                : label,
                            value: value.levels[i],
                            color: palette.meter,
                            backgroundColor: palette.groove(palette.panel),
                          ),
                        ),
                        if (!compact)
                          SizedBox(
                            width: 76,
                            child: FittedBox(
                              fit: BoxFit.scaleDown,
                              alignment: Alignment.centerRight,
                              child: Text(
                                value.levels[i] > 0
                                    ? '${(20 * math.log(value.levels[i]) / math.ln10).toStringAsFixed(1)} dB'
                                    : '−∞ dB',
                              ),
                            ),
                          ),
                      ],
                    ),
                ],
              ),
            ),
          );
        },
      ));
}
