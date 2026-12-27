import 'dart:async' show Timer, scheduleMicrotask;
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals, setEquals;
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart' show RenderMetaData;
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

import 'package:flutter/services.dart';

import 'components/custom_button.dart';
import 'controller.dart';
import 'custom_buttons.dart';
import 'strip_layout.dart';
import 'geometry.dart';
import 'mixer_layers.dart';
import 'page_fit.dart';
import 'page_layout.dart';
import 'surface_layout.dart';
import '../screens/channel.dart' show ChannelTab;
import '../settings/prefs.dart';
import 'components/banks.dart';
import 'components/bar_keys.dart';
import 'components/channel_choice.dart';
import '../core/haptics.dart';
import 'components/layout_gestures.dart';
import 'components/layout_panel.dart';
import 'components/meter_bar.dart';
import 'components/rail.dart';
import 'components/nameplate.dart' show StripNames;
import 'components/not_live.dart';
import 'components/own_page.dart';
import 'components/space_strip.dart';
import 'components/strip.dart';
import 'components/toggle.dart' show toggleStripMute, toggleStripSolo;
import 'components/strip_edit.dart';
import 'components/toolbar.dart';

/// Responsive composition only. Shared controls are in components/ and all
/// selection, demo initialisation and writes are in MixerController.
class MixerPage extends StatefulWidget {
  final MixerController controller;
  final ValueChanged<MixerDestination> onNavigate;

  /// Return to the Mixer workspace home.
  final VoidCallback? onHome;
  final bool embedded;

  /// Goes in the sidebar, on a phone on its side.
  final Widget? sideToolbar;

  /// For the keys at the foot of the sidebar.
  final BarActions? bar;
  final bool personalMix;
  final bool Function()? personalMixValid;
  const MixerPage({
    super.key,
    required this.controller,
    required this.onNavigate,
    this.onHome,
    this.embedded = false,
    this.sideToolbar,
    this.bar,
    this.personalMix = false,
    this.personalMixValid,
  });
  @override
  State<MixerPage> createState() => _MixerPageState();
}

/// What a held strip is above. A page can have the channel already.
enum _Over { strips, panel, page, itsPage }

class _MixerPageState extends State<MixerPage> {
  late final _StripScroll _scroll;
  /// Has the keyboard while no control of the page has it. The arrows then go
  /// to the selected strip.
  final _focus = FocusNode(debugLabel: 'Mixer keyboard', skipTraversal: true);
  String? _shownPage;
  String? _spillId;
  double? _beforeSpillOffset;
  late int _followRevision;
  (LogicalKeyboardKey, bool, Object)? _levelPress;

  late final LayoutGestures _gestures;
  final _body = GlobalKey(), _strips = GlobalKey(), _panel = GlobalKey();

  /// The page built from pieces that is open, by the ID of its page.
  (String, GlobalKey<OwnPageState>)? _own;
  GlobalKey<OwnPageState> _ownKey(String page) {
    final own = _own;
    if (own != null && own.$1 == page) return own.$2;
    final key = GlobalKey<OwnPageState>();
    _own = (page, key);
    return key;
  }

  /// Strips of the last build by key, with everything they were built from.
  final _built = <String, (Object, Widget)>{};
  Object? _builtFrom;

  /// Rows without a use on the open page. They stay as they are while the
  /// mixer is away.
  Set<StripElement> _emptyRows = const {}, _absentRows = const {};

  /// The strip built before when nothing it shows has changed. A new
  /// selection then costs the two strips it moves between, not all of them.
  Widget _keepStrip(MixerChannel ch, bool mobile, Widget Function() build) {
    final controller = widget.controller;
    final from = (controller, controller.contentRevision, mobile);
    if (_builtFrom != from) {
      _builtFrom = from;
      _built.clear();
    }
    final now = (
      ch.channel,
      ch.selected,
      ch.master
          ? controller.masterIdentityChannel
          : controller.store.channelIndex == ch.channel,
      controller.stripLayer,
      controller.faderScope(ch),
    );
    final last = _built[ch.key];
    if (last != null && last.$1 == now) return last.$2;
    final strip = build();
    _built[ch.key] = (now, strip);
    return strip;
  }

  /// How the strips were placed by the last build.
  _StripGrid _grid = const _StripGrid();
  var _names = ConsoleSharedFit(const {});
  int _pinRoom = 0;
  EdgeDraggingAutoScroller? _edgeScroll, _panelScroll;

  /// The width of whole strips that a drag stands at.
  int? _fitted;

  ({
    List<int> pinned,
    List<int?> list,
    List<String> pinnedKeys,
    List<String> keys,
    double width,
  })?
  _onScreen;

  // --- the size of the window -------------------------------------------------

  static const _rest = Duration(milliseconds: 300);

  /// Further than this in one step is a turned phone or a split screen, not
  /// an edge that is being dragged.
  static const _jump = AppDesign.touchTarget * 2;
  Size? _window;
  PageFit? _fitNext;
  Timer? _fitting;

  /// What pages built from pieces have to fit. Only the window counts, not a
  /// keyboard, a notice or a panel over it. While a finger is down nothing is
  /// arranged anew.
  void _fitPages(BuildContext context, {required double above}) {
    final controller = widget.controller;
    final window = MediaQuery.sizeOf(context), last = _window;
    final next = PageFit(
      PageSize.of(window, controller.pageFit?.size),
      height:
          window.height -
          MediaQuery.viewPaddingOf(context).vertical -
          above -
          AppDesign.spaceLg,
      target: ConsoleDensity.of(context).largeTargets
          ? AppDesign.controlHeight
          : AppDesign.touchTarget,
      text: MediaQuery.textScalerOf(context).scale(10) / 10,
    );
    _window = window;
    if (next == controller.pageFit) {
      _fitting?.cancel();
      _fitNext = null;
      return;
    }
    final jumped =
        last == null ||
        (window.width - last.width).abs() > _jump ||
        (window.height - last.height).abs() > _jump;
    if (controller.pageFit == null || jumped && !_busy) {
      _fitting?.cancel();
      _fitNext = null;
      controller.pageFit = next;
    } else if (next != _fitNext || window != last) {
      _fitNext = next;
      _fitting?.cancel();
      _fitting = Timer(_rest, _fitRested);
    }
  }

  bool get _busy => widget.controller.touched || _gestures.dragging;

  void _fitRested() {
    final next = _fitNext;
    if (!mounted || next == null) return;
    if (_busy) {
      _fitting = Timer(_rest, _fitRested);
      return;
    }
    _fitNext = null;
    widget.controller.fitPages(next);
  }

  void _reportShown() {
    final shown = _onScreen;
    final view = _viewport;
    if (!mounted ||
        shown == null ||
        view == null ||
        !view.hasViewportDimension) {
      return;
    }
    final first = (view.pixels / shown.width).floor().clamp(
      0,
      shown.list.length,
    );
    final last = ((view.pixels + view.viewportDimension) / shown.width)
        .ceil()
        .clamp(first, shown.list.length);
    widget.controller.store.showStrips([
      ...shown.pinned,
      ...shown.list.sublist(first, last).nonNulls,
    ]);
    if (widget.personalMix) return;
    // An empty place counts too, so nothing moves to another control.
    final from = (view.pixels / shown.width).round().clamp(
      0,
      shown.keys.length,
    );
    widget.controller.midi.places = [
      for (final key in shown.pinnedKeys.followedBy(shown.keys.skip(from)))
        (strip: key, group: null),
    ];
  }

  @override
  void initState() {
    super.initState();
    // Retain horizontal scroll across tab switches (channel home returns
    // to the same mixer state).
    _scroll = _StripScroll(
      initialScrollOffset: widget.personalMix
          ? 0
          : widget.controller.scrollOffset,
      onAttach: (_) {
        if (!widget.personalMix) widget.controller.stripGridAttached(true);
      },
      onDetach: (_) {
        if (!widget.personalMix) widget.controller.stripGridAttached(false);
      },
    );
    // The first frame is a return to the page left before, not a change of
    // page that should reset its horizontal position.
    _shownPage = widget.controller.selectionKey;
    _spillId = widget.controller.spill?.id;
    _followRevision =
        widget.controller.followRevision -
        (widget.controller.revealPending ? 1 : 0);
    _gestures = LayoutGestures(widget.controller)
      ..stopScroll = _stopScroll
      ..onPinch = _pinch;
  }

