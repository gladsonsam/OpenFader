part of 'layout_panel.dart';

/// Where a key can be. What is in neither bar is still in Tools.
enum _BarZone {
  toolbar('Toolbar'),
  sidebar('Sidebar'),
  tools('Only in Tools');

  final String label;
  const _BarZone(this.label);
}

typedef _BarPlace = ({_BarZone zone, int index});

/// The keys of the toolbar, the sidebar and Tools, to drag from one to the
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
  static const _height = AppDesign.controlHeight + AppDesign.spaceLg;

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
      top += _heading + _rows(value.length) * (_height + _tileGap);
    }
    return tops;
  }

  int _rows(int count) => math.max(1, (count / _across).ceil());

  Offset _place(_BarPlace place) => Offset(
    place.index % _across * (_width + _tileGap),
    _tops[place.zone]! +
        _heading +
        place.index ~/ _across * (_height + _tileGap),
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
    final middle = _at + Offset(_width / 2, _height / 2);
    final tops = _tops;
    var zone = tops.keys.first;
    for (final MapEntry(:key, :value) in tops.entries) {
      if (middle.dy >= value) zone = key;
    }
    // The order in Tools is fixed, and Tools itself has to be in a bar.
    if (zone == _BarZone.tools) {
      if (item != BarItem.tools) return (zone: zone, index: 0);
      zone = tops.keys.elementAt(tops.length - 2);
    }
    final others = _zones[zone]!.where((other) => other != item).length;
    final column = (middle.dx / (_width + _tileGap)).floor().clamp(
      0,
      _across - 1,
    );
    final row = ((middle.dy - tops[zone]! - _heading) / (_height + _tileGap))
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
        box.localToGlobal(_at) & Size(_width, _height),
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
    final spot = (channel: null, row: null, key: item);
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
    final still = MediaQuery.disableAnimationsOf(context);
    final shown = BarItem.fit(
      _shown(surface.bar(rail: _rail)),
      BarMetrics.room(size),
    );
    const start = SurfaceLayout();
    final changed = surface.barsChosen;
    return LayoutBuilder(
      builder: (context, box) {
        final (across, width) = _columns(
          box.maxWidth,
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
              ? 'No room here, so it is in Tools'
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
                height: _height,
                onTap: () => _choose(anchor, item, note ?? reason),
                child: BarItemIcon(item, color: p.text),
              );
            },
          );
          return AnimatedPositioned(
            key: ValueKey(item),
            duration: held || still ? Duration.zero : ConsoleMotion.page,
            curve: Curves.easeOutCubic,
            left: at.dx,
            top: at.dy,
            width: _width,
            height: _height,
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
          duration: still ? Duration.zero : ConsoleMotion.page,
          curve: Curves.easeOutCubic,
          alignment: Alignment.topCenter,
          clipBehavior: Clip.none,
          child: SizedBox(
            height:
                tops[_BarZone.tools]! +
                _heading +
                _rows(zones[_BarZone.tools]!.length) * (_height + _tileGap),
            child: Stack(
              clipBehavior: Clip.none,
              children: [
                for (final MapEntry(key: zone, value: top) in tops.entries)
                  AnimatedPositioned(
                    key: ValueKey(zone),
                    duration: still ? Duration.zero : ConsoleMotion.page,
                    curve: Curves.easeOutCubic,
                    left: 0,
                    right: 0,
                    top: top,
                    height: _heading,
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
                for (final MapEntry(key: zone, value: items) in zones.entries)
                  if (items.isEmpty)
                    Positioned(
                      left: 0,
                      right: 0,
                      top: tops[zone]! + _heading,
                      height: _height,
                      child: const EmptySlot(),
                    ),
                if (_held case final held?)
                  Positioned(
                    left: _place(_placeOf(held)).dx,
                    top: _place(_placeOf(held)).dy,
                    width: _width,
                    height: _height,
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
