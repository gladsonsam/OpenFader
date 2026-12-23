part of 'own_page.dart';

String _pieceName(MixerController controller, MusicianTile tile) {
  final name = tile.strip == null
      ? null
      : controller.pieceStrip(tile.strip!)?.name ??
            controller.musicianStripName(tile.strip!);
  return switch (tile.control) {
    MusicianControl.button => tile.button!.title,
    MusicianControl.group => controller.groupName(tile),
    MusicianControl.shortcut => tile.actionTitle(
      name ?? controller.musicianMixName(tile.mix),
      controller.musicianStripName,
    ),
    _ => [?name, tile.control.label.toLowerCase()].join(' '),
  };
}

/// The piece as it looks, but not to use.
class _Inert extends StatelessWidget {
  final OwnPageState page;
  final MusicianTile tile;

  /// Why it is not on the live page, or null.
  final String? missing;
  final String name;
  const _Inert({
    required this.page,
    required this.tile,
    required this.missing,
    required this.name,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    if (missing case final missing?) {
      return Padding(
        padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: AppDesign.radius,
            border: Border.all(color: p.panelLine),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
            child: LayoutBuilder(
              builder: (context, box) {
                final tall = box.maxHeight >= AppDesign.touchTarget * 2;
                return Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(
                      Icons.link_off,
                      size: tall
                          ? AppDesign.iconSize
                          : AppDesign.removeIconSize,
                      color: p.mutedText,
                    ),
                    ConsoleFitText(
                      [name],
                      leastSize: AppDesign.microText,
                      style: AppDesign.type(
                        AppDesign.caption,
                        color: p.mutedText,
                      ),
                    ),
                    if (tall)
                      ConsoleFitText(
                        [missing],
                        leastSize: AppDesign.microText,
                        wrap: true,
                        style: AppDesign.type(
                          AppDesign.minorText,
                          color: p.mutedText,
                        ),
                      ),
                  ],
                );
              },
            ),
          ),
        ),
      );
    }
    return Stack(
      fit: StackFit.expand,
      children: [
        ExcludeFocus(
          child: IgnorePointer(
            child: _PieceView(
              page: page,
              tile: tile,
              channel: tile.strip == null
                  ? null
                  : page.controller.pieceStrip(tile.strip!),
              plain: true,
            ),
          ),
        ),
        // This is what tells a locked piece from a live one.
        ColoredBox(color: p.background.withValues(alpha: .35)),
      ],
    );
  }
}

/// What follows the pointer.
class _PieceGhost extends StatelessWidget {
  final OwnPageState page;
  final MusicianTile tile;
  const _PieceGhost({required this.page, required this.tile});

  @override
  Widget build(BuildContext context) {
    final zoom = page.gestures.zoom;
    return LayoutBuilder(
      builder: (context, box) => FittedBox(
        fit: BoxFit.fill,
        child: SizedBox.fromSize(
          size: box.biggest / zoom,
          child: IgnorePointer(
            child: _PieceView(
              page: page,
              tile: tile,
              channel: tile.strip == null
                  ? null
                  : page.controller.pieceStrip(tile.strip!),
              plain: true,
            ),
          ),
        ),
      ),
    );
  }
}

/// A piece over the panel: letting go takes it off the page.
class _RemoveGhost extends StatelessWidget {
  final MusicianTile tile;
  final bool removes;
  const _RemoveGhost(this.tile, this.removes);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Center(
      child: removes
          ? Icon(
              Icons.delete_outline,
              size: AppDesign.space2xl,
              color: p.readable(p.mute),
            )
          : SizedBox.square(
              dimension: AppDesign.space2xl,
              child: PiecePicture(tile.control),
            ),
    );
  }
}

class _Handle extends StatelessWidget {
  final Offset at;
  final double zoom;
  final ValueChanged<PointerDownEvent> onPress;
  const _Handle({required this.at, required this.zoom, required this.onPress});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      label: 'Size',
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeUpLeftDownRight,
        child: Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: onPress,
          child: Center(
            child: Container(
              width: AppDesign.spaceLg / zoom,
              height: AppDesign.spaceLg / zoom,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: p.accent,
                border: Border.all(color: p.background, width: 2 / zoom),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A screen without pieces, in an edit.
class _EmptyScreen extends StatelessWidget {
  final VoidCallback onAdd;
  final VoidCallback? onRemove;
  const _EmptyScreen({required this.onAdd, required this.onRemove});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return CustomPaint(
      painter: _GridDots(p),
      child: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceSm,
          children: [
            ConsoleIconButton(
              label: 'Add a piece',
              filled: true,
              onPressed: onAdd,
              child: const Icon(Icons.add),
            ),
            if (onRemove case final remove?)
              ConsoleIconButton(
                label: 'Remove empty screen',
                filled: true,
                onPressed: remove,
                child: const Icon(Icons.delete_outline),
              ),
          ],
        ),
      ),
    );
  }
}

/// Where pieces snap to: every third column, and as far apart down.
class _GridDots extends CustomPainter {
  final ConsolePalette p;
  const _GridDots(this.p);

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = p.mutedText.withValues(alpha: .5);
    for (var x = 1; x < MusicianLayout.columns; x++) {
      for (var y = 2; y < MusicianLayout.rows; y += 2) {
        canvas.drawCircle(
          Offset(
            x * size.width / MusicianLayout.columns,
            y * size.height / MusicianLayout.rows,
          ),
          1,
          paint,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_GridDots old) => old.p != p;
}
