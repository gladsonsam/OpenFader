import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals, mapEquals;
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../core/name_action.dart';
import '../../screens/channel.dart' show ChannelTab;
import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../page_fit.dart';
import '../page_layout.dart';
import '../surface_layout.dart';
import 'button_face.dart';
import 'channel_choice.dart';
import 'custom_button.dart';
import 'fader.dart';
import 'gain_faders.dart';
import 'group_piece.dart';
import 'hold_to_edit.dart';
import 'layout_gestures.dart';
import 'layout_pictures.dart';
import 'meter.dart';
import 'meter_bar.dart';
import 'mix_piece.dart';
import 'nameplate.dart';
import 'piece_button.dart';
import 'piece_face.dart';
import 'processing.dart';
import 'toggle.dart';

part 'own_page_frame.dart';
part 'own_page_piece.dart';
part 'own_page_edit.dart';
part 'own_page_edit_widgets.dart';
part 'own_page_tools.dart';

typedef StripBuilder = Widget Function(
  MixerChannel channel, {
  required bool plain,
});

/// A page built from pieces. Its screens are side by side: a phone shows one
/// and swipes to the next, a wider window shows as many as fit.
class OwnPage extends StatefulWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final PageLayout layout;

  /// The whole page, which the ghost of a drag is drawn over, and the panel.
  final GlobalKey body, panel;

  /// A [StripBuilder.plain] strip is only looked at.
  final StripBuilder strip;
  final void Function(MixerChannel channel, ChannelTab? tab) open;
  const OwnPage({
    super.key,
    required this.controller,
    required this.gestures,
    required this.layout,
    required this.body,
    required this.panel,
    required this.strip,
    required this.open,
  });

  @override
  State<OwnPage> createState() => OwnPageState();
}

class OwnPageState extends State<OwnPage> {
  MixerController get controller => widget.controller;
  LayoutGestures get gestures => widget.gestures;
  PageLayout get layout => widget.layout;
  LayoutEdit get edit => controller.edit;

  /// The pieces can be moved and changed.
  bool get editing => edit.active && !edit.pointing && !edit.looking;

  late PageController _pages;
  final _pager = GlobalKey();
  final _guard = MixPieceGuard();

  /// The piece with handles, by its place in the layout.
  final _chosen = ValueNotifier<int?>(null);
  int _shown = 0;
  Object? _inspected;

  /// The size an edit draws in a frame, or null.
  PageSize? _framed;

  /// Turns to the next screen while a piece is held at the edge.
  Timer? _flip;
  int _turning = 0;
  static const _turnAfter = Duration(milliseconds: 700);

  @override
  void initState() {
    super.initState();
    _pages = PageController(
      initialPage: controller.pageScreens[controller.activeLayer.id] ?? 0,
    );
    controller.faderTouchActive.addListener(_released);
    _form = _formNow;
    _inspect();
  }