  @override
  void dispose() {
    widget.controller.clearTouches();
    _fitting?.cancel();
    _gestures.dispose();
    if (!widget.personalMix) {
      widget.controller.scrollOffset = _scroll.hasClients ? _scroll.offset : 0;
    }
    _scroll.dispose();
    _focus.dispose();
    super.dispose();
  }

  // --- drags of an edit -------------------------------------------------------

  Rect _global(GlobalKey key) {
    final box = key.currentContext?.findRenderObject() as RenderBox?;
    return box == null || !box.attached
        ? Rect.zero
        : MatrixUtils.transformRect(
            box.getTransformTo(null),
            Offset.zero & box.size,
          );
  }

  ScrollPosition? get _viewport {
    final position = _scroll.positions.singleOrNull;
    return position != null && position.hasPixels ? position : null;
  }

  /// Up and down on a wheel goes along the strips. A list inside a strip and
  /// a wheel that goes sideways come first.
  void _wheel(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || event.scrollDelta.dy == 0) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (_) {
      if (widget.controller.faderTouchActive.value || _gestures.dragging) {
        return;
      }
      _viewport?.pointerScroll(event.scrollDelta.dy);
    });
  }

  void _stopScroll() {
    final position = _viewport;
    if (position != null) position.jumpTo(position.pixels);
  }

  /// Left edge of the strip in place [slot], counted from the first one beside
  /// the panel. Only the ones in the list scroll.
  double _slotLeft(_StripGrid grid, int slot) =>
      _global(_strips).left +
      slot * grid.width -
      (slot < grid.before ? 0 : _scrolled);

  /// How far the list is scrolled, as it is drawn.
  double get _scrolled => (_viewport?.pixels ?? 0) * _gestures.zoom;

  /// Draws all strips [width] wide with place [slot] at [left]. At the ends
  /// of the list the strips are shifted, and slide back after the drag.
  void _resize(_StripGrid grid, double width, {double? slot, double? left}) {
    final zoom = _gestures.zoom;
    final now = (grid.width / zoom).round();
    final asked = width / zoom;
    final wide = asked.clamp(grid.least, grid.most);
    var next = wide.round();
    // Whole strips fill the page. That width is easy to hit.
    final fit = (grid.room / math.max(1, (grid.room / wide).round())).floor();
    final fits =
        (wide - fit).abs() <= AppDesign.spaceXs &&
        fit >= grid.least &&
        fit <= grid.most;
    if (fits) {
      if (fit != _fitted) hapticTick();
      next = fit;
    }
    _fitted = fits ? fit : null;
    final count = grid.room / next;
    _gestures.size.value =
        '${fits ? count.floor() : count.toStringAsFixed(1)} strips';
    _gestures.stopAt(
      asked < grid.least - 1 || asked > grid.most + 1
          ? (kind: null, row: null)
          : null,
    );
    widget.controller.edit.attempt(
      next == now ? null : () => widget.controller.edit.setWidth(next),
    );
    final position = _viewport;
    if (position == null || slot == null || left == null) return;
    final strips = _global(_strips);
    final shown = next == now ? grid.width : next * zoom;
    final wanted = (slot * shown - (left - strips.left)) / zoom;
    final last = math.max(0.0, (grid.count * shown - strips.width) / zoom);
    final scroll = wanted.clamp(0.0, last);
    position.correctPixels(scroll);
    _gestures.shift.value = scroll - wanted;
  }

  void _stepWidth(bool wider) {
    final now = (_grid.width / _gestures.zoom).round();
    final next = (now + (wider ? AppDesign.spaceSm : -AppDesign.spaceSm))
        .clamp(_grid.least, _grid.most)
        .round();
    if (next != now) widget.controller.edit.setWidth(next);
  }

  /// [slot] is the place of the strip whose edge is dragged. Null is the main
  /// strip, which keeps to its side.
  LayoutDrag? _dragWidth(Offset at, int? slot) {
    final grid = _grid;
    final left = slot == null ? 0.0 : _slotLeft(grid, slot);
    return LayoutDrag(
      move: (now) {
        final by = now.dx - at.dx;
        if (slot == null) {
          _resize(grid, grid.width + (grid.mainLeft ? by : -by));
        } else if (slot < grid.before) {
          // The strips before it grow as well.
          _resize(grid, grid.width + by / (slot + 1));
        } else {
          _resize(grid, grid.width + by, slot: slot.toDouble(), left: left);
        }
      },
    );
  }

  void Function(double, Offset)? _pinch(Offset at) {
    final grid = _grid;
    if (grid.width == 0) return null;
    final slot = (at.dx - _global(_strips).left + _scrolled) / grid.width;
    return (scale, now) =>
        _resize(grid, grid.width * scale, slot: slot, left: now.dx);
  }

  /// Scrolls the strips with the mouse, which drags rows and edges as well.
  LayoutDrag? _dragScroll(Offset at) {
    final position = _viewport;
    if (position == null) return null;
    Drag? drag = position.drag(DragStartDetails(globalPosition: at), () {});
    var last = at.dx;
    return LayoutDrag(
      edits: false,
      move: (now) {
        final by = (now.dx - last) / _gestures.zoom;
        last = now.dx;
        drag?.update(
          DragUpdateDetails(
            globalPosition: now,
            delta: Offset(by, 0),
            primaryDelta: by,
          ),
        );
      },
      end: () {
        drag?.end(DragEndDetails(primaryVelocity: 0));
        drag = null;
      },
    );
  }

  /// Moves a strip with the pointer. [target] names the place below its middle
  /// and [change] is what putting it there does, or null for no change.
  LayoutDrag _carry({
    required Offset at,
    required String slot,
    required Rect from,
    required Widget Function(_Over over) picture,
    required Object? Function(double middle, _Over over, String? page) target,
    required VoidCallback? Function(Object? target) change,
    bool scrolls = false,
  }) {
    final grid = _grid;
    final grab = Offset(
      from.isEmpty ? grid.width / 2 : at.dx - from.left,
      at.dy - from.top,
    );
    final origin = _global(_body).topLeft;
    final strips = _global(_strips);
    const tile = Size.square(AppDesign.touchTarget * 1.5);
    var last = at;
    Object? shown = const Object();
    var over = _Over.strips;
    // Built once each, so a move does not build the strip again.
    final pictures = <_Over, Widget>{};
    void ghost(Rect rect) => _gestures.ghost.value = LayoutGhost(
      slot,
      rect.shift(-origin),
      pictures[over] ??= picture(over),
    );
    final listLeft = strips.left + grid.before * grid.width;
    final listRight = strips.right - (grid.mainLeft ? 0 : grid.width);
    void move(Offset now) {
      last = now;
      final page = scrolls ? _pageUnder(now) : null;
      over = page != null
          ? widget.controller.edit.isOnPage(page, slot) && shown != (page: page)
                ? _Over.itsPage
                : _Over.page
          : _global(_gestures.away).contains(now)
          ? _Over.panel
          : _Over.strips;
      _gestures.page.value = page;
      final rect = over != _Over.strips
          ? Rect.fromCenter(center: now, width: tile.width, height: tile.height)
          : Rect.fromLTWH(
              now.dx - grab.dx,
              from.isEmpty ? strips.top : now.dy - grab.dy,
              grid.width,
              strips.height,
            );
      final next = target(rect.center.dx, over, page);
      ghost(rect);
      if (next != shown) {
        shown = next;
        widget.controller.edit.attempt(change(next));
      }
      // Only a finger over the strips scrolls them. Crossing the main strip or
      // choosing a page tile does not.
      if (over != _Over.strips || now.dx < listLeft || now.dx > listRight) {
        _edgeScroll?.stopAutoScroll();
      } else {
        _edgeScroll?.startAutoScrollIfNecessary(
          Rect.fromLTWH(rect.left, strips.top, rect.width, 1),
        );
      }
      // The list of pages can be longer than the panel.
      if (over == _Over.strips) {
        _panelScroll?.stopAutoScroll();
      } else {
        _panelScroll?.startAutoScrollIfNecessary(rect);
      }
    }

    EdgeDraggingAutoScroller? follow(ScrollPosition? position) {
      final list = position?.context.notificationContext;
      return !scrolls || list == null
          ? null
          : EdgeDraggingAutoScroller(
              Scrollable.of(list),
              velocityScalar: 20,
              onScrollViewScrolled: () {
                if (_gestures.dragging) move(last);
              },
            );
    }

    _edgeScroll = follow(_viewport);
    _panelScroll = widget.controller.edit.tab != EditTab.pages
        ? null
        : follow(_gestures.panelList.positions.singleOrNull);
    return LayoutDrag(
      move: move,
      end: () {
        _edgeScroll?.stopAutoScroll();
        _panelScroll?.stopAutoScroll();
        _panelScroll = null;
        _gestures.ghost.value = null;
      },
    );
  }

  /// The page whose tile in the panel is at [at].
  String? _pageUnder(Offset at) {
    final hits = HitTestResult();
    WidgetsBinding.instance.hitTestInView(hits, at, View.of(context).viewId);
    for (final hit in hits.path) {
      if (hit.target case RenderMetaData(metaData: PageDrop(:final key))) {
        return key;
      }
    }
    return null;
  }

  Widget _carried(MixerChannel channel, _Over over) => over != _Over.strips
      ? CarriedTile(
          channel,
          icon: switch (over) {
            _Over.page => Icons.add,
            _Over.itsPage => Icons.check,
            _ => Icons.visibility_off_outlined,
          },
        )
      : FittedBox(
          fit: BoxFit.fill,
          child: SizedBox.fromSize(
            size: Size(_grid.width, _global(_strips).height) / _gestures.zoom,
            child: channel.spacer
                ? const SpaceStrip()
                : StripNames(
                    fit: _names,
                    child: MixerStrip(
                      channel: channel,
                      controller: widget.controller,
                      onOpen: () {},
                    ),
                  ),
          ),
        );

  /// A channel on its way to a place in the list, or to a page in the panel.
  /// From the panel, and beside those pages, the rest of the panel means no
  /// change; from the strips it means off the page.
  LayoutDrag? _carryChannel(
    MixerChannel channel,
    Offset at, {
    required bool fromPanel,
  }) {
    final grid = _grid;
    final order = grid.order;
    final from = order.indexOf(channel.key);
    final count = order.length + (from < 0 ? 1 : 0);
    const off = 'off', same = 'same';
    final keeps = fromPanel || widget.controller.edit.tab == EditTab.pages;
    return _carry(
      at: at,
      slot: channel.key,
      scrolls: true,
      from: fromPanel
          ? Rect.zero
          : Rect.fromLTWH(
              _slotLeft(grid, grid.before + from),
              _global(_strips).top,
              grid.width,
              _global(_strips).height,
            ),
      picture: (over) => over == _Over.panel && keeps
          ? CarriedTile(channel)
          : _carried(channel, over),
      target: (middle, over, page) {
        if (over == _Over.itsPage) return same;
        if (page != null) return (page: page);
        if (over == _Over.panel) return keeps ? same : off;
        final to = ((middle - _slotLeft(grid, grid.before)) / grid.width)
            .floor()
            .clamp(0, count - 1);
        return to == from ? same : to;
      },
      change: (target) => switch (target) {
        same => null,
        (page: final String page) => () => widget.controller.edit.putOnPage(
          page,
          channel.key,
        ),
        final int to => () => widget.controller.edit.placeChannel(
          order,
          channel.key,
          to,
        ),
        _ => () => widget.controller.edit.showChannel(channel.key, false),
      },
    );
  }

  /// A pinned strip changes place among the pinned ones, or is unpinned over
  /// the panel.
  LayoutDrag? _carryPin(MixerChannel channel, Offset at) {
    final grid = _grid;
    final from = grid.pins.indexOf(channel.key);
    final first = grid.before - grid.pins.length;
    final surface = widget.controller.surface;
    final strips = _global(_strips);
    int place(double middle) => ((middle - strips.left) / grid.width - first)
        .floor()
        .clamp(0, grid.pins.length - 1);
    return _carry(
      at: at,
      slot: 'pin:${channel.key}',
      from: Rect.fromLTWH(
        _slotLeft(grid, first + from),
        strips.top,
        grid.width,
        strips.height,
      ),
      picture: (over) => _carried(channel, over),
      target: (middle, over, _) => over == _Over.panel ? -1 : place(middle),
      change: (target) {
        if (target == from) return null;
        final pins = [...surface.pins]..remove(channel.key);
        if (target case final int to when to >= 0) {
          pins.insert(to.clamp(0, pins.length), channel.key);
        }
        return () =>
            widget.controller.edit.surface(surface.copyWith(pins: pins));
      },
    );
  }

  /// The main strip goes to either side.
  LayoutDrag? _carryMain(MixerChannel channel, Offset at) {
    final surface = widget.controller.surface;
    final strips = _global(_strips);
    final width = _grid.width;
    double left(bool onLeft) => onLeft ? strips.left : strips.right - width;
    return _carry(
      at: at,
      slot: _mainSlot,
      from: Rect.fromLTWH(
        left(surface.masterLeft),
        strips.top,
        width,
        strips.height,
      ),
      picture: (_) => _carried(channel, _Over.strips),
      target: (middle, _, _) => middle < strips.center.dx,
      change: (target) => target == surface.masterLeft
          ? null
          : () => widget.controller.edit.surface(
              surface.copyWith(masterLeft: target == true),
            ),
    );
  }

  static const _mainSlot = 'main strip';

  KeyEventResult _editShortcut(KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (event is! KeyDownEvent ||
        !(keyboard.isControlPressed || keyboard.isMetaPressed)) {
      return KeyEventResult.ignored;
    }
    final edit = widget.controller.edit;
    if (event.logicalKey == LogicalKeyboardKey.keyY ||
        event.logicalKey == LogicalKeyboardKey.keyZ &&
            keyboard.isShiftPressed) {
      edit.redo();
    } else if (event.logicalKey == LogicalKeyboardKey.keyZ) {
      edit.undo();
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  ScrollPosition? get _idleViewport {
    final position = _scroll.positions.singleOrNull;
    if (position == null ||
        !position.hasContentDimensions ||
        !position.hasViewportDimension ||
        !position.hasPixels ||
        position.isScrollingNotifier.value) {
      return null;
    }
    return position;
  }

  ({List<String> order, int pinned, double width})? _ownPlace;

  /// The channels of a musician can change at any moment. The first one on
  /// screen that is still there stays under the finger. The start of the list
  /// stays the start for what is [chosenHere], in the list of channels.
  void _keepOwnPlace(
    List<String> order,
    int pinned,
    double width, {
    required bool chosenHere,
  }) {
    final old = _ownPlace;
    _ownPlace = (order: order, pinned: pinned, width: width);
    final position = _scroll.positions.singleOrNull as _StripPosition?;
    if (old == null ||
        old.width != width ||
        old.pinned == pinned && listEquals(old.order, order) ||
        position == null ||
        !position.hasPixels ||
        !position.hasViewportDimension ||
        chosenHere && position.pixels <= 0) {
      return;
    }
    final first = math.max(0, (position.pixels / width).floor());
    for (var was = first; was < old.order.length; was++) {
      final now = order.indexOf(old.order[was]);
      if (now < 0) continue;
      final pins = (pinned - old.pinned) * width;
      final most = order.length * width - (position.viewportDimension - pins);
      final next = position.pixels + (now - was) * width + pins;
      // The list is laid out after this, so nothing is seen to move.
      position.shiftTo(next.clamp(0.0, math.max(0.0, most)).toDouble());
      return;
    }
  }

  // Item offsets run from the leading edge of the list in either direction.
  // Only navigation can scroll the surface. A shortcut that changes audio
  // needs the selected strip to be in view already.
  bool _stripInView(int index, double width, {bool reveal = false}) {
    final position = _idleViewport;
    if (position == null || index < 0) return false;
    final left = width * index;
    final right = left + width;
    final offset = left < position.pixels
        ? left
        : right > position.pixels + position.viewportDimension
        ? right - position.viewportDimension
        : position.pixels;
    if ((offset - position.pixels).abs() < 0.01) return true;
    if (reveal) {
      _scroll.jumpTo(offset.clamp(0.0, position.maxScrollExtent).toDouble());
    }
    return false;
  }

  /// The strip that had the keyboard last, and how high its control was.
  (String, double)? _lastControl;

  void _noteControl(FocusNode node) {
    if (ConsoleFocusColumn.of(node) case final id?) {
      _lastControl = (id, node.rect.center.dy);
    }
  }

  /// Gives the keyboard to strip [key]: its control at [height], or its fader.
  void _takeStrip(
    String key,
    double? height,
    List<MixerChannel> strips,
    double width,
  ) {
    final index = strips.indexWhere((s) => s.key == key);
    if (index >= 0 && _idleViewport == null) return;
    if (index < 0 || _stripInView(index, width, reveal: true)) {
      if (ConsoleFocusColumn.take(_focus, key, height) && index < 0) {
        // On a page of its own a strip can be out of sight.
        final node = FocusManager.instance.primaryFocus;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (node?.context?.mounted == true && node!.hasPrimaryFocus) {
            ConsoleFocus.bringBack(node);
          }
        });
      }
      return;
    }
    // It is built once the list has moved.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) ConsoleFocusColumn.take(_focus, key, height);
    });
    WidgetsBinding.instance.scheduleFrame();
  }

  /// Page Up and Page Down go to the same control of the channel before or
  /// after. [all] are the strips from left to right, [strips] those that
  /// scroll.
  KeyEventResult _toStrip(
    KeyEvent event,
    List<MixerChannel> all,
    List<MixerChannel> strips,
    double width,
  ) {
    final keyboard = HardwareKeyboard.instance;
    final down = event.logicalKey == LogicalKeyboardKey.pageDown;
    final node = FocusManager.instance.primaryFocus;
    if (!down && event.logicalKey != LogicalKeyboardKey.pageUp ||
        event is KeyUpEvent ||
        event.synthesized ||
        node == null ||
        ConsoleFocus.typing ||
        keyboard.isShiftPressed ||
        keyboard.isAltPressed ||
        keyboard.isControlPressed ||
        keyboard.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    // Without a control the selected strip has the keys, as for the arrows.
    final whole = _focus.hasPrimaryFocus;
    final id = whole
        ? widget.controller.selected?.key
        : ConsoleFocusColumn.of(node);
    if (id == null) return KeyEventResult.ignored;
    final real = [
      for (final ch in all)
        if (!ch.spacer) ch.key,
    ];
    final at = real.indexOf(id);
    final to = at + (down ? 1 : -1);
    if (at >= 0 && to >= 0 && to < real.length) {
      _takeStrip(real[to], whole ? null : node.rect.center.dy, strips, width);
    }
    return KeyEventResult.handled;
  }

  /// F6 came to the strips: the control that had the keyboard, or the fader of
  /// the selected channel, or of the first one in sight.
  bool _enterStrips(
    List<MixerChannel> all,
    List<MixerChannel> strips,
    double width,
  ) {
    final real = {
      for (final ch in all)
        if (!ch.spacer) ch.key,
    };
    if (real.isEmpty) return false;
    final last = _lastControl;
    if (last != null && real.contains(last.$1)) {
      _takeStrip(last.$1, last.$2, strips, width);
      return true;
    }
    final selected = widget.controller.selected?.key;
    final position = _idleViewport;
    final first = position == null || strips.isEmpty
        ? null
        : strips[(position.pixels / width).ceil().clamp(0, strips.length - 1)]
              .key;
    _takeStrip(
      real.contains(selected)
          ? selected!
          : real.contains(first)
          ? first!
          : real.first,
      null,
      strips,
      width,
    );
    return true;
  }

  /// After a click or touch the keys belong to the selected strip again, not
  /// to the control that had them before.
  void _keysToStrips(PointerDownEvent _) {
    // The page around it has the keyboard after a menu was closed by a click.
    final holder = FocusManager.instance.primaryFocus;
    if (_focus.hasPrimaryFocus ||
        ConsoleFocus.typing ||
        !_focus.hasFocus && !_focus.ancestors.contains(holder)) {
      return;
    }
    // Once everything that hears the click has let go of the old control.
    scheduleMicrotask(() {
      if (mounted) _focus.requestFocus();
    });
  }

  KeyEventResult _shortcut(
    KeyEvent event,
    Object layer,
    List<MixerChannel> strips,
    Set<String> fixed,
    double width,
    bool masterSelected,
  ) {
    final keyboard = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final fine = keyboard.isShiftPressed;
    final level =
        key == LogicalKeyboardKey.arrowUp ||
        key == LogicalKeyboardKey.arrowDown;
    final move =
        key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.arrowRight;
    final toggle =
        key == LogicalKeyboardKey.keyM || key == LogicalKeyboardKey.keyS;
    if (event is! KeyRepeatEvent) _levelPress = null;
    if (!_focus.hasPrimaryFocus) {
      if (event is KeyDownEvent &&
          key == LogicalKeyboardKey.escape &&
          !ConsoleFocus.typing) {
        _focus.requestFocus();
        return KeyEventResult.handled;
      }
      // The arrows belong to the control that has the focus, or go to the next.
      return KeyEventResult.ignored;
    }
    if (!(level || move || toggle) ||
        event is KeyUpEvent ||
        event.synthesized ||
        keyboard.isAltPressed ||
        keyboard.isControlPressed ||
        keyboard.isMetaPressed ||
        fine && !level ||
        FocusManager.instance.primaryFocus?.context
                ?.findAncestorWidgetOfExactType<EditableText>() !=
            null) {
      return KeyEventResult.ignored;
    }
    final controller = widget.controller;
    if (!controller.onStripLayer(layer)) {
      _levelPress = null;
      return KeyEventResult.handled;
    }
    if (move) {
      if (_idleViewport == null) return KeyEventResult.handled;
      controller.moveSelection(key == LogicalKeyboardKey.arrowLeft ? -1 : 1);
      final selected = controller.selected?.key;
      _stripInView(
        strips.indexWhere((s) => s.key == selected),
        width,
        reveal: true,
      );
      return KeyEventResult.handled;
    }
    final ch = controller.selected;
    if (ch == null || !ch.selected || ch.master != masterSelected) {
      _levelPress = null;
      return KeyEventResult.handled;
    }
    if (!ch.master && !fixed.contains(ch.key)) {
      final index = strips.indexWhere(
        (s) => s.selected && s.key == ch.key && s.channel == ch.channel,
      );
      if (!_stripInView(index, width)) {
        _levelPress = null;
        return KeyEventResult.handled;
      }
    }
    // The arrows set levels, which are not on the faders now.
    if (level && controller.gainOnFaders) return KeyEventResult.handled;
    if (level) {
      // A held arrow must not follow solo or cross a change of mix.
      final scope = controller.faderScope(ch);
      final press = scope == null ? null : (key, fine, scope);
      if (event is KeyDownEvent) _levelPress = press;
      if (press == null || _levelPress != press) {
        _levelPress = null;
        return KeyEventResult.handled;
      }
      final up = key == LogicalKeyboardKey.arrowUp;
      if (fine) {
        controller.nudgeFineSelected(up);
      } else {
        controller.nudgeSelected(up ? .01 : -.01);
      }
    } else if (event is KeyDownEvent) {
      final ready = controller.store
          .controlReadyNote(ch.master ? -1 : ch.channel ?? -1)
          .value;
      key == LogicalKeyboardKey.keyM
          ? toggleStripMute(context, controller, ch, ready)
          : toggleStripSolo(context, controller, ch, ready);
    }
    return KeyEventResult.handled;
  }

  void _open(MixerChannel ch, ChannelTab? tab) {
    widget.controller.select(ch);
    if (!widget.controller.opens(ch)) return;
    if (tab != null) widget.controller.store.setTab(tab);
    widget.onNavigate(MixerDestination.channel);
  }

  BarActions get _bar =>
      widget.bar ??
      BarActions(onNavigate: widget.onNavigate);

  void _openPage() => widget.onNavigate(MixerDestination.channel);

  @override
  Widget build(BuildContext context) => Listener(
    onPointerDown: (event) => widget.controller.touch(event.pointer, true),
    onPointerUp: (event) => widget.controller.touch(event.pointer, false),
    onPointerCancel: (event) => widget.controller.touch(event.pointer, false),
    child: _page(context),
  );

  Widget _page(BuildContext context) => Material(
    key: _body,
    color: ConsolePalette.of(context).background,
    child: SafeArea(
      bottom: false,
      child: LayoutBuilder(
        builder: (context, constraints) {
          final controller = widget.controller;
          final mobile = constraints.maxWidth < AppDesign.narrowBreakpoint;
          final sideRail =
              !mobile && !widget.personalMix || widget.sideToolbar != null;
          return ListenableBuilder(
            // Rebuild on prefs too so large-targets/interface changes
            // apply without reopening the screen (rare notifications).
            listenable: Listenable.merge([controller, PrefsService.instance]),
            builder: (context, _) {
              if (widget.personalMix &&
                  widget.personalMixValid?.call() != true) {
                return const ConsoleStatus(label: 'Mix unavailable');
              }
              final spillId = controller.spill?.id;
              final shownPage = controller.selectionKey;
              // A musician has the same channels on every page.
              final layoutChanged =
                  !widget.personalMix && _shownPage != shownPage;
              if (layoutChanged || _spillId != spillId) {
                if (_spillId == null && spillId != null) {
                  _beforeSpillOffset = _scroll.hasClients ? _scroll.offset : 0;
                }
                // Ending a spill returns to the strips the operator left.
                final restore =
                    !layoutChanged && _spillId != null && spillId == null
                    ? _beforeSpillOffset ?? 0.0
                    : 0.0;
                _spillId = spillId;
                _shownPage = shownPage;
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted && _scroll.hasClients && _spillId == spillId) {
                    _scroll.jumpTo(
                      restore
                          .clamp(0.0, _scroll.position.maxScrollExtent)
                          .toDouble(),
                    );
                  }
                });
              }
              final layer = controller.stripLayer;
              final editing = !widget.personalMix && controller.edit.active;
              final pageChannels = widget.personalMix
                  ? controller.personalChannels
                  : controller.placed;
              final layout = controller.surface;
              final page = controller.activeLayer;
              final pointing = editing && controller.edit.pointing;
              // Without a sidebar its buttons are here as well.
              final buttons = <PlacedButton>[
                if (!widget.personalMix) ...[
                  for (final button in page.buttons[pageButtons] ?? const [])
                    (place: pagePlace, button: button),
                  if (!sideRail)
                    for (final button in layout.buttons)
                      (place: sidebarPlace, button: button),
                ],
              ];
              // The place of a new button is there before what it does is
              // chosen, so the strips stay where they are for the next tap.
              final landing =
                  editing &&
                  switch (controller.edit.newButtonPlace) {
                    pagePlace => true,
                    sidebarPlace => !sideRail,
                    _ => false,
                  };
              final hasButtons = buttons.isNotEmpty || landing;
              // Height is what a phone on its side has least of.
              final column = hasButtons && widget.sideToolbar != null;
              final meters = widget.personalMix
                  ? MeterBarPlace.off
                  : layout.meters;
              final meterRow = meters == MeterBarPlace.off
                  ? 0.0
                  : MeterBar.height;
              final buttonRow = hasButtons && !column
                  ? CustomButtonMetrics.rowHeight
                  : 0.0;
              if (!widget.personalMix) {
                _fitPages(
                  context,
                  above:
                      meterRow +
                      (column || buttons.isEmpty
                          ? 0
                          : CustomButtonMetrics.rowHeight) +
                      (widget.sideToolbar != null
                          ? 0
                          : constraints.maxWidth >=
                                AppDesign.compactToolbarBreakpoint
                          ? AppDesign.toolbarHeight
                          : AppDesign.toolbarCompactHeight),
                );
              }
              final arrangement = widget.personalMix
                  ? null
                  : controller.pageLayout;
              final barWidth = sideRail
                  ? MixerGeometry.mixerRailWidth(constraints.maxWidth)
                  : 0.0;
              final railWidth =
                  barWidth + (column ? CustomButtonMetrics.columnWidth : 0);
              final density = widget.personalMix
                  ? MixerLayer.defaultStripsPerPage
                  : page.stripsPerPage;
              final autoWidth = MixerGeometry.stripWidth(
                constraints.maxWidth,
                mobile,
                density,
                railWidth,
                constraints.maxWidth >= AppDesign.largeWindowWidth &&
                        constraints.maxHeight >= AppDesign.tallHeight
                    ? MixerGeometry.largeStripWidth
                    : MixerGeometry.maxStripWidth,
              );
              final usable = constraints.maxWidth - railWidth;
              // Fit whole strips beside the fixed master on phones. Preserve
              // the operator's explicit width and a density saved with the page.
              final phone =
                  MediaQuery.sizeOf(context).shortestSide <
                  AppDesign.narrowBreakpoint;
              final fittedWidth =
                  phone && density == MixerLayer.defaultStripsPerPage
                  ? usable /
                        (usable / MixerGeometry.maxStripWidth).ceil().clamp(
                          2,
                          999,
                        )
                  : autoWidth;
              final ownWidth = !widget.personalMix && page.width != 0
                  ? page.width
                  : layout.width;
              final minWidth = SurfaceLayout.minWidth.toDouble();
              final maxWidth = (usable / 2).clamp(
                minWidth,
                SurfaceLayout.maxWidth.toDouble(),
              );
              final stripWidth =
                  (ownWidth == 0 ? fittedWidth : ownWidth.toDouble())
                      .clamp(minWidth, maxWidth)
                      .toDouble();
              // The edit panel takes the place of the sidebar. A narrow
              // window has it over the lower part of the strips instead.
              // Until it is opened, an edit leaves everything in place.
              final panel = editing && !pointing && controller.edit.tab != null;
              final wide =
                  constraints.maxWidth >= AppDesign.compactToolbarBreakpoint ||
                  widget.sideToolbar != null;
              final sidePanel = panel && wide;
              // There its tabs are at the lower edge during the whole edit.
              final tabs = editing && !pointing && !wide;
              final bottomInset = MediaQuery.paddingOf(context).bottom;
              final bodyHeight =
                  constraints.maxHeight - bottomInset - buttonRow - meterRow;
              _gestures.zoom = !tabs
                  ? 1
                  : 1 -
                        LayoutPanelMetrics.tabsHeight / bodyHeight -
                        (panel ? LayoutPanelMetrics.coverage : 0);
              final sideWidth = sidePanel
                  ? LayoutPanelMetrics.width +
                        (widget.sideToolbar == null ? 0 : barWidth)
                  : railWidth;
              // Reserve a scrollable channel and the master before pinning.
              // Extra pins stay in the list when this window is narrow.
              // A drag leaves the room as it is.
              if (!_gestures.dragging) {
                _pinRoom = math.max(
                  0,
                  ((constraints.maxWidth - sideWidth) / stripWidth).floor() - 2,
                );
              }
              final pinCount = _pinRoom;
              // A page can be without the main strip, and then has only its
              // pieces.
              final bare = arrangement?.main == false;
              final hasMain =
                  !bare && (!widget.personalMix || controller.personalMaster);
              final pinned =
                  pinCount == 0 ||
                      layout.pins.isEmpty && !widget.personalMix ||
                      bare
                  ? const <MixerChannel>[]
                  : widget.personalMix
                  ? [
                      for (final key in {?controller.monitorMe, ...layout.pins})
                        for (final channel in pageChannels)
                          if (channel.key == key) channel,
                    ].take(pinCount).toList()
                  : controller
                        .pinnedChannels(layout.pins)
                        .take(pinCount)
                        .toList();
              final keys = pinned.map((c) => c.key).toSet();
              final channels = pinned.isEmpty
                  ? pageChannels
                  : pageChannels.where((c) => !keys.contains(c.key)).toList();
              if (!widget.personalMix &&
                  _followRevision != controller.followRevision) {
                final revision = _followRevision = controller.followRevision;
                controller.revealPending = false;
                if (arrangement != null) {
                  final key = controller.selected?.key;
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (key != null) _own?.$2.currentState?.revealStrip(key);
                  });
                }
                final index = channels.indexWhere((ch) => ch.selected);
                if (index >= 0) {
                  final key = channels[index].key;
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (!mounted ||
                        !_scroll.hasClients ||
                        controller.followRevision != revision ||
                        controller.selected?.key != key) {
                      return;
                    }
                    _stripInView(index, stripWidth, reveal: true);
                  });
                }
              }
              // The pieces tell this by themselves.
              _onScreen = arrangement != null
                  ? null
                  : (
                      pinned: [for (final ch in pinned) ?ch.channel],
                      list: [for (final ch in channels) ch.channel],
                      pinnedKeys: [for (final ch in pinned) ch.key],
                      keys: [for (final ch in channels) ch.key],
                      width: stripWidth,
                    );
              WidgetsBinding.instance.addPostFrameCallback(
                (_) => _reportShown(),
              );
              final order = [for (final ch in channels) ch.key];
              if (widget.personalMix) {
                _keepOwnPlace(
                  order,
                  pinned.length,
                  stripWidth,
                  chosenHere: ModalRoute.of(this.context)?.isCurrent == false,
                );
              }
              if (editing) {
                // A channel that was just added is not left out of sight.
                if (controller.edit.takeAdded() case final added?) {
                  final index = order.indexOf(added);
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (mounted) _stripInView(index, stripWidth, reveal: true);
                  });
                }
                _grid = _StripGrid(
                  width: stripWidth * _gestures.zoom,
                  room: usable,
                  least: minWidth,
                  // Every pinned strip needs its place beside the list.
                  most: pinned.isEmpty
                      ? maxWidth
                      : math.max(
                          minWidth,
                          (constraints.maxWidth - sideWidth) /
                              (pinned.length + 2),
                        ),
                  pins: [for (final ch in pinned) ch.key],
                  order: arrangement == null ? order : const [],
                  mainLeft: layout.masterLeft,
                );
              }
              Widget held(String slot, Widget strip) => !editing
                  ? strip
                  : ValueListenableBuilder(
                      valueListenable: _gestures.ghost,
                      child: strip,
                      builder: (context, ghost, strip) =>
                          ghost?.slot == slot ? const EmptySlot() : strip!,
                    );
              final picking =
                  editing &&
                  controller.edit.picking &&
                  controller.edit.tab == EditTab.strips;
              Widget newStrip(
                MixerChannel ch, {
                int? index,
                bool plain = false,
              }) => ch.spacer
                  ? SpaceStrip(
                      key: ValueKey(ch.key),
                      overlay: !editing || pointing || picking
                          ? null
                          : StripEditOverlay(
                              controller: controller,
                              gestures: _gestures,
                              channel: ch,
                              rows: const {},
                              room: 0,
                              scrolls: false,
                              index: index,
                              order: order,
                              onLift: (at) =>
                                  _carryChannel(ch, at, fromPanel: false),
                              onWidth: (_) => null,
                            ),
                    )
                  : ch.unavailable != null
                  ? UnavailableStrip(key: ValueKey(ch.key), channel: ch)
                  : MixerStrip(
                      key: ValueKey(ch.key),
                      channel: ch,
                      controller: controller,
                      gain: !widget.personalMix && controller.gainOnFaders,
                      edit: !editing || plain
                          ? null
                          : StripEdit(
                              gestures: _gestures,
                              overlay:
                                  (
                                    rows, {
                                    required room,
                                    required scrolls,
                                  }) => pointing
                                  ? StripPointOverlay(
                                      controller: controller,
                                      channel: ch,
                                      keys: {
                                        ButtonKind.mute:
                                            ?rows[StripElement.mute]?.rect,
                                        if (controller.edit.hasRow(
                                          ch,
                                          StripElement.solo,
                                        ))
                                          ButtonKind.solo:
                                              ?rows[StripElement.solo]?.rect,
                                        ButtonKind.level:
                                            ?rows[StripElement.fader]?.rect,
                                      },
                                    )
                                  : picking
                                  ? StripPickOverlay(
                                      controller: controller,
                                      channel: ch,
                                    )
                                  : StripEditOverlay(
                                      controller: controller,
                                      gestures: _gestures,
                                      channel: ch,
                                      rows: rows,
                                      room: room,
                                      scrolls: scrolls,
                                      index: index,
                                      order: order,
                                      leftEdge: ch.master && !layout.masterLeft,
                                      onLift: (at) => ch.master
                                          ? _carryMain(ch, at)
                                          : index == null
                                          ? _carryPin(ch, at)
                                          : _carryChannel(
                                              ch,
                                              at,
                                              fromPanel: false,
                                            ),
                                      // Once is enough, it is for all.
                                      onWidthStep: index == 0 ? _stepWidth : null,
                                      onWidth: (at) => _dragWidth(
                                        at,
                                        ch.master
                                            ? null
                                            : index != null
                                            ? _grid.before + index
                                            : _grid.before -
                                                  pinned.length +
                                                  _grid.pins.indexOf(ch.key),
                                      ),
                                    ),
                            ),
                      personalMixValid: widget.personalMix
                          ? widget.personalMixValid
                          : null,
                      identityChannel: ch.master
                          ? controller.masterIdentityChannel
                          : null,
                      compact: mobile,
                      onControlFocus: (control) =>
                          controller.focusReadout(ch, control),
                      onOpenProcessing: !widget.personalMix
                          ? (tab) {
                              controller.select(ch);
                              if (!ch.master) {
                                if (!controller.opens(ch)) return null;
                                controller.store.setTab(tab);
                              } else if (!controller.openMasterProcessing(
                                tab,
                              )) {
                                return controller
                                    .masterProcessingUnavailableReason;
                              }
                              _openPage();
                              return null;
                            }
                          : null,
                      onAllNames:
                          widget.personalMix ||
                              _bar.absent.contains(BarItem.names)
                          ? null
                          : () => widget.onNavigate(MixerDestination.names),
                      onOpenAt: !widget.personalMix && ch.master
                          ? (anchor) => controller.gainOnFaders
                                ? controller.endGain()
                                : showMixerBuses(
                                    anchor,
                                    controller,
                                    onOutput: _openPage,
                                  )
                          : null,
                      onOpen: () {
                        if (widget.personalMix) return;
                        if (ch.master && controller.gainOnFaders) {
                          return controller.endGain();
                        }
                        controller.select(ch);
                        if (ch.master) {
                          showMixerBuses(
                            context,
                            controller,
                            onOutput: _openPage,
                          );
                        } else {
                          widget.onNavigate(MixerDestination.channel);
                        }
                      },
                    );
              // Tab goes down one strip and then to the next.
              Widget strip(MixerChannel ch, {int? index}) => FocusTraversalGroup(
                key: ValueKey(ch.key),
                child: ConsoleFocusColumn(id: ch.key, child: StripNames(
                fit: _names,
                child: editing || widget.personalMix || ch.spacer
                    ? newStrip(ch, index: index)
                    : controller.choice.active &&
                          (controller.choice.asked ||
                              controller.choice.canChoose(ch))
                    ? ChoiceOverlay(
                        controller: controller,
                        channel: ch,
                        child: _keepStrip(ch, mobile, () => newStrip(ch)),
                      )
                    : _keepStrip(ch, mobile, () => newStrip(ch)),
              )));
              Widget emptyState() {
                if (widget.personalMix) {
                  return controller.monitorOptions.isEmpty
                      ? const ConsoleStatus(label: 'No sources for this mix')
                      : ConsoleStatus(
                          label: 'No channels chosen',
                          icon: Icons.visibility_off_outlined,
                          action: controller.store.accessLocked
                              ? null
                              : Builder(
                                  builder: (anchor) => ConsoleButton(
                                    label: 'Choose channels',
                                    onPressed: () =>
                                        showMonitorChannels(anchor, controller),
                                  ),
                                ),
                        );
                }
                if (editing ||
                    controller.isCustomLayerActive ||
                    !page.followsBank) {
                  return ConsoleStatus(
                    label: controller.layerEmptyMessage,
                    icon: Icons.layers_outlined,
                    action: ConsoleButton(
                      label: 'Choose channels',
                      onPressed: () => editing
                          ? controller.edit.open(EditTab.channels)
                          : controller.edit.begin(EditTab.channels),
                    ),
                  );
                }
                final loading = controller.store.bankLoading;
                return ConsoleStatus(
                  label: loading
                      ? 'Loading channels'
                      : controller.store.emptyBankMessage,
                  loading: loading,
                );
              }

              final output = controller.masterFor(
                personalMix: widget.personalMix,
              );
              // The whole page, so that a scroll does not change the size.
              final names = {
                output.shownName,
                for (final ch in pinned.followedBy(channels))
                  if (!ch.spacer && ch.unavailable == null) ch.shownName,
              };
              if (!setEquals(names, _names.names)) {
                _names = ConsoleSharedFit(names);
              }
              if (controller.store.engine.capsReady) {
                _emptyRows = controller.emptyRows([
                  if (hasMain) output,
                  if (arrangement == null) ...[
                    ...pinned,
                    ...channels,
                  ] else ...[
                    for (final tile in arrangement.tiles)
                      if (tile.control == PieceKind.strip)
                        ?controller.pieceStrip(tile.strip!),
                  ],
                ], personal: widget.personalMix);
                _absentRows = widget.personalMix
                    ? _emptyRows
                    : controller.absentRows;
              }
              Widget master() => SizedBox(
                key: const ValueKey('fixed-master'),
                width: stripWidth,
                child: ConsoleFocusArea(
                  place: ConsoleAreaPlace.main,
                  onEnter: () => ConsoleFocusColumn.take(
                    _focus,
                    output.key,
                    null,
                  ),
                  child: held(_mainSlot, strip(output)),
                ),
              );
              final pieces = (
                carry: (PagePiece piece, Offset at) =>
                    _own?.$2.currentState?.carry(piece, at),
                add: (PagePiece piece) => _own?.$2.currentState?.add(piece),
              );
              LayoutDrag? carry(MixerChannel channel, Offset at) =>
                  arrangement != null
                  ? null
                  : _carryChannel(channel, at, fromPanel: true);
              Widget rail() => SizedBox(
                key: const ValueKey('mixer-sidebar'),
                width: sidePanel ? sideWidth : barWidth,
                child: ConsoleFocusArea(place: ConsoleAreaPlace.side, child: sidePanel
                    ? LayoutPanel(
                        key: _panel,
                        controller: controller,
                        gestures: _gestures,
                        onCarry: carry,
                        pieces: pieces,
                        unavailable: _bar.unavailable,
                        absent: _bar.absent,
                        onNames: () => _bar.onNavigate(MixerDestination.names),
                        toolbar: widget.sideToolbar,
                        toolbarWidth: barWidth,
                        toolbarLeft: layout.railLeft,
                      )
                    : editing && !pointing && widget.sideToolbar != null
                    ? LayoutEditColumn(
                        controller: controller,
                        toolbar: widget.sideToolbar!,
                        width: barWidth,
                        left: layout.railLeft,
                      )
                    : MixerRail(
                        controller: controller,
                        actions: _bar,
                        locked:
                            editing &&
                            (!pointing || controller.edit.pointsAtStrip),
                        onPick: pointing ? controller.edit.choose : null,
                        toolbar: widget.sideToolbar,
                        left: layout.railLeft,
                      )),
              );
              Widget buttonStrip(Axis axis) => NotLive.still(
                context,
                IgnorePointer(
                  ignoring: pointing,
                  child: CustomButtonStrip(
                    controller: controller,
                    buttons: buttons,
                    axis: axis,
                    landing: landing,
                  ),
                ),
              );
              final showColumn = column && !sidePanel;
              final showSide = sidePanel || sideRail;

              Widget list() => FocusTraversalGroup(child: ScrollConfiguration(
                behavior: const MaterialScrollBehavior().copyWith(
                  scrollbars: false,
                  dragDevices: {
                    PointerDeviceKind.touch,
                    // An edit tells a click from a drag by itself.
                    if (!editing) PointerDeviceKind.mouse,
                    PointerDeviceKind.trackpad,
                  },
                ),
                child: Listener(
                  onPointerSignal: _wheel,
                  child: ClipRect(
                    child: ValueListenableBuilder<double>(
                      valueListenable: _gestures.shift,
                      builder: (context, shift, child) => Transform.translate(
                        offset: Offset(shift, 0),
                        child: child,
                      ),
                      // Keeps its place during an edit and while the mixer
                      // reconnects.
                      child: KeyedSubtree(
                        key: PageStorageKey(('mixer-strips', widget.personalMix)),
                        child: NotificationListener<ScrollEndNotification>(
                          onNotification: (_) {
                            _reportShown();
                            return false;
                          },
                          child: ValueListenableBuilder<bool>(
                            valueListenable: controller.faderTouchActive,
                            builder: (context, touched, _) => ListView.builder(
                              physics: touched && !editing
                                  ? const NeverScrollableScrollPhysics()
                                  : null,
                              controller: _scroll,
                              scrollDirection: Axis.horizontal,
                              itemExtent: stripWidth,
                              itemCount: channels.length,
                              findChildIndexCallback: !editing && !widget.personalMix
                                  ? null
                                  : (key) {
                                      final index = key is ValueKey<String>
                                          ? order.indexOf(key.value)
                                          : -1;
                                      return index < 0 ? null : index;
                                    },
                              itemBuilder: (context, i) => !editing
                                  ? strip(channels[i])
                                  : EditStripSlot(
                                      key: ValueKey(order[i]),
                                      index: i,
                                      width: stripWidth,
                                      child: held(
                                        order[i],
                                        strip(channels[i], index: i),
                                      ),
                                    ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ));

              Widget withPanel(Widget strips) => !tabs
                  ? strips
                  : Stack(
                      children: [
                        // Laid out like on the mixer, so what fits there fits
                        // here, and drawn small enough to show all of it.
                        Positioned(
                          left: 0,
                          right: 0,
                          top: 0,
                          height: bodyHeight * _gestures.zoom,
                          child: FittedBox(
                            fit: BoxFit.fill,
                            child: SizedBox(
                              width: constraints.maxWidth / _gestures.zoom,
                              height: bodyHeight,
                              child: strips,
                            ),
                          ),
                        ),
                        Positioned(
                          left: 0,
                          right: 0,
                          bottom: 0,
                          child: LayoutPanel(
                            key: _panel,
                            controller: controller,
                            gestures: _gestures,
                            onCarry: carry,
                            pieces: pieces,
                            unavailable: _bar.unavailable,
                            absent: _bar.absent,
                            onNames: () =>
                                _bar.onNavigate(MixerDestination.names),
                            overlay: true,
                            height: bodyHeight * LayoutPanelMetrics.coverage,
                          ),
                        ),
                      ],
                    );

              // From left to right, for the keyboard.
              final scrolled = arrangement == null
                  ? channels
                  : const <MixerChannel>[];
              final inOrder = [
                if (layout.masterLeft && hasMain) output,
                ...pinned,
                if (arrangement == null)
                  ...channels
                else
                  for (final tile in arrangement.tiles)
                    if (tile.control == PieceKind.strip)
                      ?controller.pieceStrip(tile.strip!),
                if (!layout.masterLeft && hasMain) output,
              ];
              return ConsoleFocusArea(
                place: ConsoleAreaPlace.content,
                whole: _focus,
                onFocus: _noteControl,
                // Something else than a strip is reached with Tab from there.
                onEnter: editing
                    ? null
                    : () => _enterStrips(
                        [
                          for (final ch in inOrder)
                            if (!hasMain || ch.key != output.key) ch,
                        ],
                        scrolled,
                        stripWidth,
                      ),
                child: Focus(
                focusNode: _focus,
                autofocus: !NotLive.of(context),
                canRequestFocus: !NotLive.of(context),
                onFocusChange: (focused) {
                  if (!focused) _levelPress = null;
                },
                onKeyEvent: editing
                    ? (_, event) => _editShortcut(event)
                    : (_, event) {
                        final moved = _toStrip(
                          event,
                          inOrder,
                          scrolled,
                          stripWidth,
                        );
                        return moved == KeyEventResult.handled ||
                                widget.personalMix ||
                                arrangement != null ||
                                controller.choice.active
                            ? moved
                            : _shortcut(
                                event,
                                layer,
                                channels,
                                keys,
                                stripWidth,
                                output.selected,
                              );
                      },
                child: Listener(
                  onPointerDown: _keysToStrips,
                  child: StripRows(
                  empty: _emptyRows,
                  absent: _absentRows,
                  child: Stack(
                    children: [
                      Column(
                        children: [
                          if (!widget.embedded && !widget.personalMix)
                            FocusTraversalGroup(child: MixerToolbar(
                              controller: controller,
                              actions: _bar,
                              onHome: widget.onHome,
                              compact:
                                  constraints.maxWidth <
                                  AppDesign.compactToolbarBreakpoint,
                            )),
                          if (meters == MeterBarPlace.top)
                            NotLive.still(
                              context,
                              MeterBar(controller: controller),
                            ),
                          if (buttonRow > 0) buttonStrip(Axis.horizontal),
                          Expanded(
                            child: withPanel(
                              !widget.personalMix &&
                                      controller.store.engine.strips.isEmpty &&
                                      !editing
                                  ? Row(
                                      children: [
                                        Expanded(child: emptyState()),
                                        if (widget.sideToolbar != null) rail(),
                                      ],
                                    )
                                  : Row(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.stretch,
                                      children: [
                                        if (showSide && layout.railLeft) rail(),
                                        if (showColumn && layout.railLeft)
                                          buttonStrip(Axis.vertical),
                                        Expanded(
                                          child: NotLive.still(context, Listener(
                                            key: _strips,
                                            onPointerDown: !editing
                                                ? null
                                                : (event) {
                                                    _gestures.finger(event);
                                                    if (event.kind ==
                                                        PointerDeviceKind
                                                            .mouse) {
                                                      _gestures.press(
                                                        context,
                                                        event,
                                                        _dragScroll,
                                                        axis: Axis.horizontal,
                                                      );
                                                    }
                                                  },
                                            onPointerPanZoomUpdate: editing
                                                ? _gestures.trackpad
                                                : null,
                                            onPointerPanZoomEnd: editing
                                                ? _gestures.trackpadEnd
                                                : null,
                                            child: Row(
                                              crossAxisAlignment:
                                                  CrossAxisAlignment.stretch,
                                              children: [
                                                if (layout.masterLeft &&
                                                    hasMain)
                                                  master(),
                                                for (final ch in pinned)
                                                  SizedBox(
                                                    key: ValueKey(
                                                      'pin:${ch.key}',
                                                    ),
                                                    width: stripWidth,
                                                    child: held(
                                                      'pin:${ch.key}',
                                                      strip(ch),
                                                    ),
                                                  ),
                                                Expanded(
                                                  child: arrangement != null
                                                      ? StripNames(
                                                          fit: _names,
                                                          child: OwnPage(
                                                            key: _ownKey(
                                                              page.id,
                                                            ),
                                                            controller:
                                                                controller,
                                                            gestures: _gestures,
                                                            layout: arrangement,
                                                            body: _body,
                                                            panel: _gestures.away,
                                                            strip:
                                                                (
                                                                  ch, {
                                                                  required plain,
                                                                }) => plain
                                                                ? newStrip(
                                                                    ch,
                                                                    plain: true,
                                                                  )
                                                                : strip(ch),
                                                            open: (ch, tab) =>
                                                                _open(ch, tab),
                                                          ),
                                                        )
                                                      : (editing
                                                                    ? pageChannels
                                                                    : channels)
                                                                .isEmpty &&
                                                            (editing ||
                                                                pinned.isEmpty)
                                                      ? emptyState()
                                                      : list(),
                                                ),
                                                if (!layout.masterLeft &&
                                                    hasMain)
                                                  master(),
                                              ],
                                            ),
                                          )),
                                        ),
                                        if (showColumn && !layout.railLeft)
                                          buttonStrip(Axis.vertical),
                                        if (showSide && !layout.railLeft)
                                          rail(),
                                      ],
                                    ),
                            ),
                          ),
                          if (meters == MeterBarPlace.bottom)
                            NotLive.still(
                              context,
                              MeterBar(controller: controller),
                            ),
                          // The system gesture area belongs to no channel.
                          if (bottomInset > 0)
                            SizedBox(
                              width: double.infinity,
                              height: bottomInset,
                              child: ColoredBox(
                                color: ConsolePalette.of(context).page,
                              ),
                            ),
                        ],
                      ),
                      if (editing)
                        Positioned.fill(
                          child: LayoutGhostLayer(
                            _gestures,
                            top: widget.sideToolbar != null
                                ? 0
                                : constraints.maxWidth <
                                      AppDesign.compactToolbarBreakpoint
                                ? AppDesign.toolbarCompactHeight
                                : AppDesign.toolbarHeight,
                          ),
                        ),
                    ],
                  ),
                )),
              ));
            },
          );
        },
      ),
    ),
  );
}

/// The strips of an edit as they were last built. [width] is as drawn, [least]
/// and [most] are as laid out. [order] scrolls between the
/// main strip and the ones in [pins].
class _StripGrid {
  final double width, least, most;

  /// What the strips have on the page, without the panel.
  final double room;
  final List<String> pins, order;
  final bool mainLeft;
  const _StripGrid({
    this.width = 0,
    this.room = 0,
    this.least = 0,
    this.most = 0,
    this.pins = const [],
    this.order = const [],
    this.mainLeft = false,
  });

  /// Places before the list.
  int get before => pins.length + (mainLeft ? 1 : 0);
  int get count => pins.length + order.length + 1;
}

class _StripScroll extends ScrollController {
  _StripScroll({super.initialScrollOffset, super.onAttach, super.onDetach});

  @override
  ScrollPosition createScrollPosition(
    ScrollPhysics physics,
    ScrollContext context,
    ScrollPosition? oldPosition,
  ) => _StripPosition(
    physics: physics,
    context: context,
    initialPixels: initialScrollOffset,
    keepScrollOffset: keepScrollOffset,
    oldPosition: oldPosition,
  );
}

class _StripPosition extends ScrollPositionWithSingleContext {
  _StripPosition({
    required super.physics,
    required super.context,
    super.initialPixels,
    super.keepScrollOffset,
    super.oldPosition,
  });

  /// Goes along with strips that get another place, before they are laid out.
  /// A list that still runs has its way from the old place, so it goes on from
  /// here with the same speed.
  void shiftTo(double pixels) {
    correctPixels(pixels);
    final run = activity;
    if (run is! BallisticScrollActivity && run is! DrivenScrollActivity) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (identical(activity, run)) goBallistic(run!.velocity);
    });
  }
}
