import 'package:flutter/foundation.dart' show listEquals;
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../musician_layout.dart';
import '../strip_layout.dart';

/// Parts of a strip that can be shown or hidden. A new one needs an entry
/// here and a drawing below; the panel and its reasons follow from it.
enum StripPart {
  source('Source', row: StripElement.source),
  gain('Gain', preview: StripPreview.gain),
  gainValue('Gain dB', preview: StripPreview.gain),
  eq('EQ', preview: StripPreview.eq),
  gate('Gate', preview: StripPreview.gate),
  comp('Comp', preview: StripPreview.comp),
  automix('Automix', row: StripElement.automix),
  sends('Sends', row: StripElement.sends),
  pan('Pan', row: StripElement.pan),
  groups('Groups', row: StripElement.groups),
  button('Button', row: StripElement.buttons),
  mute('Mute', row: StripElement.mute),
  solo('Solo', row: StripElement.solo),
  soloSideways('Solo sideways', row: StripElement.solo),
  meter('Meter', row: StripElement.meter),
  scale('Scale'),
  icon('Icon'),
  number('Number'),
  phantom('48V');

  final String label;
  final StripElement? row;
  final StripPreview? preview;
  const StripPart(this.label, {this.row, this.preview});

  bool shownIn(StripLayout layout) => switch (this) {
    gainValue => gain.shownIn(layout) && layout.showGainValue,
    soloSideways => solo.shownIn(layout) && layout.soloSideways,
    StripPart(:final preview?) =>
      layout.shows(StripElement.processing) &&
          layout.previews.contains(preview),
    StripPart(:final row?) => layout.shows(row),
    scale => layout.showScale,
    icon => layout.showArtwork,
    number => layout.showNumber,
    _ => layout.showPhantom,
  };

  StripLayout change(StripLayout layout, bool on) => switch (this) {
    // The value stands on the gain, so it brings that along.
    gainValue => (on ? gain.change(layout, true) : layout).copyWith(
      showGainValue: on,
    ),
    soloSideways => (on ? solo.change(layout, true) : layout).copyWith(
      soloSideways: on,
    ),
    // The first part turns the row back on by itself.
    StripPart(:final preview?)
        when on && !layout.shows(StripElement.processing) =>
      layout
          .copyWith(previews: {preview})
          .withVisibility(StripElement.processing, true),
    StripPart(:final preview?) => layout.withPreview(preview, on),
    StripPart(:final row?) => layout.withVisibility(row, on),
    scale => layout.copyWith(showScale: on),
    icon => layout.copyWith(showArtwork: on),
    number => layout.copyWith(showNumber: on),
    _ => layout.copyWith(showPhantom: on),
  };
}

class StripPartPicture extends StatelessWidget {
  final StripPart part;
  const StripPartPicture(this.part, {super.key});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    Widget key(String text, Color fill, Color ink) => Container(
      width: AppDesign.space2xl,
      height: AppDesign.spaceXl,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: fill,
        borderRadius: AppDesign.actionCorners,
      ),
      child: Text(
        text,
        style: AppDesign.type(
          AppDesign.controlLabel,
          color: ink,
          weight: FontWeight.w700,
        ),
      ),
    );
    Widget text(String value, Color color) => Text(
      value,
      maxLines: 1,
      style: AppDesign.type(
        AppDesign.controlLabel,
        color: color,
        weight: FontWeight.w700,
      ),
    );
    Widget mark(String text, Color fill, Color ink) => Container(
      width: AppDesign.spaceXl,
      height: AppDesign.spaceLg,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: fill,
        borderRadius: AppDesign.actionCorners,
      ),
      child: Text(
        text,
        style: AppDesign.type(
          AppDesign.caption,
          color: ink,
          weight: FontWeight.w700,
        ),
      ),
    );
    return switch (part) {
      StripPart.gainValue => text('24 dB', p.text),
      StripPart.source => Icon(
        Icons.input,
        size: AppDesign.iconSize,
        color: p.text,
      ),
      StripPart.groups => FittedBox(
        fit: BoxFit.scaleDown,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceXs / 2,
          children: [
            mark('D1', p.bus, p.inkOn(p.bus)),
            mark('M2', p.mute, p.onDanger),
          ],
        ),
      ),
      StripPart.button => Icon(
        Icons.crop_16_9,
        size: AppDesign.iconSize,
        color: p.text,
      ),
      StripPart.mute => key('M', p.mute, p.onDanger),
      StripPart.solo => key('S', p.solo, p.onSolo),
      StripPart.soloSideways => Icon(
        Icons.stay_current_landscape,
        size: AppDesign.iconSize,
        color: p.soloInk,
      ),
      StripPart.phantom => text('48V', p.phantom),
      StripPart.number => text('12', p.text),
      StripPart.icon => Icon(
        Icons.mic,
        size: AppDesign.iconSize,
        color: p.text,
      ),
      _ => CustomPaint(
        size: const Size(AppDesign.touchTarget, AppDesign.spaceXl),
        painter: _PartPainter(part, p),
      ),
    };
  }
}

