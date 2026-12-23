part of 'layout_panel.dart';

IconData _sizeIcon(PageSize size) => switch (size) {
  PageSize.computer => Icons.desktop_windows_outlined,
  PageSize.phone => Icons.smartphone,
  PageSize.side => Icons.stay_current_landscape,
};

/// The sizes of window an own page is arranged for. The marked one is shown
/// and changed.
class _SizeKeys extends StatelessWidget {
  final MixerController controller;
  const _SizeKeys(this.controller);

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceXs,
    children: [
      for (final size in PageSize.values)
        _SizeKey(
          size: size,
          open: size == controller.edit.size,
          onPressed: () => controller.edit.showSize(size),
        ),
    ],
  );
}

class _SizeKey extends StatelessWidget {
  final PageSize size;
  final bool open;
  final VoidCallback onPressed;

  /// What it does, where that is not to show [size].
  final String? label;
  const _SizeKey({
    required this.size,
    required this.open,
    required this.onPressed,
    this.label,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Stack(
      children: [
        ConsoleIconButton(
          label: label ?? size.label,
          selected: open,
          onPressed: onPressed,
          child: Icon(_sizeIcon(size), color: open ? p.text : p.mutedText),
        ),
        if (open)
          Positioned.fill(
            top: (AppDesign.touchTarget - AppDesign.keyRegularHeight) / 2,
            bottom: (AppDesign.touchTarget - AppDesign.keyRegularHeight) / 2,
            child: IgnorePointer(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  borderRadius: AppDesign.actionCorners,
                  border: Border.all(
                    color: p.selectedLine,
                    width: p.selectedWidth,
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// The open page on every size, beside the key at [anchor].
Future<void> _showSizes(BuildContext anchor, MixerController controller) =>
    showAnchoredPopover<void>(
      label: 'Page sizes',
      anchor,
      (_) => _SizeMenu(controller.edit),
    );

class _SizeMenu extends StatelessWidget {
  final LayoutEdit edit;
  const _SizeMenu(this.edit);

  @override
  Widget build(BuildContext context) {
    void close(VoidCallback then) {
      Navigator.pop(context);
      then();
    }

    return SingleChildScrollView(
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          for (final size in PageSize.values)
            _Tile(
              label: size.label,
              selected: size == edit.size,
              height: _height + 2 * AppDesign.spaceSm,
              padding: const EdgeInsets.all(AppDesign.spaceSm),
              onTap: () => close(() => edit.showSize(size)),
              child: Row(
                spacing: AppDesign.spaceMd,
                children: [
                  SizedBox(
                    width: _width,
                    height: _height,
                    child: Center(
                      child: AspectRatio(
                        aspectRatio: _ratio(size),
                        child: PagePicture(const [], arranged: _first(size)),
                      ),
                    ),
                  ),
                  Icon(_sizeIcon(size), size: AppDesign.iconSize),
                  Expanded(
                    child: ConsoleText(
                      size.label,
                      weight: FontWeight.w600,
                      maxLines: 2,
                    ),
                  ),
                ],
              ),
            ),
          if (edit.ownSize)
            ConsoleButton(
              label: 'Arrange automatically',
              icon: Icons.restart_alt,
              onPressed: () => close(edit.arrangeItself),
            ),
        ],
      ),
    );
  }

  static const _width = AppDesign.touchTarget * 3;
  static const _height = AppDesign.touchTarget * 1.75;

  static double _ratio(PageSize size) {
    final screen = PageFit.screenOf(size);
    return screen.width * PageFit.across(size) / screen.height;
  }

  /// What is in sight first.
  PageLayout _first(PageSize size) => PageLayout([
    for (final tile in edit.pageOn(size)?.tiles ?? const <PagePiece>[])
      if (tile.screen < PageFit.across(size)) tile,
  ], main: false);
}
