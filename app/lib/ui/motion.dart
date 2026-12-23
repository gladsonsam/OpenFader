import 'package:material_ui/material_ui.dart';

/// Short visual responses never delay the action or change its hit area.
abstract final class ConsoleMotion {
  static const press = Duration(milliseconds: 90);
  static const state = Duration(milliseconds: 110);
  static const page = Duration(milliseconds: 160);
  static const slide = Duration(milliseconds: 240);
}

class ConsolePressFeedback extends StatefulWidget {
  final Widget child;
  final bool enabled;
  const ConsolePressFeedback(
      {super.key, required this.child, this.enabled = true});

  @override
  State<ConsolePressFeedback> createState() => _ConsolePressFeedbackState();
}

class _ConsolePressFeedbackState extends State<ConsolePressFeedback> {
  final Set<int> _pointers = {};

  void _pointer(int pointer, bool down) {
    // What a press opens can take the key away before the finger is up.
    if (!mounted) return;
    setState(() {
      if (down) {
        _pointers.add(pointer);
      } else {
        _pointers.remove(pointer);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final reduced = MediaQuery.disableAnimationsOf(context);
    return Listener(
        onPointerDown: widget.enabled ? (e) => _pointer(e.pointer, true) : null,
        onPointerUp: (e) => _pointer(e.pointer, false),
        onPointerCancel: (e) => _pointer(e.pointer, false),
        child: TweenAnimationBuilder<double>(
            tween: Tween<double>(
                end: !reduced && widget.enabled && _pointers.isNotEmpty
                    ? .975
                    : 1),
            duration: reduced ? Duration.zero : ConsoleMotion.press,
            curve: Curves.easeOutCubic,
            builder: (context, scale, child) => Transform.scale(
                scale: scale, transformHitTests: false, child: child),
            child: widget.child));
  }
}
