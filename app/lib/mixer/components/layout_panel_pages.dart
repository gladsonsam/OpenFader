part of 'layout_panel.dart';

/// Every page, and what can be done with the open one.
class _PagesTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final Set<BarItem> absent;
  final VoidCallback onNames;
  const _PagesTab(this.controller, this.gestures, this.absent, this.onNames);

  LayoutEdit get edit => controller.edit;

  static const _keyHeight = AppDesign.controlHeight + AppDesign.spaceSm;

  Future<void> _add(BuildContext anchor) async {
    final action = await showAnchoredPopover<VoidCallback>(anchor, (popup) {
      Widget tile(
        String label,
        String caption,
        Widget child,
        VoidCallback run,
      ) => _Tile(
        label: label,
        caption: caption,
        height: _tallTile,
        onTap: () => Navigator.pop(popup, run),
        child: child,
      );
      Widget icon(IconData icon) => Icon(icon, size: AppDesign.space2xl);
      return SingleChildScrollView(
        primary: false,
        padding: const EdgeInsets.all(AppDesign.spaceSm),
        child: _Groups([
          _Group(
            'New page',
            children: [
              _Tiles(
                least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
                children: [
                  if (edit.canBuild)
                    tile(
                      'Build your own',
                      'Your own',
                      icon(Icons.dashboard_customize_outlined),
                      edit.buildPage,
                    ),
                  if (edit.canBuild && controller.pageLayout == null)
                    tile(
                      'Build from this page',
                      'From this page',
                      icon(Icons.dashboard_outlined),
                      () => edit.buildPage(strips: true),
                    ),
                  tile(
                    'Row of strips',
                    'Row of strips',
                    icon(Icons.view_column_outlined),
                    () => edit.addPage(),
                  ),
                  tile(
                    'Copy this page',
                    'Copy',
                    icon(Icons.copy_outlined),
                    edit.copyPage,
                  ),
                ],
              ),
            ],
          ),
          _Group(
            'By channel name',
            children: [
              ConsoleKeys(
                columns: 2,
                children: [
                  for (final template in MixerLayerTemplate.all)
                    ConsoleKey(
                      expand: true,
                      horizontalPadding: AppDesign.spaceSm,
                      label: template.name,
                      semanticLabel: '${template.name}, by channel name',
                      onPressed: () =>
                          Navigator.pop(popup, () => edit.addPage(template)),
                    ),
                ],
              ),
            ],
          ),
        ]),
      );
    });
    if (edit.active) action?.call();
  }

  Future<void> _more(BuildContext anchor, BuildContext context) async {
    final page = controller.activeLayer;
    final own = !page.builtIn;
    final action = await showAnchoredMenu<VoidCallback>(anchor, [
      PopupMenuItem(value: edit.copyPage, child: const Text('Copy page')),
      if (page.builtIn)
        PopupMenuItem(
          enabled: edit.canRestore,
          value: edit.restorePage,
          child: const Text('Restore page'),
        ),
      PopupMenuItem(
        enabled: edit.canMovePage(-1),
        value: () => edit.movePage(-1),
        child: const Text('Move back'),
      ),
      PopupMenuItem(
        enabled: edit.canMovePage(1),
        value: () => edit.movePage(1),
        child: const Text('Move forward'),
      ),
      if (own)
        PopupMenuItem(
          value: () => edit.shareWithMixers(page.scope != null),
          child: Text(
            page.scope == null ? 'Only on this mixer' : 'Show on every mixer',
          ),
        ),
      PopupMenuItem(
        enabled: controller.pages.any((entry) => !entry.page.builtIn),
        value: () => _share(context),
        child: const Text('Copy pages as text'),
      ),
      PopupMenuItem(
        value: () => _import(context),
        child: const Text('Import pages'),
      ),
    ]);
    if (context.mounted) action?.call();
  }

  Future<void> _color(BuildContext anchor) async {
    // Null closes without a choice; -1 is no colour.
    final color = await showAnchoredPopover<int>(label: 'Page color', anchor, (
      context,
    ) {
      final tapes = ConsolePalette.of(context).tapes;
      final now = controller.activeLayer.color;
      return Padding(
        padding: AppDesign.panelPadding,
        child: _Tiles(
          least: AppDesign.touchTarget,
          children: [
            _Tile(
              label: 'No color',
              selected: now == null,
              onTap: () => Navigator.pop(context, -1),
              child: const Icon(
                Icons.format_color_reset_outlined,
                size: AppDesign.iconSize,
              ),
            ),
            for (final (index, name) in _colorNames.indexed)
              _Tile(
                label: name,
                selected: now == index,
                onTap: () => Navigator.pop(context, index),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: tapes[index],
                    borderRadius: AppDesign.radius,
                  ),
                  child: const SizedBox.expand(),
                ),
              ),
          ],
        ),
      );
    }, width: AppDesign.touchTarget * 4);
    if (color == null || !edit.active) return;
    edit.colorPage(color < 0 ? null : color);
  }

  /// In the order of the tape colours.
  static const _colorNames = [
    'Orange',
    'Amber',
    'Yellow',
    'Green',
    'Teal',
    'Blue',
    'Purple',
    'Pink',
  ];

  Future<void> _rename(BuildContext context) async {
    final page = controller.activeLayer;
    final name = await showConsoleNameDialog(
      context,
      title: 'Rename page',
      confirmLabel: 'Rename',
      initialValue: page.name,
      fieldLabel: 'Name',
      maxLength: 36,
    );
    if (name == null || name.trim().isEmpty || !edit.active) return;
    if (controller.activeLayer == page) edit.renamePage(name.trim());
  }

  Future<void> _share(BuildContext context) async {
    final pages = controller.pages.where((entry) => !entry.page.builtIn);
    final left = edit.unsharedPages;
    await Clipboard.setData(ClipboardData(text: edit.sharedPages));
    if (!context.mounted) return;
    InlineFeedbackScope.show(
      context,
      'Copied ${pages.length == 1 ? '1 page' : '${pages.length} pages'}.'
      '${left > 0 ? ' Left out: ${left == 1 ? '1 changed page' : '$left changed pages'} of the mixer.' : ''}',
    );
  }

  Future<void> _import(BuildContext context) async {
    final text = await showConsoleTextInput(
      context,
      title: 'Import pages',
      confirmLabel: 'Import',
      fieldLabel: 'Shared text',
      validate: (value) => MixerLayer.tryDecodeList(value) == null
          ? 'This is not text shared from OpenFader.'
          : null,
    );
    final pages = text == null ? null : MixerLayer.tryDecodeList(text);
    if (pages == null || !context.mounted) return;
    final added = edit.importPages(pages);
    InlineFeedbackScope.show(
      context,
      added > 0
          ? 'Added ${added == 1 ? '1 page' : '$added pages'}'
          : pages.isEmpty
          ? 'No pages in this text'
          : 'These pages are already here',
    );
  }

  /// Leaves the edit for [then], unless there are changes to keep.
  Future<void> _leave(BuildContext context, VoidCallback then) async {
    await cancelLayoutEdit(context, controller);
    if (!edit.active) then();
  }

  /// What is not about pages, but is set up at the same time.
  List<Widget> _others(BuildContext context) {
    Widget row(String label, IconData icon, ValueChanged<BuildContext> open) =>
        Builder(
          builder: (anchor) => ConsoleKey(
            label: label,
            icon: icon,
            section: true,
            width: double.infinity,
            trailing: const ConsoleEndIcon(Icons.chevron_right),
            onPressed: () => open(anchor),
          ),
        );
    return [
      if (!absent.contains(BarItem.names))
        row(
          BarItem.names.label,
          Icons.label_outline,
          (_) => _leave(context, onNames),
        ),
      if (!absent.contains(BarItem.channels))
        row(
          BarItem.channels.label,
          Icons.checklist,
          (_) => _leave(context, controller.choice.start),
        ),
      row(
        'Group members',
        Icons.groups_outlined,
        (_) => showMixerGroupMembership(context, controller),
      ),
      if (controller.openMuteGroups.isNotEmpty)
        row(
          'Mute groups',
          Icons.volume_off_outlined,
          (anchor) => showMixerMuteGroups(anchor, controller),
        ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final page = controller.activeLayer;
    final palette = ConsolePalette.of(context);
    final pages = {for (final entry in controller.pages) entry.key: entry.page};
    return _Groups([
      _Group(
        'Pages',
        actions: [
          Builder(
            builder: (anchor) => ConsoleButton(
              label: 'New page',
              icon: Icons.add,
              size: ConsoleButtonSize.compact,
              variant: ConsoleButtonVariant.quiet,
              onPressed: () => _add(anchor),
            ),
          ),
        ],
        children: [
          _SortTiles(
            gestures: gestures,
            least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
            height: AppDesign.touchTarget * 2,
            keys: pages.keys.toList(),
            place: edit.placePage,
            tile: (key) => MetaData(
              metaData: PageDrop(key),
              behavior: HitTestBehavior.opaque,
              child: ValueListenableBuilder(
                valueListenable: gestures.page,
                builder: (context, over, tile) => DecoratedBox(
                  position: DecorationPosition.foreground,
                  decoration: BoxDecoration(
                    borderRadius: AppDesign.actionCorners,
                    border: over == key
                        ? Border.all(color: palette.accent, width: 3)
                        : null,
                  ),
                  child: tile,
                ),
                child: _PageTile(
                  controller,
                  pages[key]!,
                  selected: key == controller.selectionKey,
                  onTap: () => controller.openPage(key),
                ),
              ),
            ),
          ),
        ],
      ),
      // The open page and what can be done with it.
      _Group(
        'Open page',
        children: [
          Semantics(
            button: true,
            excludeSemantics: true,
            label: 'Rename ${page.name}',
            onTap: () => _rename(context),
            child: Tooltip(
              message: 'Rename page',
              child: ConsoleKey(
                label: page.name,
                height: AppDesign.touchTarget,
                width: double.infinity,
                trailing: Icon(
                  Icons.edit_outlined,
                  size: AppDesign.removeIconSize,
                  color: palette.mutedText,
                ),
                onPressed: () => _rename(context),
              ),
            ),
          ),
          _Tiles(
            least: AppDesign.touchTarget + AppDesign.spaceLg,
            children: [
              Builder(
                builder: (anchor) => _Tile(
                  label: 'Page color',
                  caption: 'Color',
                  height: _keyHeight,
                  onTap: () => _color(anchor),
                  child: Icon(
                    page.color == null ? Icons.palette_outlined : Icons.palette,
                    size: AppDesign.iconSize,
                    color: switch (mixerPageColor(palette, page)) {
                      final color? => palette.readable(color),
                      null => null,
                    },
                  ),
                ),
              ),
              _Tile(
                label: page.hidden ? 'Show page' : 'Hide page',
                caption: page.hidden ? 'Show' : 'Hide',
                reason: edit.canHidePage ? null : 'One page has to stay',
                height: _keyHeight,
                onTap: edit.canHidePage
                    ? () => edit.hidePage(!page.hidden)
                    : null,
                child: Icon(
                  page.hidden
                      ? Icons.visibility_outlined
                      : Icons.visibility_off_outlined,
                  size: AppDesign.iconSize,
                ),
              ),
              Builder(
                builder: (anchor) => _Tile(
                  label: 'More for this page',
                  caption: 'More',
                  height: _keyHeight,
                  onTap: () => _more(anchor, context),
                  child: const Icon(Icons.more_horiz, size: AppDesign.iconSize),
                ),
              ),
              // Last, as a page that came with the app does not have it.
              if (!page.builtIn)
                _Tile(
                  label: 'Delete page',
                  caption: 'Delete',
                  height: _keyHeight,
                  onTap: edit.deletePage,
                  child: const Icon(
                    Icons.delete_outline,
                    size: AppDesign.iconSize,
                  ),
                ),
            ],
          ),
          if (edit.otherArrangements.isNotEmpty) _OtherMixers(controller),
        ],
      ),
      ConsoleSections(
        children: [
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: _Group.inset),
            child: _Heading('Channels and groups'),
          ),
          ..._others(context),
        ],
      ),
    ]);
  }
}

