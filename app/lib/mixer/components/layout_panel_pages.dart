part of 'layout_panel.dart';

/// Every page, and what can be done with the open one.
class _PagesTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final Set<BarItem> absent;
  final VoidCallback onNames;
  const _PagesTab(this.controller, this.gestures, this.absent, this.onNames);

  LayoutEdit get edit => controller.edit;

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

  /// Only what can be done with the open page now.
  List<ConsoleMoreAction> _pageActions() {
    final page = controller.activeLayer;
    return [
      ConsoleMoreAction(
        'Copy page',
        Icons.copy_outlined,
        (_) => edit.copyPage(),
      ),
      if (page.builtIn && edit.canRestore)
        ConsoleMoreAction(
          'Restore page',
          Icons.restart_alt,
          (_) => edit.restorePage(),
        ),
      if (edit.canMovePage(-1))
        ConsoleMoreAction(
          'Move back',
          Icons.arrow_back,
          (_) => edit.movePage(-1),
        ),
      if (edit.canMovePage(1))
        ConsoleMoreAction(
          'Move forward',
          Icons.arrow_forward,
          (_) => edit.movePage(1),
        ),
      if (!page.builtIn) ...[
        ConsoleMoreAction(
          page.scope == null ? 'Only on this mixer' : 'Show on every mixer',
          Icons.tune,
          (_) => edit.shareWithMixers(page.scope != null),
        ),
        ConsoleMoreAction(
          'Delete page',
          Icons.delete_outline,
          (_) => edit.deletePage(),
        ),
      ],
    ];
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
    final fit = edit.fitPages(pages, LayoutPlace.ofPages(jsonDecode(text!)));
    final added = edit.importPages(fit?.pages ?? pages, onlyHere: fit != null);
    InlineFeedbackScope.show(
      context,
      added > 0
          ? 'Added ${added == 1 ? '1 page' : '$added pages'}'
                '${fit == null ? '' : '. ${fit.fit.note}'}'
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

  /// What is not about one page, but is set up at the same time.
  List<ConsoleMoreAction> _others(BuildContext context) => [
    if (controller.pages.any((entry) => !entry.page.builtIn))
      ConsoleMoreAction(
        'Copy pages as text',
        Icons.copy_all_outlined,
        (_) => _share(context),
      ),
    ConsoleMoreAction(
      'Import pages',
      Icons.download_outlined,
      (_) => _import(context),
    ),
    if (!absent.contains(BarItem.names))
      ConsoleMoreAction(
        BarItem.names.label,
        Icons.label_outline,
        (_) => _leave(context, onNames),
      ),
    if (!absent.contains(BarItem.channels))
      ConsoleMoreAction(
        BarItem.channels.label,
        Icons.checklist,
        (_) => _leave(context, controller.choice.start),
      ),
    ConsoleMoreAction(
      'Group members',
      Icons.groups_outlined,
      (_) => showMixerGroupMembership(context, controller),
    ),
    if (controller.openMuteGroups.isNotEmpty)
      ConsoleMoreAction(
        'Mute groups',
        Icons.volume_off_outlined,
        (anchor) => showMixerMuteGroups(anchor, controller),
      ),
  ];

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
          ConsoleMoreKey(actions: _others(context)),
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
      ConsoleSections(
        children: [
          Padding(
            padding: const EdgeInsets.only(
              left: AppDesign.spaceLg,
              right: AppDesign.spaceXs,
            ),
            child: _Heading(
              'Open page',
              actions: [
                ConsoleMoreKey(
                  label: 'More for this page',
                  actions: _pageActions(),
                ),
              ],
            ),
          ),
          ConsoleLinkRow(
            label: 'Name',
            value: page.name,
            onPressed: (_) => _rename(context),
          ),
          ConsoleLinkRow(
            label: 'Color',
            value: switch (page.color) {
              final color? when color < _colorNames.length =>
                _colorNames[color],
              _ => 'None',
            },
            onPressed: _color,
          ),
          ConsoleLinkRow(
            label: page.hidden ? 'Show page' : 'Hide page',
            arrow: null,
            unavailableReason: 'One page has to stay',
            onPressed: edit.canHidePage
                ? (_) => edit.hidePage(!page.hidden)
                : null,
          ),
          if (edit.otherArrangements.isNotEmpty)
            Padding(
              padding: AppDesign.panelPadding,
              child: _OtherMixers(controller),
            ),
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
Widget _pageList(
  String title,
  List<Widget> tiles, {
  List<ConsoleMoreAction> more = const [],
}) => SingleChildScrollView(
  primary: false,
  padding: AppDesign.panelPadding,
  child: Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ConsolePopoverTitle(
        title,
        end: more.isEmpty ? null : ConsoleMoreKey(actions: more),
      ),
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
      builder: (context, _) => _pageList(
        'Pages',
        [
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
                    controller.tapPage(key);
                    Navigator.pop(popup, true);
                  },
                ),
              ),
            ),
        ],
        more: [
          if (controller.canEditLayout)
            ConsoleMoreAction('New page', Icons.add, (_) {
              fresh = true;
              Navigator.pop(popup, true);
            }),
        ],
      ),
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
