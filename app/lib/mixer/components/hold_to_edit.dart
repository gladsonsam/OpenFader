import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

import '../../core/haptics.dart';
import '../controller.dart';

/// Holding [child] opens the layout editor at it. Nothing happens while
/// another finger is on the mixer, so it cannot interrupt a move of a fader.
class HoldToEdit extends StatefulWidget {
  /// A little before the name of a key would show.
  static const delay = Duration(milliseconds: 450);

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
  int? _pointer;

  void _edit() {
    final controller = widget.controller;
    if (!controller.canHoldToEdit || controller.touchedBeside(_pointer)) return;
    hapticTick();
    widget.onEdit();
  }

  @override
  Widget build(BuildContext context) => Listener(
    onPointerDown: (event) => _pointer = event.pointer,
    // A screen reader has Edit mixer in Settings.
    child: RawGestureDetector(
      excludeFromSemantics: true,
      gestures: {
        // The child keeps a tap in progress when this comes or goes.
        if (widget.controller.canHoldToEdit)
          LongPressGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<LongPressGestureRecognizer>(
                () => LongPressGestureRecognizer(duration: HoldToEdit.delay),
                (recognizer) => recognizer.onLongPress = _edit,
              ),
      },
      child: widget.child,
    ),
  );
}
