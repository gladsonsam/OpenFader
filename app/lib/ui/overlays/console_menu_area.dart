import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

/// A secondary click anywhere on [child] opens the menu of all of it, also over
/// controls with a secondary click of their own. [onMenu] gets the place in the
/// window and the place in [child].
class ConsoleMenuArea extends StatefulWidget {
  final void Function(BuildContext context, Offset at, Offset local) onMenu;
  final Widget child;
  const ConsoleMenuArea({super.key, required this.onMenu, required this.child});

  @override
  State<ConsoleMenuArea> createState() => _ConsoleMenuAreaState();
}

class _ConsoleMenuAreaState extends State<ConsoleMenuArea> {
  PointerDownEvent? _down;

  @override
  Widget build(BuildContext context) => RawGestureDetector(
    excludeFromSemantics: true,
    gestures: {
      EagerGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<EagerGestureRecognizer>(
            () => EagerGestureRecognizer(
              allowedButtonsFilter: (buttons) => buttons == kSecondaryButton,
            ),
            (_) {},
          ),
    },
    child: Listener(
      onPointerDown: (event) =>
          _down = event.buttons == kSecondaryButton ? event : null,
      onPointerUp: (event) {
        final down = _down;
        _down = null;
        if (down == null ||
            down.pointer != event.pointer ||
            (event.position - down.position).distance > kTouchSlop) {
          return;
        }
        widget.onMenu(context, event.position, event.localPosition);
      },
      onPointerCancel: (_) => _down = null,
      child: widget.child,
    ),
  );
}
