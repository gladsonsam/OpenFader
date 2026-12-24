import 'dart:math' as math;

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

/// Around the key on the page. The one that [StopOverDialogs] shows goes over it.
class StopKeyPlace extends StatefulWidget {
  final Widget child;
  const StopKeyPlace({super.key, required this.child});

  @override
  State<StopKeyPlace> createState() => _StopKeyPlaceState();
}

class _StopKeyPlaceState extends State<StopKeyPlace> {
  _StopOverDialogsState? _over;

  @override
  void initState() {
    super.initState();
    // None for the key over the dialogs, which is in the overlay.
    _over = context.findAncestorStateOfType<_StopOverDialogsState>();
    _over?._places.add(this);
    _over?._look();
  }

  @override
  void dispose() {
    _over?._places.remove(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Keeps the key that stops live inserts in reach while a dialog, a menu or
/// another page lies over [child] and takes every tap. It stands exactly where
/// the page has it, or in the middle where that is not at the top.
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
  final _places = <_StopKeyPlaceState>[];

  /// Of the key on the page, in the window.
  Rect? _place;

  @override
  void initState() {
    super.initState();
    widget.live.addListener(_look);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // The key moves with the size of the window.
    MediaQuery.sizeOf(context);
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

  Rect? _find(RenderObject overlay) {
    final box = _places.lastOrNull?.context.findRenderObject();
    if (box is! RenderBox || !box.attached || !box.hasSize) return null;
    return MatrixUtils.transformRect(
      box.getTransformTo(overlay),
      Offset.zero & box.size,
    );
  }

  void _show() {
    if (!mounted) return;
    final overlay = Overlay.of(context, rootOverlay: true);
    final view = View.of(context);
    final edge = view.viewPadding.top / view.devicePixelRatio;
    var place = widget.live.value
        ? _find(overlay.context.findRenderObject()!)
        : null;
    // Lower down, a dialog would have to leave too much room above it.
    if (place != null && place.bottom - edge > 2 * AppDesign.touchTarget) {
      place = null;
    }
    stopStrip.value = widget.live.value
        ? math.max(
            AppDesign.touchTarget + 2 * AppDesign.spaceXs,
            place == null ? 0 : place.bottom - edge + AppDesign.spaceXs,
          )
        : 0;
    if (place != _place) {
      _place = place;
      _entry?.markNeedsBuild();
    }
    if (!_covered || !widget.live.value) return _remove();
    if (_entry != null) return;
    final entry = _entry = OverlayEntry(
      builder: (context) => _place != null
          ? Positioned.fromRect(rect: _place!, child: _key())
          : Positioned(
              top:
                  MediaQuery.viewPaddingOf(context).top -
                  stopStrip.value +
                  AppDesign.spaceXs,
              left: 0,
              right: 0,
              child: Align(heightFactor: 1, child: _key()),
            ),
    );
    // No route owns it, so it stays over those that come later.
    overlay.insert(entry);
  }

  Widget _key() =>
      Material(type: MaterialType.transparency, child: widget.stopKey());

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    // The page itself has the key and stays where it is.
    valueListenable: stopStrip,
    child: widget.child,
    builder: (context, strip, child) => _shifted(context, -strip, child!),
  );
}
