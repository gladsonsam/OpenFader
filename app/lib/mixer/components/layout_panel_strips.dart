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
                        ? part.row == StripElement.solo
                              ? 'Strip too narrow'
                              : 'No room'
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
        _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceMd,
          children: [
            for (final (label, preset) in _presets)
              _Tile(
                label: '$label strip',
                caption: label,
                height: _lookHeight,
                onTap: () => edit.strips((_) => preset),
                child: _look(preset, palette.mutedText),
              ),
            for (final saved in edit.savedStrips)
              Builder(
                builder: (anchor) => _Tile(
                  label: 'Saved strip ${saved.name}',
                  caption: saved.name,
                  height: _lookHeight,
                  onTap: () => _saved(anchor, saved),
                  child: _look(
                    saved.layout(edit.kind ?? StripKind.input),
                    palette.text,
                  ),
                ),
              ),
            _Tile(
              label: 'Save these strips',
              caption: 'Save',
              height: _lookHeight,
              onTap: () => _save(context),
              child: const Icon(Icons.add),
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

  static const _lookHeight = AppDesign.touchTarget * 2;

  Widget _look(StripLayout layout, Color color) => SizedBox(
    width: AppDesign.spaceXl,
    child: StripPicture(layout, color: color),
  );

  Future<void> _save(BuildContext context) async {
    final edit = controller.edit;
    final name = await showConsoleTextInput(
      context,
      title: 'Save strips',
      fieldLabel: 'Strip name',
      confirmLabel: 'Save',
      maxLength: 24,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return _presets.any((preset) => preset.$1.toLowerCase() == name) ||
                edit.savedStrips.any((s) => s.name.toLowerCase() == name)
            ? 'Choose a different name.'
            : null;
      },
    );
    if (name != null && edit.active) edit.saveStrips(name.trim());
  }

  Future<void> _saved(BuildContext anchor, SavedStrips saved) async {
    final edit = controller.edit;
    final action = await showAnchoredMenu<VoidCallback>(anchor, [
      PopupMenuItem(
        value: () => edit.useStrips(saved),
        child: const Text('Use'),
      ),
      PopupMenuItem(
        value: () => edit.saveStrips(saved.name, replaced: saved),
        child: const Text('Replace with these strips'),
      ),
      PopupMenuItem(
        value: () => edit.deleteStrips(saved),
        child: const Text('Delete'),
      ),
    ]);
    if (edit.active) action?.call();
  }

  static const _partHeight = AppDesign.controlHeight + AppDesign.spaceSm;
}