/// Tells that the open page looks different on another mixer. A tap shows how,
/// and takes that over.
class _OtherMixers extends StatelessWidget {
  final MixerController controller;
  const _OtherMixers(this.controller);

  @override
  Widget build(BuildContext context) =>
      controller.edit.otherArrangements.isEmpty
      ? const SizedBox.shrink()
      : Builder(
          builder: (anchor) => ConsoleButton(
            label: 'Differs per mixer',
            icon: Icons.call_split,
            trailing: const ConsoleSelectArrow(),
            size: ConsoleButtonSize.regular,
            onPressed: () => _choose(anchor),
          ),
        );

  Future<void> _choose(BuildContext anchor) async {
    final palette = ConsolePalette.of(anchor);
    final page = controller.activeLayer;
    final from = await showAnchoredPopover<String>(
      label: 'Use the one from',
      anchor,
      (popup) => SingleChildScrollView(
        primary: false,
        padding: AppDesign.panelPadding,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const _Heading('Use the one from'),
            _Tiles(
              least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
              children: [
                for (final MapEntry(:key, :value)
                    in controller.edit.otherArrangements.entries)
                  _Tile(
                    label: 'Use the page of ${MixerLayer.modelLabel(key)}',
                    caption: MixerLayer.modelLabel(key),
                    height: _pageTileHeight,
                    padding: const EdgeInsets.all(AppDesign.spaceSm),
                    onTap: () => Navigator.pop(popup, key),
                    child: PagePicture(
                      const [],
                      main: palette.bus,
                      arranged: value,
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
    if (from == null || !controller.edit.active) return;
    if (controller.activeLayer == page) controller.edit.takeArrangement(from);
  }
}

/// A page as its strips in small, with its name.
class _PageTile extends StatelessWidget {
  final MixerController controller;
  final MixerLayer page;
  final bool selected;

  final VoidCallback onTap;
  const _PageTile(
    this.controller,
    this.page, {
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final endpoint = controller.layerEndpoint;
    return _Tile(
      label: page.hidden ? '${page.name}, hidden' : page.name,
      caption: page.name,
      height: _pageTileHeight,
      padding: const EdgeInsets.all(AppDesign.spaceSm),
      selected: selected,
      on: page.hidden ? false : null,
      foot: mixerPageColor(palette, page),
      onTap: onTap,
      child: PagePicture(
        [
          for (final channel in controller.channelsOf(page))
            channel.spacer ? null : mixerTapeColor(palette, channel),
        ],
        main: palette.bus,
        arranged: endpoint == null ? null : page.arrangementFor(endpoint),
      ),
    );
  }
}

const _pageTileHeight = AppDesign.touchTarget * 2;

/// The pages of a list to choose from.
Widget _pageList(String title, List<Widget> tiles) => SingleChildScrollView(
  primary: false,
  padding: AppDesign.panelPadding,
  child: Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ConsolePopoverTitle(title),
      _Tiles(
        least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
        children: tiles,
      ),
    ],
  ),
);

/// A page tile with a key in its corner that opens the page in a window.
class _WindowCorner extends StatelessWidget {
  final String page;
  final VoidCallback? onOpen;
  final Widget child;
  const _WindowCorner(this.page, {required this.onOpen, required this.child});

  @override
  Widget build(BuildContext context) =>
      onOpen == null ||
          MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint
      ? child
      : Stack(
          fit: StackFit.passthrough,
          children: [
            child,
            Positioned(
              top: 0,
              right: 0,
              child: ConsoleIconButton(
                label: 'Open $page in a window',
                onPressed: onOpen,
                child: DecoratedBox(
                  // Readable over the picture of the page.
                  decoration: ShapeDecoration(
                    color: ConsolePalette.of(context).chip,
                    shape: RoundedRectangleBorder(
                      borderRadius: AppDesign.actionCorners,
                    ),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.all(AppDesign.spaceXs),
                    child: Icon(
                      Icons.open_in_new,
                      size: AppDesign.removeIconSize,
                      color: ConsolePalette.of(context).text,
                    ),
                  ),
                ),
              ),
            ),
          ],
        );
}

/// Opens another page, or a new one to build. True when one was chosen.
Future<bool> showMixerPages(
  BuildContext anchor,
  MixerController controller,
) async {
  var fresh = false;
  String? held;
  final chosen = await showAnchoredPopover<bool>(
    anchor,
    (popup) => ListenableBuilder(
      listenable: controller,
      builder: (context, _) => _pageList('Pages', [
        for (final (:key, :page) in controller.shownPages)
          _WindowCorner(
            page.name,
            onOpen: switch (controller.onOpenWindow) {
              null => null,
              final open => () {
                open(key);
                Navigator.pop(popup, false);
              },
            },
            child: HoldToEdit(
              controller: controller,
              onEdit: () {
                held = key;
                Navigator.pop(popup, true);
              },
              child: _PageTile(
                controller,
                page,
                selected: key == controller.selectionKey,
                onTap: () {
                  controller.openPage(key);
                  Navigator.pop(popup, true);
                },
              ),
            ),
          ),
        if (controller.canEditLayout)
          _Tile(
            label: 'New page',
            caption: 'New page',
            height: _pageTileHeight,
            padding: const EdgeInsets.all(AppDesign.spaceSm),
            onTap: () {
              fresh = true;
              Navigator.pop(popup, true);
            },
            child: const Icon(Icons.add, size: AppDesign.space2xl),
          ),
      ]),
    ),
  );
  if (fresh && controller.canEditLayout) controller.edit.beginNewPage();
  if (held case final key? when controller.canHoldToEdit) {
    unawaited(controller.edit.beginAtPage(key));
  }
  return chosen ?? false;
}

/// Puts a channel on the page that is tapped. The ones that have it already
/// are marked.
Future<void> showPutOnPage(
  BuildContext anchor,
  MixerController controller,
  String channel,
) => showAnchoredPopover<void>(
  anchor,
  (popup) => _pageList('Put on page', [
    for (final (:key, :page) in controller.pages)
      _PageTile(
        controller,
        page,
        selected: controller.edit.isOnPage(key, channel),
        onTap: () {
          controller.edit.putOnPage(key, channel);
          Navigator.pop(popup);
        },
      ),
  ]),
);
