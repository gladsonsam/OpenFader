import 'package:flutter/gestures.dart';

import '../../palette.dart';
import '../../ui/density.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../../u4law.dart';
import '../design.dart';
import 'meter.dart';
import '../../design.dart';

/// Each cap owns its first pointer until release, independently of other caps.
/// Global pointer displacement keeps travel stable while the cap itself moves.
class MixerFader extends StatefulWidget {
  final MixerChannel channel;
  final bool compact;
  final bool showMeter;
  final ValueChanged<double> onPosition;
  final VoidCallback onSelect;
  final VoidCallback? onUnity;
  final VoidCallback? onTouch;
  final void Function(int pointer, bool held)? onHeldChanged;
  const MixerFader({
    super.key,
    required this.channel,
    this.compact = false,
    this.showMeter = true,
    required this.onPosition,
    required this.onSelect,
    this.onTouch,
    this.onHeldChanged,
    required this.onUnity,
  });
  @override
  State<MixerFader> createState() => _MixerFaderState();
}

class _MixerFaderState extends State<MixerFader> {
  int? _pointer;
  double? _drag;
  Offset? _origin;
  Duration? _downAt;
  Offset? _lastPosition;
  double _travel = 1;
  bool _moved = false;
  bool _secondTap = false;
  Duration? _lastTapUp;
  Offset? _lastTapPosition;
  bool get _held => _pointer != null;

  void _endHold({bool deferNotification = false}) {
    final pointer = _pointer;
    final notify = widget.onHeldChanged;
    _pointer = null;
    _drag = null;
    _origin = null;
    _lastPosition = null;
    _downAt = null;
    if (pointer != null && notify != null) {
      if (deferNotification) {
        WidgetsBinding.instance.addPostFrameCallback(
          (_) => notify(pointer, false),
        );
      } else {
        notify(pointer, false);
      }
    }
  }

  void _down(PointerDownEvent event, double position, double travel) {
    if (_held || event.buttons != kPrimaryButton) return;
    final sinceTap = _lastTapUp == null ? null : event.timeStamp - _lastTapUp!;
    _secondTap =
        sinceTap != null &&
        sinceTap >= kDoubleTapMinTime &&
        sinceTap <= kDoubleTapTimeout &&
        _lastTapPosition != null &&
        (event.position - _lastTapPosition!).distance <= kDoubleTapSlop;
    _lastTapUp = null;
    _lastTapPosition = null;
    setState(() {
      _pointer = event.pointer;
      _origin = event.position;
      _downAt = event.timeStamp;
      _lastPosition = event.position;
      _travel = travel;
      _drag = position;
      _moved = false;
    });
    widget.onHeldChanged?.call(event.pointer, true);
    widget.onTouch?.call();
    widget.onSelect();
  }

  void _move(PointerMoveEvent event) {
    if (event.pointer != _pointer || _origin == null) return;
    final displacement = event.position - _origin!;
    _moved |= displacement.distance > kDoubleTapTouchSlop / 3;
    final delta = event.position - (_lastPosition ?? event.position);
    _lastPosition = event.position;
    // Clamp each movement, so reversing at an end stop responds immediately
    // rather than requiring the finger to undo an off-track overshoot.
    final next =
        ((_drag ?? MixerFaderScale.fromEngine(widget.channel.fader)) -
                delta.dy / _travel)
            .clamp(0.0, 1.0);
    if (next == _drag) return;
    setState(() => _drag = next);
    widget.onPosition(next);
  }

  void _up(PointerUpEvent event) {
    if (event.pointer != _pointer) return;
    final tap =
        !_moved &&
        _downAt != null &&
        event.timeStamp - _downAt! <= kDoubleTapTimeout;
    final unity = tap && _secondTap ? widget.onUnity : null;
    if (tap && !_secondTap) {
      _lastTapUp = event.timeStamp;
      _lastTapPosition = event.position;
    }
    setState(_endHold);
    unity?.call();
  }

  void _cancel(PointerCancelEvent event) {
    if (event.pointer != _pointer) return;
    _lastTapUp = null;
    _lastTapPosition = null;
    setState(_endHold);
  }

