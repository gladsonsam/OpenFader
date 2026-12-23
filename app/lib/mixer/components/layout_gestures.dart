import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../ui/console.dart';
import '../controller.dart';
import '../strip_layout.dart';

/// What one pointer does from the moment it counts as a drag. Positions are
/// global.
class LayoutDrag {
  final ValueChanged<Offset> move;

  /// Called just before the change is kept.
  final VoidCallback? drop;

  /// Called last, whether the change was kept or put back.
  final VoidCallback? end;

  /// False for a drag that only scrolls.
  final bool edits;
  const LayoutDrag({
    required this.move,
    this.drop,
    this.end,
    this.edits = true,
  });
}

/// A row that follows the pointer, on every strip of its type.
typedef RowLift = ({StripKind kind, StripElement row, double top});

typedef LayoutStop = ({StripKind? kind, StripElement? row});

/// A strip or tile that follows the pointer over the whole page.
class LayoutGhost {
  /// Which strip left its place for it.
  final String slot;

  /// In the coordinates of the page.
  final Rect rect;
  final Widget child;
  const LayoutGhost(this.slot, this.rect, this.child);
}

/// Every drag of an edit. One at a time: a second finger neither starts
/// another one nor disturbs the first. The pointer is followed here and not in
/// the strip or tile, which a drag can scroll away or rebuild.
class LayoutGestures with WidgetsBindingObserver {
  final MixerController controller;
  LayoutGestures(this.controller);

  LayoutEdit get _edit => controller.edit;

  final row = ValueNotifier<RowLift?>(null);
  final ghost = ValueNotifier<LayoutGhost?>(null);

  /// The edge that is held and cannot go further: a row, or null for the width.
  final stop = ValueNotifier<LayoutStop?>(null);

  void stopAt(LayoutStop? at) {
    if (at != null && at != stop.value) hapticTick();
    stop.value = at;
  }

  /// The size under a held edge, in words.
  final size = ValueNotifier<String?>(null);

  /// Stays the same while a drag passes over other things.
  final cursor = ValueNotifier<MouseCursor?>(null);

  /// The list of the open part of the panel.
  final panelList = ScrollController();

  /// The open part of the panel, where a strip or piece is taken off the page.
  /// The tabs beside it are too near the names of the strips for that.
  final away = GlobalKey();

  /// How far the strips are drawn from where the scroll position puts them,
  /// so the strip being sized stays under the pointer at either end.
  final shift = ValueNotifier<double>(0);

  /// How large the strips are drawn. Beside a panel over the lower part they
  /// are smaller, so all of a strip shows.
  double zoom = 1;

  /// Too small to touch a single row.
  bool get small => zoom < .8;

  int? _pointer;
  LayoutDrag? _drag;

  /// How far a held strip or tile is drawn above its place, so a finger covers
  /// neither what it holds nor where that will land.
  double get raise => _touch ? AppDesign.touchTarget : 0;
  bool _touch = false;

  /// The page a held channel is over.
  final page = ValueNotifier<String?>(null);

  /// The row that was touched last. It has a handle for its height.
  final chosen = ValueNotifier<LayoutStop?>(null);

  /// The strip whose menu is open.
  final menuOf = ValueNotifier<String?>(null);
  var _menus = 0;
  Future<void> showMenuOf(String strip, Future<void> Function() show) async {
    final menu = ++_menus;
    menuOf.value = strip;
    await show();
    // The menu can open another one, or the mixer can be gone.
    if (menu == _menus) menuOf.value = null;
  }

  bool get dragging => _drag != null || _pinch != null;

  void dispose() {
    if (dragging) {
      _finish();
      // The page goes while widgets are being removed, and what listens to the
      // layout cannot be built before that is over.
      scheduleMicrotask(_edit.revert);
    }
    for (final presses in _presses.values.toList()) {
      presses();
    }
    _claim.dispose();
    row.dispose();
    stop.dispose();
    ghost.dispose();
    page.dispose();
    chosen.dispose();
    _menus++;
    menuOf.dispose();
    shift.dispose();
    size.dispose();
    cursor.dispose();
    panelList.dispose();
  }

  // --- one pointer ------------------------------------------------------------

  final _presses = <int, VoidCallback>{};

