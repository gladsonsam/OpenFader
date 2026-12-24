import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../motion.dart';
import 'console_focus.dart';

/// A switch with the cap and groove of a slider, an accessible name and a
/// touch target.
class ConsoleSwitch extends StatelessWidget {
  const ConsoleSwitch({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    final change = onChanged;
    final VoidCallback? turn = change == null ? null : () => change(!value);
    return Semantics(
      label: label,
      toggled: value,
      enabled: change != null,
      onTap: turn,
      child: ConsoleFocus(
        onTap: turn,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onTap: turn,
          child: SizedBox(
            width: AppDesign.controlHeight,
            height: AppDesign.touchTarget,
            child: TweenAnimationBuilder<double>(
              tween: Tween(end: value ? 1 : 0),
              duration: MediaQuery.disableAnimationsOf(context)
                  ? Duration.zero
                  : ConsoleMotion.press,
              builder: (context, at, _) => CustomPaint(
                painter: _SwitchPainter(
                  palette: ConsolePalette.of(context),
                  at: at,
                  enabled: change != null,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _SwitchPainter extends CustomPainter {
  static const _height = 28.0, _cap = 20.0, _air = 3.0;
  final ConsolePalette palette;

  /// From off at 0 to on at 1.
  final double at;
  final bool enabled;
  const _SwitchPainter({
    required this.palette,
    required this.at,
    required this.enabled,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final body = Rect.fromCenter(
      center: size.center(Offset.zero),
      width: size.width,
      height: _height,
    );
    final off = palette.groove(palette.control);
    final on = enabled ? palette.accentFill : palette.disabledText;
    final track = AppDesign.actionCorners.toRRect(body);
    canvas.drawRRect(track, Paint()..color = Color.lerp(off, on, at)!);
    canvas.drawRRect(
      track.deflate(.5),
      Paint()
        ..style = PaintingStyle.stroke
        ..color = Color.lerp(palette.lineCtl, on, at)!,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(
          body.left + _air + (body.width - _cap - _air * 2) * at,
          body.top + _air,
          _cap,
          _height - _air * 2,
        ),
        AppDesign.actionCorners.topLeft - const Radius.circular(_air),
      ),
      Paint()
        ..color = enabled
            // As dark on the lit body as the text of a lit key.
            ? Color.lerp(palette.panKnob, palette.onAccent, at)!
            : palette.lineCtl,
    );
  }

  @override
  bool shouldRepaint(_SwitchPainter old) =>
      old.at != at || old.enabled != enabled || old.palette != palette;
}
