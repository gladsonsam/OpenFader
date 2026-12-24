import '../../design.dart';
import 'dart:math' as math;
import 'package:material_ui/material_ui.dart';

import '../../palette.dart';
import '../layout/console_more_below.dart';

/// Keep option menus attached to the control that opened them. Flutter fits
/// the menu to the available space when its trigger is near a screen edge. After
/// a secondary click the menu opens [at] that place of the window instead.
Future<T?> showAnchoredMenu<T>(
  BuildContext anchor,
  List<PopupMenuEntry<T>> items, {
  Offset? at,
}) async {
  if (!anchor.mounted || items.isEmpty) return null;
  final box = anchor.findRenderObject() as RenderBox?;
  final overlay = Overlay.of(anchor).context.findRenderObject() as RenderBox?;
  if (box == null || overlay == null || !box.attached) return null;
  final origin = at == null
      ? box.localToGlobal(Offset.zero, ancestor: overlay)
      : overlay.globalToLocal(at);
  final size = at == null ? box.size : Size.zero;
  // Beside the control rather than over it: above it when there is more room
  // there, and scrolling when neither side has enough.
  const edge = AppDesign.spaceSm;
  final safe = MediaQuery.paddingOf(Overlay.of(anchor).context);
  final bottom = origin.dy + size.height;
  final below = overlay.size.height - safe.bottom - bottom - edge;
  final above = origin.dy - safe.top - edge;
  final wanted =
      items.fold<double>(0, (sum, item) => sum + item.height) +
      2 * AppDesign.spaceSm;
  final up = wanted > below && above > below;
  final room = up ? above : below;
  // At a pointer it moves up as far as it needs to rather than scroll.
  final beside =
      room >= (at == null ? AppDesign.touchTarget * 3 : wanted);
  final tallest = beside
      ? room
      : overlay.size.height - safe.vertical - 2 * AppDesign.spaceSm;
  final top = beside && up ? origin.dy - math.min(wanted, above) : bottom;
  return showMenu<T>(
    popUpAnimationStyle: AnimationStyle.noAnimation,
    context: anchor,
    color: ConsolePalette.of(anchor).panel,
    shape: RoundedRectangleBorder(
      borderRadius: AppDesign.radius,
      side: BorderSide(color: ConsolePalette.of(anchor).line),
    ),
    constraints: beside || at != null
        ? AppDesign.menuConstraints.copyWith(maxHeight: tallest)
        : AppDesign.menuConstraints,
    position: at == null
        ? RelativeRect.fromRect(
            Rect.fromLTWH(origin.dx, top, size.width, 0),
            Offset.zero & overlay.size,
          )
        // To the right of the pointer wherever there is room.
        : RelativeRect.fromLTRB(origin.dx, top, origin.dx, 0),
    items: wanted > tallest
        ? [_LongMenu<T>(items, tallest - 2 * AppDesign.spaceSm)]
        : items,
  );
}

/// More choices than fit: they scroll, and an arrow marks that there are more.
class _LongMenu<T> extends PopupMenuEntry<T> {
  final List<PopupMenuEntry<T>> items;
  @override
  final double height;
  const _LongMenu(this.items, this.height);

  @override
  bool represents(T? value) => items.any((item) => item.represents(value));

  @override
  State<_LongMenu<T>> createState() => _LongMenuState<T>();
}

class _LongMenuState<T> extends State<_LongMenu<T>> {
  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: BoxConstraints(maxHeight: widget.height),
    child: ConsoleMoreBelow(
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: widget.items,
        ),
      ),
    ),
  );
}

/// An editable popup uses the same spatial convention as option menus, with
/// enough room for forms and a live viewport that excludes the keyboard.
/// Where neither side of the control has [room], it may cover the control.
Future<T?> showAnchoredPopover<T>(BuildContext anchor, WidgetBuilder builder,
    {String? label,
    Rect? anchorBounds,
    double width = 340,
    double room = 0}) {
  final box = anchor.findRenderObject() as RenderBox?;
  final navigator = Navigator.of(anchor);
  final overlay = navigator.overlay?.context.findRenderObject() as RenderBox?;
  if (box == null || overlay == null || !box.attached) {
    return Future.value();
  }
  return navigator.push(_AnchoredPopoverRoute<T>(
      // The control can be drawn at another size than it was laid out.
      anchor: MatrixUtils.transformRect(box.getTransformTo(overlay),
          anchorBounds ?? Offset.zero & box.size),
      width: width,
      room: room,
      label: label,
      themes: InheritedTheme.capture(from: anchor, to: navigator.context),
      dismissLabel: MaterialLocalizations.of(anchor).modalBarrierDismissLabel,
      builder: builder));
}

