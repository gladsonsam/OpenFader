import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import 'console_focus.dart';

/// A small picture of everything in a wide scroll view. A finger drags it. The
/// arrows and a screen reader move the view by half of what it shows.
class ConsoleScrollMap extends StatelessWidget {
  final String label;
  final ScrollController controller;

  /// What the scroll view shows at once, and all that is in it.
  final double view, total;

  /// Names what is shown, from and to a part of the whole.
  final String Function(double from, double to) text;

  /// Before the user moves the view.
  final VoidCallback? onMove;
  final Widget child;
  const ConsoleScrollMap({
    super.key,
    required this.label,
    required this.controller,
    required this.view,
    required this.total,
    required this.text,
    this.onMove,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, child) {
      final end = math.max(0.0, total - view);
      final at = (controller.hasClients ? controller.offset : 0.0).clamp(
        0.0,
        end,
      );
      void go(double offset) {
        if (!controller.hasClients) return;
        onMove?.call();
        controller.jumpTo(
          offset.clamp(0.0, controller.position.maxScrollExtent),
        );
      }

      String shown(double offset) {
        final from = offset.clamp(0.0, end);
        return text(from / total, math.min(1, (from + view) / total));
      }

      // Everything is in view.
      final still = end < 1;
      final left = at - view / 2, right = at + view / 2;
      return Semantics(
        container: true,
        slider: !still,
        label: still ? null : label,
        value: still ? null : shown(at),
        increasedValue: still ? null : shown(right),
        decreasedValue: still ? null : shown(left),
        onIncrease: still || at >= end ? null : () => go(right),
        onDecrease: still || at <= 0 ? null : () => go(left),
        child: ConsoleFocus(
          onStep: still ? null : (on) => go(on ? right : left),
          onEnd: still ? null : (last) => go(last ? end : 0),
          child: child!,
        ),
      );
    },
    child: ExcludeSemantics(child: child),
  );
}
