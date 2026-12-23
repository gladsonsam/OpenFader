part of 'layout_panel.dart';

/// Which channels are on the page.
class _ChannelsTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final LayoutDrag? Function(MixerChannel channel, Offset at) onCarry;
  const _ChannelsTab(this.controller, this.gestures, this.onCarry);

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    final options = controller.pageOptions;
    final known = {for (final option in controller.layerChannels) option.key};
    final keys = edit.pageKeys;
    final shown = keys.toSet();
    final missing = <String, List<String>>{};
    for (final key in keys) {
      if (known.contains(key) || isSpace(key)) continue;
      (missing[controller.missingReason(key)] ??= []).add(key);
    }
    const least = AppDesign.touchTarget + AppDesign.spaceLg;
    const height = AppDesign.controlHeight + AppDesign.spaceLg;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final kind in StripKind.values)
          if ([
                for (final channel in options)
                  if (controller.stripKind(channel) == kind) channel,
              ]
              case final channels when channels.isNotEmpty) ...[
            _Heading(
              kind.label,
              actions: [
                for (final (label, on) in const [
                  ('All', true),
                  ('None', false),
                ])
                  ConsoleButton(
                    label: label,
                    size: ConsoleButtonSize.compact,
                    variant: ConsoleButtonVariant.quiet,
                    onPressed:
                        channels.every(
                          (channel) => shown.contains(channel.key) == on,
                        )
                        ? null
                        : () => edit.showChannels([
                            for (final channel in channels) channel.key,
                          ], on),
                  ),
              ],
            ),
            _Tiles(
              least: least,
              children: [
                for (final channel in channels)
                  Builder(
                    builder: (context) => Listener(
                      onPointerDown: (event) => gestures.press(
                        context,
                        event,
                        (at) => onCarry(channel, at),
                        axis: event.kind == PointerDeviceKind.mouse
                            ? null
                            : Axis.horizontal,
                        patient: true,
                      ),
                      child: _ChannelTile(
                        channel,
                        on: shown.contains(channel.key),
                        onTap: () => edit.showChannel(
                          channel.key,
                          !shown.contains(channel.key),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ],
        const _Heading('Between strips'),
        _Tiles(
          least: least,
          children: [
            Builder(
              builder: (context) => Listener(
                onPointerDown: (event) => gestures.press(
                  context,
                  event,
                  (at) => onCarry(edit.newSpace, at),
                  axis: event.kind == PointerDeviceKind.mouse
                      ? null
                      : Axis.horizontal,
                  patient: true,
                ),
                child: _ChannelTile(
                  edit.newSpace,
                  label: 'Add a space',
                  onTap: () => edit.addSpace(const []),
                ),
              ),
            ),
          ],
        ),
        // On the page, but not on screen now. A tap takes it off the page.
        for (final MapEntry(key: reason, value: keys) in missing.entries) ...[
          _Heading(reason),
          _Tiles(
            least: least,
            children: [
              for (final key in keys)
                _Tile(
                  label: 'Remove ${controller.musicianStripName(key)}. $reason',
                  height: height,
                  caption: controller.musicianStripName(key),
                  onTap: () => edit.showChannel(key, false),
                  child: const Icon(Icons.link_off, size: AppDesign.iconSize),
                ),
            ],
          ),
        ],
      ],
    );
  }
}

/// Every page, and what can be done with the open one.
class _PagesTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _PagesTab(this.controller, this.gestures);

  LayoutEdit get edit => controller.edit;

  Future<void> _add(BuildContext anchor) async {
    final action = await showAnchoredMenu<VoidCallback>(anchor, [
      if (edit.canBuild)
        PopupMenuItem(
          value: edit.buildPage,
          child: const Text('Build your own'),
        ),
      if (edit.canBuild && controller.musicianLayout == null)
        PopupMenuItem(
          value: () => edit.buildPage(strips: true),
          child: const Text('Build from this page'),
        ),
      PopupMenuItem(
        value: () => edit.addPage(),
        child: const Text('Row of strips'),
      ),
      PopupMenuItem(value: edit.copyPage, child: const Text('Copy this page')),
      const PopupMenuDivider(),
      for (final template in MixerLayerTemplate.all)
        PopupMenuItem(
          value: () => edit.addPage(template),
          child: Text('${template.name}, by channel name'),
        ),
    ]);
    action?.call();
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
    final color = await showAnchoredPopover<int>(anchor, (context) {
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
    final arranged = pages.any((entry) => entry.page.arrangements.isNotEmpty);
    await Clipboard.setData(ClipboardData(text: edit.sharedPages));
    if (!context.mounted) return;
    InlineFeedbackScope.show(
      context,
      'Copied ${pages.length == 1 ? '1 page' : '${pages.length} pages'}.'
      '${arranged ? ' Arranged controls work on the same mixer model.' : ''}',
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

  @override
  Widget build(BuildContext context) {
    final page = controller.activeLayer;
    final palette = ConsolePalette.of(context);
    final pages = {for (final entry in controller.pages) entry.key: entry.page};
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: AppDesign.spaceXs),
        // The open page and what can be done with it.
        _Bar(
          children: [
            Expanded(
              child: Semantics(
                button: true,
                excludeSemantics: true,
                label: 'Rename ${page.name}',
                onTap: () => _rename(context),
                child: Tooltip(
                  message: 'Rename page',
                  child: InkWell(
                    onTap: () => _rename(context),
                    borderRadius: AppDesign.actionCorners,
                    child: Container(
                      height: AppDesign.touchTarget,
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                      ),
                      child: Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          Flexible(
                            child: ConsoleText(
                              page.name,
                              weight: FontWeight.w600,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          Icon(
                            Icons.edit_outlined,
                            size: AppDesign.removeIconSize,
                            color: palette.mutedText,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
            Builder(
              builder: (anchor) => ConsoleIconButton(
                label: 'Page color',
                onPressed: () => _color(anchor),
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
            _action(
              page.hidden
                  ? 'Show page'
                  : edit.canHidePage
                  ? 'Hide page'
                  : 'Hide page. One page has to stay',
              page.hidden
                  ? Icons.visibility_off_outlined
                  : Icons.visibility_outlined,
              edit.canHidePage ? () => edit.hidePage(!page.hidden) : null,
            ),
            if (!page.builtIn)
              _action('Delete page', Icons.delete_outline, edit.deletePage),
            Builder(
              builder: (anchor) => _action(
                'More',
                Icons.more_horiz,
                () => _more(anchor, context),
              ),
            ),
          ],
        ),
        _gap,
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
          last: Builder(
            builder: (anchor) => _Tile(
              label: 'New page',
              caption: 'New page',
              height: AppDesign.touchTarget * 2,
              onTap: () => _add(anchor),
              child: const Icon(Icons.add, size: AppDesign.space2xl),
            ),
          ),
        ),
      ],
    );
  }
}

/// A page as its strips in small, with its name.
class _PageTile extends StatelessWidget {
  final MixerController controller;
  final MixerLayer page;
  final bool selected;

  /// In a list to choose from, joined with the others.
  final bool flat;
  final VoidCallback onTap;
  const _PageTile(
    this.controller,
    this.page, {
    this.flat = false,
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
      flat: flat,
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

/// The pages of a list to choose from, edge to edge.
Widget _pageList(List<Widget> tiles) => SingleChildScrollView(
  primary: false,
  child: LayoutBuilder(
    builder: (context, box) => ConsoleSectionGrid(
      columns: _columns(box.maxWidth, AppDesign.touchTarget * 2).$1,
      height: _pageTileHeight,
      children: tiles,
    ),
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
  final chosen = await showAnchoredPopover<bool>(
    anchor,
    (popup) => ListenableBuilder(
      listenable: controller,
      builder: (context, _) => _pageList([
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
            child: _PageTile(
              controller,
              page,
              flat: true,
              selected: key == controller.selectionKey,
              onTap: () {
                controller.openPage(key);
                Navigator.pop(popup, true);
              },
            ),
          ),
        if (controller.canEditLayout)
          _Tile(
            label: 'New page',
            caption: 'New page',
            height: _pageTileHeight,
            flat: true,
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
  return chosen ?? false;
}

/// Which channels a musician sees in the open mix. A tap shows or hides one.
Future<void> showMonitorChannels(
  BuildContext anchor,
  MixerController controller,
) => showAnchoredPopover<void>(
  anchor,
  (_) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final options = controller.monitorOptions;
      Widget all(String label, bool on) => ConsoleButton(
        label: label,
        size: ConsoleButtonSize.compact,
        variant: ConsoleButtonVariant.quiet,
        onPressed: options.every((option) => option.shown == on)
            ? null
            : () => controller.showMonitorSources([
                for (final option in options) option.channel.key,
              ], on),
      );
      return SingleChildScrollView(
        primary: false,
        padding: AppDesign.panelPadding,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _Heading(
              'Channels you see',
              actions: [all('All', true), all('None', false)],
            ),
            _Tiles(
              least: AppDesign.touchTarget + AppDesign.spaceLg,
              children: [
                for (final (:channel, :shown) in options)
                  _ChannelTile(
                    channel,
                    on: shown,
                    onTap: () =>
                        controller.showMonitorSources([channel.key], !shown),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  ),
);

/// Opens [showMonitorChannels]. Marked while a channel is hidden.
class MonitorChannelsButton extends StatelessWidget {
  final MixerController controller;
  const MonitorChannelsButton(this.controller, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final locked = controller.store.accessLocked;
      final some = controller.monitorOptions.any((option) => !option.shown);
      final p = ConsolePalette.of(context);
      return ConsoleIconButton(
        label: locked ? '$_label. $_reason' : _label,
        filled: true,
        selected: some,
        onPressed: () => locked
            ? showConsoleNotice(
                context,
                const ConsoleNotice(_reason, icon: Icons.lock),
              )
            : showMonitorChannels(context, controller),
        child: Opacity(
          opacity: locked ? p.dimmed(.4) : 1,
          child: Icon(
            some ? Icons.visibility_off_outlined : Icons.visibility_outlined,
            size: AppDesign.iconSize,
            color: locked ? p.disabledText : p.mutedText,
          ),
        ),
      );
    },
  );

  static const _label = 'Choose channels';
  static const _reason = 'The limits of this device are locked.';
}

/// Puts a channel on the page that is tapped. The ones that have it already
/// are marked.
Future<void> showPutOnPage(
  BuildContext anchor,
  MixerController controller,
  String channel,
) => showAnchoredPopover<void>(
  anchor,
  (popup) => _pageList([
    for (final (:key, :page) in controller.pages)
      _PageTile(
        controller,
        page,
        flat: true,
        selected: controller.edit.isOnPage(key, channel),
        onTap: () {
          controller.edit.putOnPage(key, channel);
          Navigator.pop(popup);
        },
      ),
  ]),
);

/// What stays around the strips on this mixer.
class _BarsTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final Map<BarItem, String> unavailable;
  final Set<BarItem> absent;
  const _BarsTab(this.controller, this.gestures, this.unavailable, this.absent);

  Future<void> _pin(BuildContext anchor) async {
    final pins = controller.surface.pins;
    final key = await showAnchoredPopover<String>(
      anchor,
      (context) => SingleChildScrollView(
        padding: AppDesign.panelPadding,
        child: _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceLg,
          children: [
            for (final channel in controller.pageOptions)
              if (!pins.contains(channel.key))
                _ChannelTile(
                  channel,
                  onTap: () => Navigator.pop(context, channel.key),
                ),
          ],
        ),
      ),
    );
    if (key == null || !edit.active) return;
    final now = controller.surface;
    edit.surface(now.copyWith(pins: [...now.pins, key]));
  }

  LayoutEdit get edit => controller.edit;

  Future<void> _save(BuildContext context) async {
    final name = await showConsoleTextInput(
      context,
      title: 'Save layout',
      fieldLabel: 'Layout name',
      confirmLabel: 'Save',
      maxLength: 36,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return edit.savedLayouts.any((s) => s.name.toLowerCase() == name)
            ? 'Choose a different name.'
            : null;
      },
    );
    if (name != null && edit.active) edit.saveLayout(name.trim());
  }

  Future<void> _saved(BuildContext anchor, SavedSurface saved) async {
    final action = await showAnchoredMenu<VoidCallback>(anchor, [
      PopupMenuItem(
        value: () => edit.useLayout(saved),
        child: const Text('Use'),
      ),
      PopupMenuItem(
        value: () => edit.deleteLayout(saved),
        child: const Text('Delete'),
      ),
    ]);
    action?.call();
  }

  @override
  Widget build(BuildContext context) {
    final surface = controller.surface;
    final pinned = {
      for (final channel in controller.pageOptions) channel.key: channel,
    };
    void unpin(String key) =>
        edit.surface(surface.copyWith(pins: [...surface.pins]..remove(key)));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: AppDesign.spaceXs),
        _BarZones(controller, gestures, unavailable, absent),
        const SizedBox(height: AppDesign.spaceMd),
        _SurfacePicture(controller, gestures),
        const _Heading('Meters of all channels'),
        _Tiles(
          least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
          children: [
            for (final place in MeterBarPlace.values)
              _Tile(
                label: 'Meters: ${place.label}',
                caption: place.label,
                selected: surface.meters == place,
                height: AppDesign.controlHeight + AppDesign.spaceLg,
                onTap: () => edit.surface(surface.copyWith(meters: place)),
                child: Icon(switch (place) {
                  MeterBarPlace.off => Icons.visibility_off_outlined,
                  MeterBarPlace.top => Icons.vertical_align_top,
                  MeterBarPlace.bottom => Icons.vertical_align_bottom,
                }),
              ),
          ],
        ),
        const _Heading('Sidebar parts'),
        _SortTiles(
          gestures: gestures,
          least: double.maxFinite,
          height: AppDesign.controlHeight,
          keys: [for (final section in surface.sections) section.name],
          place: (key, to) {
            final now = controller.surface;
            final section = RailSection.values.byName(key);
            final order = [...now.sections]..remove(section);
            edit.surface(now.copyWith(sections: order..insert(to, section)));
          },
          tile: (key) => _section(RailSection.values.byName(key), surface),
        ),
        const _Heading('Pinned on every page'),
        _SortTiles(
          gestures: gestures,
          least: AppDesign.touchTarget + AppDesign.spaceLg,
          height: AppDesign.controlHeight + AppDesign.spaceLg,
          keys: surface.pins,
          place: (key, to) {
            final now = controller.surface;
            final pins = [...now.pins]..remove(key);
            edit.surface(now.copyWith(pins: pins..insert(to, key)));
          },
          tile: (key) => switch (pinned[key]) {
            final channel? => _ChannelTile(
              channel,
              label: 'Unpin ${channel.name}',
              icon: Icons.push_pin,
              onTap: () => unpin(key),
            ),
            null => _Tile(
              label: 'Unpin $key, not available on this mixer',
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              caption: controller.musicianStripName(key),
              onTap: () => unpin(key),
              child: const Icon(Icons.link_off),
            ),
          },
          last: Builder(
            builder: (anchor) => _Tile(
              label: 'Pin a channel',
              caption: 'Pin',
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              onTap: () => _pin(anchor),
              child: const Icon(Icons.add),
            ),
          ),
        ),
        const _Heading('Saved layouts'),
        _Tiles(
          least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
          children: [
            for (final saved in edit.savedLayouts)
              Builder(
                builder: (anchor) => _Tile(
                  label: 'Saved layout ${saved.name}',
                  caption: saved.name,
                  height: AppDesign.controlHeight + AppDesign.spaceLg,
                  onTap: () => _saved(anchor, saved),
                  child: const Icon(Icons.bookmark),
                ),
              ),
            _Tile(
              label: 'Save this layout',
              caption: 'Save',
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              onTap: () => _save(context),
              child: const Icon(Icons.add),
            ),
          ],
        ),
      ],
    );
  }

  /// One part of the sidebar: a tap shows or hides what can be hidden.
  Widget _section(RailSection section, SurfaceLayout surface) {
    final (on, reason, change) = switch (section) {
      RailSection.groups => (
        surface.groups,
        controller.muteGroupCount > 0 ? null : 'This mixer has none',
        () => edit.surface(surface.copyWith(groups: !surface.groups)),
      ),
      RailSection.pages => (null, null, null),
      RailSection.outputs => (
        surface.filters,
        null,
        () => edit.surface(surface.copyWith(filters: !surface.filters)),
      ),
    };
    return _SectionTile(
      section: section,
      on: on,
      reason: reason,
      onChange: change,
    );
  }
}

/// A part of the sidebar, to drag up or down.
class _SectionTile extends StatelessWidget {
  final RailSection section;
  final bool? on;
  final String? reason;
  final VoidCallback? onChange;
  const _SectionTile({
    required this.section,
    required this.on,
    required this.reason,
    required this.onChange,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final outputs = section == RailSection.outputs;
    final (name, icon) = outputs
        ? ('Output filters', Icons.filter_list)
        : (section.label, Icons.visibility_outlined);
    return Material(
      color: p.keyFill,
      clipBehavior: Clip.antiAlias,
      shape: RoundedRectangleBorder(
        borderRadius: AppDesign.actionCorners,
        side: BorderSide(color: p.keyBorder),
      ),
      child: Row(
        children: [
          const SizedBox(width: AppDesign.spaceSm),
          Icon(
            Icons.drag_indicator,
            size: AppDesign.iconSize,
            color: p.mutedText,
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Expanded(
            child: ConsoleText(
              section.label,
              weight: FontWeight.w600,
              tone: reason == null
                  ? ConsoleTextTone.normal
                  : ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (on case final on?)
            _action(
              reason != null
                  ? '$name. $reason'
                  : on
                  ? 'Hide ${name.toLowerCase()}'
                  : 'Show ${name.toLowerCase()}',
              on && reason == null
                  ? icon
                  : outputs
                  ? Icons.filter_list_off
                  : Icons.visibility_off_outlined,
              reason == null ? onChange : null,
            ),
        ],
      ),
    );
  }
}

/// The mixer screen in small. Tap the sidebar or the main strip, or drag it,
/// to put it on the other side.
class _SurfacePicture extends StatefulWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _SurfacePicture(this.controller, this.gestures);

  @override
  State<_SurfacePicture> createState() => _SurfacePictureState();
}

class _SurfacePictureState extends State<_SurfacePicture> {
  /// The part under the pointer and how far it has moved.
  ({String part, double dx})? _held;

  /// Follows the pointer. The side changes on the drop, since the panel with
  /// this picture moves to the other side with the sidebar.
  LayoutDrag _across(String part, Offset at, void Function(bool left) put) {
    final box = context.findRenderObject() as RenderBox;
    final middle = box.localToGlobal(box.size.center(Offset.zero)).dx;
    var last = at;
    return LayoutDrag(
      move: (now) {
        last = now;
        setState(() => _held = (part: part, dx: now.dx - at.dx));
      },
      drop: () => widget.controller.edit.attempt(() => put(last.dx < middle)),
      end: () {
        if (mounted) setState(() => _held = null);
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final controller = widget.controller;
    final surface = controller.surface;
    final edit = controller.edit;
    final groups = surface.groups && controller.muteGroupCount > 0;
    final wide =
        MediaQuery.sizeOf(context).width >= AppDesign.mixerRailBreakpoint;
    Widget bars(int count, Color color) => Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (var i = 0; i < count; i++)
          Container(
            height: AppDesign.spaceSm,
            margin: const EdgeInsets.only(bottom: 3),
            decoration: BoxDecoration(
              color: color,
              borderRadius: AppDesign.actionCorners,
            ),
          ),
      ],
    );
    final side = SizedBox(
      width: AppDesign.touchTarget * 1.4,
      child: _Tile(
        label: 'Sidebar, on the ${surface.railLeft ? 'left' : 'right'}',
        height: AppDesign.touchTarget * 3,
        reason: wide ? null : 'Shown on wider screens',
        onTap: () =>
            edit.surface(surface.copyWith(railLeft: !surface.railLeft)),
        child: Column(
          children: [
            for (final section in surface.sections)
              switch (section) {
                RailSection.groups => bars(groups ? 2 : 0, palette.mute),
                RailSection.pages => bars(2, palette.accent),
                RailSection.outputs => bars(
                  surface.filters ? 3 : 2,
                  palette.mutedText,
                ),
              },
            const Spacer(),
            const Icon(Icons.swap_horiz, size: AppDesign.iconSize),
          ],
        ),
      ),
    );
    final main = SizedBox(
      width: AppDesign.touchTarget,
      child: _Tile(
        label: 'Main, on the ${surface.masterLeft ? 'left' : 'right'}',
        height: AppDesign.touchTarget * 3,
        onTap: () =>
            edit.surface(surface.copyWith(masterLeft: !surface.masterLeft)),
        child: Column(
          children: [
            Expanded(
              child: StripPicture(
                controller.stripLayout(StripKind.main),
                color: palette.bus,
              ),
            ),
            const Icon(Icons.swap_horiz, size: AppDesign.iconSize),
          ],
        ),
      ),
    );
    void putSide(bool left) => edit.surface(surface.copyWith(railLeft: left));
    void putMain(bool left) => edit.surface(surface.copyWith(masterLeft: left));
    Widget movable(
      String part,
      Widget child,
      void Function(bool) put, [
      bool enabled = true,
    ]) {
      final held = _held?.part == part;
      return Listener(
        onPointerDown: !enabled
            ? null
            : (event) => widget.gestures.press(
                context,
                event,
                (at) => _across(part, at, put),
                axis: Axis.horizontal,
              ),
        child: Transform.translate(
          offset: Offset(held ? _held!.dx : 0, 0),
          child: held ? LiftedCard(child: child) : child,
        ),
      );
    }

    final sidebar = movable('side', side, putSide, wide);
    final mainStrip = movable('main', main, putMain);
    final strips = Expanded(
      child: SizedBox(
        height: AppDesign.touchTarget * 3,
        child: PagePicture([
          for (final channel in controller.channels.take(6))
            mixerTapeColor(palette, channel),
        ]),
      ),
    );
    final onLeft = switch (_held?.part) {
      'side' => surface.railLeft,
      'main' => surface.masterLeft,
      _ => false,
    };
    final parts = [
      if (surface.railLeft) sidebar,
      if (surface.masterLeft) mainStrip,
      strips,
      if (!surface.masterLeft) mainStrip,
      if (!surface.railLeft) sidebar,
    ];
    final meters = SizedBox(
      height: AppDesign.spaceMd,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.end,
        spacing: AppDesign.spaceXs,
        children: [
          for (var i = 0; i < 20; i++)
            Expanded(
              child: Container(
                height: AppDesign.spaceXs + i * 5 % 9,
                color: palette.readable(palette.meterGreen),
              ),
            ),
        ],
      ),
    );
    return Container(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      decoration: BoxDecoration(
        color: palette.background,
        borderRadius: AppDesign.radius,
        border: Border.all(color: palette.line),
      ),
      child: Column(
        spacing: AppDesign.spaceXs,
        children: [
          if (surface.meters == MeterBarPlace.top) meters,
          // The held part is drawn last, above what it passes over.
          Row(
            spacing: AppDesign.spaceXs,
            textDirection: onLeft ? TextDirection.rtl : TextDirection.ltr,
            children: onLeft ? parts.reversed.toList() : parts,
          ),
          if (surface.meters == MeterBarPlace.bottom) meters,
        ],
      ),
    );
  }
}