class _AnchoredPopoverRoute<T> extends PopupRoute<T> {
  final Rect anchor;
  final double width, room;

  /// What a screen reader calls it, where it has no title.
  final String? label;
  final CapturedThemes themes;
  final String dismissLabel;
  final WidgetBuilder builder;
  _AnchoredPopoverRoute(
      {required this.anchor,
      required this.width,
      required this.room,
      required this.label,
      required this.themes,
      required this.dismissLabel,
      required this.builder});
  @override
  Color? get barrierColor => null;
  @override
  bool get barrierDismissible => true;
  @override
  String get barrierLabel => dismissLabel;
  @override
  // It opens and closes in one frame: what was chosen shows at once.
  Duration get transitionDuration => Duration.zero;
  @override
  Widget buildPage(BuildContext context, Animation<double> animation,
      Animation<double> secondaryAnimation) {
    final media = MediaQuery.of(context);
    return themes.wrap(CustomSingleChildLayout(
        delegate: _PopoverLayout(
            anchor,
            width,
            room,
            EdgeInsets.fromLTRB(
                media.padding.left,
                media.padding.top,
                media.padding.right,
                math.max(media.padding.bottom, media.viewInsets.bottom))),
        child: Material(
                color: ConsolePalette.of(context).panel,
                elevation: 12,
                shape: RoundedRectangleBorder(
                    borderRadius: AppDesign.radius,
                    side: BorderSide(color: ConsolePalette.of(context).line)),
                clipBehavior: Clip.antiAlias,
                // The layout keeps clear of the device edges already.
                child: MediaQuery.removePadding(
                    context: context,
                    removeLeft: true,
                    removeTop: true,
                    removeRight: true,
                    removeBottom: true,
                    child: Semantics(
                        namesRoute: label != null,
                        explicitChildNodes: true,
                        label: label,
                        child: ConsoleMoreBelow(
                            child: Builder(builder: builder)))))));
  }
}

class _PopoverLayout extends SingleChildLayoutDelegate {
  final Rect anchor;
  final double width, room;
  final EdgeInsets insets;
  const _PopoverLayout(this.anchor, this.width, this.room, this.insets);

  Rect _available(Size size) => Rect.fromLTRB(
      insets.left + AppDesign.spaceSm,
      insets.top + AppDesign.spaceSm,
      size.width - insets.right - AppDesign.spaceSm,
      size.height - insets.bottom - AppDesign.spaceSm);

  /// The height on the side of the control with more room.
  double _beside(Rect area) => math.max(
      math.min(anchor.top, area.bottom) - AppDesign.spaceSm - area.top,
      area.bottom - math.max(anchor.bottom, area.top) - AppDesign.spaceSm)
      .clamp(0.0, area.height);

  /// Opened from a whole page and not from a control: nothing to stand beside.
  bool _filled(Rect area) => _beside(area) < AppDesign.touchTarget;

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints constraints) {
    final area = _available(constraints.biggest);
    final popupWidth = math.min(width, area.width);
    return BoxConstraints(
        minWidth: popupWidth,
        maxWidth: popupWidth,
        maxHeight: _filled(area)
            ? area.height
            : math.max(_beside(area), math.min(room, area.height)));
  }

  @override
  Offset getPositionForChild(Size size, Size childSize) {
    final area = _available(size);
    if (_filled(area)) {
      return area.center - childSize.center(Offset.zero);
    }
    // The side with more room. A control near the
    // top opens downwards instead of over the toolbar.
    final above = anchor.top - insets.top >=
        size.height - insets.bottom - anchor.bottom;
    final top = above
        ? math.min(anchor.top, area.bottom) - AppDesign.spaceSm - childSize.height
        : math.max(anchor.bottom, area.top) + AppDesign.spaceSm;
    return Offset(anchor.left.clamp(area.left, area.right - childSize.width),
        top.clamp(area.top, area.bottom - childSize.height));
  }

  @override
  bool shouldRelayout(_PopoverLayout oldDelegate) =>
      oldDelegate.anchor != anchor ||
      oldDelegate.width != width ||
      oldDelegate.room != room ||
      oldDelegate.insets != insets;
}

/// Ends typing in a field but keeps the focus in the popover or dialog it is
/// in, so that Escape still closes that.
void dropFieldFocus(BuildContext context) =>
    FocusScope.of(context).focusedChild?.unfocus();