  /// Let [event] become a drag along [axis], or in any direction. Where touch
  /// also scrolls, a [patient] drag begins in any direction once a finger has
  /// rested, and before that only along [axis] if there is one. A [handle]
  /// answers sooner than a list that scrolls the same way.
  void press(
    BuildContext context,
    PointerDownEvent event,
    LayoutDrag? Function(Offset at) start, {
    Axis? axis,
    bool patient = false,
    bool handle = false,
  }) {
    if (dragging || !_edit.active) return;
    final settings = MediaQuery.maybeGestureSettingsOf(context);
    final touch = event.kind != PointerDeviceKind.mouse;
    void begin(Offset at) {
      _touch = touch;
      _begin(event.pointer, at, start);
      if (_pointer != event.pointer) return;
      cursor.value = !handle
          ? SystemMouseCursors.grabbing
          : switch (axis) {
              Axis.horizontal => SystemMouseCursors.resizeColumn,
              Axis.vertical => SystemMouseCursors.resizeRow,
              null => SystemMouseCursors.resizeUpLeftDownRight,
            };
    }

    final recognizers = <GestureRecognizer>[
      if (!(patient && touch && axis == null))
        switch (axis) {
          Axis.horizontal => _Horizontal(
            handle,
          )..onStart = (d) => begin(d.globalPosition),
          Axis.vertical => _Vertical(
            handle,
          )..onStart = (d) => begin(d.globalPosition),
          null => _Free()..onStart = (d) => begin(d.globalPosition),
        },
      if (patient && touch)
        DelayedMultiDragGestureRecognizer(delay: _rest)
          ..onStart = (at) {
            begin(at);
            return null;
          },
    ];
    for (final recognizer in recognizers) {
      recognizer
        ..gestureSettings = settings
        ..addPointer(event);
    }
    final previous = _presses[event.pointer];
    _presses[event.pointer] = () {
      previous?.call();
      for (final recognizer in recognizers) {
        recognizer.dispose();
      }
    };
    if (previous == null) {
      GestureBinding.instance.pointerRouter.addRoute(event.pointer, _route);
    }
  }

  static const _rest = Duration(milliseconds: 300);

  void _route(PointerEvent event) {
    if (event.pointer == _pointer) {
      switch (event) {
        case PointerMoveEvent():
          _drag?.move(event.position);
        case PointerUpEvent():
          _drag?.move(event.position);
          _drag?.drop?.call();
          if (_drag?.edits == false) {
            _finish();
          } else {
            hapticTick();
            _edit.release();
          }
        case PointerCancelEvent():
          putBack();
      }
    }
    if (event is PointerUpEvent || event is PointerCancelEvent) {
      GestureBinding.instance.pointerRouter.removeRoute(event.pointer, _route);
      final release = _presses.remove(event.pointer);
      // The recognizers still handle this event.
      if (release != null) scheduleMicrotask(release);
    }
  }

  void _begin(int pointer, Offset at, LayoutDrag? Function(Offset) start) {
    if (dragging || !_edit.active || !_presses.containsKey(pointer)) return;
    ghost.value = null;
    final drag = start(at);
    if (drag == null || drag.edits && !_edit.hold(_finish)) return;
    _pointer = pointer;
    _drag = drag;
    if (drag.edits) hapticTick();
    _watch();
    // Draws the strips once with what is held above the rest.
    if (drag.edits) _edit.attempt();
    drag.move(at);
  }

  /// End the drag as if it never began.
  void putBack() {
    if (_drag?.edits == false) {
      _finish();
    } else {
      _edit.revert();
    }
  }

  void _watch() {
    WidgetsBinding.instance.addObserver(this);
    HardwareKeyboard.instance.addHandler(_key);
  }

  void _finish() {
    final drag = _drag;
    if (!dragging) return;
    _drag = null;
    _pointer = null;
    _pinch = null;
    WidgetsBinding.instance.removeObserver(this);
    HardwareKeyboard.instance.removeHandler(_key);
    row.value = null;
    stop.value = null;
    page.value = null;
    shift.value = 0;
    size.value = null;
    cursor.value = null;
    drag?.end?.call();
  }

  bool _key(KeyEvent event) {
    if (event.logicalKey != LogicalKeyboardKey.escape) return false;
    ConsoleFocus.use(event);
    if (event is KeyDownEvent) putBack();
    return true;
  }

