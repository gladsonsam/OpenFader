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

  String? _reason(StripPart part) => switch (part) {
    StripPart(:final preview?) => controller.edit.previewUnavailable(preview),
    StripPart(:final row?) => controller.edit.unavailable(row),
    _ => null,
  };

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
    final shownSends = [
      for (final send in controller.stripSends(layout)) send.key,
    ];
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
                  selected: edit.pageOnly == only,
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
            for (final kind in <StripKind?>[null, ...StripKind.values])
              Expanded(
                child: _Tile(
                  label: kind == null ? 'All strips' : kind.label,
                  caption: kind == null ? 'All' : kind.label,
                  height: AppDesign.touchTarget * 2.5,
                  selected: edit.kind == kind,
                  onTap: () => edit.target(kind: kind),
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    spacing: AppDesign.spaceXs / 2,
                    children: [
                      for (final shown
                          in kind == null ? StripKind.values : [kind])
                        SizedBox(
                          width: kind == null
                              ? AppDesign.spaceLg
                              : AppDesign.spaceXl,
                          child: StripPicture(
                            controller.stripLayout(shown),
                            color: color(shown),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
          ],
        ),
        const _Heading('Show'),
        _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceMd,
          children: [
            for (final part in StripPart.values)
              Builder(
                builder: (context) {
                  final reason = _reason(part);
                  final on = reason == null && part.shownIn(layout);
                  return _Tile(
                    label: part.label,
                    caption: part.label,
                    reason: reason,
                    on: on,
                    note: on && edit.hasNoRoom(part.preview ?? part.row ?? part)
                        ? 'No room'
                        : null,
                    height: _partHeight,
                    onTap: () =>
                        edit.strips((layout) => part.change(layout, !on)),
                    child: StripPartPicture(part),
                  );
                },
              ),
          ],
        ),
        if (controller.edit.unavailable(StripElement.sends) == null &&
            layout.shows(StripElement.sends)) ...[
          const _Heading('Sends'),
          _Tiles(
            least: AppDesign.touchTarget + AppDesign.spaceMd,
            children: [
              for (final send in controller.store.stripSends)
                _Tile(
                  label: 'Send to ${send.name}',
                  on: shownSends.contains(send.key),
                  onTap: () => edit.toggleSend(send.key),
                  child: ConsoleText(
                    send.name,
                    role: ConsoleTextRole.caption,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
            ],
          ),
        ],
        const _Heading('Start from'),
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final (label, preset) in _presets)
              Expanded(
                child: _Tile(
                  label: '$label strip',
                  caption: label,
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
        _gap,
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final (label, caption, icon, action) in [
              (
                'Automatic sizes',
                'Auto size',
                Icons.height,
                edit.automaticSizes,
              ),
              (
                'Use these strips on every page',
                'Everywhere',
                Icons.filter_none,
                custom ? edit.useEverywhere : null,
              ),
              (
                'Same strips as other pages',
                'Reset page',
                Icons.restart_alt,
                custom ? edit.clearPageStrips : null,
              ),
            ])
              Expanded(
                child: _Tile(
                  label: label,
                  caption: caption,
                  height: _partHeight,
                  onTap: action,
                  child: Icon(icon, size: AppDesign.iconSize),
                ),
              ),
          ],
        ),
      ],
    );
  }

  static const _partHeight = AppDesign.controlHeight + AppDesign.spaceSm;
}
