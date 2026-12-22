import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

import '../../core/haptics.dart';
import '../controller.dart';

/// Holding [child] opens the layout editor at it. Nothing happens while
/// another finger is on the mixer, so it cannot interrupt a move of a fader.
class HoldToEdit extends StatefulWidget {
  final MixerController controller;
  final VoidCallback onEdit;
  final Widget child;
  const HoldToEdit({
    super.key,
    required this.controller,
    required this.onEdit,
    required this.child,
  });

  @override
  State<HoldToEdit> createState() => _HoldToEditState();
}

class _HoldToEditState extends State<HoldToEdit> {
  /// A little before the name of a key would show.
  static const _delay = Duration(milliseconds: 450);
  int? _pointer;

  void _edit() {
    final controller = widget.controller;
    if (!controller.canHoldToEdit || controller.touchedBeside(_pointer)) return;
    hapticTick();
    widget.onEdit();
  }

  @override
  Widget build(BuildContext context) => !widget.controller.canHoldToEdit
      ? widget.child
      : Semantics(
          onLongPressHint: 'Edit layout',
          onLongPress: widget.onEdit,
          child: Listener(
            onPointerDown: (event) => _pointer = event.pointer,
            child: RawGestureDetector(
              excludeFromSemantics: true,
              gestures: {
                LongPressGestureRecognizer:
                    GestureRecognizerFactoryWithHandlers<
                      LongPressGestureRecognizer
                    >(
                      () => LongPressGestureRecognizer(duration: _delay),
                      (recognizer) => recognizer.onLongPress = _edit,
                    ),
              },
              child: widget.child,
            ),
          ),
        );
}
