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

  /// Why a part is not offered. This mixer or these strips do not have it.
  String? _reason(StripPart part) => switch (part) {
    StripPart(:final preview?) => controller.edit.previewUnavailable(preview),
    StripPart(:final row?) => controller.edit.unavailable(row),
    _ => null,
  };

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    final layout = edit.layout;
    final picking = edit.picking, count = edit.picked.length;
    // Nothing is chosen that a tap could change.
    final none = picking && count == 0 ? 'Choose channels first' : null;
    final custom =
        controller.activeLayer.strips.isNotEmpty ||
        controller.activeLayer.width != 0;
    final reset = custom || controller.activeLayer.channelStrips.isNotEmpty;
    return _Groups([
      _Group(
        // On which strips, as that is chosen further down.
        switch (edit.kind) {
          _ when none != null => none,
          _ when picking => 'Show on $count ${count == 1 ? 'strip' : 'strips'}',
          null => 'Show on all strips',
          final kind => 'Show on ${kind.label.toLowerCase()}',
        },
        actions: [
          ConsoleMoreKey(
            actions: [
              if (!picking)
                ConsoleMoreAction(
                  'Automatic sizes',
                  Icons.height,
                  (_) => edit.automaticSizes(),
                ),
              // Only what would change something.
              if (edit.pickedDiffer)
                ConsoleMoreAction(
                  'Same as the page',
                  Icons.restart_alt,
                  (_) => edit.sameAsPage(),
                ),
              if (custom && !picking)
                ConsoleMoreAction(
                  'Use on every page',
                  Icons.filter_none,
                  semanticLabel: 'Use these strips on every page',
                  (_) => edit.useEverywhere(),
                ),
              if (reset && !picking)
                ConsoleMoreAction(
                  'Reset page',
                  Icons.restart_alt,
                  semanticLabel: 'Same strips as other pages',
                  (_) => edit.clearPageStrips(),
                ),
            ],
          ),
        ],
        children: [
          _Tiles(
            least: AppDesign.touchTarget + AppDesign.spaceMd,
            children: [
              for (final part in StripPart.values)
                if (_reason(part) == null)
                  Builder(
                    builder: (context) {
                      final on = part.shownIn(layout);
                      return _Tile(
                        label: part.label,
                        caption: part.label,
                        on: none == null ? on : null,
                        reason: none,
                        note:
                            none == null &&
                                on &&
                                edit.hasNoRoom(part.preview ?? part.row ?? part)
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
        ],
      ),
      ConsoleSections(
        children: [
          ConsoleLinkRow(
            label: 'Change',
            value: [
              picking
                  ? 'Selected channels'
                  : edit.pageOnly
                  ? 'This page'
                  : 'Every page',
              ?edit.kind?.label,
            ].join(', '),
            onPressed: (anchor) =>
                _showBeside(anchor, controller, 'What to change', _targets),
          ),
          ConsoleLinkRow(
            label: 'Start from',
            unavailableReason: none,
            onPressed: none != null
                ? null
                : (anchor) => _showBeside(
                    anchor,
                    controller,
                    'Start from',
                    (popup) => _looks(context, popup),
                  ),
          ),
          // Last, as it comes with the sends.
          if (none == null &&
              edit.unavailable(StripElement.sends) == null &&
              layout.shows(StripElement.sends))
            ConsoleLinkRow(
              label: 'Sends',
              value: '${controller.stripSends(layout).length}',
              onPressed: (anchor) =>
                  _showBeside(anchor, controller, 'Sends', _sends),
            ),
        ],
      ),
    ]);
  }

  List<Widget> _sends(BuildContext popup) {
    final edit = controller.edit;
    final shownSends = [
      for (final send in controller.stripSends(edit.layout)) send.key,
    ];
    return [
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
    ];
  }

  /// On which strips.
  List<Widget> _targets(BuildContext popup) {
    final edit = controller.edit;
    final palette = ConsolePalette.of(popup);
    final kinds = StripKind.values.where(edit.hasKind).toList();
    Color color(StripKind kind) => switch (kind) {
      StripKind.input => palette.tapes.first,
      StripKind.bus => palette.amber,
      StripKind.main => palette.bus,
    };
    return [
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
                selected: !edit.picking && edit.pageOnly == only,
                onTap: () => edit.target(pageOnly: only, kind: edit.kind),
                child: Icon(icon, size: AppDesign.iconSize),
              ),
            ),
          // The pieces of a page are changed one by one already.
          if (controller.pageLayout == null)
            Expanded(
              child: _Tile(
                label: 'Selected channels',
                caption: 'Selected channels',
                selected: edit.picking,
                onTap: () {
                  // The strips to tap are under this.
                  Navigator.pop(popup);
                  if (!edit.picking) edit.pick();
                },
                child: const Icon(Icons.checklist, size: AppDesign.iconSize),
              ),
            ),
        ],
      ),
      Row(
        spacing: AppDesign.spaceSm,
        children: [
          for (final kind in <StripKind?>[null, ...kinds])
            Expanded(
              child: _Tile(
                label: kind == null ? 'All strips' : kind.label,
                caption: kind == null ? 'All' : kind.label,
                height: AppDesign.touchTarget * 2.5,
                selected: !edit.picking && edit.kind == kind,
                onTap: () => edit.target(kind: kind),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  spacing: AppDesign.spaceXs / 2,
                  children: [
                    for (final shown in kind == null ? kinds : [kind])
                      SizedBox(
                        width: kind == null
                            ? AppDesign.spaceLg
                            : AppDesign.spaceXl,
                        child: StripPicture(
                          edit.pictured(shown),
                          color: color(shown),
                        ),
                      ),
                  ],
                ),
              ),
            ),
        ],
      ),
    ];
  }

  /// Strips to begin with. [context] is the panel, which stays.
  List<Widget> _looks(BuildContext context, BuildContext popup) {
    final edit = controller.edit;
    final palette = ConsolePalette.of(popup);
    return [
      _Tiles(
        least: AppDesign.touchTarget + AppDesign.spaceMd,
        children: [
          for (final (label, preset) in _presets)
            _Tile(
              label: '$label strip',
              caption: label,
              height: _lookHeight,
              onTap: () {
                Navigator.pop(popup);
                edit.strips((_) => preset);
              },
              child: _look(preset, palette.mutedText),
            ),
          for (final saved in edit.savedStrips)
            Builder(
              builder: (anchor) => _Tile(
                label: 'Saved strip ${saved.name}',
                caption: saved.name,
                height: _lookHeight,
                onTap: () => _saved(anchor, saved, () {
                  if (popup.mounted) Navigator.pop(popup);
                }),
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
            onTap: () {
              Navigator.pop(popup);
              _save(context);
            },
            child: const Icon(Icons.add),
          ),
        ],
      ),
    ];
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

  Future<void> _saved(
    BuildContext anchor,
    SavedStrips saved,
    VoidCallback close,
  ) async {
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
    if (action == null || !edit.active) return;
    close();
    action();
  }

  static const _partHeight = AppDesign.controlHeight + AppDesign.spaceSm;
}