  @override
  void didUpdateWidget(covariant MixerFader oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.channel.key != oldWidget.channel.key ||
        !widget.channel.fader.isFinite) {
      // A bank/provider change cannot redirect an existing finger to a new strip.
      final oldNotify = oldWidget.onHeldChanged;
      final pointer = _pointer;
      _pointer = null;
      _drag = null;
      _origin = null;
      _lastTapUp = null;
      _lastTapPosition = null;
      if (pointer != null && oldNotify != null) {
        WidgetsBinding.instance.addPostFrameCallback(
          (_) => oldNotify(pointer, false),
        );
      }
    }
  }

  @override
  void dispose() {
    _endHold(deferNotification: true);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final ch = widget.channel;
      final geometry = _FaderGeometry(
        box.biggest,
        widget.compact,
        ConsoleDensity.of(context).largeTargets,
      );
      final position = _drag ?? MixerFaderScale.fromEngine(ch.fader);
      final y = geometry.top + (1 - position) * geometry.travel;
      // Enlarge only while held; selection keeps only its outline.
      final scale = _held ? geometry.heldScale : 1.0;
      return Semantics(
        label: '${ch.name} level',
        value: ch.levelLabel,
        hint: widget.onUnity == null ? null : 'Double-tap fader cap for unity',
        increasedValue: !ch.fader.isFinite
            ? null
            : '${fmtDb(MixerFaderScale.toEngine(position + .01))} dB',
        decreasedValue: !ch.fader.isFinite
            ? null
            : '${fmtDb(MixerFaderScale.toEngine(position - .01))} dB',
        slider: ch.fader.isFinite,
          onTap: ch.fader.isFinite ? widget.onSelect : null,
        onIncrease: ch.fader.isFinite
            ? () {
                widget.onSelect();
                widget.onPosition(position + .01);
              }
            : null,
        onDecrease: ch.fader.isFinite
            ? () {
                widget.onSelect();
                widget.onPosition(position - .01);
              }
            : null,
        child: Container(
          decoration: BoxDecoration(
            color: ConsolePalette.of(context).well,
            borderRadius: BorderRadius.circular(12),
          ),
          foregroundDecoration: BoxDecoration(
            borderRadius: BorderRadius.circular(12),
            border: Border.all(
              color: ch.selected || _held
                  ? ConsolePalette.of(context).selectedLine
                  : ConsolePalette.of(context).line,
              width: ch.selected || _held ? 1.5 : 1,
            ),
          ),
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              Positioned.fill(
                child: CustomPaint(
                  painter: _ScalePainter(
                    ConsolePalette.of(context),
                    geometry,
                    ch.number,
                  ),
                ),
              ),
              Positioned(
                left: box.maxWidth * (widget.compact ? 22 / 96.2 : 45 / 178.2),
                top: geometry.top - MixerMeter.scaleInset,
                width: box.maxWidth * (widget.compact ? 20 / 96.2 : 36 / 178.2),
                bottom: geometry.bottom,
                child: widget.showMeter
                    ? MixerMeter(level: ch.meter, stereo: ch.master)
                    : const SizedBox.shrink(),
              ),
              if (ch.fader.isFinite)
                Positioned(
                  left: geometry.x - geometry.capWidth / 2 - geometry.touchPad,
                  top: y - geometry.capHeight / 2 - geometry.touchPad,
                  width: geometry.capWidth + geometry.touchPad * 2,
                  height: geometry.capHeight + geometry.touchPad * 2,
                  child: Tooltip(
                    message: widget.onUnity == null
                        ? '${ch.levelLabel} · unity reset requires an unmuted level within 12 dB of 0'
                        : '${ch.levelLabel} · double-tap for unity',
                    triggerMode: TooltipTriggerMode.manual,
                    child: RawGestureDetector(
                      gestures: {
                        EagerGestureRecognizer:
                            GestureRecognizerFactoryWithHandlers<
                              EagerGestureRecognizer
                            >(
                              () => EagerGestureRecognizer(
                                allowedButtonsFilter: (buttons) =>
                                    buttons == kPrimaryButton,
                              ),
                              (_) {},
                            ),
                      },
                      child: Listener(
                        behavior: HitTestBehavior.opaque,
                        onPointerDown: (event) =>
                            _down(event, position, geometry.travel),
                        onPointerMove: _move,
                        onPointerUp: _up,
                        onPointerCancel: _cancel,
                        child: Padding(
                          padding: EdgeInsets.all(geometry.touchPad),
                          child: AnimatedScale(
                            scale: scale,
                            duration: MediaQuery.disableAnimationsOf(context)
                                ? Duration.zero
                                : const Duration(milliseconds: 40),
                            curve: Curves.easeOutCubic,
                            child: CustomPaint(
                              painter: _CapPainter(
                                palette: ConsolePalette.of(context),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ),
      );
    },
  );
}

class _FaderGeometry {
  final Size size;
  final bool compact;
  final bool largeTargets;
  const _FaderGeometry(this.size, this.compact, this.largeTargets);
  // Keep the entire cap, including its held enlargement and touch padding,
  // inside the well even when a compact layout shortens the travel.
  double get heldScale => compact ? 1.5 : 1.55;
  double get endClearance =>
      math.max(capHeight * heldScale / 2, capHeight / 2 + touchPad) +
      AppDesign.spaceSm;
  double get top =>
      math.max(endClearance, size.height * (compact ? 38 / 534 : 65 / 647));
  double get bottom =>
      math.max(endClearance, size.height * (compact ? 56 / 534 : 55 / 647));
  double get travel => math.max(1, size.height - top - bottom);
  double get x => size.width * (compact ? 57 / 96.2 : 101 / 178.2);
  double get capWidth => math.max(
    34,
    size.width *
        (compact ? 54 / 96.2 : 84 / 178.2) *
        (!compact && largeTargets ? 1.08 : 1),
  );
  double get capHeight => capWidth;

  double get touchPad => largeTargets ? 10 : 6;
}

class _ScalePainter extends CustomPainter {
  final ConsolePalette palette;
  final _FaderGeometry g;
  final String number;
  const _ScalePainter(this.palette, this.g, this.number);
  @override
  void paint(Canvas c, Size s) {
    mixerBox(c, Rect.fromLTWH(g.x - 3, g.top - 3, 6, g.travel + 6),
        palette.faderSlot,
        radius: 3, border: palette.faderSlotBorder);
    for (final mark in MixerFaderScale.marks) {
      final y = g.top + (1 - MixerFaderScale.positionForDb(mark.$1)) * g.travel;
      final x = s.width * (g.compact ? 66 / 96.2 : 127 / 178.2);
      final label = mark.$2;
      final fontSize = s.width * (g.compact ? 11 / 96.2 : 14 / 178.2);
      if (label == 'U') {
        // Barlow has no hollow-circle glyph. Paint the unity ring so a web
        // mixer never needs to fetch a fallback symbol font from the internet.
        c.drawCircle(
            Offset(x + fontSize * .25, y - 6 + fontSize * .6),
            fontSize * .2,
            Paint()
              ..color = palette.scaleTick
              ..style = PaintingStyle.stroke
              ..strokeWidth = math.max(.7, fontSize * .08));
        mixerText(c, label, Offset(x + fontSize * .6, y - 6), fontSize,
            color: palette.scaleTick);
      } else {
        final prefix = label.isEmpty
            ? '·'
            : s.width < 140
                ? '–'
                : '•';
        mixerText(c, '$prefix$label', Offset(x, y - 6), fontSize,
            color: palette.scaleTick);
      }
    }
  }

  @override
  bool shouldRepaint(_ScalePainter old) =>
      old.palette != palette ||
      old.g.size != g.size ||
      old.g.largeTargets != g.largeTargets ||
      old.number != number;
}

class _CapPainter extends CustomPainter {
  final ConsolePalette palette;
  const _CapPainter({required this.palette});
  @override
  void paint(Canvas c, Size s) {
    // Design cap: one rounded square with ribbed grip zones top + bottom
    // and the lime position line through the middle.
    mixerBox(c, Offset.zero & s, palette.cap,
        radius: 14, border: palette.capBorder);
    // Ribbed grips: repeating dark slits across the top and bottom zones.
    // All insets are proportional so the small phone cap keeps the same
    // look as the large tablet one (design: 14px inset on an 84px cap).
    final ix = s.width * .17;
    final ribTop = s.height * .14;
    final ribGap = s.height * .08;
    for (var zone = 0; zone < 2; zone++) {
      final top = zone == 0 ? ribTop : s.height - ribTop - 2 * ribGap - 3;
      for (var row = 0; row < 3; row++) {
        mixerBox(c, Rect.fromLTWH(ix, top + row * ribGap, s.width - 2 * ix, 2),
            palette.capGrip,
            radius: 1);
        mixerBox(
            c,
            Rect.fromLTWH(ix, top + row * ribGap + 2, s.width - 2 * ix, 1),
            palette.capGripLight,
            radius: 1);
      }
    }
    final lineH = (s.height * .06).clamp(3.0, 6.0);
    mixerBox(
        c,
        Rect.fromLTWH(ix, s.height / 2 - lineH / 2, s.width - 2 * ix, lineH),
        palette.faderAccent,
        radius: 3);
  }

  @override
  bool shouldRepaint(_CapPainter old) => old.palette != palette;
}
