part of 'own_page.dart';

enum _Corner { topLeft, bottomRight }

/// Moving, sizing and adding pieces. Everything snaps to the grid, and no other
/// piece moves: two of the same size change places, and one that finds no room
/// goes back.
extension OwnPageEdit on OwnPageState {
  Rect _global(GlobalKey key) {
    final box = key.currentContext?.findRenderObject() as RenderBox?;
    return box == null || !box.attached || !box.hasSize
        ? Rect.zero
        : MatrixUtils.transformRect(
            box.getTransformTo(null),
            Offset.zero & box.size,
          );
  }

  /// One screen as it is drawn now.
  Rect _screenRect(int screen) {
    final pager = _global(_pager);
    final width = pager.width / _shown;
    return Rect.fromLTWH(
      pager.left + (screen - _at) * width,
      pager.top,
      width,
      pager.height,
    );
  }

  Rect _tileRect(MusicianTile tile) {
    final screen = _screenRect(tile.screen);
    return OwnPageState._rect(tile, screen.size).shift(screen.topLeft);
  }

  /// Scrolls the screens with the mouse.
  LayoutDrag? _scroll(Offset at) {
    final position = _position;
    if (position == null) return null;
    Drag? drag = position.drag(DragStartDetails(globalPosition: at), () {});
    var last = at.dx, speed = 0.0;
    return LayoutDrag(
      edits: false,
      move: (now) {
        final by = (now.dx - last) / gestures.zoom;
        last = now.dx;
        speed = by;
        drag?.update(
          DragUpdateDetails(
            globalPosition: now,
            delta: Offset(by, 0),
            primaryDelta: by,
          ),
        );
      },
      end: () {
        // Enough to turn the page the way it was going.
        final velocity = speed.sign * AppDesign.pageFlingVelocity;
        drag?.end(
          DragEndDetails(
            velocity: Velocity(pixelsPerSecond: Offset(velocity, 0)),
            primaryVelocity: velocity,
          ),
        );
        drag = null;
      },
    );
  }

  /// Where [tile] lands when its top left corner is dropped at [corner].
  MusicianTile _snap(MusicianTile tile, Offset corner) {
    final pager = _global(_pager);
    final wide = pager.width / _shown;
    final middle = corner.dx + tile.width / MusicianLayout.columns * wide / 2;
    final last = math.min(layout.screens, MusicianLayout.maxScreens - 1);
    final screen = ((middle - pager.left) / wide + _at).floor().clamp(0, last);
    final rect = _screenRect(screen);
    return tile.place(
      screen: screen,
      x: ((corner.dx - rect.left) / rect.width * MusicianLayout.columns)
          .round()
          .clamp(0, MusicianLayout.columns - tile.width),
      y: ((corner.dy - rect.top) / rect.height * MusicianLayout.rows)
          .round()
          .clamp(0, MusicianLayout.rows - tile.height),
    );
  }

  /// [from] with the piece at [index], or a new one, put at [to]. Null when it
  /// finds no room there.
  MusicianLayout? _put(MusicianLayout from, int? index, MusicianTile to) {
    if (!from.fits(to, replacing: index) && index != null) {
      final own = from.tiles[index];
      final other = from.tiles.indexWhere(
        (tile) =>
            tile != own &&
            tile.screen == to.screen &&
            tile.width == own.width &&
            tile.height == own.height &&
            (tile.x - to.x).abs() * 2 <= own.width &&
            (tile.y - to.y).abs() * 2 <= own.height,
      );
      if (other >= 0) {
        final there = from.tiles[other];
        return from.withTiles(
          [...from.tiles]
            ..[index] = own.place(screen: there.screen, x: there.x, y: there.y)
            ..[other] = there.place(screen: own.screen, x: own.x, y: own.y),
        );
      }
    }
    final at = from.fits(to, replacing: index)
        ? to
        : from.near(to, replacing: index);
    if (at == null) return null;
    return index == null
        ? from.withTiles([...from.tiles, at])
        : from.replace(index, at);
  }

  /// Carry a new piece from the panel.
  LayoutDrag? carry(MusicianTile tile, Offset at) => _carry(tile, null, at);

  /// Put a new piece at the first free place.
  void add(MusicianTile tile) {
    final at = edit.addPiece(tile, from: _at.round());
    if (at == null) {
      showConsoleNotice(
        context,
        const ConsoleNotice('This page is full.', problem: true),
      );
      return;
    }
    _chosen.value = layout.tiles.length;
    _reveal(at.screen);
  }

