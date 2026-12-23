import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import 'bar_status.dart';

/// Marks a page that shows how a mixer was left while the real one is not
/// there yet. Its meters are empty and its caps have no bright line.
class NotLive extends InheritedWidget {
  /// The page is dimmed once this tells of trouble.
  final BarStatusSource status;
  const NotLive({super.key, required this.status, required super.child});

  static bool of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<NotLive>() != null;

  /// On such a page [child] takes no input, and nobody is told its values as
  /// if they were those of now.
  static Widget still(BuildContext context, Widget child) {
    final page = context.dependOnInheritedWidgetOfExactType<NotLive>();
    if (page == null) return child;
    return ExcludeSemantics(
      child: ExcludeFocus(
        child: AbsorbPointer(
          child: ValueListenableBuilder(
            valueListenable: page.status.at,
            // A cover is cheaper on slow devices than a transparent page.
            builder: (context, status, child) => DecoratedBox(
              position: DecorationPosition.foreground,
              decoration: BoxDecoration(
                color: status?.troubled != true
                    ? null
                    : ConsolePalette.of(context).background
                          .withValues(alpha: 1 - AppDesign.lastKnownOpacity),
              ),
              child: child,
            ),
            child: child,
          ),
        ),
      ),
    );
  }

  @override
  bool updateShouldNotify(NotLive old) => status != old.status;
}
