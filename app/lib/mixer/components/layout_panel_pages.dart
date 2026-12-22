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
  const _ChannelsTab(this.controller);

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    final options = controller.pageOptions;
    final known = {for (final option in controller.layerChannels) option.key};
    final keys = edit.pageKeys;
    final shown = keys.toSet();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Actions([
          _action(
            'All channels',
            Icons.select_all,
            shown.containsAll(known) ? null : () => edit.showAllChannels(true),
          ),
          _action(
            'No channels',
            Icons.deselect,
            keys.isEmpty ? null : () => edit.showAllChannels(false),
          ),
        ]),
        const SizedBox(height: AppDesign.spaceXs),
        _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceLg,
          children: [
            for (final channel in options)
              _ChannelTile(
                channel,
                on: shown.contains(channel.key),
                onTap: () =>
                    edit.showChannel(channel.key, !shown.contains(channel.key)),
              ),
            // Saved for a mixer with more channels, or limited here.
            for (final key in keys)
              if (!known.contains(key))
                _Tile(
                  label: 'Remove $key, not available on this mixer',
                  height: AppDesign.controlHeight + AppDesign.spaceLg,
                  caption: controller.musicianStripName(key),
                  on: false,
                  onTap: () => edit.showChannel(key, false),
                  child: const Icon(Icons.link_off, size: AppDesign.iconSize),
                ),
          ],
        ),
      ],
    );
  }
}

/// Every page, and what can be done with the open one.
class _PagesTab extends StatelessWidget {
  final MixerController controller;
  const _PagesTab(this.controller);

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
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Actions([
          _action('Rename page', Icons.edit_outlined, () => _rename(context)),
          _action('Copy page', Icons.copy_outlined, edit.copyPage),
          if (page.builtIn)
            _action(
              'Restore page',
              Icons.restart_alt,
              edit.canRestore ? edit.restorePage : null,
            )
          else ...[
            _action(
              'Move page back',
              Icons.arrow_back,
              edit.canMovePage(-1) ? () => edit.movePage(-1) : null,
            ),
            _action(
              'Move page forward',
              Icons.arrow_forward,
              edit.canMovePage(1) ? () => edit.movePage(1) : null,
            ),
            _action('Delete page', Icons.delete_outline, edit.deletePage),
          ],
          Builder(
            builder: (anchor) =>
                _action('More', Icons.more_horiz, () => _more(anchor, context)),
          ),
        ]),
        const SizedBox(height: AppDesign.spaceXs),
        _Tiles(
          least: AppDesign.touchTarget * 2 - AppDesign.spaceXs,
          children: [
            for (final (:key, page: entry) in controller.pages)
              _Tile(
                label: entry.name,
                caption: entry.name,
                height: AppDesign.touchTarget * 2,
                padding: const EdgeInsets.all(AppDesign.spaceSm),
                on: key == controller.selectionKey ? true : null,
                onTap: () => controller.openPage(key),
                child: PagePicture(
                  [
                    for (final channel in controller.channelsOf(entry))
                      mixerTapeColor(palette, channel),
                  ],
                  arranged: endpoint == null
                      ? null
                      : entry.arrangementFor(endpoint),
                ),
              ),
            Builder(
              builder: (anchor) => _Tile(
                label: 'Add page',
                height: AppDesign.touchTarget * 2,
                onTap: () => _add(anchor),
                child: const Icon(Icons.add, size: AppDesign.space2xl),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

/// What stays around the strips on this mixer.
class _SidebarTab extends StatelessWidget {
  final MixerController controller;
  const _SidebarTab(this.controller);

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
    final hasGroups = controller.muteGroupCount > 0;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: AppDesign.spaceXs),
        _SurfacePicture(controller),
        _gap,
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(
              child: _Tile(
                label: 'Mute groups',
                caption: 'Mute groups',
                height: AppDesign.touchTarget * 1.5,
                reason: hasGroups ? null : 'This mixer has none',
                on: hasGroups && surface.groups,
                onTap: () =>
                    edit.surface(surface.copyWith(groups: !surface.groups)),
                child: const Icon(Icons.volume_off_outlined),
              ),
            ),
            Expanded(
              child: _Tile(
                label: 'Output filters',
                caption: 'Filters',
                height: AppDesign.touchTarget * 1.5,
                on: surface.filters,
                onTap: () =>
                    edit.surface(surface.copyWith(filters: !surface.filters)),
                child: const Icon(Icons.filter_list),
              ),
            ),
            Expanded(
              child: _Tile(
                label: 'My pages first',
                caption: 'Mine first',
                height: AppDesign.touchTarget * 1.5,
                on: surface.layersFirst,
                onTap: () => edit.surface(
                  surface.copyWith(layersFirst: !surface.layersFirst),
                ),
                child: const Icon(Icons.vertical_align_top),
              ),
            ),
          ],
        ),
        _gap,
        const _Mark(Icons.push_pin_outlined, 'Pinned on every page'),
        _Tiles(
          least: AppDesign.touchTarget + AppDesign.spaceLg,
          children: [
            for (final key in surface.pins)
              if (pinned[key] case final channel?)
                _ChannelTile(
                  channel,
                  label: 'Unpin ${channel.name}',
                  icon: Icons.push_pin,
                  onTap: () => unpin(key),
                )
              else
                _Tile(
                  label: 'Unpin $key, not available on this mixer',
                  height: AppDesign.controlHeight + AppDesign.spaceLg,
                  caption: controller.musicianStripName(key),
                  on: false,
                  onTap: () => unpin(key),
                  child: const Icon(Icons.push_pin),
                ),
            Builder(
              builder: (anchor) => _Tile(
                label: 'Pin a channel',
                height: AppDesign.controlHeight + AppDesign.spaceLg,
                onTap: () => _pin(anchor),
                child: const Icon(Icons.add),
              ),
            ),
          ],
        ),
        _gap,
        const _Mark(Icons.bookmark_border, 'Saved layouts'),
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
              height: AppDesign.controlHeight + AppDesign.spaceLg,
              onTap: () => _save(context),
              child: const Icon(Icons.add),
            ),
          ],
        ),
      ],
    );
  }
}

class _Mark extends StatelessWidget {
  final IconData icon;
  final String label;
  const _Mark(this.icon, this.label);

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
    child: Row(
      spacing: AppDesign.spaceSm,
      children: [
        Icon(
          icon,
          size: AppDesign.removeIconSize,
          color: ConsolePalette.of(context).mutedText,
        ),
        ConsoleText(label, tone: ConsoleTextTone.muted),
      ],
    ),
  );
}

/// The mixer screen in small. Tap the sidebar or the main strip to put it on
/// the other side.
class _SurfacePicture extends StatelessWidget {
  final MixerController controller;
  const _SurfacePicture(this.controller);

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
            if (groups) bars(2, palette.mute),
            bars(4, palette.accent),
            if (surface.filters) bars(1, palette.mutedText),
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
          if (surface.railLeft) side,
          if (surface.masterLeft) main,
          Expanded(
            child: SizedBox(
              height: AppDesign.touchTarget * 3,
              child: PagePicture([
                for (final channel in controller.channels.take(6))
                  mixerTapeColor(palette, channel),
              ]),
            ),
          ),
          if (!surface.masterLeft) main,
          if (!surface.railLeft) side,
        ],
      ),
    );
  }
}
