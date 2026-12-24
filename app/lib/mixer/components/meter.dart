import 'dart:math' as math;

import '../../core/steady_clock.dart';
import '../../core/timings.dart';
import '../../palette.dart';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../design.dart';
import 'not_live.dart';

/// Live meter tunable behavior, driven by the Appearance prefs (applied
/// by the shell; read at signal-update time, no rebuild needed).
abstract final class MeterTuning {
  /// Peak-hold time in ms (Peak hold setting, 1/3/5 s).
  static int peakHoldMs = 1000;

  /// When true the clip LED follows the held peak; otherwise live level.
  static bool holdClips = true;
}

/// Live meter reusable in strips, bus pickers, and future meter bridges.
/// The signal repaints this boundary directly; it does not rebuild controls.
class MixerMeter extends StatefulWidget {
  /// Space above the signal track for the clip indicator.
  static const scaleInset = 17.0;
  final ValueListenable<double> level;
  static const clipHeight = 11.0;
  final bool stereo;

  /// Start and end of the room for the clip light, from the left. Without it
  /// the light sits right above the signal.
  final (double, double)? clip;
  const MixerMeter({
    super.key,
    required this.level,
    this.stereo = false,
    this.clip,
  });
  @override
  State<MixerMeter> createState() => _MixerMeterState();
}

class _MixerMeterState extends State<MixerMeter> {
  late _MeterSignal _signal;
  @override
  void initState() {
    super.initState();
    _signal = _MeterSignal(widget.level);
  }

  @override
  void didUpdateWidget(MixerMeter old) {
    super.didUpdateWidget(old);
    if (old.level != widget.level) {
      _signal.dispose();
      _signal = _MeterSignal(widget.level);
    }
  }

  @override
  void dispose() {
    _signal.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: RepaintBoundary(
      child: CustomPaint(
        painter: _MeterPainter(
          ConsolePalette.of(context),
          _signal,
          widget.stereo,
          widget.clip,
          empty: NotLive.of(context),
        ),
      ),
    ),
  );
}

class _MeterSignal extends ChangeNotifier {
  final ValueListenable<double> source;
  double peak = 0;

  /// Places along the track, from 0 to 1, and the clip light.
  ({bool measured, double level, double peak, bool clipped}) drawn = (
    measured: false,
    level: 0,
    peak: 0,
    clipped: false,
  );
  DateTime _peakAt = steadyNow();
  DateTime _tick = steadyNow();
  _MeterSignal(this.source) {
    source.addListener(_update);
    _update();
  }
  void _update() {
    final now = steadyNow();
    if (!source.value.isFinite) {
      peak = 0;
      _tick = now;
      _draw((measured: false, level: 0, peak: 0, clipped: false));
      return;
    }
    final level = source.value.clamp(0.0, 1.0);
    if (level >= peak) {
      peak = level;
      _peakAt = now;
    } else if (now.difference(_peakAt).inMilliseconds >
        MeterTuning.peakHoldMs) {
      peak = (peak - now.difference(_tick).inMilliseconds / 5000).clamp(
        level,
        1,
      );
    }
    _tick = now;
    _draw((
      measured: true,
      level: MixerFaderScale.positionForLevel(source.value),
      peak: MixerFaderScale.positionForLevel(peak),
      clipped: (MeterTuning.holdClips ? peak : source.value) >= .99,
    ));
  }

  /// The noise of an unused input moves below the scale. It paints nothing.
  void _draw(
    ({bool measured, double level, double peak, bool clipped}) next,
  ) {
    if (next == drawn) return;
    drawn = next;
    notifyListeners();
  }

  @override
  void dispose() {
    source.removeListener(_update);
    super.dispose();
  }
}

class _MeterPainter extends CustomPainter {
  static final _unity = MixerFaderScale.positionForDb(0);
  static final _warning = MixerFaderScale.positionForDb(-12);
  final ConsolePalette palette;
  final _MeterSignal signal;
  final bool stereo;
  final (double, double)? clip;

  /// Without a level there is an empty track, not the sign for none.
  final bool empty;
  _MeterPainter(
    this.palette,
    this.signal,
    this.stereo,
    this.clip, {
    this.empty = false,
  }) : super(repaint: signal);
  @override
  void paint(Canvas c, Size s) {
    Timings.painted('meter');
    final (:measured, :level, :peak, :clipped) = signal.drawn;
    if (!measured && !empty) {
      final center = s.center(Offset.zero);
      c.drawLine(
        center.translate(-3, 0),
        center.translate(3, 0),
        Paint()
          ..color = palette.scaleTick
          ..strokeWidth = 2,
      );
      return;
    }
    const top = MixerMeter.scaleInset;
    final h = (s.height - top).clamp(1.0, double.infinity);
    final floor = top + h;
    double yFor(double position) => top + (1 - position) * h;
    final unityY = yFor(_unity);
    final warningY = yFor(_warning);
    final count = stereo ? 2 : 1;
    final w = (s.width - (count - 1) * 3) / count;
    final levelY = yFor(level);
    final peakY = yFor(peak);
    final (clipStart, clipEnd) = clip ?? (0.0, s.width);
    final clipRight = math.min(s.width, clipEnd);
    final clipLeft = math.max(clipStart, clipRight - s.width);
    final clipW = (clipRight - clipLeft - (count - 1) * 3) / count;
    for (var i = 0; i < count; i++) {
      final x = i * (w + 3);
      mixerBox(
        c,
        Rect.fromLTWH(
          clipLeft + i * (clipW + 3),
          0,
          clipW,
          MixerMeter.clipHeight,
        ),
        clipped ? palette.meterRed : palette.meterClipBack,
        radius: 3,
      );
      mixerBox(
        c,
        Rect.fromLTWH(x, unityY, w, warningY - unityY),
        palette.meterAmberBack,
        radius: 3,
      );
      mixerBox(
        c,
        Rect.fromLTWH(x, warningY, w, floor - warningY),
        palette.meterGreenBack,
        radius: 2,
      );
      if (level > 0) {
        mixerBox(
          c,
          Rect.fromLTWH(x, levelY, w, floor - levelY),
          palette.meter,
          radius: 2,
        );
        if (palette.meterSteps) {
          for (final (from, to, color) in [
            (warningY, unityY, palette.meterAmber),
            (unityY, top, palette.meterRed),
          ]) {
            if (levelY >= from) continue;
            mixerBox(
              c,
              Rect.fromLTRB(x, math.max(levelY, to), x + w, from),
              color,
            );
          }
        }
      }
      if (peak > 0) {
        mixerBox(
          c,
          Rect.fromLTWH(x, peakY, w, (floor - peakY).clamp(0.0, 3.0)),
          palette.meterAmber,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_MeterPainter old) =>
      old.palette != palette ||
      old.signal != signal ||
      old.stereo != stereo ||
      old.clip != clip;
}