  LayoutDrag? _carry(MusicianTile tile, int? index, Offset at) {
    final from = layout;
    final slot = 'piece:${index ?? from.tiles.length}';
    final still = MediaQuery.disableAnimationsOf(context);
    final start = index == null ? _screenRect(0) : _tileRect(tile);
    final size = index == null
        ? OwnPageState._rect(tile, start.size).size
        : start.size;
    final grab = index == null ? size.center(Offset.zero) : at - start.topLeft;
    final origin = _global(widget.body).topLeft;
    final picture = _PieceGhost(page: this, tile: tile);
    MusicianTile? target;
    bool? removes;
    var last = at;
    void ghost(Rect rect, {bool settling = false}) =>
        gestures.ghost.value = LayoutGhost(
          slot,
          rect.shift(-origin),
          removes == true ? _RemoveGhost(tile, index != null) : picture,
          settling: settling,
        );
    void move(Offset now) {
      if (!mounted) return;
      last = now;
      final over = _global(widget.panel).contains(now);
      final wasOver = removes;
      removes = over;
      if (over) {
        ghost(
          Rect.fromCenter(
            center: now,
            width: AppDesign.touchTarget * 1.5,
            height: AppDesign.touchTarget * 1.5,
          ),
        );
        _turn(null, () {});
        if (wasOver != true) {
          target = null;
          edit.attempt(
            index == null
                ? null
                : () => edit.putPieces(
                    from.withTiles([...from.tiles]..removeAt(index)),
                  ),
          );
        }
        return;
      }
      final corner = now - grab;
      ghost(corner & size);
      _turn(now, () => move(last));
      final next = _snap(tile, corner);
      final was = target;
      if (wasOver == false &&
          was != null &&
          next.screen == was.screen &&
          next.x == was.x &&
          next.y == was.y) {
        return;
      }
      target = next;
      final placed = _put(from, index, next);
      edit.attempt(placed == null ? null : () => edit.putPieces(placed));
    }

    return LayoutDrag(
      move: move,
      end: () {
        _turn(null, () {});
        if (removes != false || still || !mounted) {
          gestures.ghost.value = null;
          return;
        }
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (!mounted || gestures.dragging) return;
          final place = index ?? from.tiles.length;
          if (!editing || place >= layout.tiles.length) {
            gestures.ghost.value = null;
            return;
          }
          _chosen.value = place;
          final rect = _tileRect(layout.tiles[place]);
          final now = gestures.ghost.value;
          if (now == null ||
              (now.rect.topLeft + origin - rect.topLeft).distance < 1) {
            gestures.ghost.value = null;
          } else {
            ghost(rect, settling: true);
          }
        });
      },
    );
  }

  /// Holding a piece at the edge turns to the next screen.
  void _turn(Offset? at, void Function() then) {
    final pager = _global(_pager);
    const edge = AppDesign.space2xl;
    final by = at == null
        ? 0
        : at.dx < pager.left + edge
        ? -1
        : at.dx > pager.right - edge
        ? 1
        : 0;
    if (by == _turning) return;
    _turning = by;
    _flip?.cancel();
    _flip = by == 0
        ? null
        : Timer.periodic(OwnPageState._turnAfter, (_) async {
            if (!mounted || !gestures.dragging) return _flip?.cancel();
            final to = _at.round() + by;
            if (to < 0 || to > layout.screens - _shown + 1) return;
            hapticTick();
            _goTo(to);
            await Future<void>.delayed(ConsoleMotion.slide);
            if (mounted && gestures.dragging) then();
          });
  }

  LayoutDrag? _resize(int index, _Corner corner, Offset at) {
    final from = layout, tile = from.tiles[index];
    final screen = _screenRect(tile.screen);
    final (narrow, low) = tile.control.smallest;
    final least = math.min(narrow, tile.width);
    final short = math.min(low, tile.height);
    var width = tile.width, height = tile.height;
    return LayoutDrag(
      move: (now) {
        final dx = ((now.dx - at.dx) / screen.width * MusicianLayout.columns)
            .round();
        final dy = ((now.dy - at.dy) / screen.height * MusicianLayout.rows)
            .round();
        MusicianTile sized(int w, int h) => corner == _Corner.bottomRight
            ? tile.place(width: w, height: h)
            : tile.place(
                x: tile.right - w,
                y: tile.bottom - h,
                width: w,
                height: h,
              );
        final by = corner == _Corner.bottomRight ? 1 : -1;
        final w = (tile.width + dx * by).clamp(
          least,
          by > 0 ? MusicianLayout.columns - tile.x : tile.right,
        );
        final h = (tile.height + dy * by).clamp(
          short,
          by > 0 ? MusicianLayout.rows - tile.y : tile.bottom,
        );
        // As far as it goes, in each direction by itself.
        var nextWidth = w, nextHeight = h;
        while (nextWidth > tile.width &&
            !from.fits(
              sized(nextWidth, math.min(h, tile.height)),
              replacing: index,
            )) {
          nextWidth--;
        }
        while (nextHeight > tile.height &&
            !from.fits(sized(nextWidth, nextHeight), replacing: index)) {
          nextHeight--;
        }
        if (nextWidth == width && nextHeight == height) return;
        width = nextWidth;
        height = nextHeight;
        hapticTick();
        final next = sized(width, height);
        edit.attempt(
          width == tile.width && height == tile.height
              ? null
              : () => edit.putPieces(from.replace(index, next)),
        );
      },
    );
  }

  /// A piece in an edit: a tap has its tools, a drag moves it.
  Widget _held(int index, MusicianTile tile) {
    final missing = _missing(tile);
    final name = _pieceName(controller, tile);
    return ValueListenableBuilder(
      valueListenable: gestures.ghost,
      builder: (context, ghost, piece) =>
          ghost?.slot == 'piece:$index' ? const EmptySlot() : piece!,
      child: Builder(
        builder: (anchor) {
          _arrive(anchor, index, tile);
          return Semantics(
            button: true,
            label: 'Edit $name${missing == null ? '' : ', $missing'}',
            excludeSemantics: true,
            onTap: () => _tap(index),
            child: MouseRegion(
              cursor: SystemMouseCursors.grab,
              child: Listener(
                onPointerDown: (event) => gestures.press(
                  anchor,
                  event,
                  (at) => _carry(tile, index, at),
                  // Across, a finger turns the page until it has rested.
                  axis: event.kind == PointerDeviceKind.mouse
                      ? null
                      : Axis.vertical,
                  patient: true,
                ),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => _tap(index),
                  child: _Inert(
                    page: this,
                    index: index,
                    tile: tile,
                    missing: missing,
                    name: name,
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }

  /// Holding a strip or a piece on the mixer opened this edit at it.
  void _arrive(BuildContext anchor, int index, MusicianTile tile) {
    if (edit.openPiece == index) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && edit.arriveAtPiece(index)) _chosen.value = index;
      });
      return;
    }
    if (tile.strip == null || !edit.isAtStrip(tile.strip!)) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && edit.arriveAtStrip(tile.strip!)) {
        _chosen.value = index;
      }
    });
  }

  void _tap(int index) {
    if (gestures.dragging) return;
    if (_chosen.value != index) hapticTick();
    _chosen.value = index;
  }

  /// What the chosen piece can become, beside it. Other pieces stay in reach.
  Widget _tools(MusicianTile tile) {
    final strip = tile.strip == null
        ? null
        : controller.pieceStrip(tile.strip!);
    final changes =
        strip != null &&
        tile.control != MusicianControl.mute &&
        tile.control != MusicianControl.shortcut;
    // A fader of one mix is still a fader.
    final now = tile.control == MusicianControl.level
        ? MusicianControl.fader
        : tile.control;
    final kinds = [
      if (changes)
        for (final kind in channelPieces)
          if (controller.hasPiece(
            MusicianTile(
              control: kind,
              strip: tile.strip,
              x: 0,
              y: 0,
              width: 0,
              height: 0,
            ),
          ))
            kind,
    ];
    final mixes = now == MusicianControl.fader && strip != null
        ? pieceMixes(controller, tile.strip!)
        : const <String, String>{};
    Widget tool(
      String label,
      Widget icon,
      void Function(BuildContext anchor) action, {
      bool selected = false,
    }) => Builder(
      builder: (anchor) => ConsoleIconButton(
        label: label,
        selected: selected,
        onPressed: () {
          if (edit.active && mounted) action(anchor);
        },
        child: icon,
      ),
    );
    return Padding(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final kind in kinds)
            tool(
              kind.label,
              SizedBox.square(
                dimension: AppDesign.iconSize,
                child: PiecePicture(kind),
              ),
              (_) => _change(tile, tile.withControl(kind)),
              selected: kind == now,
            ),
          if (mixes.isNotEmpty)
            tool(
              'Which mix',
              const Icon(Icons.call_split),
              (anchor) => unawaited(_chooseMix(anchor, tile, mixes)),
              selected: tile.control == MusicianControl.level,
            ),
          if (tile.control == MusicianControl.shortcut)
            tool(
              'Change button',
              const Icon(Icons.edit_outlined),
              (_) => unawaited(_changeButton(tile)),
            ),
          if (tile.control == MusicianControl.group) ...[
            tool(
              'Channels',
              const Icon(Icons.checklist),
              (anchor) => unawaited(_chooseMembers(anchor, tile)),
            ),
            tool(
              'Name',
              const Icon(Icons.edit_outlined),
              (_) => unawaited(_nameGroup(tile)),
            ),
          ],
          if (tile.button case final button?)
            tool(
              'Change button',
              const Icon(Icons.edit_outlined),
              (anchor) => unawaited(
                showButtonOptions(
                  anchor,
                  controller,
                  LayoutEdit.piecePlace(button),
                  button,
                ),
              ),
            ),
          tool(
            'Remove',
            const Icon(Icons.delete_outline),
            (_) => edit.putPiece(tile, null),
          ),
        ],
      ),
    );
  }

  void _change(MusicianTile tile, MusicianTile next) {
    if (edit.putPiece(tile, next)) return;
    showConsoleNotice(
      context,
      const ConsoleNotice('No room here.', problem: true),
    );
  }

  Future<void> _changeButton(MusicianTile tile) async {
    final next = await editPieceButton(context, controller, tile);
    if (next != null && edit.active && mounted) edit.putPiece(tile, next);
  }

  Future<void> _chooseMembers(BuildContext anchor, MusicianTile tile) async {
    final members = await chooseGroupMembers(anchor, controller, tile.members);
    if (members.isEmpty ||
        listEquals(members, tile.members) ||
        !edit.active ||
        !mounted) {
      return;
    }
    edit.putPiece(tile, tile.withGroup(members: members));
  }

  Future<void> _nameGroup(MusicianTile tile) async {
    final name = await showConsoleNameDialog(
      context,
      title: 'Group name',
      confirmLabel: 'Save',
      initialValue: tile.caption,
      fieldLabel: 'Name',
      maxLength: 32,
    );
    if (name == null || !edit.active || !mounted) return;
    final caption = name.trim();
    if (caption != tile.caption) {
      edit.putPiece(tile, tile.withGroup(caption: caption));
    }
  }

  /// A fader shows the open mix, or always the same one.
  Future<void> _chooseMix(
    BuildContext anchor,
    MusicianTile tile,
    Map<String, String> mixes,
  ) async {
    final chosen = await showAnchoredMenu<String>(anchor, [
      for (final MapEntry(key: mix, value: name) in {
        '': 'The open mix',
        ...mixes,
      }.entries)
        PopupMenuItem(
          value: mix,
          child: Row(
            children: [
              Expanded(child: Text(name)),
              if (mix == tile.mix) const Icon(Icons.check),
            ],
          ),
        ),
    ]);
    if (chosen == null || chosen == tile.mix || !edit.active || !mounted) {
      return;
    }
    _change(
      tile,
      chosen.isEmpty
          ? tile.withControl(MusicianControl.fader)
          : tile.withControl(MusicianControl.level, mix: chosen),
    );
  }

  /// Handles on two corners of the chosen piece, over all others.
  Widget _handles(Size size, List<(int, MusicianTile)> pieces) =>
      ListenableBuilder(
        listenable: Listenable.merge([_chosen, gestures.ghost]),
        builder: (context, _) {
          final chosen = pieces
              .where((piece) => piece.$1 == _chosen.value)
              .firstOrNull;
          if (chosen == null || gestures.ghost.value != null) {
            return const SizedBox.shrink();
          }
          final (index, tile) = chosen;
          final rect = OwnPageState._rect(tile, size);
          // As large to touch when the page is drawn smaller.
          final target = AppDesign.touchTarget / gestures.zoom;
          final bounds = Offset.zero & size;
          return Stack(
            children: [
              Positioned.fill(
                child: _BesidePiece(rect: rect, child: _tools(tile)),
              ),
              Positioned.fromRect(
                rect: rect,
                child: IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      borderRadius: AppDesign.radius,
                      border: Border.all(
                        color: ConsolePalette.of(context).accent,
                        width: 2,
                      ),
                    ),
                  ),
                ),
              ),
              for (final (corner, at, side) in [
                (_Corner.topLeft, rect.topLeft, 1),
                (_Corner.bottomRight, rect.bottomRight, -1),
              ])
                Positioned.fromRect(
                  // Mostly outside, so the piece itself can still be held.
                  rect: _inside(
                    Rect.fromCenter(
                      center: at - Offset(side * target / 6, side * target / 6),
                      width: target,
                      height: target,
                    ),
                    bounds,
                  ),
                  child: _Handle(
                    at: at,
                    zoom: gestures.zoom,
                    onPress: (event) => gestures.press(
                      context,
                      event,
                      (at) => _resize(index, corner, at),
                      handle: true,
                    ),
                  ),
                ),
            ],
          );
        },
      );

  static Rect _inside(Rect rect, Rect bounds) => rect.shift(
    Offset(
      math.max(0, bounds.left - rect.left) -
          math.max(0, rect.right - bounds.right),
      math.max(0, bounds.top - rect.top) -
          math.max(0, rect.bottom - bounds.bottom),
    ),
  );
}

