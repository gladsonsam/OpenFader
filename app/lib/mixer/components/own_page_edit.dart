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