class _PartPainter extends CustomPainter {
  final StripPart part;
  final ConsolePalette p;
  const _PartPainter(this.part, this.p);

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    final fill = Paint();
    void bar(double x, double y, double width, double height, Color color) =>
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(x, y, width, height),
            const Radius.circular(2),
          ),
          fill..color = color,
        );
    switch (part) {
      case StripPart.gain:
        bar(0, h / 2 - 4, w, 8, p.groove(p.control));
        bar(0, h / 2 - 4, w * .45, 8, p.meter);
        bar(w * .45 - 3, h / 2 - 8, 6, 16, p.panKnob);
      case StripPart.eq:
        final path = Path()
          ..moveTo(0, h * .55)
          ..cubicTo(w * .2, h * .55, w * .2, h * .1, w * .35, h * .1)
          ..cubicTo(w * .5, h * .1, w * .5, h * .9, w * .68, h * .9)
          ..cubicTo(w * .82, h * .9, w * .8, h * .5, w, h * .5);
        canvas.drawPath(
          path,
          Paint()
            ..color = p.text
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2,
        );
      // A gate opens above its threshold; a compressor bends down there.
      case StripPart.gate || StripPart.comp:
        final gate = part == StripPart.gate;
        final x = w * .5;
        canvas.drawPath(
          Path()..addPolygon(
            gate
                ? [
                    Offset(w * .2, h),
                    Offset(x, h),
                    Offset(x, h / 2),
                    Offset(w * .8, 0),
                  ]
                : [
                    Offset(w * .2, h),
                    Offset(x, h * .4),
                    Offset(w * .8, h * .2),
                  ],
            false,
          ),
          Paint()
            ..color = p.readable(p.comp)
            ..style = PaintingStyle.stroke
            ..strokeJoin = StrokeJoin.round
            ..strokeWidth = 2.5,
        );
      case StripPart.sends:
        for (final (i, share) in const [.75, .45].indexed) {
          final y = h * (.25 + i * .5);
          bar(0, y - 3, w, 6, p.groove(p.control));
          bar(0, y - 3, w * share, 6, p.display.bus);
          bar(w * share - 2, y - 5, 4, 10, p.panKnob);
        }
      // One voice turned up over the others.
      case StripPart.automix:
        for (final (i, level) in const [.35, 1.0, .35, .2].indexed) {
          bar(
            w * .16 + i * w * .18,
            h * (1 - level),
            6,
            h * level,
            i == 1 ? p.readable(p.meter) : p.control,
          );
        }
      case StripPart.pan:
        canvas.drawPath(
          Path()
            ..moveTo(0, h * .2)
            ..lineTo(w / 2, h * .42)
            ..lineTo(w, h * .2)
            ..lineTo(w, h * .8)
            ..lineTo(w / 2, h * .58)
            ..lineTo(0, h * .8)
            ..close(),
          fill..color = p.panShape,
        );
        bar(w / 2 - 4, h * .1, 8, h * .8, p.panKnob);
      case StripPart.meter:
        for (final (i, level) in const [.55, .85, .4].indexed) {
          final x = w * .2 + i * w * .23;
          bar(x, 0, 6, h, p.groove(p.control));
          bar(x, h * (1 - level), 6, h * level, p.meter);
        }
      case StripPart.scale:
        bar(w * .3, 0, 3, h, p.control);
        for (var i = 0; i < 5; i++) {
          bar(
            w * .45,
            h * i / 4 - (i == 4 ? 2 : 0),
            i.isEven ? 14 : 8,
            2,
            p.text,
          );
        }
      default:
    }
  }

  @override
  bool shouldRepaint(_PartPainter old) => old.part != part || old.p != p;
}