  @override
  void didUpdateWidget(OwnPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_chosen.value case final chosen?) {
      final now = editing ? _follow(chosen, oldWidget.layout) : null;
      if (now != chosen) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted && _chosen.value == chosen) _chosen.value = now;
        });
      }
    }
    final form = _formNow;
    if (form != _form) {
      _form = form;
      if (layout != oldWidget.layout) _stayAt(oldWidget.layout);
    } else if (editing && !gestures.dragging && layout != oldWidget.layout) {
      // Undo can change a screen that is out of sight.
      final now = layout.tiles, old = oldWidget.layout.tiles;
      final changed =
          now.where((tile) => !old.contains(tile)).firstOrNull ??
          old.where((tile) => !now.contains(tile)).firstOrNull;
      if (changed != null) _reveal(changed.screen);
    }
    final opened = edit.openPiece;
    if (editing && opened != null && opened < layout.tiles.length) {
      _reveal(layout.tiles[opened].screen);
    }
    _inspect();
  }

  /// The page changes as a whole with the size of the window and with an edit.
  late Object _form;
  Object get _formNow =>
      (controller.pageFit, edit.active, edit.active ? edit.size : null);

  /// The piece that was first in view on [old] stays in view. Every piece has
  /// the same place in the list of both.
  void _stayAt(PageLayout old) {
    if (old.tiles.length != layout.tiles.length || _position == null) return;
    final from = _at.round();
    int? first;
    for (final (index, tile) in old.tiles.indexed) {
      if (tile.screen < from) continue;
      final best = first == null ? null : old.tiles[first];
      if (best == null ||
          (tile.screen - best.screen) * PageLayout.rows * PageLayout.columns +
                  (tile.y - best.y) * PageLayout.columns +
                  tile.x -
                  best.x <
              0) {
        first = index;
      }
    }
    if (first == null) return;
    final screen = layout.tiles[first].screen;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _goTo(screen);
    });
  }

  /// Where the piece [chosen] of [old] is now. Null when it was taken off.
  int? _follow(int chosen, PageLayout old) {
    final tiles = layout.tiles;
    if (tiles.length != old.tiles.length && chosen < old.tiles.length) {
      final at = tiles.indexOf(old.tiles[chosen]);
      return at < 0 ? null : at;
    }
    return chosen < tiles.length ? chosen : null;
  }

  @override
  void dispose() {
    controller.faderTouchActive.removeListener(_released);
    _flip?.cancel();
    _pages.dispose();
    _chosen.dispose();
    super.dispose();
  }

  /// Levels of other mixes are read once for each connection and mix.
  void _inspect() {
    final owner = controller.musicianTargetsContext;
    if (owner == _inspected) return;
    if (owner == null ||
        // An edit offers the mixes that a fader can stay in.
        !editing &&
            !layout.tiles.any(
              (t) => t.control == PieceKind.level && t.mix != 'main',
            )) {
      return;
    }
    _inspected = owner;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && controller.musicianTargetsContext == owner) {
        unawaited(controller.inspectMusicianTargets());
      }
    });
  }

  // --- screens ----------------------------------------------------------------

  ScrollPosition? get _position {
    final position = _pages.hasClients ? _pages.position : null;
    return position != null &&
            position.hasPixels &&
            position.hasContentDimensions
        ? position
        : null;
  }

  double get _screenWidth => (_position?.viewportDimension ?? 0) / _shown;

  /// The first screen in view.
  double get _at {
    final width = _screenWidth;
    return width <= 0 ? 0 : _position!.pixels / width;
  }

  void _goTo(int screen) {
    final position = _position;
    if (position == null) return;
    final to = (screen * _screenWidth).clamp(0.0, position.maxScrollExtent);
    if ((to - position.pixels).abs() < 1) return;
    position.jumpTo(to);
  }

  Duration _wheeled = Duration.zero;

  /// One step of a wheel turns one page.
  void _wheel(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || event.scrollDelta.dy == 0) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (_) {
      if (controller.faderTouchActive.value ||
          gestures.dragging ||
          event.timeStamp - _wheeled < const Duration(milliseconds: 150)) {
        return;
      }
      _wheeled = event.timeStamp;
      _goTo(math.max(0, _at.round() + event.scrollDelta.dy.sign.toInt()));
    });
  }

  /// Brings [screen] into view after the next layout, if it is not.
  void _reveal(int screen) => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (!mounted || _position == null) return;
    if (screen < _at - .01) {
      _goTo(screen);
    } else if (screen > _at + _shown - .99) {
      _goTo(screen - _shown + 1);
    }
  });

  void revealStrip(String key) {
    final strip = controller.pieceStrip(key)?.key;
    final piece = layout.tiles
        .where(
          (tile) =>
              tile.strip != null &&
              controller.pieceStrip(tile.strip!)?.key == strip,
        )
        .firstOrNull;
    if (strip != null && piece != null) _reveal(piece.screen);
  }

  void _settled() {
    if (!mounted || _position == null) return;
    final first = _at.round();
    controller.pageScreens[controller.activeLayer.id] = first;
    final places =
        layout.tiles
            .where(
              (tile) =>
                  tile.screen >= first &&
                  (tile.control == PieceKind.strip ||
                      tile.control == PieceKind.fader ||
                      tile.control == PieceKind.group),
            )
            .toList()
          ..sort(
            (a, b) => a.screen != b.screen
                ? a.screen - b.screen
                : a.y != b.y
                ? a.y - b.y
                : a.x - b.x,
          );
    controller.midi.places = [
      for (final tile in places)
        (
          strip: tile.strip,
          group: tile.control == PieceKind.group ? tile : null,
        ),
    ];
    controller.store.showStrips(
      {
        for (final tile in layout.tiles)
          if (tile.screen >= first && tile.screen < first + _shown)
            for (final key in [?tile.strip, ...tile.members])
              ?controller.pieceStrip(key)?.channel,
      }.toList(),
    );
  }

  /// Tools stay with a piece that is in sight.
  void _keepChosen() {
    final chosen = _chosen.value;
    if (chosen == null || chosen >= layout.tiles.length) return;
    final first = _at.round(), screen = layout.tiles[chosen].screen;
    if (screen < first || screen >= first + _shown) _chosen.value = null;
  }

  /// Two columns hold a touch target, so every piece can be hit.
  double _least(BuildContext context) => ConsoleDensity.of(context).largeTargets
      ? AppDesign.controlHeight * 6 + AppDesign.space2xl
      : AppDesign.touchTarget * 6 + AppDesign.spaceLg;

  /// Four strips are never wider than strips can be.
  static const _most = SurfaceLayout.maxWidth * 4.0;

  bool _late = false;
  void _released() {
    if (_late && !controller.faderTouchActive.value && mounted) {
      setState(() {});
    }
  }

  void _show(int shown) {
    // A drag keeps the screens as they are, and so does a finger on a fader.
    if (shown == _shown) return;
    if (_shown > 0 &&
        (gestures.dragging || controller.faderTouchActive.value)) {
      _late = true;
      return;
    }
    _late = false;
    final first = _position == null ? _pages.initialPage : _at.round();
    final old = _pages;
    _shown = shown;
    _pages = PageController(initialPage: first, viewportFraction: 1 / shown);
    WidgetsBinding.instance.addPostFrameCallback((_) => old.dispose());
  }

  @override
  Widget build(BuildContext context) => InlineFeedbackScope(
    expand: true,
    builder: (context) => LayoutBuilder(
      builder: (context, box) {
        if (edit.looking) return _LookedAt(this);
        final screens = math.max(1, layout.screens);
        // An edit has an empty screen at the end, in sight if there is room.
        final count = editing
            ? math.min(screens + 1, PageLayout.maxScreens)
            : screens;
        final frame = edit.framed ? _Frame(edit.size, box.biggest) : null;
        _framed = frame?.size;
        final room =
            frame?.room ?? math.max(1, box.maxWidth ~/ _least(context));
        _show(
          math.min(
            room,
            (frame != null || editing && edit.tab != null) ? count : screens,
          ),
        );
        final more = count > _shown;
        WidgetsBinding.instance.addPostFrameCallback((_) => _settled());
        return Column(
          children: [
            if (frame != null) _SizeTitle(edit),
            Expanded(
              child: Align(
                alignment: frame == null ? Alignment.center : Alignment.topLeft,
                child: SizedBox(
                  key: _pager,
                  width: frame == null
                      ? math.min(box.maxWidth, _most * _shown)
                      : frame.screen.width * _shown,
                  height: frame?.screen.height,
                  child: _screens(count),
                ),
              ),
            ),
            if (more) _Dots(pages: _pages, count: count, shown: _shown),
          ],
        );
      },
    ),
  );

  Widget _screens(int count) {
    final editing = this.editing;
    _fitButtons();
    // The same for every finger on a fader, so that builds no piece again.
    final screens = SliverChildBuilderDelegate((context, screen) {
      final view = LayoutBuilder(
        builder: (context, box) => StripNames(
          fit: _namesFor(box.maxWidth),
          child: _screen(context, screen, box.biggest),
        ),
      );
      final framed = _framed;
      return framed == null
          ? view
          : CustomPaint(
              painter: _FramePainter(
                framed,
                screen,
                ConsolePalette.of(context),
              ),
              child: Padding(
                padding: _Frame.inset(framed, screen),
                child: view,
              ),
            );
    }, childCount: count);
    return ScrollConfiguration(
      behavior: const MaterialScrollBehavior().copyWith(
        scrollbars: false,
        dragDevices: {
          PointerDeviceKind.touch,
          PointerDeviceKind.trackpad,
          // An edit tells a click from a drag by itself.
          if (!editing) PointerDeviceKind.mouse,
        },
      ),
      child: NotificationListener<ScrollEndNotification>(
        onNotification: (end) {
          if (end.depth == 0) {
            _settled();
            _keepChosen();
          }
          return false;
        },
        child: ValueListenableBuilder<bool>(
          valueListenable: controller.faderTouchActive,
          builder: (context, touched, _) => Listener(
            onPointerSignal: _wheel,
            child: PageView.custom(
              key: ObjectKey(_pages),
              controller: _pages,
              padEnds: false,
              // A finger on a fader never turns the page.
              physics: touched && !editing
                  ? const NeverScrollableScrollPhysics()
                  : null,
              childrenDelegate: screens,
            ),
          ),
        ),
      ),
    );
  }

  static Rect _rect(PagePiece tile, Size size) {
    final cell = Size(
      size.width / PageLayout.columns,
      size.height / PageLayout.rows,
    );
    return Rect.fromLTWH(
      tile.x * cell.width,
      tile.y * cell.height,
      tile.width * cell.width,
      tile.height * cell.height,
    );
  }

  Widget _screen(BuildContext context, int screen, Size size) {
    final p = ConsolePalette.of(context);
    final pieces = [
      for (final (index, tile) in layout.tiles.indexed)
        if (tile.screen == screen) (index, tile),
    ];
    final editing = this.editing;
    return DecoratedBox(
      decoration: BoxDecoration(
        color: p.background,
        border: editing
            ? Border(right: BorderSide(color: p.mutedText, width: 1))
            : null,
      ),
      child: Stack(
        fit: StackFit.expand,
        clipBehavior: Clip.none,
        children: [
          if (editing)
            Listener(
              onPointerDown: (event) {
                if (event.kind == PointerDeviceKind.mouse) {
                  gestures.press(
                    context,
                    event,
                    _scroll,
                    axis: Axis.horizontal,
                  );
                }
              },
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                excludeFromSemantics: true,
                onTap: () => _chosen.value = null,
                child: pieces.isEmpty
                    ? _EmptyScreen(
                        onAdd: () => edit.open(EditTab.channels),
                        // The one at the end is always there.
                        onRemove: screen < layout.screens
                            ? () => edit.putPieces(layout.withoutScreen(screen))
                            : null,
                      )
                    : CustomPaint(painter: _GridDots(p)),
              ),
            )
          else
            HoldToEdit(
              controller: controller,
              onEdit: () => edit.begin(EditTab.channels),
              child: ColoredBox(color: p.background),
            ),
          if (!editing &&
              controller.canHoldToEdit &&
              layout.tiles.every((tile) => _missing(tile) != null))
            Center(
              child: ConsoleIconButton(
                label: 'Add a piece',
                filled: true,
                onPressed: () => edit.begin(EditTab.channels),
                child: const Icon(Icons.add),
              ),
            ),
          for (final (index, tile) in pieces)
            if (editing || _missing(tile) == null)
              Positioned.fromRect(
                key: ValueKey(index),
                rect: _rect(tile, size),
                child: editing
                    ? _held(index, tile)
                    : _live(index, tile, _rect(tile, size).height),
              ),
          if (editing) _handles(size, pieces),
        ],
      ),
    );
  }

  /// Why a piece is not on the live page, or null.
  String? _missing(PagePiece tile) =>
      tile.button == null || hasButtonTarget(controller, tile.button!)
      ? controller.pieceMissing(tile)
      : 'Not on this mixer';

  /// Room beside a name in its piece.
  static const _besideName = AppDesign.spaceXs * 3.5;
  _PageNames? _names;

  /// One text size for the names of all screens, as on other pages.
  _PageNames _namesFor(double width) {
    final rooms = <String, double>{};
    for (final tile in layout.tiles) {
      final group = tile.control == PieceKind.group;
      if (tile.strip == null && !group ||
          tile.control == PieceKind.shortcut ||
          tile.control == PieceKind.mute ||
          _missing(tile) != null) {
        continue;
      }
      final name = group
          ? controller.groupName(tile)
          : tile.control == PieceKind.level
          ? controller.musicianStripName(tile.strip!)
          : controller.pieceStrip(tile.strip!)!.shownName;
      final room = width * tile.width / PageLayout.columns - _besideName;
      rooms[name] = math.min(room, rooms[name] ?? room);
    }
    final now = _names;
    return now != null && mapEquals(now.rooms, rooms)
        ? now
        : _names = _PageNames(rooms);
  }

  /// For the buttons of all screens that are larger than a new one, by size.
  var _buttonFits = <(int, int), ButtonFit>{};

  static bool _large(PagePiece tile) {
    final (width, height) = tile.control.normal;
    return tile.control.isButton &&
        (tile.width > width || tile.height > height);
  }

  ButtonWords _wordsOf(PagePiece tile) => tile.button != null
      ? buttonWords(controller, tile.button!)
      : mixPieceWords(controller, tile);

  /// What each of them said when it was last there.
  var _buttonWords = <PagePiece, ButtonWords>{};

  /// Those that the open mix or a limit hides count too, or the others would
  /// change their text with every mix.
  void _fitButtons() {
    final words = <(int, int), List<ButtonWords>>{};
    final said = <PagePiece, ButtonWords>{};
    for (final tile in layout.tiles) {
      if (!_large(tile)) continue;
      final button = tile.button;
      final hidden =
          _missing(tile) != null ||
          button != null && isButtonGone(controller, button);
      final now = hidden
          ? _buttonWords[tile] ?? _wordsOf(tile)
          : _wordsOf(tile);
      said[tile] = now;
      (words[(tile.width, tile.height)] ??= []).add(now);
    }
    _buttonWords = said;
    final last = _buttonFits;
    _buttonFits = {
      for (final MapEntry(key: size, value: words) in words.entries)
        size: switch (last[size]) {
          final fit? when listEquals(fit.words, words) => fit,
          _ => ButtonFit(words),
        },
    };
  }

  /// Null for a button of the usual size.
  ButtonFit? fitOf(PagePiece tile) => !_large(tile)
      ? null
      // One that is being sized is not on the page yet.
      : _buttonFits[(tile.width, tile.height)] ?? ButtonFit([_wordsOf(tile)]);

  /// Pieces of the last build by place, with everything they were built from.
  final _built = <int, (Object, Widget)>{};

  /// The piece built before when nothing it shows has changed. A new selection
  /// then costs the pieces it moves between, not the whole screen.
  Widget _keepPiece(int index, PagePiece tile, MixerChannel? channel) {
    final kept =
        channel != null &&
        (tile.control == PieceKind.fader ||
            tile.control == PieceKind.meter ||
            tile.control == PieceKind.eq);
    if (!kept) return _PieceView(page: this, tile: tile, plain: false);
    final now = (
      controller,
      controller.contentRevision,
      tile,
      channel.key,
      channel.selected,
      controller.store.channelIndex == channel.channel,
      controller.stripLayer,
      controller.faderScope(channel),
    );
    final last = _built[index];
    if (last != null && last.$1 == now) return last.$2;
    final piece = _PieceView(page: this, tile: tile, plain: false);
    _built[index] = (now, piece);
    return piece;
  }

  Widget _live(int index, PagePiece tile, double height) {
    final channel = tile.strip == null
        ? null
        : controller.pieceStrip(tile.strip!);
    final view = _keepPiece(index, tile, channel);
    final piece = switch (tile.control) {
      // Only to look at. On the others a hand rests, so they are held by the
      // name, and a button knows by itself whether it acts while it is held.
      PieceKind.meter || PieceKind.meters || PieceKind.eq => HoldToEdit(
        controller: controller,
        onEdit: () => edit.beginAtPiece(tile),
        child: view,
      ),
      _ => view,
    };
    if (tile.control == PieceKind.group) {
      return IgnorePointer(ignoring: edit.pointing, child: piece);
    }
    final strip = tile.control == PieceKind.strip;
    if (channel == null || strip && height >= _shortStrip) return piece;
    if (edit.pointing) {
      return Stack(
        fit: StackFit.expand,
        children: [
          IgnorePointer(child: piece),
          if (!edit.pointsAtStrip)
            StripPointOverlay(
              controller: controller,
              channel: channel,
              keys: const {},
            ),
        ],
      );
    }
    if ((strip || tile.control == PieceKind.fader) &&
        controller.choice.active &&
        (controller.choice.asked || controller.choice.canChoose(channel))) {
      return ChoiceOverlay(
        controller: controller,
        channel: channel,
        child: piece,
      );
    }
    return piece;
  }
}

