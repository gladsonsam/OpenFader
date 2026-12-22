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
  bool _more = false;

  bool _measured(ScrollMetrics metrics, int depth) {
    if (depth != 0 || metrics.axis != Axis.vertical) return false;
    final more = metrics.extentAfter > AppDesign.spaceSm;
    if (more != _more) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && more != _more) setState(() => _more = more);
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
      onNotification: (n) => _measured(n.metrics, n.depth),
      child: NotificationListener<ScrollNotification>(
        onNotification: (n) => _measured(n.metrics, n.depth),
        child: Stack(
          fit: StackFit.passthrough,
          children: [
            widget.child,
            if (_more)
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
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
