import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

/// Changes a value by dragging along one [axis], without taking a swipe that
/// was meant for something else. Where the page behind it scrolls along the
/// same axis, a finger that moves at once scrolls the page; one that rests
/// for a moment first changes the value. Where the page cannot follow, the
/// value moves at once. A finger that comes in from the edge
/// of the screen is left to the system, which uses it to go back.
class ConsoleDragArea extends StatefulWidget {
  /// How long a finger rests before it changes a value on a scrolling page.
  static const rest = Duration(milliseconds: 180);

  /// A drag that the system takes away this soon was meant for the system.
  static const taken = Duration(seconds: 1);

  final Axis axis;
  final GestureDragStartCallback? onStart;
  final GestureDragUpdateCallback? onUpdate;
  final GestureDragEndCallback? onEnd;

  /// Called instead of [onEnd] for a drag that the system took away early.
  /// The value goes back to where it was.
  final GestureDragCancelCallback? onCancel;
  final Widget child;
  const ConsoleDragArea({
    super.key,
    this.axis = Axis.horizontal,
    this.onStart,
    this.onUpdate,
    this.onEnd,
    this.onCancel,
    required this.child,
  });

  @override
  State<ConsoleDragArea> createState() => _ConsoleDragAreaState();
}

class _ConsoleDragAreaState extends State<ConsoleDragArea> {
  bool _allowed(PointerDownEvent event) {
    if (event.kind != PointerDeviceKind.touch || widget.axis == Axis.vertical) {
      return true;
    }
    final edge = MediaQuery.systemGestureInsetsOf(context);
    final x = event.position.dx;
    return x >= edge.left && x <= MediaQuery.sizeOf(context).width - edge.right;
  }

  /// Whether the page behind can follow a finger that went [by]. At its end,
  /// and where everything fits, it cannot.
  bool _scrolls(double by) {
    final page = Scrollable.maybeOf(context, axis: widget.axis)?.position;
    if (page == null ||
        !page.hasContentDimensions ||
        !page.physics.shouldAcceptUserOffset(page)) {
      return false;
    }
    final on = axisDirectionIsReversed(page.axisDirection) ? by > 0 : by < 0;
    return on ? page.extentAfter > .5 : page.extentBefore > .5;
  }

  void _bind(DragGestureRecognizer drag, _Patient finger) => drag
    ..onStart = widget.onStart
    ..onUpdate = widget.onUpdate
    ..onEnd = ((end) {
      final cancel = widget.onCancel;
      finger.taken && cancel != null ? cancel() : widget.onEnd?.call(end);
    })
    ..gestureSettings = MediaQuery.maybeGestureSettingsOf(context);

  @override
  Widget build(BuildContext context) => RawGestureDetector(
    behavior: HitTestBehavior.opaque,
    excludeFromSemantics: true,
    gestures: {
      if (widget.onUpdate != null)
        if (widget.axis == Axis.horizontal)
          _Horizontal: GestureRecognizerFactoryWithHandlers<_Horizontal>(
            () => _Horizontal(this),
            (drag) => _bind(drag, drag),
          )
        else
          _Vertical: GestureRecognizerFactoryWithHandlers<_Vertical>(
            () => _Vertical(this),
            (drag) => _bind(drag, drag),
          ),
    },
    child: widget.child,
  );
}

class _Horizontal extends HorizontalDragGestureRecognizer with _Patient {
  _Horizontal(this.area);
  @override
  final _ConsoleDragAreaState area;

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind pointerDeviceKind,
    double? deviceTouchSlop,
  ) =>
      super.hasSufficientGlobalDistanceToAccept(
        pointerDeviceKind,
        deviceTouchSlop,
      ) &&
      _may(globalDistanceMoved);
}

class _Vertical extends VerticalDragGestureRecognizer with _Patient {
  _Vertical(this.area);
  @override
  final _ConsoleDragAreaState area;

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind pointerDeviceKind,
    double? deviceTouchSlop,
  ) =>
      super.hasSufficientGlobalDistanceToAccept(
        pointerDeviceKind,
        deviceTouchSlop,
      ) &&
      _may(globalDistanceMoved);
}

mixin _Patient on OneSequenceGestureRecognizer {
  _ConsoleDragAreaState get area;
  Duration _down = Duration.zero, _now = Duration.zero;
  bool _touch = false, _cancelled = false;

  /// The drag that ends was taken away by the system.
  bool get taken => _cancelled && _now - _down < ConsoleDragArea.taken;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    if (!area._allowed(event)) return;
    _down = _now = event.timeStamp;
    _cancelled = false;
    _touch = event.kind == PointerDeviceKind.touch;
    super.addAllowedPointer(event);
  }

  @override
  void handleEvent(PointerEvent event) {
    _now = event.timeStamp;
    _cancelled = event is PointerCancelEvent;
    super.handleEvent(event);
  }

  /// Whether a finger that went [by] may take the value along.
  bool _may(double by) =>
      !_touch || _now - _down >= ConsoleDragArea.rest || !area._scrolls(by);
}
