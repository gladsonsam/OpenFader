import 'dart:async' show scheduleMicrotask, unawaited;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart' show RenderAbstractViewport;
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../../design.dart';
import '../../palette.dart';
import 'console_focus_area.dart';

/// Lets a keyboard reach something that is drawn or dragged. What it is called
/// and does for a screen reader is told by the [Semantics] around it.
class ConsoleFocus extends StatelessWidget {
  /// Enter and Space, as a tap.
  final VoidCallback? onTap;

  /// The menu key and Shift+F10, as holding or a secondary tap.
  final VoidCallback? onHold;

  /// The arrows along [axis] move the value by a step, up for true. The other
  /// two go on to the next control.
  final ValueChanged<bool>? onStep;
  final Axis axis;

  /// Home and End, the end for true.
  final ValueChanged<bool>? onEnd;

  /// Enter and Space for as long as they are held, instead of [onTap].
  final VoidCallback? onPress, onRelease;
  final Widget child;
  const ConsoleFocus({
    super.key,
    this.onTap,
    this.onHold,
    this.onStep,
    this.axis = Axis.horizontal,
    this.onEnd,
    this.onPress,
    this.onRelease,
    required this.child,
  });

  static final _taps = {
    LogicalKeyboardKey.enter,
    LogicalKeyboardKey.numpadEnter,
    LogicalKeyboardKey.space,
    LogicalKeyboardKey.select,
    LogicalKeyboardKey.gameButtonA,
  };

  /// Whether [event] does what a tap does.
  static bool taps(KeyEvent event) => _taps.contains(event.logicalKey);

  /// Whether [event] does what holding does.
  static bool holds(KeyEvent event) =>
      event.logicalKey == LogicalKeyboardKey.contextMenu ||
      event.logicalKey == LogicalKeyboardKey.f10 &&
          HardwareKeyboard.instance.isShiftPressed;

  /// Whether the keys go to a text field now.
  static bool get typing =>
      FocusManager.instance.primaryFocus?.context
          ?.findAncestorWidgetOfExactType<EditableText>() !=
      null;

  static KeyEvent? _used;

  /// For a handler that is asked before the focus is: nothing else acts on
  /// [event] any more.
  static void use(KeyEvent event) => _used = event;
  static bool isUsed(KeyEvent event) => identical(event, _used);

  /// Whether the control was scrolled away after it got the keyboard.
  static bool _outOfView(FocusNode node) {
    final box = node.context?.findRenderObject();
    if (box is! RenderBox || !box.attached || !box.hasSize) return false;
    final RenderObject? view = RenderAbstractViewport.maybeOf(box);
    if (view is! RenderBox || !view.hasSize) return false;
    final middle = MatrixUtils.transformPoint(
      box.getTransformTo(view),
      box.size.center(Offset.zero),
    );
    return !(Offset.zero & view.size).contains(middle);
  }

  /// Scrolls to a control that is out of sight. The key that did this does
  /// nothing else, so that no value moves unseen.
  static bool bringBack(FocusNode node) {
    if (!_outOfView(node)) return false;
    final context = node.context!;
    final position = Scrollable.maybeOf(context)?.position;
    if (position == null) return false;
    final before = position.pixels;
    unawaited(Scrollable.ensureVisible(context, alignment: .5));
    return position.pixels != before;
  }