/// The kinds of piece that show a channel.
const channelPieces = [
  MusicianControl.strip,
  MusicianControl.fader,
  MusicianControl.meter,
  MusicianControl.eq,
];

String _pieceName(MixerController controller, MusicianTile tile) {
  final name = tile.strip == null
      ? null
      : controller.pieceStrip(tile.strip!)?.name ??
            controller.musicianStripName(tile.strip!);
  return switch (tile.control) {
    MusicianControl.button => tile.button!.title,
    MusicianControl.group => controller.groupName(tile),
    MusicianControl.shortcut => tile.actionTitle(
      name ?? controller.musicianMixName(tile.mix),
      controller.musicianStripName,
    ),
    _ => [?name, tile.control.label.toLowerCase()].join(' '),
  };
}

/// The piece as it looks, but not to use.
class _Inert extends StatelessWidget {
  final OwnPageState page;
  final int index;
  final MusicianTile tile;

  /// Why it is not on the live page, or null.
  final String? missing;
  final String name;
  const _Inert({
    required this.page,
    required this.index,
    required this.tile,
    required this.missing,
    required this.name,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    if (missing case final missing?) {
      return Padding(
        padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: AppDesign.radius,
            border: Border.all(color: p.panelLine),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
            child: LayoutBuilder(
              builder: (context, box) {
                final tall = box.maxHeight >= AppDesign.touchTarget * 2;
                return Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(
                      Icons.link_off,
                      size: tall
                          ? AppDesign.iconSize
                          : AppDesign.removeIconSize,
                      color: p.mutedText,
                    ),
                    ConsoleFitText(
                      [name],
                      leastSize: AppDesign.microText,
                      style: AppDesign.type(
                        AppDesign.caption,
                        color: p.mutedText,
                      ),
                    ),
                    if (tall)
                      ConsoleFitText(
                        [missing],
                        leastSize: AppDesign.microText,
                        wrap: true,
                        style: AppDesign.type(
                          AppDesign.minorText,
                          color: p.mutedText,
                        ),
                      ),
                  ],
                );
              },
            ),
          ),
        ),
      );
    }
    return Stack(
      fit: StackFit.expand,
      children: [
        ExcludeFocus(
          child: IgnorePointer(
            child: _PieceView(
              page: page,
              tile: tile,
              channel: tile.strip == null
                  ? null
                  : page.controller.pieceStrip(tile.strip!),
              plain: true,
            ),
          ),
        ),
        // This is what tells a locked piece from a live one.
        ColoredBox(color: p.background.withValues(alpha: .35)),
      ],
    );
  }
}