/// The names of a page whose places differ in width.
class _PageNames extends ConsoleSharedFit {
  /// The narrowest place of each name.
  final Map<String, double> rooms;
  double? _size;
  TextScaler? _scaler;
  _PageNames(this.rooms)
    : super(rooms.keys.toSet(), leastSize: AppDesign.microText);

  @override
  double size(BuildContext context, TextStyle style, double room) {
    final scaler = MediaQuery.textScalerOf(context);
    if (_size case final size? when _scaler == scaler) return size;
    _scaler = scaler;
    final full = style.copyWith(fontSize: AppDesign.controlLabel);
    return _size = [
      AppDesign.controlLabel,
      for (final MapEntry(key: name, value: room) in rooms.entries)
        ConsoleSharedFit({
          name,
        }, leastSize: leastSize).size(context, full, room),
    ].reduce(math.min);
  }
}

/// Which screens are in view.
class _Dots extends StatelessWidget {
  final PageController pages;
  final int count, shown;
  const _Dots({required this.pages, required this.count, required this.shown});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return SizedBox(
      height: AppDesign.spaceLg,
      child: ListenableBuilder(
        listenable: pages,
        builder: (context, _) {
          final at =
              (pages.hasClients && pages.position.hasContentDimensions
                      ? pages.page ?? 0
                      : pages.initialPage)
                  .round();
          return Semantics(
            label: 'Screen ${at + 1} of $count',
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              spacing: AppDesign.spaceSm,
              children: [
                for (var i = 0; i < count; i++)
                  Flexible(
                    child: Container(
                      constraints: const BoxConstraints.tightFor(
                        width: AppDesign.spaceSm,
                        height: AppDesign.spaceSm,
                      ),
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        // Full or empty, as the two inks are close on grey.
                        color: i >= at && i < at + shown ? p.accent : null,
                        border: Border.all(
                          color: i >= at && i < at + shown
                              ? p.accent
                              : p.disabledText,
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          );
        },
      ),
    );
  }
}