/// A strip drawn from its layout: the same rows in the same order.
class StripPicture extends StatelessWidget {
  final StripLayout layout;
  final Color color;
  const StripPicture(this.layout, {super.key, required this.color});

  @override
  Widget build(BuildContext context) => CustomPaint(
    size: Size.infinite,
    painter: _StripPainter(layout, color, ConsolePalette.of(context)),
  );
}

class _StripPainter extends CustomPainter {
  final StripLayout layout;
  final Color color;
  final ConsolePalette p;
  const _StripPainter(this.layout, this.color, this.p);

  @override
  void paint(Canvas canvas, Size size) {
    const gap = 2.0;
    final rows = layout.visibleOrder;
    final unit = size.height / 14;
    double height(StripElement row) =>
        switch (row) {
          StripElement.processing => layout.previews.length * 1.3,
          StripElement.nameplate => 1.8,
          _ => 1.1,
        } *
        unit;
    final fixed = rows
        .where((row) => row != StripElement.fader)
        .fold<double>(0, (sum, row) => sum + height(row) + gap);
    final fill = Paint();
    void box(Rect rect, Color color) => canvas.drawRRect(
      RRect.fromRectAndRadius(rect, const Radius.circular(2)),
      fill..color = color,
    );
    var y = 0.0;
    final w = size.width;
    for (final row in rows) {
      final h = row == StripElement.fader ? size.height - fixed : height(row);
      final rect = Rect.fromLTWH(0, y, w, h);
      switch (row) {
        case StripElement.processing:
          box(rect, p.display.well);
          final step = h / layout.previews.length;
          for (final (i, part)
              in StripPreview.values.where(layout.previews.contains).indexed) {
            final middle = y + step * (i + .5);
            box(Rect.fromLTWH(3, middle - 1, w - 6, 2), switch (part) {
              StripPreview.gain => p.meter,
              StripPreview.eq => p.display.text,
              StripPreview.gate || StripPreview.comp => p.comp,
            });
          }
        case StripElement.source ||
            StripElement.automix ||
            StripElement.groups ||
            StripElement.buttons ||
            StripElement.sends:
          box(rect, p.display.well);
          box(
            Rect.fromLTWH(3, rect.center.dy - 1, w * .6, 2),
            row == StripElement.automix ? p.meter : p.display.bus,
          );
        case StripElement.pan:
          box(Rect.fromLTWH(3, rect.center.dy - 1, w - 6, 2), p.panShape);
          box(
            Rect.fromCenter(center: rect.center, width: 4, height: h),
            p.panKnob,
          );
        case StripElement.mute:
          box(rect, p.mute);
        case StripElement.solo:
          box(rect, p.solo);
        case StripElement.nameplate:
          box(rect, color);
        case StripElement.fader:
          box(rect, p.well);
          if (layout.showMeter) {
            box(
              Rect.fromLTWH(3, y + 4, 5, h - 8),
              p.groove(Colors.transparent),
            );
            box(Rect.fromLTWH(4, y + h * .4, 3, h * .55), p.meter);
          }
          box(Rect.fromLTWH(w * .6, y + 4, 2, h - 8), p.groove(p.control));
          box(
            Rect.fromCenter(
              center: Offset(w * .6 + 1, y + h * .35),
              width: w * .4,
              height: 6,
            ),
            p.panKnob,
          );
        case StripElement.meter:
      }
      y += h + gap;
    }
  }

