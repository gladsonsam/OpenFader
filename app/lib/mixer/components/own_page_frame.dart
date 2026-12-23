part of 'own_page.dart';

/// Screens of a phone in an edit on a wide window: beside each other, about as
/// large as they are there.
class _Frame {
  final PageSize size;

  /// One screen with its share of the frame, and how many are in sight.
  final Size screen;
  final int room;
  const _Frame._(this.size, this.screen, this.room);

  factory _Frame(PageSize size, Size box) {
    final real = PageFit.screenOf(size);
    final height = math.max(
      1.0,
      box.height - _SizeTitle.height - AppDesign.spaceLg - AppDesign.spaceXs,
    );
    final width = math.min(real.width, height * real.width / real.height);
    final across = PageFit.across(size);
    // Whole windows, a little smaller if one more fits that way.
    final windows = math.max(1, (box.width / (width * across) + .25).floor());
    final room = windows * across;
    final fitted = math.min(width, box.width / room);
    return _Frame._(
      size,
      Size(
        fitted,
        size == PageSize.phone
            ? height
            : math.min(height, fitted * real.height / real.width),
      ),
      room,
    );
  }

  /// Between the edge of a screen and its pieces. Two screens beside each
  /// other in one window have the frame around both.
  static EdgeInsets inset(PageSize size, int screen) {
    final across = PageFit.across(size), at = screen % across;
    return EdgeInsets.fromLTRB(
      at == 0 ? AppDesign.spaceSm : 0,
      AppDesign.spaceXs,
      at == across - 1 ? AppDesign.spaceSm : 0,
      AppDesign.spaceXs,
    );
  }
}

/// The line around one window, of which this is the part at one screen.
class _FramePainter extends CustomPainter {
  final PageSize size;
  final int screen;
  final ConsolePalette p;
  const _FramePainter(this.size, this.screen, this.p);

  @override
  void paint(Canvas canvas, Size box) {
    final across = PageFit.across(size), at = screen % across;
    canvas
      ..save()
      ..clipRect(Offset.zero & box)
      ..drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(
            -at * box.width,
            0,
            across * box.width,
            box.height,
          ).deflate(AppDesign.spaceXs / 2),
          const Radius.circular(AppDesign.spaceMd),
        ),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2
          ..color = p.panelLine,
      )
      ..restore();
  }

  @override
  bool shouldRepaint(_FramePainter old) =>
      old.size != size || old.screen != screen || old.p != p;
}

/// Which size is shown, and the way back to the page arranging itself.
class _SizeTitle extends StatelessWidget {
  static const height = AppDesign.controlHeight;
  final LayoutEdit edit;
  const _SizeTitle(this.edit);

  @override
  Widget build(BuildContext context) => SizedBox(
    height: height,
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ConsoleText(
              edit.size.label,
              weight: FontWeight.w600,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (edit.ownSize)
            ConsoleButton(
              label: 'Arrange automatically',
              icon: Icons.restart_alt,
              onPressed: edit.arrangeItself,
            ),
        ],
      ),
    ),
  );
}

/// A page on a size that is too large to change here, drawn to fit.
class _LookedAt extends StatelessWidget {
  final OwnPageState page;
  const _LookedAt(this.page);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final size = page.edit.size, layout = page.layout;
    final across = PageFit.across(size), screen = PageFit.screenOf(size);
    final whole = Size(screen.width * across, screen.height);
    final windows = (math.max(1, layout.screens) / across).ceil();
    page._fitButtons();
    Widget window(int first) => Row(
      children: [
        for (var at = first; at < first + across; at++)
          SizedBox.fromSize(
            size: screen,
            child: StripNames(
              fit: page._namesFor(screen.width),
              child: Stack(
                fit: StackFit.expand,
                children: [
                  for (final tile in layout.on(at))
                    if (page._missing(tile) == null)
                      Positioned.fromRect(
                        rect: OwnPageState._rect(tile, screen),
                        child: _Inert(
                          page: page,
                          tile: tile,
                          missing: null,
                          name: _pieceName(page.controller, tile),
                        ),
                      ),
                ],
              ),
            ),
          ),
      ],
    );
    return Column(
      children: [
        _SizeTitle(page.edit),
        Expanded(
          child: LayoutBuilder(
            builder: (context, box) {
              final width = math.min(
                box.maxWidth - 2 * AppDesign.spaceSm,
                (box.maxHeight - AppDesign.spaceSm) *
                    whole.width /
                    whole.height,
              );
              return SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(
                  AppDesign.spaceSm,
                  0,
                  AppDesign.spaceSm,
                  AppDesign.spaceSm,
                ),
                child: Wrap(
                  spacing: AppDesign.spaceSm,
                  runSpacing: AppDesign.spaceSm,
                  children: [
                    for (var i = 0; i < windows; i++)
                      Semantics(
                        label: '${size.label}, ${i + 1} of $windows',
                        excludeSemantics: true,
                        child: Container(
                          width: width,
                          height: width * whole.height / whole.width,
                          foregroundDecoration: BoxDecoration(
                            borderRadius: AppDesign.radius,
                            border: Border.all(color: p.panelLine, width: 2),
                          ),
                          clipBehavior: Clip.antiAlias,
                          decoration: BoxDecoration(
                            color: p.background,
                            borderRadius: AppDesign.radius,
                          ),
                          child: FittedBox(
                            child: SizedBox.fromSize(
                              size: whole,
                              child: window(i * across),
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}