  /// Where the arrow that is held went down. When that control goes away, the
  /// keyboard goes to another one, which must not move on with the held key.
  static WeakReference<FocusNode>? _stepping;

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (taps(event)) {
      if (event is KeyUpEvent) onRelease?.call();
      final act = onPress ?? onTap;
      if (act == null) return KeyEventResult.ignored;
      if (event is KeyDownEvent && !bringBack(node)) act();
      return KeyEventResult.handled;
    }
    if (onHold != null && event is KeyDownEvent && holds(event)) {
      if (!bringBack(node)) onHold!();
      return KeyEventResult.handled;
    }
    final last = event.logicalKey == LogicalKeyboardKey.end;
    if (onEnd != null &&
        (last || event.logicalKey == LogicalKeyboardKey.home)) {
      if (event is KeyDownEvent && !bringBack(node)) onEnd!(last);
      return KeyEventResult.handled;
    }
    if (onStep == null ||
        event is KeyUpEvent ||
        keyboard.isControlPressed ||
        keyboard.isAltPressed ||
        keyboard.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    final across = axis == Axis.horizontal;
    final key = event.logicalKey;
    final up =
        key ==
        (across ? LogicalKeyboardKey.arrowRight : LogicalKeyboardKey.arrowUp);
    if (!up &&
        key !=
            (across
                ? LogicalKeyboardKey.arrowLeft
                : LogicalKeyboardKey.arrowDown)) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent) {
      _stepping = null;
      if (bringBack(node)) return KeyEventResult.handled;
      _stepping = WeakReference(node);
    } else if (!identical(_stepping?.target, node) || _outOfView(node)) {
      return KeyEventResult.handled;
    }
    onStep!(up);
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Focus(
    canRequestFocus:
        onTap != null || onHold != null || onStep != null || onPress != null,
    includeSemantics: false,
    onKeyEvent: _key,
    onFocusChange: onRelease == null
        ? null
        : (focused) {
            if (!focused) onRelease!();
          },
    child: child,
  );
}

/// Draws a line around the control that has the keyboard, over everything, and
/// slows down keys that are held. F6 goes to the next [ConsoleFocusArea]. The
/// line is there from the first of these keys until the next touch or click.
class ConsoleFocusRing extends StatefulWidget {
  final Widget child;
  const ConsoleFocusRing({super.key, required this.child});

  /// Between two steps of a held arrow. Each step is a change for the mixer.
  static const pace = Duration(milliseconds: 80);

  /// Whether a control that has the keyboard shows the line.
  static bool get shown => _ConsoleFocusRingState._shown;

  @override
  State<ConsoleFocusRing> createState() => _ConsoleFocusRingState();
}

class _ConsoleFocusRingState extends State<ConsoleFocusRing> {
  static final _moves = {
    LogicalKeyboardKey.tab,
    LogicalKeyboardKey.arrowUp,
    LogicalKeyboardKey.arrowDown,
    LogicalKeyboardKey.arrowLeft,
    LogicalKeyboardKey.arrowRight,
    LogicalKeyboardKey.pageUp,
    LogicalKeyboardKey.pageDown,
  };
  final _place = ValueNotifier<Rect?>(null);
  final _sinceStep = Stopwatch()..start();
  static bool _shown = false;
  bool _waits = false;

  /// Controls that had the line.
  static final _lined = Expando<bool>();

  @override
  void initState() {
    super.initState();
    _shown = false;
    FocusManager.instance
      ..addListener(_follow)
      ..addListener(_giveBack)
      ..addListener(ConsoleFocusArea.note)
      ..addEarlyKeyEventHandler(_early)
      ..addLateKeyEventHandler(_late);
    GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
  }

