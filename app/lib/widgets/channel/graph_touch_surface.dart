import 'package:material_ui/material_ui.dart';

import 'package:flutter/gestures.dart';

/// Graph touches belong to the graph from pointer-down, so an enclosing
/// scroll view cannot win the gesture arena halfway through a node edit.
/// A graph can leave empty space unclaimed through [capturePointer].
class U4GraphTouchSurface extends StatelessWidget {
  final PointerDownEventListener onDown;
  final PointerMoveEventListener onMove;
  final PointerUpEventListener onUp;
  final PointerCancelEventListener onCancel;
  final Widget child;
  final bool Function(PointerDownEvent)? capturePointer;

  const U4GraphTouchSurface({
    super.key,
    required this.onDown,
    required this.onMove,
    required this.onUp,
    required this.onCancel,
    required this.child,
    this.capturePointer,
  });

  @override
  Widget build(BuildContext context) => RawGestureDetector(
        behavior: HitTestBehavior.opaque,
        gestures: {
          _GraphGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<_GraphGestureRecognizer>(
            _GraphGestureRecognizer.new,
            (recognizer) => recognizer.capturePointer = capturePointer,
          ),
        },
        child: Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: onDown,
          onPointerMove: onMove,
          onPointerUp: onUp,
          onPointerCancel: onCancel,
          child: child,
        ),
      );
}

class _GraphGestureRecognizer extends EagerGestureRecognizer {
  bool Function(PointerDownEvent)? capturePointer;

  @override
  bool isPointerAllowed(PointerDownEvent event) =>
      (capturePointer?.call(event) ?? true) && super.isPointerAllowed(event);
}