/// What follows the pointer.
class _PieceGhost extends StatelessWidget {
  final OwnPageState page;
  final MusicianTile tile;
  const _PieceGhost({required this.page, required this.tile});

  @override
  Widget build(BuildContext context) {
    final zoom = page.gestures.zoom;
    return LayoutBuilder(
      builder: (context, box) => FittedBox(
        fit: BoxFit.fill,
        child: SizedBox.fromSize(
          size: box.biggest / zoom,
          child: IgnorePointer(
            child: _PieceView(
              page: page,
              tile: tile,
              channel: tile.strip == null
                  ? null
                  : page.controller.pieceStrip(tile.strip!),
              plain: true,
            ),
          ),
        ),
      ),
    );
  }
}

/// A piece over the panel: letting go takes it off the page.
class _RemoveGhost extends StatelessWidget {
  final MusicianTile tile;
  final bool removes;
  const _RemoveGhost(this.tile, this.removes);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Center(
      child: removes
          ? Icon(
              Icons.delete_outline,
              size: AppDesign.space2xl,
              color: p.readable(p.mute),
            )
          : SizedBox.square(
              dimension: AppDesign.space2xl,
              child: PiecePicture(tile.control),
            ),
    );
  }
}

class _Handle extends StatelessWidget {
  final Offset at;
  final double zoom;
  final ValueChanged<PointerDownEvent> onPress;
  const _Handle({required this.at, required this.zoom, required this.onPress});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      label: 'Size',
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeUpLeftDownRight,
        child: Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: onPress,
          child: Center(
            child: Container(
              width: AppDesign.spaceLg / zoom,
              height: AppDesign.spaceLg / zoom,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: p.accent,
                border: Border.all(color: p.background, width: 2 / zoom),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A screen without pieces, in an edit.
class _EmptyScreen extends StatelessWidget {
  final VoidCallback onAdd;
  final VoidCallback? onRemove;
  const _EmptyScreen({required this.onAdd, required this.onRemove});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return CustomPaint(
      painter: _GridDots(p),
      child: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceSm,
          children: [
            ConsoleIconButton(
              label: 'Add a piece',
              filled: true,
              onPressed: onAdd,
              child: const Icon(Icons.add),
            ),
            if (onRemove case final remove?)
              ConsoleIconButton(
                label: 'Remove empty screen',
                filled: true,
                onPressed: remove,
                child: const Icon(Icons.delete_outline),
              ),
          ],
        ),
      ),
    );
  }
}

