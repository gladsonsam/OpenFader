import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'console_focus.dart';

/// In the order in which F6 goes through them.
enum ConsoleAreaPlace { content, main, side, bar }

/// A part of the screen that F6 leads to: the strips, the main strip, the
/// sidebar or the bar. One inside another is an area of its own.
class ConsoleFocusArea extends StatefulWidget {
  final ConsoleAreaPlace place;

  /// Where the keyboard goes when no control of this area had it yet, or that
  /// one is gone. False when there is nothing. Without this it is the first
  /// control, and in the bar the last one, which opens Tools.
  final bool Function()? onEnter;

  /// Has the keyboard for the page as a whole, and is no control.
  final FocusNode? whole;

  /// The control that has the keyboard now.
  final ValueChanged<FocusNode>? onFocus;
  final Widget child;
  const ConsoleFocusArea({
    super.key,
    required this.place,
    this.onEnter,
    this.whole,
    this.onFocus,
    required this.child,
  });

  static final _areas = <_ConsoleFocusAreaState>[];

  /// The browser was given the key after the last area. When it comes back,
  /// it starts from the other end.
  static bool _left = false;

  /// Takes the keyboard to the next area, or the one before. False where there
  /// is none, such as in a dialog. A browser has areas of its own after the
  /// last one here, elsewhere it goes round.
  static bool step({required bool back}) {
    final open = [
      for (final area in _areas)
        if (area._open) area,
    ]..sort((a, b) => a.widget.place.index - b.widget.place.index);
    if (open.isEmpty) return false;
    final now = _of(FocusManager.instance.primaryFocus);
    var at = now == null || _left ? -1 : open.indexOf(now);
    _left = false;
    // From nowhere it goes to the first one, or to the last one.
    if (at < 0) at = back ? open.length : -1;
    for (var i = 0; i < open.length; i++) {
      at += back ? -1 : 1;
      if (at < 0 || at >= open.length) {
        if (kIsWeb) {
          _left = true;
          return false;
        }
        at %= open.length;
      }
      if (open[at]._enter()) return true;
    }
    return false;
  }

  /// Remembers where the keyboard is.
  static void note() {
    _left = false;
    final node = FocusManager.instance.primaryFocus;
    final area = _of(node);
    if (node == null || area == null) return;
    area._last = node;
    area.widget.onFocus?.call(node);
  }

  /// The innermost area of a control. A page that has the keyboard as a whole
  /// is in none.
  static _ConsoleFocusAreaState? _of(FocusNode? node) {
    final context = node?.context;
    if (node == null ||
        context == null ||
        !context.mounted ||
        node is FocusScopeNode) {
      return null;
    }
    final area = context.findAncestorStateOfType<_ConsoleFocusAreaState>();
    return area?.widget.whole == node ? null : area;
  }

  @override
  State<ConsoleFocusArea> createState() => _ConsoleFocusAreaState();
}

class _ConsoleFocusAreaState extends State<ConsoleFocusArea> {
  final _node = FocusNode(
    debugLabel: 'area',
    canRequestFocus: false,
    skipTraversal: true,
  );
  FocusNode? _last;

  /// Nothing lies over it.
  bool get _open => mounted && ModalRoute.of(context)?.isCurrent != false;

  @override
  void initState() {
    super.initState();
    ConsoleFocusArea._areas.add(this);
  }

  @override
  void dispose() {
    ConsoleFocusArea._areas.remove(this);
    _node.dispose();
    super.dispose();
  }

  bool _enter() {
    final last = _last;
    if (last != null &&
        last.canRequestFocus &&
        ConsoleFocusArea._of(last) == this) {
      last.requestFocus();
      ConsoleFocus.bringBack(last);
      return true;
    }
    if (widget.onEnter case final enter?) return enter();
    final screen = Offset.zero & MediaQuery.sizeOf(context);
    final all = [
      for (final node in _node.traversalDescendants)
        if (ConsoleFocusArea._of(node) == this) node,
    ];
    final seen = [
      for (final node in all)
        if (screen.contains(node.rect.center)) node,
    ]..sort(_reading);
    final node = widget.place == ConsoleAreaPlace.bar
        ? seen.lastOrNull ?? all.lastOrNull
        : seen.firstOrNull ?? all.firstOrNull;
    if (node == null) return false;
    node.requestFocus();
    ConsoleFocus.bringBack(node);
    return true;
  }

  static int _reading(FocusNode a, FocusNode b) {
    final down = a.rect.center.dy - b.rect.center.dy;
    return down.abs() > (a.rect.shortestSide + b.rect.shortestSide) / 4
        ? down.sign.toInt()
        : a.rect.left.compareTo(b.rect.left);
  }

  @override
  Widget build(BuildContext context) =>
      Focus(focusNode: _node, includeSemantics: false, child: widget.child);
}

/// One of several columns with the same controls, such as a strip.
class ConsoleFocusColumn extends StatelessWidget {
  final String id;
  final Widget child;
  const ConsoleFocusColumn({super.key, required this.id, required this.child});

  /// The column that [node] is in.
  static String? of(FocusNode? node) {
    final context = node?.context;
    return context == null || !context.mounted
        ? null
        : context.findAncestorWidgetOfExactType<ConsoleFocusColumn>()?.id;
  }

  /// Gives the keyboard to the control of column [id] under [root] that is as
  /// high as [height], or to its fader. False when the column is not built or
  /// has no control.
  static bool take(FocusNode root, String id, double? height) {
    final all = [
      for (final node in root.traversalDescendants)
        if (of(node) == id) node,
    ];
    if (all.isEmpty) return false;
    double off(FocusNode node) => (node.rect.center.dy - height!).abs();
    final node = height == null
        ? all.where(_isFader).firstOrNull ?? all.first
        : all.reduce((a, b) => off(b) < off(a) ? b : a);
    node.requestFocus();
    return true;
  }

  static bool _isFader(FocusNode node) {
    final control = node.context?.findAncestorWidgetOfExactType<ConsoleFocus>();
    return control?.onStep != null && control?.axis == Axis.vertical;
  }

  @override
  Widget build(BuildContext context) => child;
}