  @override
  void didChangeMetrics() => putBack();

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) putBack();
  }

  // --- two fingers --------------------------------------------------------------

  /// Starts a change of width around a global position, and returns what
  /// applies a scale and the new position.
  void Function(double scale, Offset at)? Function(Offset at)? onPinch;

  /// Stops a scroll that the first finger already began.
  VoidCallback? stopScroll;

  final _fingers = <int, Offset>{};
  final _claim = _Claim();
  ({double spread, void Function(double, Offset) apply})? _pinch;

  static const _leastSpread = AppDesign.touchTarget;

  void finger(PointerDownEvent event) {
    if (event.kind != PointerDeviceKind.touch || !_edit.active) return;
    _fingers[event.pointer] = event.position;
    GestureBinding.instance.pointerRouter.addRoute(event.pointer, _follow);
    _claim.addPointer(event);
    if (_fingers.length != 2 || dragging) return;
    _claim.take();
    _startPinch(_middle, _spread);
  }

  Offset get _middle => _fingers.values.reduce((a, b) => a + b) / 2;
  double get _spread => math.max(
    _leastSpread,
    (_fingers.values.first - _fingers.values.last).distance,
  );

  void _startPinch(Offset at, double spread) {
    ghost.value = null;
    stopScroll?.call();
    final apply = onPinch?.call(at);
    if (apply == null || !_edit.hold(_finish)) return;
    _pinch = (spread: spread, apply: apply);
    _watch();
  }

  void _follow(PointerEvent event) {
    final pinch = _pinch;
    if (event is PointerMoveEvent) {
      _fingers[event.pointer] = event.position;
      if (pinch != null && _fingers.length == 2) {
        pinch.apply(_spread / pinch.spread, _middle);
      }
    } else if (event is PointerUpEvent || event is PointerCancelEvent) {
      GestureBinding.instance.pointerRouter.removeRoute(event.pointer, _follow);
      _fingers.remove(event.pointer);
      if (pinch != null) {
        event is PointerUpEvent ? _edit.release() : _edit.revert();
      }
    }
  }

  static const _leastScale = .04;

  void trackpad(PointerPanZoomUpdateEvent event) {
    if (!_edit.active) return;
    if (!dragging && (event.scale - 1).abs() > _leastScale) {
      _startPinch(event.position, 1);
    }
    if (_drag == null) _pinch?.apply(event.scale, event.position);
  }

  void trackpadEnd(PointerPanZoomEndEvent event) {
    if (_pinch != null) _edit.release();
  }
}

/// A mouse click may move this far and still be a click.
const _mouseSlop = 6.0;

bool _far(
  double moved,
  PointerDeviceKind kind,
  double? slop, [
  bool handle = false,
]) =>
    moved.abs() >
    (kind == PointerDeviceKind.mouse
        ? _mouseSlop
        : (slop ?? kTouchSlop) * (handle ? .5 : 1));

class _Horizontal extends HorizontalDragGestureRecognizer {
  final bool handle;
  _Horizontal(this.handle);

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind kind,
    double? slop,
  ) => _far(globalDistanceMoved, kind, slop, handle);
}

class _Vertical extends VerticalDragGestureRecognizer {
  final bool handle;
  _Vertical(this.handle);

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind kind,
    double? slop,
  ) => _far(globalDistanceMoved, kind, slop, handle);
}

class _Free extends PanGestureRecognizer {
  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind kind,
    double? slop,
  ) => _far(globalDistanceMoved, kind, slop);
}

/// Waits beside the other recognizers and takes both fingers of a pinch from
/// them, so neither ends as a tap or a drag.
class _Claim extends OneSequenceGestureRecognizer {
  void take() => resolve(GestureDisposition.accepted);

  @override
  void handleEvent(PointerEvent event) =>
      stopTrackingIfPointerNoLongerDown(event);

  @override
  void didStopTrackingLastPointer(int pointer) =>
      resolve(GestureDisposition.rejected);

  @override
  String get debugDescription => 'pinch';
}

/// A row in its place on a strip being edited. It slides when the order
/// changes, and follows the pointer while it is the one held.
class EditRowSlot extends StatelessWidget {
  final LayoutGestures gestures;
  final StripKind kind;
  final StripElement row;
  final Rect rect;