  @override
  bool shouldRepaint(_StripPainter old) =>
      old.layout != layout || old.color != color || old.p != p;
}

/// A page in small: one bar for each channel in the colour of its name, none for
/// an empty place, or the arranged controls where they are.
class PagePicture extends StatelessWidget {
  final List<Color?> channels;
  final MusicianLayout? arranged;

  /// Colour of the main strip at the end. Without one it is not drawn.
  final Color? main;
  const PagePicture(this.channels, {super.key, this.arranged, this.main});

  @override
  Widget build(BuildContext context) => CustomPaint(
    size: Size.infinite,
    painter: _PagePainter(channels, arranged, main, ConsolePalette.of(context)),
  );
}

class _PagePainter extends CustomPainter {
  final List<Color?> channels;
  final MusicianLayout? arranged;
  final Color? main;
  final ConsolePalette p;
  const _PagePainter(this.channels, this.arranged, this.main, this.p);

  @override
  void paint(Canvas canvas, Size size) {
    final fill = Paint();
    void box(Rect rect, Color color) => canvas.drawRRect(
      RRect.fromRectAndRadius(rect, const Radius.circular(2)),
      fill..color = color,
    );
    final tiles = arranged?.tiles;
    if (tiles != null) {
      final docked = arranged!.main && main != null ? size.width / 9 : 0.0;
      final screens = arranged!.screens.clamp(1, 3);
      final screen = Size((size.width - docked) / screens, size.height);
      final cell = Size(
        screen.width / MusicianLayout.columns,
        screen.height / MusicianLayout.rows,
      );
      for (final tile in tiles) {
        if (tile.screen >= screens) continue;
        paintPiece(
          canvas,
          tile.control,
          Rect.fromLTWH(
            tile.screen * screen.width + tile.x * cell.width,
            tile.y * cell.height,
            tile.width * cell.width,
            tile.height * cell.height,
          ).deflate(.5),
          p,
        );
      }
      if (docked > 0) {
        paintPiece(
          canvas,
          MusicianControl.strip,
          Rect.fromLTWH(
            size.width - docked,
            0,
            docked,
            size.height,
          ).deflate(.5),
          p,
          color: main,
        );
      }
      return;
    }
    const most = 12, least = 6;
    final shown = channels.take(most).toList();
    final places = shown.length.clamp(least, most) + (main == null ? 0 : 1);
    final step = size.width / places;
    final foot = size.height * .18;
    for (var i = 0; i < places; i++) {
      final color = main != null && i == places - 1
          ? main
          : shown.elementAtOrNull(i);
      final strip = Rect.fromLTWH(i * step + 1, 0, step - 2, size.height);
      if (color == null) {
        canvas.drawRRect(
          RRect.fromRectAndRadius(strip.deflate(.5), const Radius.circular(2)),
          Paint()
            ..color = p.line
            ..style = PaintingStyle.stroke,
        );
        continue;
      }
      box(
        Rect.fromLTWH(strip.left, 0, strip.width, size.height - foot - 2),
        main != null && i == places - 1 ? p.masterWell : p.well,
      );
      box(
        Rect.fromCenter(
          center: Offset(strip.center.dx, (size.height - foot - 2) / 2),
          width: 1.5,
          height: size.height - foot - 8,
        ),
        p.groove(Colors.transparent),
      );
      box(
        Rect.fromCenter(
          center: Offset(strip.center.dx, size.height * .45),
          width: step - 3,
          height: 4,
        ),
        p.panKnob,
      );
      box(
        Rect.fromLTWH(strip.left, size.height - foot, strip.width, foot),
        color,
      );
    }
  }

  @override
  bool shouldRepaint(_PagePainter old) =>
      !listEquals(old.channels, channels) ||
      old.arranged != arranged ||
      old.main != main ||
      old.p != p;
}

/// What a kind of piece looks like, in small.
class PiecePicture extends StatelessWidget {
  final MusicianControl control;
  const PiecePicture(this.control, {super.key});