  @override
  void dispose() {
    FocusManager.instance
      ..removeListener(_follow)
      ..removeListener(_giveBack)
      ..removeListener(ConsoleFocusArea.note)
      ..removeEarlyKeyEventHandler(_early)
      ..removeLateKeyEventHandler(_late);
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointer);
    _place.dispose();
    super.dispose();
  }

  /// With the line gone nothing shows what the arrows would move, so the
  /// control gives up the keyboard as well.
  void _pointer(PointerEvent event) {
    if (event is! PointerDownEvent || !_shown) return;
    _shown = false;
    _place.value = null;
    final node = FocusManager.instance.primaryFocus;
    if (node != null && node is! FocusScopeNode && !ConsoleFocus.typing) {
      node.unfocus();
    }
  }

  /// A menu that a click closed gives the keyboard back to what had it before,
  /// where no line would show it.
  void _giveBack() {
    final node = FocusManager.instance.primaryFocus;
    if (_shown || node == null || _lined[node] != true) return;
    scheduleMicrotask(() {
      if (!_shown && node.hasPrimaryFocus) node.unfocus();
    });
  }

  KeyEventResult _early(KeyEvent event) {
    final key = event.logicalKey;
    if (event is KeyDownEvent) {
      _sinceStep.reset();
      final keyboard = HardwareKeyboard.instance;
      if (key == LogicalKeyboardKey.f6 &&
          !event.synthesized &&
          !keyboard.isControlPressed &&
          !keyboard.isAltPressed &&
          !keyboard.isMetaPressed &&
          ConsoleFocusArea.step(back: keyboard.isShiftPressed)) {
        _shown = true;
        _follow();
        return KeyEventResult.handled;
      }
      if (!_shown && _moves.contains(key) && !ConsoleFocus.typing) {
        _shown = true;
        _follow();
      } else if (!_shown && key == LogicalKeyboardKey.tab) {
        _shown = true;
        _follow();
      }
      return KeyEventResult.ignored;
    }
    if (event is! KeyRepeatEvent) return KeyEventResult.ignored;
    // One press closes one thing, also when a text field gets the keyboard
    // back while the key is still held.
    if (key == LogicalKeyboardKey.escape) return KeyEventResult.handled;
    if (ConsoleFocus.typing || key == LogicalKeyboardKey.tab) {
      return KeyEventResult.ignored;
    }
    // A held key presses once. Only the arrows go on, and not faster than a
    // mixer can follow.
    if (!_moves.contains(key)) {
      return ConsoleFocus.taps(event)
          ? KeyEventResult.handled
          : KeyEventResult.ignored;
    }
    if (_sinceStep.elapsed < ConsoleFocusRing.pace) {
      return KeyEventResult.handled;
    }
    _sinceStep.reset();
    return KeyEventResult.ignored;
  }

  /// Escape ends typing on a page. In a dialog it has closed that already.
  KeyEventResult _late(KeyEvent event) {
    if (event is! KeyDownEvent ||
        event.logicalKey != LogicalKeyboardKey.escape ||
        !ConsoleFocus.typing) {
      return KeyEventResult.ignored;
    }
    FocusManager.instance.primaryFocus?.unfocus();
    return KeyEventResult.handled;
  }

  /// The control can move or change its size in any frame. This asks for no
  /// frame of its own.
  void _follow() {
    if (!_shown || _waits) return;
    _waits = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _waits = false;
      if (!mounted || !_shown) return;
      _place.value = _find();
      _follow();
    });
    // A new focus alone may draw nothing.
    if (_place.value != _find()) WidgetsBinding.instance.scheduleFrame();
  }

  Rect? _find() {
    final node = FocusManager.instance.primaryFocus;
    final area = context.findRenderObject();
    if (node == null ||
        node is FocusScopeNode ||
        node.skipTraversal ||
        // A text field has its own line and a cursor.
        ConsoleFocus.typing ||
        area is! RenderBox ||
        !area.hasSize) {
      return null;
    }
    final focused = node.context;
    if (focused == null || !focused.mounted) return null;
    final box = focused.findRenderObject();
    if (box is! RenderBox || !box.attached || !box.hasSize) return null;
    final place = MatrixUtils.transformRect(
      box.getTransformTo(area),
      Offset.zero & box.size,
    ).intersect(Offset.zero & area.size);
    if (place.width <= 0 || place.height <= 0) return null;
    _lined[node] = true;
    return place;
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Stack(
      fit: StackFit.passthrough,
      children: [
        widget.child,
        Positioned.fill(
          child: IgnorePointer(
            child: ExcludeSemantics(
              child: RepaintBoundary(
                child: CustomPaint(
                  painter: _RingPainter(_place, p.text, p.background),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _RingPainter extends CustomPainter {
  final ValueListenable<Rect?> place;
  final Color line, ground;
  _RingPainter(this.place, this.line, this.ground) : super(repaint: place);

  static const _width = AppDesign.spaceXs / 2;

  @override
  void paint(Canvas canvas, Size size) {
    final at = place.value;
    if (at == null) return;
    // Inside the control, and dark beside it, so it shows on every colour.
    final outer = AppDesign.actionCorners.toRRect(at).deflate(_width / 2);
    final paint = Paint()..style = PaintingStyle.stroke;
    canvas
      ..drawRRect(
        outer.deflate(_width),
        paint
          ..color = ground
          ..strokeWidth = _width,
      )
      ..drawRRect(
        outer,
        paint
          ..color = line
          ..strokeWidth = _width,
      );
  }

  @override
  bool shouldRepaint(_RingPainter old) =>
      old.place != place || old.line != line || old.ground != ground;
}
