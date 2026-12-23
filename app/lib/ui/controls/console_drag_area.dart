import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

/// Changes a value by dragging along one [axis], without taking a swipe that
/// was meant for something else. Where the page behind it scrolls along the
/// same axis, a finger that moves at once scrolls the page; one that rests
/// for a moment first changes the value. A finger that comes in from the edge
/// of the screen is left to the system, which uses it to go back.
class ConsoleDragArea extends StatefulWidget {
  /// How long a finger rests before it changes a value on a scrolling page.
  static const rest = Duration(milliseconds: 180);

  final Axis axis;
  final GestureDragStartCallback? onStart;
  final GestureDragUpdateCallback? onUpdate;
  final GestureDragEndCallback? onEnd;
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

  bool _scrolls() {
    final page = Scrollable.maybeOf(context, axis: widget.axis)?.position;
    return page != null &&
        page.hasContentDimensions &&
        page.physics.shouldAcceptUserOffset(page);
  }

  void _bind(DragGestureRecognizer drag) => drag
    ..onStart = widget.onStart
    ..onUpdate = widget.onUpdate
    ..onEnd = widget.onEnd
    ..onCancel = widget.onCancel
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
            _bind,
          )
        else
          _Vertical: GestureRecognizerFactoryWithHandlers<_Vertical>(
            () => _Vertical(this),
            _bind,
          ),
    },
    child: widget.child,
  );
}

class _Horizontal extends HorizontalDragGestureRecognizer {
  final _ConsoleDragAreaState area;
  _Horizontal(this.area);
  Duration _down = Duration.zero, _now = Duration.zero;
  bool _waits = false;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    if (!area._allowed(event)) return;
    _down = _now = event.timeStamp;
    _waits = event.kind == PointerDeviceKind.touch && area._scrolls();
    super.addAllowedPointer(event);
  }

  @override
  void handleEvent(PointerEvent event) {
    _now = event.timeStamp;
    super.handleEvent(event);
  }

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind pointerDeviceKind,
    double? deviceTouchSlop,
  ) =>
      (!_waits || _now - _down >= ConsoleDragArea.rest) &&
      super.hasSufficientGlobalDistanceToAccept(
        pointerDeviceKind,
        deviceTouchSlop,
      );
}

class _Vertical extends VerticalDragGestureRecognizer {
  final _ConsoleDragAreaState area;
  _Vertical(this.area);
  Duration _down = Duration.zero, _now = Duration.zero;
  bool _waits = false;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    if (!area._allowed(event)) return;
    _down = _now = event.timeStamp;
    _waits = event.kind == PointerDeviceKind.touch && area._scrolls();
    super.addAllowedPointer(event);
  }

  @override
  void handleEvent(PointerEvent event) {
    _now = event.timeStamp;
    super.handleEvent(event);
  }

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind pointerDeviceKind,
    double? deviceTouchSlop,
  ) =>
      (!_waits || _now - _down >= ConsoleDragArea.rest) &&
      super.hasSufficientGlobalDistanceToAccept(
        pointerDeviceKind,
        deviceTouchSlop,
      );
}
