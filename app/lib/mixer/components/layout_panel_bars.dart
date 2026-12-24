part of 'layout_panel.dart';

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
      label: 'Pin a channel',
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
      title: 'Save bars and strips',
      fieldLabel: 'Name',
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

  /// Where the meters of all channels are.
  Future<void> _meters(BuildContext anchor) async {
    final place = await showAnchoredMenu<MeterBarPlace>(anchor, [
      for (final place in MeterBarPlace.values)
        CheckedPopupMenuItem(
          value: place,
          checked: controller.surface.meters == place,
          child: Text(place.label, semanticsLabel: 'Meters: ${place.label}'),
        ),
    ]);
    if (place == null || !edit.active) return;
    edit.surface(controller.surface.copyWith(meters: place));
  }

  Future<void> _layouts(BuildContext anchor, BuildContext context) =>
      _showBeside(
        anchor,
        controller,
        'Saved bars and strips',
        (popup) => [
          ConsoleSections(
            children: [
              for (final saved in edit.savedLayouts)
                ConsoleLinkRow(
                  label: saved.name,
                  icon: Icons.bookmark_outline,
                  arrow: null,
                  onPressed: (_) {
                    Navigator.pop(popup);
                    if (edit.active) edit.useLayout(saved);
                  },
                  end: ConsoleIconButton(
                    label: 'Delete ${saved.name}',
                    onPressed: () => edit.deleteLayout(saved),
                    child: const Icon(Icons.delete_outline),
                  ),
                ),
              ConsoleLinkRow(
                label: 'Save these',
                icon: Icons.add,
                arrow: null,
                onPressed: (_) {
                  Navigator.pop(popup);
                  _save(context);
                },
              ),
            ],
          ),
        ],
      );

  @override
  Widget build(BuildContext context) {
    final surface = controller.surface;
    final wide =
        MediaQuery.sizeOf(context).width >= AppDesign.mixerRailBreakpoint;
    final sections = [
      for (final section in surface.sections)
        if (section != RailSection.groups || controller.muteGroupCount > 0)
          section.name,
    ];
    final pinned = {
      for (final channel in controller.pageOptions) channel.key: channel,
    };
    final pins = [
      for (final key in surface.pins)
        if (pinned.containsKey(key) || !controller.store.engine.capsReady) key,
    ];
    void unpin(String key) =>
        edit.surface(surface.copyWith(pins: [...surface.pins]..remove(key)));
    return _Groups([
      _BarZones(controller, gestures, unavailable, absent),
      _Group('Sides', children: [_SurfacePicture(controller, gestures)]),
      ConsoleSections(
        children: [
          ConsoleLinkRow(
            label: 'Meter bar',
            value: surface.meters.label,
            onPressed: (anchor) => unawaited(_meters(anchor)),
          ),
          ConsoleLinkRow(
            label: 'Saved bars and strips',
            value: edit.savedLayouts.isEmpty
                ? ''
                : '${edit.savedLayouts.length}',
            onPressed: (anchor) => unawaited(_layouts(anchor, context)),
          ),
        ],
      ),
      if (wide)
        _Group(
          'Sidebar parts',
          children: [
            _SortTiles(
              gestures: gestures,
              least: double.maxFinite,
              height: AppDesign.controlHeight,
              keys: sections,
              place: (key, to) {
                final now = controller.surface;
                final order = _moved(
                  [for (final section in now.sections) section.name],
                  sections,
                  key,
                  to,
                );
                edit.surface(
                  now.copyWith(
                    sections: [
                      for (final name in order) RailSection.values.byName(name),
                    ],
                  ),
                );
              },
              tile: (key) => _section(RailSection.values.byName(key), surface),
            ),
          ],
        ),
      _Group(
        'Pinned on every page',
        children: [
          _SortTiles(
            gestures: gestures,
            least: AppDesign.touchTarget + AppDesign.spaceLg,
            height: _tallTile,
            keys: pins,
            place: (key, to) {
              final now = controller.surface;
              edit.surface(now.copyWith(pins: _moved(now.pins, pins, key, to)));
            },
            tile: (key) => switch (pinned[key]) {
              final channel? => _ChannelTile(
                channel,
                label: 'Unpin ${channel.name}',
                icon: Icons.push_pin,
                onTap: () => unpin(key),
              ),
              null => _Tile(
                label: 'Unpin $key',
                height: _tallTile,
                caption: controller.musicianStripName(key),
                onTap: () => unpin(key),
                child: const Icon(Icons.link_off),
              ),
            },
            last: Builder(
              builder: (anchor) => _Tile(
                label: 'Pin a channel',
                caption: 'Pin',
                height: _tallTile,
                onTap: () => _pin(anchor),
                child: const Icon(Icons.add),
              ),
            ),
          ),
        ],
      ),
    ]);
  }

  /// [all] with [key] at place [to] among the [shown] ones. Those that are not
  /// shown keep their places.
  static List<String> _moved(
    List<String> all,
    List<String> shown,
    String key,
    int to,
  ) {
    final order = [...all]..remove(key);
    final next = [
      for (final other in shown)
        if (other != key) other,
    ].elementAtOrNull(to);
    return order
      ..insert(next == null ? order.length : order.indexOf(next), key);
  }

  /// One part of the sidebar: a tap shows or hides what can be hidden.
  Widget _section(RailSection section, SurfaceLayout surface) {
    final (on, change) = switch (section) {
      RailSection.groups => (
        surface.groups,
        () => edit.surface(surface.copyWith(groups: !surface.groups)),
      ),
      RailSection.pages || RailSection.outputs => (null, null),
    };
    return _SectionTile(section: section, on: on, onChange: change);
  }
}