/// Where pieces snap to: every third column, and as far apart down.
class _GridDots extends CustomPainter {
  final ConsolePalette p;
  const _GridDots(this.p);

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = p.mutedText.withValues(alpha: .5);
    for (var x = 1; x < MusicianLayout.columns; x++) {
      for (var y = 2; y < MusicianLayout.rows; y += 2) {
        canvas.drawCircle(
          Offset(
            x * size.width / MusicianLayout.columns,
            y * size.height / MusicianLayout.rows,
          ),
          1,
          paint,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_GridDots old) => old.p != p;
}

/// Draws [child] over the page at full size, next to the piece at [rect].
class _BesidePiece extends StatefulWidget {
  final Rect rect;
  final Widget child;
  const _BesidePiece({required this.rect, required this.child});

  @override
  State<_BesidePiece> createState() => _BesidePieceState();
}

class _BesidePieceState extends State<_BesidePiece> {
  final _portal = OverlayPortalController()..show();

  @override
  Widget build(BuildContext context) => OverlayPortal.overlayChildLayoutBuilder(
    controller: _portal,
    overlayChildBuilder: (context, info) {
      final p = ConsolePalette.of(context);
      Rect global(Rect rect) =>
          MatrixUtils.transformRect(info.childPaintTransform, rect);
      return CustomSingleChildLayout(
        delegate: _BesideLayout(
          global(widget.rect),
          global(Offset.zero & info.childSize),
        ),
        child: Material(
          color: p.panel,
          elevation: 12,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.radius,
            side: BorderSide(color: p.panelLine),
          ),
          clipBehavior: Clip.antiAlias,
          child: widget.child,
        ),
      );
    },
    child: const SizedBox.expand(),
  );
}

/// Below the piece, else above it, else over its lower part.
class _BesideLayout extends SingleChildLayoutDelegate {
  final Rect piece, screen;
  const _BesideLayout(this.piece, this.screen);

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints constraints) =>
      constraints.loosen();

  @override
  Offset getPositionForChild(Size size, Size child) {
    // Clear of the handles on the corners.
    const gap = AppDesign.spaceMd;
    final below = piece.bottom + gap, above = piece.top - gap - child.height;
    return Offset(
      (piece.center.dx - child.width / 2).clamp(
        AppDesign.spaceXs,
        math.max(
          AppDesign.spaceXs,
          size.width - child.width - AppDesign.spaceXs,
        ),
      ),
      below + child.height <= screen.bottom
          ? below
          : above >= screen.top
          ? above
          : math.max(screen.top, piece.bottom - gap * 2 - child.height),
    );
  }

  @override
  bool shouldRelayout(_BesideLayout old) =>
      old.piece != piece || old.screen != screen;
}
