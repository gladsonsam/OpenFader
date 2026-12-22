import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

/// Marks a list that continues under its lower edge, until the end is seen.
/// Lies over the list, so nothing moves when it comes and goes.
class ConsoleMoreBelow extends StatefulWidget {
  final Widget child;

  /// The surface under the list. The panel color when null.
  final Color? surface;
  const ConsoleMoreBelow({super.key, required this.child, this.surface});

  @override
  State<ConsoleMoreBelow> createState() => _ConsoleMoreBelowState();
}

class _ConsoleMoreBelowState extends State<ConsoleMoreBelow> {
  /// Where the list that continues is drawn, null when its end is seen.
  Rect? _list;

  bool _measured(ScrollMetrics metrics, BuildContext? list, int depth) {
    if (depth != 0 || metrics.axis != Axis.vertical) return false;
    final more = metrics.extentAfter > AppDesign.spaceSm;
    if (more || _list != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        final own = context.findRenderObject();
        final box = list != null && list.mounted
            ? list.findRenderObject()
            : null;
        final next = more && own is RenderBox && box is RenderBox
            ? box.localToGlobal(Offset.zero, ancestor: own) & box.size
            : null;
        if (next != _list) setState(() => _list = next);
      });
    }
    // Handled here, so a surface around this list does not mark it again.
    return true;
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final surface = widget.surface ?? palette.panel;
    return NotificationListener<ScrollMetricsNotification>(
      onNotification: (n) => _measured(n.metrics, n.context, n.depth),
      child: NotificationListener<ScrollNotification>(
        onNotification: (n) => _measured(n.metrics, n.context, n.depth),
        child: Stack(
          fit: StackFit.passthrough,
          children: [
            widget.child,
            if (_list case final list?)
              Positioned(
                left: list.left,
                width: list.width,
                top: list.bottom - AppDesign.touchTarget,
                height: AppDesign.touchTarget,
                child: IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        begin: Alignment.topCenter,
                        end: Alignment.bottomCenter,
                        colors: [surface.withValues(alpha: 0), surface],
                      ),
                    ),
                    child: Align(
                      alignment: Alignment.bottomCenter,
                      child: Icon(
                        Icons.keyboard_arrow_down,
                        color: palette.accent,
                        semanticLabel: 'More below',
                      ),
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
