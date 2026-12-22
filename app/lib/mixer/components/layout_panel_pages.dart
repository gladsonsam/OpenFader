part of 'layout_panel.dart';

Future<void> _arrange(BuildContext context, MixerController controller) async {
  final page = controller.activeLayer;
  final catalog = controller.layoutCatalog(page.channelKeys);
  if (catalog == null ||
      catalog.mixes.isEmpty && controller.musicianLayout == null) {
    InlineFeedbackScope.show(context, 'No mix can be arranged on this mixer.');
    return;
  }
  await arrangeMusicianLayer(
    context,
    catalog: catalog,
    layer: page,
    channels: controller.layerChannels,
    save: (next) async {
      final fresh = controller.layoutCatalog(page.channelKeys);
      if (!controller.edit.active ||
          controller.activeLayer != page ||
          fresh == null ||
          fresh.owner != catalog.owner) {
        throw StateError('Mixer, page or access changed. Reopen Arrange.');
      }
      final saved = page.arrangementFor(catalog.endpoint);
      if (next != null &&
          (!next.valid ||
              next.tiles.any(
                (tile) =>
                    !fresh.supports(tile) &&
                    saved?.tiles.contains(tile) != true,
              ))) {
        throw StateError('A control is unavailable. Check the mix and access.');
      }
      controller.edit.arrange(next);
    },
  );
}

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
    final missing = [
      for (final key in keys)
        if (!known.contains(key)) key,
    ];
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
        // Saved for a mixer with more channels, or limited here.
        if (missing.isNotEmpty) ...[
          const _Heading('Not on this mixer'),
          _Tiles(
            least: least,
            children: [
              for (final key in missing)
                _Tile(
                  label: 'Remove $key, not available on this mixer',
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
      PopupMenuItem(
        value: () => edit.addPage(),
        child: const Text('Empty page'),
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
          value: () => _arrange(context, controller),
          child: const Text('Arrange controls'),
        ),
      if (own)
        CheckedPopupMenuItem(
          checked: page.scope == null,
          value: () => edit.shareWithMixers(page.scope != null),
          child: const Text('Show on every mixer'),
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
    if (name == null || name.trim().isEmpty) return;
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
    final endpoint = controller.layerEndpoint;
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
                        horizontal: AppDesign.spaceSm,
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
            _action('Copy page', Icons.copy_outlined, edit.copyPage),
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
          tile: (key) => _Tile(
            label: pages[key]!.name,
            caption: pages[key]!.name,
            height: AppDesign.touchTarget * 2,
            padding: const EdgeInsets.all(AppDesign.spaceSm),
            selected: key == controller.selectionKey,
            onTap: () => controller.openPage(key),
            child: PagePicture(
              [
                for (final channel in controller.channelsOf(pages[key]!))
                  mixerTapeColor(palette, channel),
              ],
              main: palette.bus,
              arranged: endpoint == null
                  ? null
                  : pages[key]!.arrangementFor(endpoint),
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

/// What stays around the strips on this mixer.
class _SidebarTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _SidebarTab(this.controller, this.gestures);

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
    if (name != null) edit.saveLayout(name.trim());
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
        _SurfacePicture(controller, gestures),
        const _Heading('Sidebar'),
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
class _SurfacePicture extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _SurfacePicture(this.controller, this.gestures);

  /// Follows the pointer to the other half of the picture.
  LayoutDrag? _across(BuildContext context, void Function(bool left) put) {
    final box = context.findRenderObject() as RenderBox;
    bool? side;
    return LayoutDrag(
      move: (now) {
        final left = box.globalToLocal(now).dx < box.size.width / 2;
        if (left == side) return;
        side = left;
        controller.edit.attempt(() => put(left));
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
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
    Widget movable(Widget child, void Function(bool) put, bool enabled) =>
        Listener(
          onPointerDown: !enabled
              ? null
              : (event) => gestures.press(
                  context,
                  event,
                  (_) => _across(context, put),
                  axis: Axis.horizontal,
                ),
          child: child,
        );
    return Container(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      decoration: BoxDecoration(
        color: palette.background,
        borderRadius: AppDesign.radius,
        border: Border.all(color: palette.line),
      ),
      child: Row(
        spacing: AppDesign.spaceXs,
        children: [
          if (surface.railLeft) movable(side, putSide, wide),
          if (surface.masterLeft) movable(main, putMain, true),
          Expanded(
            child: SizedBox(
              height: AppDesign.touchTarget * 3,
              child: PagePicture([
                for (final channel in controller.channels.take(6))
                  mixerTapeColor(palette, channel),
              ]),
            ),
          ),
          if (!surface.masterLeft) movable(main, putMain, true),
          if (!surface.railLeft) movable(side, putSide, wide),
        ],
      ),
    );
  }
}
