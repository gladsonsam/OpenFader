import 'package:material_ui/material_ui.dart';

import '../core/take_report.dart';
import '../ui/console.dart';

/// A take from its start to its end: its songs, and the places where something
/// was wrong. A tap plays the nearest of them.
class ReportTimeline extends StatelessWidget {
  const ReportTimeline({
    super.key,
    required this.report,
    required this.notes,
    required this.heard,
    required this.onPlace,
  });
  final TakeReport report;
  final List<ReportNote> notes;
  final ReportPlace? heard;
  final ValueChanged<ReportPlace>? onPlace;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final places = [
      for (final note in notes)
        if (note.urgent) ...note.places,
    ];
    // The same places have keys with names in the list below.
    return ExcludeSemantics(
      child: LayoutBuilder(
        builder: (context, box) {
          final width = box.maxWidth;
          double x(num frame) => frame / report.frames * width;
          return GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapUp: places.isEmpty || onPlace == null
                ? null
                : (tap) {
                    double away(ReportPlace place) =>
                        (x(place.frame) - tap.localPosition.dx).abs();
                    final nearest = places.reduce(
                      (a, b) => away(a) <= away(b) ? a : b,
                    );
                    if (away(nearest) <= AppDesign.touchTarget / 2) {
                      onPlace!(nearest);
                    }
                  },
            child: SizedBox(
              height: AppDesign.controlHeight + AppDesign.spaceMd,
              child: Stack(
                children: [
                  Positioned(
                    left: 0,
                    right: 0,
                    top: AppDesign.spaceMd,
                    bottom: 0,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: p.well,
                        borderRadius: AppDesign.actionCorners,
                        border: Border.all(color: p.panelLine),
                      ),
                    ),
                  ),
                  for (final song in report.songs)
                    Positioned(
                      left: x(song.start) + 1,
                      width: (x(song.end - song.start) - 2).clamp(
                        2.0,
                        width,
                      ),
                      top: AppDesign.spaceMd + AppDesign.spaceXs,
                      bottom: AppDesign.spaceXs,
                      child: Container(
                        decoration: BoxDecoration(
                          color: p.arrangementBlue.withValues(alpha: .28),
                          borderRadius: BorderRadius.circular(
                            AppDesign.spaceXs,
                          ),
                        ),
                        padding: const EdgeInsets.symmetric(
                          horizontal: AppDesign.spaceXs,
                        ),
                        alignment: Alignment.center,
                        child: x(song.end - song.start) < AppDesign.touchTarget
                            ? null
                            : ConsoleText(
                                song.name,
                                role: ConsoleTextRole.caption,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                shrinks: false,
                              ),
                      ),
                    ),
                  for (final place in places)
                    Positioned(
                      left: (x(place.frame) - AppDesign.spaceSm).clamp(
                        0.0,
                        width - AppDesign.spaceLg,
                      ),
                      width: AppDesign.spaceLg,
                      top: 0,
                      bottom: 0,
                      child: CustomPaint(
                        painter: _Pin(
                          place == heard ? p.accent : p.warningInk,
                          p.well,
                        ),
                      ),
                    ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }
}

class _Pin extends CustomPainter {
  const _Pin(this.color, this.edge);
  final Color color, edge;

  @override
  void paint(Canvas canvas, Size size) {
    final x = size.width / 2;
    const r = AppDesign.spaceSm - 2;
    canvas
      ..drawLine(
        Offset(x, r),
        Offset(x, size.height),
        Paint()
          ..color = color
          ..strokeWidth = 2,
      )
      ..drawCircle(Offset(x, r + 1), r + 1, Paint()..color = edge)
      ..drawCircle(Offset(x, r + 1), r, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_Pin old) => old.color != color || old.edge != edge;
}
