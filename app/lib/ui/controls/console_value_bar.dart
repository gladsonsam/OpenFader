import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// The thin bar with a cap under a named value. A bipolar one fills from
/// [zero] outwards.
class ConsoleValueBarPainter extends CustomPainter {
  static const _cap = Size(20, 24);

  /// From an end of the bar to the middle of the cap there.
  static const inset = 10.0;
  final Color track, fill, cap, grip;
  final double n;
  final double? zero;
  const ConsoleValueBarPainter({
    required this.track,
    required this.fill,
    required this.cap,
    required this.grip,
    required this.n,
    this.zero,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final travel = math.max(0.0, size.width - 2 * inset);
    final y = size.height / 2;
    double x(double n) => inset + travel * n;
    void bar(double from, double to, Color color) => canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTRB(
          from,
          y - AppDesign.valueBarHeight / 2,
          to,
          y + AppDesign.valueBarHeight / 2,
        ),
        const Radius.circular(AppDesign.valueBarHeight / 2),
      ),
      Paint()..color = color,
    );
    bar(0, size.width, track);
    if (zero case final zero?) {
      canvas.drawRect(
        Rect.fromCenter(
          center: Offset(x(zero), y),
          width: 2,
          height: _cap.height / 2,
        ),
        Paint()..color = track,
      );
      bar(math.min(x(zero), x(n)), math.max(x(zero), x(n)), fill);
    } else {
      bar(0, x(n), fill);
    }
    final body = Rect.fromCenter(
      center: Offset(x(n), y),
      width: _cap.width,
      height: _cap.height,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(body, const Radius.circular(6)),
      Paint()..color = cap,
    );
    canvas.drawRect(
      Rect.fromCenter(center: body.center, width: 2, height: _cap.height / 2),
      Paint()..color = grip,
    );
  }

  @override
  bool shouldRepaint(ConsoleValueBarPainter o) =>
      o.track != track ||
      o.fill != fill ||
      o.cap != cap ||
      o.grip != grip ||
      o.n != n ||
      o.zero != zero;
}
