part of 'layout_panel.dart';

/// What a strip shows, for one page or for all. The mixer beside it is the
/// preview; rows are moved and sized on the strips themselves.
class _StripsTab extends StatelessWidget {
  final MixerController controller;
  const _StripsTab(this.controller);

  static final _presets = [
    ('Full', StripLayout.full),
    ('Essential', StripLayout.essential),
    ('Monitor', StripLayout.monitor),
    ('Phone', StripLayout.phone),
  ];

  bool _shows(StripLayout layout, StripPart part) => switch (part) {
    StripPart.gain => _preview(layout, StripPreview.gain),
    StripPart.eq => _preview(layout, StripPreview.eq),
    StripPart.dynamics => _preview(layout, StripPreview.dynamics),
    StripPart.pan => layout.shows(StripElement.pan),
    StripPart.mute => layout.shows(StripElement.mute),
    StripPart.solo => layout.shows(StripElement.solo),
    StripPart.meter => layout.shows(StripElement.meter),
    StripPart.scale => layout.showScale,
    StripPart.icon => layout.showArtwork,
    StripPart.number => layout.showNumber,
    StripPart.phantom => layout.showPhantom,
    StripPart.wrap => layout.wrapName,
  };

  bool _preview(StripLayout layout, StripPreview part) =>
      layout.shows(StripElement.processing) && layout.previews.contains(part);

  StripLayout _change(StripLayout l, StripPart part, bool on) {
    StripLayout preview(StripPreview part) =>
        // The first part turns the row back on by itself.
        on && !l.shows(StripElement.processing)
        ? l
              .copyWith(previews: {part})
              .withVisibility(StripElement.processing, true)
        : l.withPreview(part, on);
    return switch (part) {
      StripPart.gain => preview(StripPreview.gain),
      StripPart.eq => preview(StripPreview.eq),
      StripPart.dynamics => preview(StripPreview.dynamics),
      StripPart.pan => l.withVisibility(StripElement.pan, on),
      StripPart.mute => l.withVisibility(StripElement.mute, on),
      StripPart.solo => l.withVisibility(StripElement.solo, on),
      StripPart.meter => l.withVisibility(StripElement.meter, on),
      StripPart.scale => l.copyWith(showScale: on),
      StripPart.icon => l.copyWith(showArtwork: on),
      StripPart.number => l.copyWith(showNumber: on),
      StripPart.phantom => l.copyWith(showPhantom: on),
      StripPart.wrap => l.copyWith(wrapName: on),
    };
  }

  String? _reason(StripPart part) {
    final edit = controller.edit;
    return switch (part) {
      StripPart.gain => edit.previewUnavailable(StripPreview.gain),
      StripPart.eq => edit.previewUnavailable(StripPreview.eq),
      StripPart.dynamics => edit.previewUnavailable(StripPreview.dynamics),
      StripPart.pan => edit.unavailable(StripElement.pan),
      StripPart.mute => edit.unavailable(StripElement.mute),
      StripPart.solo => edit.unavailable(StripElement.solo),
      _ => null,
    };
  }

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    final palette = ConsolePalette.of(context);
    if (controller.musicianLayout != null) {
      return Padding(
        padding: const EdgeInsets.only(top: AppDesign.spaceMd),
        child: _Tile(
          label: 'Arrange controls',
          caption: 'Arrange controls',
          height: AppDesign.touchTarget * 3,
          onTap: () => _arrange(context, controller),
          child: PagePicture(const [], arranged: controller.musicianLayout),
        ),
      );
    }
    final layout = edit.layout;
    final custom =
        controller.activeLayer.strips.isNotEmpty ||
        controller.activeLayer.width != 0;
    Color color(StripKind kind) => switch (kind) {
      StripKind.input => palette.tapes.first,
      StripKind.bus => palette.amber,
      StripKind.main => palette.bus,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final (only, label, icon) in const [
              (true, 'This page', Icons.crop_portrait),
              (false, 'Every page', Icons.filter_none),
            ])
              Expanded(
                child: _Tile(
                  label: label,
                  caption: label,
                  on: edit.pageOnly == only,
                  onTap: () => edit.target(pageOnly: only, kind: edit.kind),
                  child: Icon(icon, size: AppDesign.iconSize),
                ),
              ),
          ],
        ),
        const SizedBox(height: AppDesign.spaceSm),
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final kind in StripKind.values)
              Expanded(
                child: _Tile(
                  label: kind.label,
                  caption: kind.label,
                  height: AppDesign.touchTarget * 3,
                  on: edit.kind == null || edit.kind == kind,
                  // A second tap goes back to all of them.
                  onTap: () =>
                      edit.target(kind: edit.kind == kind ? null : kind),
                  child: SizedBox(
                    width: AppDesign.space2xl,
                    child: StripPicture(
                      controller.stripLayout(kind),
                      color: color(kind),
                    ),
                  ),
                ),
              ),
          ],
        ),
        _gap,
        _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceLg,
          children: [
            for (final part in StripPart.values)
              Builder(
                builder: (context) {
                  final reason = _reason(part);
                  final on = reason == null && _shows(layout, part);
                  return _Tile(
                    label: part.label,
                    reason: reason,
                    on: on,
                    onTap: () =>
                        edit.strips((layout) => _change(layout, part, !on)),
                    child: StripPartPicture(part),
                  );
                },
              ),
          ],
        ),
        _gap,
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final (label, preset) in _presets)
              Expanded(
                child: _Tile(
                  label: '$label strip',
                  height: AppDesign.touchTarget * 2,
                  onTap: () => edit.strips((_) => preset),
                  child: SizedBox(
                    width: AppDesign.spaceXl,
                    child: StripPicture(preset, color: palette.mutedText),
                  ),
                ),
              ),
          ],
        ),
        const SizedBox(height: AppDesign.spaceSm),
        _Actions([
          _action(
            'Automatic sizes',
            Icons.fit_screen_outlined,
            () => edit.automaticSizes(),
          ),
          _action(
            'Use these strips everywhere',
            Icons.copy_all,
            custom ? edit.useEverywhere : null,
          ),
          _action(
            'Back to the shared strips',
            Icons.restart_alt,
            custom ? edit.clearPageStrips : null,
          ),
        ]),
      ],
    );
  }
}
