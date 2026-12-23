import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../motion.dart';
import 'console_key.dart';

/// The body of a rubber key that is shown many times on a page. It looks and
/// answers like a [TextButton] with [rubberBackground], without the theme, ink
/// and clip that one brings along and that the painted body covers.
///
/// It has no semantics of its own: the key around it names what it does.
class ConsoleKeyBody extends StatefulWidget {
  final VoidCallback? onPressed;
  final VoidCallback? onLongPress;
  final RubberKeySkin skin;

  /// Painted height. Taps count in at least [AppDesign.touchTarget].
  final double height;
  final TextStyle textStyle;

  /// Adds marks around the body. They move with it when it is pressed.
  final Widget Function(Widget body)? decorate;

  /// Part of a larger surface with these corners: flat, and as large as the
  /// space it is given.
  final BorderRadius? flat;
  final Widget child;
  const ConsoleKeyBody({
    super.key,
    required this.onPressed,
    this.onLongPress,
    required this.skin,
    required this.height,
    required this.textStyle,
    this.decorate,
    this.flat,
    required this.child,
  });

  @override
  State<ConsoleKeyBody> createState() => _ConsoleKeyBodyState();
}

class _ConsoleKeyBodyState extends State<ConsoleKeyBody> {
  static final _keys = {
    LogicalKeyboardKey.enter,
    LogicalKeyboardKey.numpadEnter,
    LogicalKeyboardKey.space,
    LogicalKeyboardKey.select,
    LogicalKeyboardKey.gameButtonA,
  };
  bool _pressed = false;

  bool get _enabled => widget.onPressed != null || widget.onLongPress != null;

  @override
  void didUpdateWidget(ConsoleKeyBody oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_enabled) _pressed = false;
  }

  void _press(bool value) {
    if (mounted && _pressed != value) setState(() => _pressed = value);
  }

  void _tap() {
    _press(false);
    unawaited(Feedback.forTap(context));
    widget.onPressed?.call();
  }

  void _hold() {
    unawaited(Feedback.forLongPress(context));
    widget.onLongPress?.call();
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent ||
        !_keys.contains(event.logicalKey) ||
        widget.onPressed == null) {
      return KeyEventResult.ignored;
    }
    _tap();
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final flat = widget.flat;
    final painted = CustomPaint(
        painter: flat == null
            ? _KeyBodyPainter(skin: widget.skin, pressed: _pressed)
            : _FlatKeyPainter(widget.skin.fill, flat, _pressed),
        child: ConstrainedBox(
          constraints: BoxConstraints(
            minWidth: double.infinity,
            minHeight: widget.height,
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
            child: Center(
              widthFactor: 1,
              heightFactor: 1,
              child: AnimatedDefaultTextStyle(
                style: widget.textStyle.copyWith(color: widget.skin.text),
                duration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : ConsoleMotion.state,
                child: widget.child,
              ),
            ),
          ),
        ),
    );
    final body = flat == null ? Center(child: painted) : painted;
    return Focus(
      canRequestFocus: _enabled,
      includeSemantics: false,
      onKeyEvent: _key,
      child: MouseRegion(
        cursor: _enabled ? SystemMouseCursors.click : SystemMouseCursors.basic,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onTapDown: _enabled ? (_) => _press(true) : null,
          onTapCancel: _enabled ? () => _press(false) : null,
          onTap: _enabled ? _tap : null,
          onLongPress: widget.onLongPress == null ? null : _hold,
          child: ConsolePressFeedback(
            enabled: widget.onPressed != null && flat == null,
            child: SizedBox(
              height: math.max(AppDesign.touchTarget, widget.height),
              width: double.infinity,
              child: widget.decorate?.call(body) ?? body,
            ),
          ),
        ),
      ),
    );
  }
}

class _FlatKeyPainter extends CustomPainter {
  final Color fill;
  final BorderRadius corners;
  final bool pressed;
  const _FlatKeyPainter(this.fill, this.corners, this.pressed);

  @override
  void paint(Canvas canvas, Size size) {
    final shade = fill.computeLuminance() < .05
        ? const Color(0xffffffff)
        : const Color(0xff000000);
    canvas.drawRRect(
      corners.toRRect(Offset.zero & size),
      Paint()..color = pressed ? Color.lerp(fill, shade, .15)! : fill,
    );
  }

  @override
  bool shouldRepaint(_FlatKeyPainter old) =>
      old.fill != fill || old.corners != corners || old.pressed != pressed;
}

/// The corners of these keys are cut a little rounder than their outline.
class _KeyBodyPainter extends RubberKeyPainter {
  const _KeyBodyPainter({required super.skin, required super.pressed});

  @override
  void paint(Canvas canvas, Size size) {
    canvas.save();
    canvas.clipRRect(AppDesign.radius.toRRect(Offset.zero & size));
    super.paint(canvas, size);
    canvas.restore();
  }
}
