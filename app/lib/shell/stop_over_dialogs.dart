import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../design.dart';

/// The height at the top of the window that is kept free for the key while a
/// live insert is on. What lies over the page of the app starts below it, so
/// the key covers nothing.
final ValueNotifier<double> stopStrip = ValueNotifier(0);

/// Tells everything in [child] about [stopStrip], as if it were the edge of the
/// device.
class StopStrip extends StatelessWidget {
  final Widget child;
  const StopStrip({super.key, required this.child});

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: stopStrip,
    child: child,
    builder: (context, strip, child) => _shifted(context, strip, child!),
  );
}

Widget _shifted(BuildContext context, double by, Widget child) {
  final media = MediaQuery.of(context);
  final top = EdgeInsets.only(top: by);
  return MediaQuery(
    data: media.copyWith(
      padding: media.padding + top,
      viewPadding: media.viewPadding + top,
    ),
    child: child,
  );
}

/// Keeps the key that stops live inserts in reach while a dialog, a menu or
/// another page lies over [child] and takes every tap.
class StopOverDialogs extends StatefulWidget {
  final ValueListenable<bool> live;
  final Widget Function() stopKey;
  final Widget child;
  const StopOverDialogs({
    super.key,
    required this.live,
    required this.stopKey,
    required this.child,
  });

  @override
  State<StopOverDialogs> createState() => _StopOverDialogsState();
}

class _StopOverDialogsState extends State<StopOverDialogs> {
  OverlayEntry? _entry;
  bool _covered = false;

  @override
  void initState() {
    super.initState();
    widget.live.addListener(_look);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _covered = ModalRoute.isCurrentOf(context) == false;
    _look();
  }

  @override
  void dispose() {
    widget.live.removeListener(_look);
    _remove();
    // Not while the tree is locked.
    WidgetsBinding.instance.addPostFrameCallback((_) => stopStrip.value = 0);
    super.dispose();
  }

  void _remove() {
    _entry?.remove();
    _entry?.dispose();
    _entry = null;
  }

  /// The overlay cannot change while it is built.
  void _look() => WidgetsBinding.instance
    ..addPostFrameCallback((_) => _show())
    ..scheduleFrame();

  void _show() {
    if (!mounted) return;
    stopStrip.value = widget.live.value
        ? AppDesign.touchTarget + 2 * AppDesign.spaceXs
        : 0;
    if (!_covered || !widget.live.value) return _remove();
    if (_entry != null) return;
    final entry = _entry = OverlayEntry(
      builder: (context) => Positioned(
        top:
            MediaQuery.viewPaddingOf(context).top -
            stopStrip.value +
            AppDesign.spaceXs,
        left: 0,
        right: 0,
        child: Align(
          heightFactor: 1,
          child: Material(
            type: MaterialType.transparency,
            child: widget.stopKey(),
          ),
        ),
      ),
    );
    // No route owns it, so it stays over those that come later.
    Overlay.of(context, rootOverlay: true).insert(entry);
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    // The page itself has the key and stays where it is.
    valueListenable: stopStrip,
    child: widget.child,
    builder: (context, strip, child) => _shifted(context, -strip, child!),
  );
}
