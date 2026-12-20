import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../design.dart';
import '../musician_layout.dart';

/// A common logical grid keeps saved positions the same on phone and tablet.
/// Narrow windows scroll instead of shrinking buttons below touch size.
class MusicianGrid extends StatelessWidget {
  final MusicianLayout layout;
  final Widget Function(int index, Size step) builder;
  final void Function(int x, int y)? add;
  const MusicianGrid({super.key, required this.layout, required this.builder, this.add});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const columns = MusicianLayout.columns;
      const gap = AppDesign.spaceSm;
      final edit = add != null;
      final rows = edit
          ? (layout.rows + 3).clamp(6, MusicianLayout.maxRows)
          : math.max(1, layout.rows);
      final width = math.max(64.0, (box.maxWidth - gap) / columns);
      // Adding a row while moving a tile must not shrink its drag step.
      final height = edit
          ? ((box.maxHeight - gap) / 6).clamp(84.0, 148.0)
          : ((box.maxHeight - gap) / math.max(3, rows)).clamp(84.0, 420.0);
      final step = Size(width, height);
      final colors = ConsolePalette.of(context);
      final spaces = [
        if (edit)
          for (var y = 0; y < rows; y++)
            for (var x = 0; x < columns; x++)
              if (!layout.tiles.any((t) => t.x <= x && t.right > x && t.y <= y && t.bottom > y))
                (x, y),
      ];
      Widget place(int x, int y, int w, int h, Widget tile, Key key) => Positioned(
        key: key,
        left: x * width + gap,
        top: y * height + gap,
        width: w * width - gap,
        height: h * height - gap,
        child: tile,
      );
      return SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: SizedBox(
          width: width * columns + gap,
          child: SingleChildScrollView(
            primary: false,
            child: SizedBox(
              height: rows * height + gap,
              child: Stack(
                children: [
                  if (edit)
                    Positioned.fill(child: CustomPaint(painter: _AlignmentDots(colors, step, gap))),
                  for (final (x, y) in spaces)
                    place(
                      x,
                      y,
                      1,
                      1,
                      Semantics(
                        label: 'Add control, row ${y + 1}, column ${x + 1}',
                        button: true,
                        child: Material(
                          type: MaterialType.transparency,
                          child: InkWell(
                            borderRadius: AppDesign.radius,
                            onTap: () => add!(x, y),
                            child: (x, y) == spaces.first
                                ? Center(
                                    child: Icon(
                                      Icons.add_circle_outline,
                                      size: 28,
                                      color: colors.mutedText,
                                    ),
                                  )
                                : null,
                          ),
                        ),
                      ),
                      ValueKey((x, y)),
                    ),
                  for (final (index, tile) in layout.tiles.indexed)
                    place(
                      tile.x,
                      tile.y,
                      tile.width,
                      tile.height,
                      builder(index, step),
                      ValueKey(index),
                    ),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

// Use one add affordance and mark the cell corners. Every free cell is
// still independently reachable with touch, keyboard and VoiceOver.
class _AlignmentDots extends CustomPainter {
  final ConsolePalette palette;
  final Size step;
  final double gap;
  const _AlignmentDots(this.palette, this.step, this.gap);

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = palette.mutedText.withValues(alpha: .52);
    for (var x = gap / 2; x < size.width; x += step.width) {
      for (var y = gap / 2; y < size.height; y += step.height) {
        canvas.drawCircle(Offset(x, y), 1.6, paint);
      }
    }
  }

  @override
  bool shouldRepaint(_AlignmentDots oldDelegate) =>
      oldDelegate.palette != palette || oldDelegate.step != step || oldDelegate.gap != gap;
}

class MusicianLabel extends StatelessWidget {
  final String text;
  final Color? color;
  final bool secondary;
  const MusicianLabel(this.text, {super.key, this.color, this.secondary = false});

  @override
  Widget build(BuildContext context) => SizedBox(
    height: secondary ? 16 : 20,
    child: LayoutBuilder(
      builder: (context, box) => FittedBox(
        fit: BoxFit.scaleDown,
        // Keep the identifying suffix on short names on a narrow phone
        // strip. Bound the shrink so long custom names still ellipsize.
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: box.maxWidth * (secondary ? 1.12 : 1.32)),
          child: Text(
            text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: mixerType(
              context,
              secondary ? 12 : 15,
              weight: secondary ? FontWeight.w500 : FontWeight.w700,
              color:
                  color ??
                  (secondary ? ConsolePalette.of(context).mutedText : ConsolePalette.of(context).text),
            ),
          ),
        ),
      ),
    ),
  );
}