/// A part of the sidebar, to drag up or down.
class _SectionTile extends StatelessWidget {
  final RailSection section;
  final bool? on;
  final VoidCallback? onChange;
  const _SectionTile({
    required this.section,
    required this.on,
    required this.onChange,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final name = section.label;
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
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (on case final on?)
            _action(
              on ? 'Hide ${name.toLowerCase()}' : 'Show ${name.toLowerCase()}',
              on ? Icons.visibility_outlined : Icons.visibility_off_outlined,
              onChange,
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
  ({String part, double dx, bool left})? _held;

  /// Follows the pointer. The side changes on the drop, since the panel with
  /// this picture moves to the other side with the sidebar.
  LayoutDrag _across(String part, Offset at, void Function(bool left) put) {
    final box = context.findRenderObject() as RenderBox;
    final middle = box.localToGlobal(box.size.center(Offset.zero)).dx;
    var last = at;
    return LayoutDrag(
      move: (now) {
        last = now;
        if (!mounted) return;
        setState(
          () => _held = (part: part, dx: now.dx - at.dx, left: now.dx < middle),
        );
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
    const sideWidth = AppDesign.touchTarget * 1.4;
    const mainWidth = AppDesign.touchTarget;
    final side = SizedBox(
      width: sideWidth,
      child: _Tile(
        label: 'Sidebar, on the ${surface.railLeft ? 'left' : 'right'}',
        height: AppDesign.touchTarget * 3,
        onTap: () =>
            edit.surface(surface.copyWith(railLeft: !surface.railLeft)),
        child: Column(
          children: [
            for (final section in surface.sections)
              switch (section) {
                RailSection.groups => bars(groups ? 2 : 0, palette.mute),
                RailSection.pages => bars(2, palette.text),
                RailSection.outputs => bars(3, palette.mutedText),
              },
            const Spacer(),
            const Icon(Icons.swap_horiz, size: AppDesign.iconSize),
          ],
        ),
      ),
    );
    final main = SizedBox(
      width: mainWidth,
      child: _Tile(
        label: 'Main, on the ${surface.masterLeft ? 'left' : 'right'}',
        height: AppDesign.touchTarget * 3,
        onTap: () =>
            edit.surface(surface.copyWith(masterLeft: !surface.masterLeft)),
        child: Column(
          children: [
            Expanded(
              child: StripPicture(
                edit.pictured(StripKind.main),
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
      bool isLeft,
      void Function(bool) put,
    ) {
      final held = _held?.part == part;
      return Listener(
        onPointerDown: (event) => widget.gestures.press(
          context,
          event,
          (at) => _across(part, at, put),
          axis: Axis.horizontal,
        ),
        child: !held
            ? child
            : Stack(
                clipBehavior: Clip.none,
                children: [
                  // Where it lands when it is let go on this side.
                  if (_held!.left == isLeft)
                    const Positioned.fill(child: EmptySlot()),
                  Transform.translate(
                    offset: Offset(_held!.dx, 0),
                    child: LiftedCard(child: child),
                  ),
                ],
              ),
      );
    }

    final sidebar = movable('side', side, surface.railLeft, putSide);
    final mainStrip = movable('main', main, surface.masterLeft, putMain);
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
    // The sidebar is always the outer one.
    final lands = switch (_held) {
      (:final part, dx: _, :final left) when left != onLeft => (
        left: left,
        inset: part == 'main' && wide && surface.railLeft == left
            ? sideWidth + AppDesign.spaceXs
            : 0.0,
        width: part == 'main' ? mainWidth : sideWidth,
      ),
      _ => null,
    };
    final parts = [
      if (wide && surface.railLeft) sidebar,
      if (surface.masterLeft) mainStrip,
      strips,
      if (!surface.masterLeft) mainStrip,
      if (wide && !surface.railLeft) sidebar,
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
          Stack(
            clipBehavior: Clip.none,
            children: [
              Row(
                spacing: AppDesign.spaceXs,
                textDirection: onLeft ? TextDirection.rtl : TextDirection.ltr,
                children: onLeft ? parts.reversed.toList() : parts,
              ),
              if (lands != null)
                Positioned(
                  top: 0,
                  bottom: 0,
                  left: lands.left ? lands.inset : null,
                  right: lands.left ? null : lands.inset,
                  width: lands.width,
                  child: const IgnorePointer(child: EmptySlot()),
                ),
            ],
          ),
          if (surface.meters == MeterBarPlace.bottom) meters,
        ],
      ),
    );
  }
}

/// Where a key can be.
enum _BarZone {
  toolbar('Toolbar'),
  sidebar('Sidebar'),
  tools('Not on a bar');

  final String label;
  const _BarZone(this.label);
}

typedef _BarPlace = ({_BarZone zone, int index});

/// The keys of the toolbar, the sidebar and neither, to drag from one to the
/// other. A tap offers the same places.
class _BarZones extends StatefulWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final Map<BarItem, String> unavailable;
  final Set<BarItem> absent;
  const _BarZones(
    this.controller,
    this.gestures,
    this.unavailable,
    this.absent,
  );

  @override
  State<_BarZones> createState() => _BarZonesState();
}

class _BarZonesState extends State<_BarZones> {
  static const _heading = AppDesign.touchTarget;

  BarItem? _held;
  Offset _at = Offset.zero;
  int _across = 1;
  double _width = 0;
  bool _rail = true;

  MixerController get controller => widget.controller;
  LayoutEdit get edit => controller.edit;

  /// Without a sidebar on this screen its keys are in the toolbar.
  Map<_BarZone, List<BarItem>> get _zones {
    final surface = controller.surface;
    final toolbar = surface.bar(rail: _rail);
    return {
      _BarZone.toolbar: _shown(toolbar),
      if (_rail) _BarZone.sidebar: _shown(surface.sidebar),
      _BarZone.tools: [
        for (final item in _shown(BarItem.values))
          if (!toolbar.contains(item) &&
              !(_rail && surface.sidebar.contains(item)))
            item,
      ],
    };
  }

  List<BarItem> _shown(List<BarItem> items) => [
    for (final item in items)
      if (!widget.absent.contains(item)) item,
  ];

  /// [now] with the keys of [saved] that this mixer has no use for, so another
  /// mixer still finds them in the same layout.
  List<BarItem> _kept(List<BarItem>? now, List<BarItem> saved) {
    final list = [...?now];
    for (final (index, item) in saved.indexed) {
      if (widget.absent.contains(item)) {
        list.insert(math.min(index, list.length), item);
      }
    }
    return list;
  }

  void _put(BarItem item, _BarPlace to) {
    final zones = {
      for (final MapEntry(:key, :value) in _zones.entries)
        key: [...value]..remove(item),
    };
    final list = zones[to.zone]!;
    list.insert(to.index.clamp(0, list.length), item);
    final surface = controller.surface;
    edit.surface(
      surface.copyWith(
        toolbar: _kept(zones[_BarZone.toolbar], surface.bar(rail: _rail)),
        sidebar: _rail
            ? _kept(zones[_BarZone.sidebar], surface.sidebar)
            : const [],
        barsChosen: true,
      ),
    );
  }

  /// Where each zone begins. An empty one keeps the room of a row.
  Map<_BarZone, double> get _tops {
    final tops = <_BarZone, double>{};
    var top = 0.0;
    for (final MapEntry(:key, :value) in _zones.entries) {
      tops[key] = top;
      top += _heightOf(value.length) + AppDesign.spaceMd;
    }
    return tops;
  }

  /// Of the surface of a zone with so many keys.
  double _heightOf(int count) =>
      _heading +
      _rows(count) * (_tallTile + _tileGap) -
      _tileGap +
      _Group.inset;

  int _rows(int count) => math.max(1, (count / _across).ceil());

  Offset _place(_BarPlace place) => Offset(
    _Group.inset + place.index % _across * (_width + _tileGap),
    _tops[place.zone]! +
        _heading +
        place.index ~/ _across * (_tallTile + _tileGap),
  );

  _BarPlace _placeOf(BarItem item) {
    for (final MapEntry(:key, :value) in _zones.entries) {
      final index = value.indexOf(item);
      if (index >= 0) return (zone: key, index: index);
    }
    return (zone: _BarZone.tools, index: 0);
  }

  /// The place under the middle of the held key.
  _BarPlace _under(BarItem item) {
    final middle = _at + Offset(_width / 2, _tallTile / 2);
    final tops = _tops;
    var zone = tops.keys.first;
    for (final MapEntry(:key, :value) in tops.entries) {
      if (middle.dy >= value) zone = key;
    }
    // The order of the rest is fixed, and Tools has to be in a bar.
    if (zone == _BarZone.tools) {
      if (item != BarItem.tools) return (zone: zone, index: 0);
      zone = tops.keys.elementAt(tops.length - 2);
    }
    final others = _zones[zone]!.where((other) => other != item).length;
    final column = ((middle.dx - _Group.inset) / (_width + _tileGap))
        .floor()
        .clamp(0, _across - 1);
    final row = ((middle.dy - tops[zone]! - _heading) / (_tallTile + _tileGap))
        .floor()
        .clamp(0, others ~/ _across);
    return (zone: zone, index: (row * _across + column).clamp(0, others));
  }

  LayoutDrag? _lift(BarItem item, Offset at) {
    final box = context.findRenderObject() as RenderBox;
    final from = _placeOf(item);
    final grab = box.globalToLocal(at) - _place(from);
    var to = from;
    late final EdgeDraggingAutoScroller scroll;
    var pointer = at;
    void move(Offset now) {
      if (!mounted) return;
      pointer = now;
      setState(() => _at = box.globalToLocal(now) - grab);
      final next = _under(item);
      if (next != to) {
        to = next;
        final back =
            next == from ||
            next.zone == _BarZone.tools && from.zone == _BarZone.tools;
        edit.attempt(back ? null : () => _put(item, next));
      }
      scroll.startAutoScrollIfNecessary(
        box.localToGlobal(_at) & Size(_width, _tallTile),
      );
    }

    scroll = EdgeDraggingAutoScroller(
      Scrollable.of(context),
      velocityScalar: 20,
      onScrollViewScrolled: () {
        if (_held != null) move(pointer);
      },
    );
    _held = item;
    return LayoutDrag(
      move: move,
      end: () {
        scroll.stopAutoScroll();
        if (mounted) setState(() => _held = null);
      },
    );
  }

  /// Offers the places of the key a hold asked for, once it is on screen.
  void _arrive(BuildContext anchor, BarItem item, String? note) {
    final spot = (channel: null, row: null, key: item, button: null);
    if (!edit.isAt(spot)) return;
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!anchor.mounted || !edit.arrive(spot)) return;
      await Scrollable.ensureVisible(anchor, alignment: .5);
      if (anchor.mounted) await _choose(anchor, item, note);
    });
  }

  Future<void> _choose(BuildContext anchor, BarItem item, String? note) async {
    final now = _placeOf(item).zone;
    final zone = await showAnchoredMenu<_BarZone>(anchor, [
      for (final zone in _zones.keys)
        if (zone != _BarZone.tools || item != BarItem.tools)
          PopupMenuItem(
            value: zone,
            child: Row(
              children: [
                Expanded(child: Text(zone.label)),
                if (zone == now) const Icon(Icons.check),
              ],
            ),
          ),
      if (note != null) PopupMenuItem(enabled: false, child: Text(note)),
    ]);
    if (zone == null || zone == now || !mounted || !edit.active) return;
    _put(item, (zone: zone, index: _zones[zone]!.length));
  }

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    _rail = BarMetrics.hasSidebar(size);
    final p = ConsolePalette.of(context);
    final surface = controller.surface;
    // Only what makes way for a held one slides.
    final still = _held == null || MediaQuery.disableAnimationsOf(context);
    final shown = BarItem.fit(
      _shown(surface.bar(rail: _rail)),
      BarMetrics.room(size),
    );
    const start = SurfaceLayout();
    final changed = surface.barsChosen;
    return LayoutBuilder(
      builder: (context, box) {
        final (across, width) = _columns(
          box.maxWidth - 2 * _Group.inset,
          AppDesign.touchTarget + AppDesign.spaceLg,
        );
        _across = across;
        _width = width;
        final zones = _zones, tops = _tops;
        Widget slot(BarItem item) {
          final held = item == _held;
          final at = held ? _at : _place(_placeOf(item));
          final note =
              zones[_BarZone.toolbar]!.contains(item) && !shown.contains(item)
              ? 'No room for it on this screen'
              : null;
          final reason = widget.unavailable[item];
          final tile = Builder(
            builder: (anchor) {
              _arrive(anchor, item, note ?? reason);
              return _Tile(
                label: item.label,
                caption: item.caption,
                note: note ?? reason,
                dim: reason != null,
                height: _tallTile,
                onTap: () => _choose(anchor, item, note ?? reason),
                child: BarItemIcon(item, color: p.text),
              );
            },
          );
          return AnimatedPositioned(
            key: ValueKey(item),
            duration: held || still ? Duration.zero : ConsoleMotion.press,
            curve: Curves.easeOutCubic,
            left: at.dx,
            top: at.dy,
            width: _width,
            height: _tallTile,
            child: Listener(
              onPointerDown: (event) => widget.gestures.press(
                context,
                event,
                (at) => _lift(item, at),
                axis: event.kind == PointerDeviceKind.mouse
                    ? null
                    : Axis.horizontal,
                patient: true,
              ),
              child: held
                  ? LiftedCard(by: widget.gestures.raise, child: tile)
                  : tile,
            ),
          );
        }

        return AnimatedSize(
          duration: still ? Duration.zero : ConsoleMotion.press,
          curve: Curves.easeOutCubic,
          alignment: Alignment.topCenter,
          clipBehavior: Clip.none,
          child: SizedBox(
            height:
                tops[_BarZone.tools]! +
                _heightOf(zones[_BarZone.tools]!.length),
            child: Stack(
              clipBehavior: Clip.none,
              children: [
                for (final MapEntry(key: zone, value: top) in tops.entries)
                  AnimatedPositioned(
                    key: ValueKey(zone),
                    duration: still ? Duration.zero : ConsoleMotion.press,
                    curve: Curves.easeOutCubic,
                    left: 0,
                    right: 0,
                    top: top,
                    height: _heightOf(zones[zone]!.length),
                    child: _GroupSurface(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: _Group.inset,
                        ),
                        child: Align(
                          alignment: Alignment.topCenter,
                          child: _Heading(
                            zone.label,
                            actions: [
                              if (zone == _BarZone.toolbar && changed)
                                ConsoleButton(
                                  label: 'Reset',
                                  variant: ConsoleButtonVariant.quiet,
                                  size: ConsoleButtonSize.compact,
                                  onPressed: () => edit.surface(
                                    controller.surface.copyWith(
                                      toolbar: start.toolbar,
                                      sidebar: start.sidebar,
                                      barsChosen: false,
                                    ),
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                for (final MapEntry(key: zone, value: items) in zones.entries)
                  if (items.isEmpty)
                    Positioned(
                      left: _Group.inset,
                      right: _Group.inset,
                      top: tops[zone]! + _heading,
                      height: _tallTile,
                      child: const EmptySlot(),
                    ),
                if (_held case final held?)
                  Positioned(
                    left: _place(_placeOf(held)).dx,
                    top: _place(_placeOf(held)).dy,
                    width: _width,
                    height: _tallTile,
                    child: const EmptySlot(),
                  ),
                for (final item in _shown(BarItem.values))
                  if (item != _held) slot(item),
                if (_held case final held?) slot(held),
              ],
            ),
          ),
        );
      },
    );
  }
}
