import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

/// The longest time between the two clicks of a double click.
const recorderDoubleClick = Duration(milliseconds: 500);

/// What a mouse takes hold of on the tracks of the recorder.
enum RecorderGrip {
  none(SystemMouseCursors.basic, SystemMouseCursors.basic),

  /// An empty place, from where a drag marks a part.
  mark(SystemMouseCursors.basic, SystemMouseCursors.resizeLeftRight),
  loopStart(
    SystemMouseCursors.resizeLeftRight,
    SystemMouseCursors.resizeLeftRight,
  ),
  loopEnd(
    SystemMouseCursors.resizeLeftRight,
    SystemMouseCursors.resizeLeftRight,
  ),
  position(SystemMouseCursors.grab, SystemMouseCursors.grabbing),
  marker(SystemMouseCursors.click, SystemMouseCursors.grabbing);

  const RecorderGrip(this.over, this.dragged);
  final MouseCursor over, dragged;
}

/// The mouse over the ruler and the tracks. Touches and the wheel go on to what
/// lies below. All places are in the view.
class RecorderMouse extends StatefulWidget {
  const RecorderMouse({
    super.key,
    required this.gripAt,
    required this.onStart,
    required this.onDrag,
    required this.onEnd,
    required this.onClick,
    required this.onMenu,
    required this.onPan,
  });
  final RecorderGrip Function(Offset at) gripAt;
  final void Function(RecorderGrip grip, Offset at) onStart;
  final void Function(Offset at) onDrag;
  final VoidCallback onEnd;
  final void Function(Offset at) onClick;

  /// After a secondary click, with its place in the window.
  final void Function(Offset at, Offset global) onMenu;

  /// The view is dragged with the middle button.
  final void Function(Offset by) onPan;

  @override
  State<RecorderMouse> createState() => _RecorderMouseState();
}

class _RecorderMouseState extends State<RecorderMouse> {
  MouseCursor _cursor = SystemMouseCursors.basic;
  bool _dragging = false;
  int? _panning;

  void _show(MouseCursor cursor) {
    if (cursor != _cursor) setState(() => _cursor = cursor);
  }

  void _end() {
    if (!_dragging) return;
    _dragging = false;
    _show(SystemMouseCursors.basic);
    widget.onEnd();
  }

  void _endPan(PointerEvent event) {
    if (event.pointer != _panning) return;
    _panning = null;
    _show(SystemMouseCursors.basic);
  }

  @override
  Widget build(BuildContext context) => MouseRegion(
    cursor: _cursor,
    opaque: false,
    hitTestBehavior: HitTestBehavior.translucent,
    onHover: (event) => _show(widget.gripAt(event.localPosition).over),
    child: Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (event) {
        if (event.buttons != kMiddleMouseButton) return;
        _panning = event.pointer;
        _show(SystemMouseCursors.grabbing);
      },
      onPointerMove: (event) {
        if (event.pointer == _panning) widget.onPan(event.localDelta);
      },
      onPointerUp: _endPan,
      onPointerCancel: _endPan,
      child: GestureDetector(
        behavior: HitTestBehavior.translucent,
        excludeFromSemantics: true,
        supportedDevices: const {PointerDeviceKind.mouse},
        dragStartBehavior: DragStartBehavior.down,
        onTapUp: (d) => widget.onClick(d.localPosition),
        onSecondaryTapUp: (d) =>
            widget.onMenu(d.localPosition, d.globalPosition),
        onHorizontalDragStart: (d) {
          final grip = widget.gripAt(d.localPosition);
          _dragging = true;
          _show(grip.dragged);
          widget.onStart(grip, d.localPosition);
        },
        onHorizontalDragUpdate: (d) => widget.onDrag(d.localPosition),
        onHorizontalDragEnd: (_) => _end(),
        onHorizontalDragCancel: _end,
      ),
    ),
  );
}