  /// How far [child] reaches above its row.
  final double lead;
  final Widget child;
  const EditRowSlot({
    super.key,
    required this.gestures,
    required this.kind,
    required this.row,
    required this.rect,
    this.lead = 0,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<RowLift?>(
    valueListenable: gestures.row,
    child: child,
    builder: (context, lift, child) {
      final held = lift?.kind == kind && lift?.row == row;
      // Only what makes way for a held row slides.
      final still =
          held || lift == null || MediaQuery.disableAnimationsOf(context);
      return AnimatedPositioned(
        duration: still ? Duration.zero : ConsoleMotion.press,
        curve: Curves.easeOutCubic,
        left: rect.left,
        width: rect.width,
        top: (held ? lift!.top : rect.top) - lead,
        height: rect.height + lead,
        child: child!,
      );
    },
  );
}

/// A strip in the list. It slides to a new place when the order changes.
class EditStripSlot extends StatefulWidget {
  final int index;
  final double width;
  final Widget child;
  const EditStripSlot({
    super.key,
    required this.index,
    required this.width,
    required this.child,
  });

  @override
  State<EditStripSlot> createState() => _EditStripSlotState();
}

class _EditStripSlotState extends State<EditStripSlot>
    with SingleTickerProviderStateMixin {
  late final _slide = AnimationController(
    vsync: this,
    duration: ConsoleMotion.press,
    value: 1,
  );
  double _from = 0;

  double get _offset =>
      _from * (1 - Curves.easeOutCubic.transform(_slide.value));

  @override
  void didUpdateWidget(EditStripSlot old) {
    super.didUpdateWidget(old);
    if (old.index == widget.index || MediaQuery.disableAnimationsOf(context)) {
      return;
    }
    _from = _offset + (old.index - widget.index) * widget.width;
    _slide.forward(from: 0);
  }

  @override
  void dispose() {
    _slide.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _slide,
    child: widget.child,
    builder: (context, child) =>
        Transform.translate(offset: Offset(_offset, 0), child: child),
  );
}

/// Marks what takes a held channel for the page [key].
class PageDrop {
  final String key;
  const PageDrop(this.key);
}

/// Where a held strip will land.
class EmptySlot extends StatelessWidget {
  const EmptySlot({super.key});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Padding(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: palette.accent.withValues(alpha: .16),
          borderRadius: AppDesign.radius,
          border: Border.all(color: palette.accent, width: 2),
        ),
      ),
    );
  }
}

/// Raised above the page while it is held, a little smaller than its place so
/// that stays in sight around it.
class LiftedCard extends StatelessWidget {
  final Widget child;
  final bool raised;

  /// How far above its place it is drawn.
  final double by;
  const LiftedCard({
    super.key,
    required this.child,
    this.raised = true,
    this.by = 0,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return TweenAnimationBuilder<double>(
      tween: Tween(begin: 0, end: raised ? 1 : 0),
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : ConsoleMotion.press,
      builder: (context, lift, child) => Transform.translate(
        offset: Offset(0, -by * lift),
        child: Transform.scale(scale: 1 - .08 * lift, child: child),
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: palette.panel,
          borderRadius: AppDesign.radius,
          boxShadow: raised ? kElevationToShadow[8] : null,
        ),
        child: DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            borderRadius: AppDesign.radius,
            border: Border.all(color: palette.accent, width: raised ? 2 : 1),
          ),
          child: child,
        ),
      ),
    );
  }
}

/// Draws the strip or tile that is under the pointer, and the size of what is
/// being sized.
class LayoutGhostLayer extends StatelessWidget {
  final LayoutGestures gestures;

  /// Where the size is shown, below the toolbar.
  final double top;
  const LayoutGhostLayer(this.gestures, {super.key, required this.top});

  @override
  Widget build(BuildContext context) => Stack(
    children: [
      Positioned.fill(
        child: ValueListenableBuilder(
          valueListenable: gestures.cursor,
          builder: (context, cursor, _) => cursor == null
              ? const SizedBox.shrink()
              : MouseRegion(
                  opaque: false,
                  hitTestBehavior: HitTestBehavior.translucent,
                  cursor: cursor,
                ),
        ),
      ),
      Positioned.fill(
        child: IgnorePointer(
          child: ExcludeSemantics(
            child: Stack(
              children: [
                ValueListenableBuilder(
                  valueListenable: gestures.ghost,
                  builder: (context, ghost, _) => ghost == null
                      ? const SizedBox.shrink()
                      : Positioned.fromRect(
                          rect: ghost.rect,
                          child: LiftedCard(
                            by: gestures.raise,
                            child: ClipRRect(
                              borderRadius: AppDesign.radius,
                              child: ghost.child,
                            ),
                          ),
                        ),
                ),
                Positioned(
                  top: top + AppDesign.spaceLg,
                  left: 0,
                  right: 0,
                  child: Center(
                    child: ValueListenableBuilder(
                      valueListenable: gestures.size,
                      builder: (context, size, _) => size == null
                          ? const SizedBox.shrink()
                          : _SizeLabel(size),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    ],
  );
}

class _SizeLabel extends StatelessWidget {
  final String text;
  const _SizeLabel(this.text);

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Container(
      constraints: const BoxConstraints(
        minWidth: AppDesign.touchTarget * 3,
        minHeight: AppDesign.touchTarget,
      ),
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
      decoration: BoxDecoration(
        color: palette.panel,
        borderRadius: AppDesign.radius,
        border: Border.all(color: palette.accent, width: 2),
        boxShadow: kElevationToShadow[8],
      ),
      child: Center(
        widthFactor: 1,
        heightFactor: 1,
        child: ConsoleText(text, weight: FontWeight.w600, maxLines: 1),
      ),
    );
  }
}