  @override
  Widget build(BuildContext context) => CustomPaint(
    size: Size.infinite,
    painter: _PiecePainter(control, ConsolePalette.of(context)),
  );
}

class _PiecePainter extends CustomPainter {
  final MusicianControl control;
  final ConsolePalette p;
  const _PiecePainter(this.control, this.p);

  @override
  void paint(Canvas canvas, Size size) {
    // Strips, faders and meters are narrow.
    final narrow = switch (control) {
      MusicianControl.strip ||
      MusicianControl.fader ||
      MusicianControl.level ||
      MusicianControl.meter => size.height / 2,
      MusicianControl.group => size.height * .75,
      _ => size.width,
    };
    paintPiece(
      canvas,
      control,
      Rect.fromCenter(
        center: size.center(Offset.zero),
        width: narrow,
        height: control == MusicianControl.button
            ? size.height * .6
            : size.height,
      ),
      p,
    );
  }

  @override
  bool shouldRepaint(_PiecePainter old) => old.control != control || old.p != p;
}

/// Draws a piece as small as it has to be. [color] is that of the name.
void paintPiece(
  Canvas canvas,
  MusicianControl control,
  Rect rect,
  ConsolePalette p, {
  Color? color,
}) {
  final fill = Paint();
  void box(Rect rect, Color color) => canvas.drawRRect(
    RRect.fromRectAndRadius(rect, const Radius.circular(2)),
    fill..color = color,
  );
  final w = rect.width, h = rect.height;
  Rect part(double x, double y, double width, double height) =>
      Rect.fromLTWH(rect.left + x * w, rect.top + y * h, width * w, height * h);
  void cap(double y) => box(part(.1, y, .8, .09), p.panKnob);
  switch (control) {
    case MusicianControl.strip:
      box(part(0, 0, 1, .82), p.well);
      box(part(.1, .05, .8, .1), p.groove(p.control));
      box(part(.1, .19, .8, .08), p.mute);
      cap(.5);
      box(part(0, .85, 1, .15), color ?? p.keyBorder);
    case MusicianControl.fader || MusicianControl.level:
      box(part(0, 0, 1, .82), p.well);
      box(part(.45, .06, .1, .7), p.groove(p.control));
      cap(.35);
      box(part(0, .85, 1, .15), color ?? p.keyBorder);
    case MusicianControl.group:
      // One cap over several channels.
      box(part(0, 0, 1, .82), p.well);
      for (final x in const [.18, .47, .76]) {
        box(part(x, .06, .06, .7), p.groove(p.control));
      }
      cap(.35);
      for (final x in const [0.0, .35, .7]) {
        box(part(x, .85, .3, .15), color ?? p.keyBorder);
      }
    case MusicianControl.meter:
      box(part(.25, 0, .5, 1), p.groove(p.well));
      box(part(.25, .4, .5, .6), p.display.meterGreen);
    case MusicianControl.meters:
      const levels = [.5, .8, .35, .6, .9, .45, .7, .3];
      for (final (i, level) in levels.indexed) {
        box(
          part(i / levels.length, 1 - level, .7 / levels.length, level),
          p.readable(p.meterGreen),
        );
      }
    case MusicianControl.eq:
      box(rect, p.display.well);
      final curve = Path()
        ..moveTo(rect.left, rect.top + h * .75)
        ..cubicTo(
          rect.left + w * .3,
          rect.top + h * .75,
          rect.left + w * .25,
          rect.top + h * .3,
          rect.left + w * .5,
          rect.top + h * .3,
        )
        ..cubicTo(
          rect.left + w * .75,
          rect.top + h * .3,
          rect.left + w * .7,
          rect.top + h * .6,
          rect.right,
          rect.top + h * .6,
        );
      canvas.drawPath(
        curve,
        Paint()
          ..color = p.display.text
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.5,
      );
    case MusicianControl.mute:
      box(rect, p.mute);
    case MusicianControl.button || MusicianControl.shortcut:
      box(rect, p.keyBorder);
      box(part(.2, .4, .6, .2), p.inkOn(p.keyBorder));
  }
}
