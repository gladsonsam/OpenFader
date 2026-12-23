import 'package:material_ui/material_ui.dart';

import '../../palette.dart';

/// Filter shapes the EQ page can draw. Providers describe their own choices
/// by label; [eqGlyphFor] only recognises a drawing for a label and never
/// assigns a native value.
enum EqGlyph {
  lowShelf,
  highShelf,
  bell,
  wideBell,
  notch,
  lowCut,
  highCut,
  bandwidth,
}

/// Recognises a drawing from a provider choice label. [first] and [last] say
/// whether the band is the lowest or highest parametric band, which resolves
/// an unqualified "Shelf". Null means the key shows the label text instead.
EqGlyph? eqGlyphFor(String label, {required bool first, required bool last}) {
  final text = label.toLowerCase();
  if (text.contains('shelf') || text.endsWith('shv')) {
    if (text.contains('low') || text.startsWith('l')) {
      return EqGlyph.lowShelf;
    }
    if (text.contains('high') || text.startsWith('h')) {
      return EqGlyph.highShelf;
    }
    if (first && !last) return EqGlyph.lowShelf;
    if (last && !first) return EqGlyph.highShelf;
    return null;
  }
  if (text.contains('notch')) return EqGlyph.notch;
  // A vintage EQ band is a broader bell.
  if (text == 'veq' || text.contains('vintage')) return EqGlyph.wideBell;
  if (text.contains('bell') || text.contains('peak') || text == 'peq') {
    return EqGlyph.bell;
  }
  if (text.contains('low cut') || text == 'lcut' || text.contains('hpf')) return EqGlyph.lowCut;
  if (text.contains('high cut') || text == 'hcut' || text.contains('lpf')) return EqGlyph.highCut;
  return null;
}

/// A provider's short code for a shape in words. Any other label stays as it is.
String eqShapeName(String label) => switch (label.toLowerCase()) {
      'lcut' => 'Low cut',
      'lshv' => 'Low shelf',
      'peq' => 'Bell',
      'veq' => 'Vintage bell',
      'hshv' => 'High shelf',
      'hcut' => 'High cut',
      _ => label,
    };

/// Small line drawing of a filter response in the surrounding icon colour.
class EqShapeGlyph extends StatelessWidget {
  final EqGlyph glyph;
  final double size;
  const EqShapeGlyph(this.glyph, {super.key, this.size = 28});

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
      child: CustomPaint(
          size: Size(size, size * .7),
          painter: _GlyphPainter(
              glyph,
              IconTheme.of(context).color ??
                  DefaultTextStyle.of(context).style.color ??
                  ConsolePalette.of(context).text)));
}

class _GlyphPainter extends CustomPainter {
  final EqGlyph glyph;
  final Color color;
  const _GlyphPainter(this.glyph, this.color);

  @override
  void paint(Canvas canvas, Size s) {
    final w = s.width, h = s.height;
    final mid = h / 2;
    final path = Path();
    switch (glyph) {
      case EqGlyph.lowShelf:
        path
          ..moveTo(0, h * .15)
          ..lineTo(w * .3, h * .15)
          ..cubicTo(w * .5, h * .15, w * .5, h * .85, w * .7, h * .85)
          ..lineTo(w, h * .85);
      case EqGlyph.highShelf:
        path
          ..moveTo(0, h * .85)
          ..lineTo(w * .3, h * .85)
          ..cubicTo(w * .5, h * .85, w * .5, h * .15, w * .7, h * .15)
          ..lineTo(w, h * .15);
      case EqGlyph.bell:
        path
          ..moveTo(0, h * .85)
          ..lineTo(w * .25, h * .85)
          ..cubicTo(w * .4, h * .85, w * .4, h * .1, w * .5, h * .1)
          ..cubicTo(w * .6, h * .1, w * .6, h * .85, w * .75, h * .85)
          ..lineTo(w, h * .85);
      case EqGlyph.wideBell:
        path
          ..moveTo(0, h * .85)
          ..cubicTo(w * .3, h * .85, w * .25, h * .1, w * .5, h * .1)
          ..cubicTo(w * .75, h * .1, w * .7, h * .85, w, h * .85);
      case EqGlyph.notch:
        path
          ..moveTo(0, h * .15)
          ..lineTo(w * .25, h * .15)
          ..cubicTo(w * .4, h * .15, w * .4, h * .9, w * .5, h * .9)
          ..cubicTo(w * .6, h * .9, w * .6, h * .15, w * .75, h * .15)
          ..lineTo(w, h * .15);
      case EqGlyph.lowCut:
        path
          ..moveTo(0, h * .95)
          ..cubicTo(w * .35, h * .95, w * .4, h * .15, w * .65, h * .15)
          ..lineTo(w, h * .15);
      case EqGlyph.highCut:
        path
          ..moveTo(0, h * .15)
          ..lineTo(w * .35, h * .15)
          ..cubicTo(w * .6, h * .15, w * .65, h * .95, w, h * .95);
      case EqGlyph.bandwidth:
        path
          ..moveTo(0, h * .1)
          ..lineTo(0, h * .9)
          ..moveTo(w, h * .1)
          ..lineTo(w, h * .9)
          ..moveTo(w * .12, mid)
          ..lineTo(w * .88, mid)
          ..moveTo(w * .3, mid - h * .2)
          ..lineTo(w * .12, mid)
          ..lineTo(w * .3, mid + h * .2)
          ..moveTo(w * .7, mid - h * .2)
          ..lineTo(w * .88, mid)
          ..lineTo(w * .7, mid + h * .2);
    }
    canvas.drawPath(
        path,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.5
          ..strokeCap = StrokeCap.round
          ..strokeJoin = StrokeJoin.round
          ..color = color);
  }

  @override
  bool shouldRepaint(_GlyphPainter o) => o.glyph != glyph || o.color != color;
}
