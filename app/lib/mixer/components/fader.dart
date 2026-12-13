import 'package:flutter/foundation.dart' show ValueListenable;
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
  final bool showScale;
  final ValueChanged<double> onPosition;
  final ValueChanged<double> Function() beginPositionEdit;
  final VoidCallback onSelect;
  final ValueListenable<double> level;
  final bool Function() canUnity;
  final VoidCallback onUnity;
  final VoidCallback? onTouch;
  final void Function(int pointer, bool held)? onHeldChanged;
  const MixerFader({
    super.key,
    required this.channel,
    this.compact = false,
    this.showMeter = true,
    this.showScale = true,
    required this.onPosition,
    required this.beginPositionEdit,
    required this.onSelect,
    this.onTouch,
    this.onHeldChanged,
    required this.level,
    required this.canUnity,
    required this.onUnity,
  });
  @override
  State<MixerFader> createState() => _MixerFaderState();
}

class _MixerFaderState extends State<MixerFader> {
  int? _pointer;
  final _drag = ValueNotifier<double>(0);

  @override
  void initState() {
    super.initState();
    widget.level.addListener(_levelChanged);
  }

  void _levelChanged() {
    // While held, the finger owns the cap. The toolbar still follows the
    // live note. Release rebuilds once with the latest confirmed/pending value.
    if (_held && widget.level.value.isFinite) return;
    setState(() {
      if (_held) _endHold();
    });
  }

  double? _pendingPosition;
  ValueChanged<double>? _positionWriter;
  bool _positionScheduled = false;
  int _positionGeneration = 0;
  Offset? _origin;
  Duration? _downAt;
  Offset? _lastPosition;
  double _travel = 1;
  bool _moved = false;
  bool _secondTap = false;
  Duration? _lastTapUp;
  Offset? _lastTapPosition;
  bool get _held => _pointer != null;

  // Keep provider validation and command submission out of pointer movement.
  // The local cap paints first; the store receives the latest sample per frame.
  void _queuePosition(double position) {
    _pendingPosition = position;
    if (_positionScheduled) return;
    _positionScheduled = true;
    final generation = _positionGeneration;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || generation != _positionGeneration) return;
      _positionScheduled = false;
      _flushPosition();
    });
  }

  void _flushPosition() {
    final position = _pendingPosition;
    _pendingPosition = null;
    if (position != null) _positionWriter?.call(position);
  }

  void _endHold({bool deferNotification = false}) {
    final pointer = _pointer;
    final notify = widget.onHeldChanged;
    _pointer = null;
    _pendingPosition = null;
    _positionWriter = null;
    _positionGeneration++;
    _positionScheduled = false;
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
    _positionWriter = widget.beginPositionEdit();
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
      _drag.value = position;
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
    final next = (_drag.value - delta.dy / _travel).clamp(0.0, 1.0);
    if (next == _drag.value) return;
    _drag.value = next;
    _queuePosition(next);
  }

  void _up(PointerUpEvent event) {
    if (event.pointer != _pointer) return;
    final tap =
        !_moved &&
        _downAt != null &&
        event.timeStamp - _downAt! <= kDoubleTapTimeout;
    final unity = tap && _secondTap && widget.canUnity()
        ? widget.onUnity
        : null;
    if (tap && !_secondTap) {
      _lastTapUp = event.timeStamp;
      _lastTapPosition = event.position;
    }
    // Release can precede the frame callback: send the final sample before
    // dropping the local cap or applying a deliberate double-tap unity reset.
    _flushPosition();
    setState(_endHold);
    unity?.call();
  }

  void _cancel(PointerCancelEvent event) {
    if (event.pointer != _pointer) return;
    _lastTapUp = null;
    _lastTapPosition = null;
    _flushPosition();
    setState(_endHold);
  }

  @override
  void didUpdateWidget(covariant MixerFader oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.level != oldWidget.level) {
      oldWidget.level.removeListener(_levelChanged);
      widget.level.addListener(_levelChanged);
    }
    if (widget.channel.key != oldWidget.channel.key ||
        widget.level != oldWidget.level ||
        !widget.level.value.isFinite) {
      // A bank/provider change cannot redirect an existing finger to a new strip.
      final oldNotify = oldWidget.onHeldChanged;
      final pointer = _pointer;
      _pointer = null;
      _pendingPosition = null;
      _positionWriter = null;
      _positionGeneration++;
      _positionScheduled = false;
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
    widget.level.removeListener(_levelChanged);
    _drag.dispose();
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
      final level = widget.level.value;
      final position = _held ? _drag.value : MixerFaderScale.fromEngine(level);
      final label = '${fmtDb(level)} dB';
      final canUnity = widget.canUnity();
      // Enlarge only while held; selection keeps only its outline.
      final scale = _held ? geometry.heldScale : 1.0;
      return Semantics(
        label: '${ch.name} level',
        value: label,
        hint: !canUnity ? null : 'Double-tap fader cap for unity',
        increasedValue: !level.isFinite
            ? null
            : '${fmtDb(MixerFaderScale.toEngine(position + .01))} dB',
        decreasedValue: !level.isFinite
            ? null
            : '${fmtDb(MixerFaderScale.toEngine(position - .01))} dB',
        slider: level.isFinite,
        onTap: level.isFinite ? widget.onSelect : null,
        onIncrease: level.isFinite
            ? () {
                widget.onSelect();
                widget.onPosition(position + .01);
              }
            : null,
        onDecrease: level.isFinite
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
          child: RepaintBoundary(
            child: Stack(
              clipBehavior: Clip.none,
              children: [
                Positioned.fill(
                  // Cap movement repaints the Stack. Retain the static scale so
                  // each drag frame does not lay out all of its tick labels.
                  child: RepaintBoundary(
                    child: CustomPaint(
                      painter: _ScalePainter(
                        ConsolePalette.of(context),
                        geometry,
                        widget.showScale,
                      ),
                    ),
                  ),
                ),
                Positioned(
                  left:
                      box.maxWidth * (widget.compact ? 22 / 96.2 : 45 / 178.2),
                  top: geometry.top - MixerMeter.scaleInset,
                  width:
                      box.maxWidth * (widget.compact ? 20 / 96.2 : 36 / 178.2),
                  bottom: geometry.bottom,
                  child: widget.showMeter
                      ? MixerMeter(level: ch.meter, stereo: ch.master)
                      : const SizedBox.shrink(),
                ),
                if (level.isFinite)
                  Positioned(
                    left:
                        geometry.x - geometry.capWidth / 2 - geometry.touchPad,
                    top:
                        geometry.top -
                        geometry.capHeight / 2 -
                        geometry.touchPad,
                    width: geometry.capWidth + geometry.touchPad * 2,
                    height: geometry.capHeight + geometry.touchPad * 2,
                    // Keep Stack parent data fixed while dragging. Translation
                    // moves both the painted cap and its padded hit target without
                    // requesting layout of the fader well on every pointer move.
                    child: ValueListenableBuilder<double>(
                      valueListenable: _drag,
                      builder: (_, drag, cap) => Transform.translate(
                        offset: Offset(
                          0,
                          (1 - (_held ? drag : position)) * geometry.travel,
                        ),
                        child: cap,
                      ),
                      child: Tooltip(
                        message: !canUnity
                            ? '$label, unity reset requires an unmuted level within 12 dB of 0'
                            : '$label, double-tap for unity',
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
                                duration:
                                    MediaQuery.disableAnimationsOf(context)
                                    ? Duration.zero
                                    : const Duration(milliseconds: 40),
                                curve: Curves.easeOutCubic,
                                child: RepaintBoundary(
                                  child: CustomPaint(
                                    painter: _CapPainter(
                                      palette: ConsolePalette.of(context),
                                      pale: ch.master,
                                    ),
                                  ),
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
        ),
      );
    },
  );
}

/// Readiness, unity and provider gating stay on the controller.
class MixerFaderCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final int ready;
  final bool Function()? personalMixValid;
  final bool compact;
  final bool showMeter;
  final bool showScale;
  final ValueChanged<MixerReadoutControl>? onControlFocus;
  const MixerFaderCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.ready,
    this.personalMixValid,
    this.compact = false,
    this.showMeter = true,
    this.showScale = true,
    this.onControlFocus,
  });

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    final chIndex = ch.channel;
    final isMaster = ch.master;
    return ListenableBuilder(
      listenable: controller.muteNoteOf(chIndex, isMaster),
      builder: (context, _) {
        return Stack(
          children: [
            ExcludeSemantics(
              excluding: ready & 1 == 0,
              child: IgnorePointer(
                ignoring: ready & 1 == 0,
                child: Opacity(
                  opacity: ready & 1 != 0 ? 1 : 0,
                  child: ValueListenableBuilder<String>(
                    valueListenable: controller.store.controlGroupNoteOf(
                      chIndex ?? -1,
                    ),
                    builder: (context, group, _) => Tooltip(
                      message: group,
                      child: MixerFader(
                        channel: ch,
                        level: controller.faderNoteOf(chIndex, isMaster),
                        compact: compact,
                        showMeter: showMeter,
                        showScale: showScale,
                        beginPositionEdit: () {
                          final write = controller.beginPositionEdit(ch);
                          return (value) {
                            if (personalMixValid?.call() != false) write(value);
                          };
                        },
                        onHeldChanged: controller.setFaderHeld,
                        onTouch: () =>
                            onControlFocus?.call(MixerReadoutControl.volume),
                        onPosition: (v) {
                          onControlFocus?.call(MixerReadoutControl.volume);
                          // Pointer-down and accessibility actions select
                          // explicitly. Moving two held caps must not alternate
                          // global selection and rebuild the entire mixer.
                          if (personalMixValid?.call() != false) {
                            controller.setPosition(ch, v, selectChannel: false);
                          }
                        },
                        onSelect: () {
                          onControlFocus?.call(MixerReadoutControl.volume);
                          if (personalMixValid == null) {
                            controller.select(ch);
                          } else if (personalMixValid!()) {
                            controller.selectMonitorSource(ch);
                          }
                        },
                        canUnity: () =>
                            personalMixValid == null && controller.canUnity(ch),
                        onUnity: () {
                          onControlFocus?.call(MixerReadoutControl.volume);
                          controller.unity(ch);
                        },
                      ),
                    ),
                  ),
                ),
              ),
            ),
            if (ready & 1 == 0)
              Center(
                child: Text(
                  '-',
                  style: AppDesign.type(
                    AppDesign.body,
                    color: ConsolePalette.of(context).mutedText,
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

class _FaderGeometry {
  final Size size;
  final bool compact;
  final bool largeTargets;
  const _FaderGeometry(this.size, this.compact, this.largeTargets);

  /// Held enlargement. The end clearance reserves the scaled cap, not just the
  /// resting one, so the feedback stays inside the well at both limits.
  double get heldScale => compact ? 1.5 : 1.55;

  /// Distance from the well edge to the cap centre at the first/last dB.
  /// Reserve the held cap, not the resting cap plus a row gap: that extra gap
  /// was dead space above and below the scale on short strips.
  double get endClearance => math.max(
    capHeight * heldScale / 2 + AppDesign.spaceXs,
    capHeight / 2 + touchPad,
  );

  double get top =>
      math.max(endClearance, MixerMeter.scaleInset + AppDesign.spaceXs);
  double get bottom => endClearance;
  double get travel => math.max(1, size.height - top - bottom);
  double get x => size.width * (compact ? 57 / 96.2 : 101 / 178.2);

  /// Painted cap size. Width alone made the cap oversized on wide-but-short
  /// cells and its clearance ate most of the travel. Cap the paint by the cell
  /// height too; the touch padding still supplies the full target.
  double get capWidth {
    final paintedWidth =
        size.width *
        (compact ? 54 / 96.2 : 84 / 178.2) *
        (!compact && largeTargets ? 1.08 : 1);
    final paintedHeight = size.height * .14;
    return math.min(math.max(34, paintedWidth), math.max(34, paintedHeight));
  }

  double get capHeight => capWidth + AppDesign.spaceXs;

  double get touchPad => largeTargets ? 10 : 6;
}

class _ScalePainter extends CustomPainter {
  final ConsolePalette palette;
  final _FaderGeometry g;
  final bool showScale;
  const _ScalePainter(this.palette, this.g, this.showScale);
  @override
  void paint(Canvas c, Size s) {
    mixerBox(
      c,
      Rect.fromLTWH(g.x - 3, g.top - 3, 6, g.travel + 6),
      palette.faderSlot,
      radius: 3,
      border: palette.faderSlotBorder,
    );
    if (!showScale) return;
    const fontSize = AppDesign.minorText;
    final unity = g.top + (1 - MixerFaderScale.positionForDb(0)) * g.travel;
    final floor = g.top + g.travel;
    var lastY = double.negativeInfinity;
    for (final mark in MixerFaderScale.marks) {
      // Silence shares the meter floor and minimum cap position.
      final y = g.top + (1 - MixerFaderScale.positionForDb(mark.$1)) * g.travel;
      final x = s.width * (g.compact ? 66 / 96.2 : 127 / 178.2);
      final label = mark.$2;
      // Keep unity and silence legible when travel is short.
      const spacing = fontSize + AppDesign.spaceXs;
      if (label != 'U' &&
          mark.$1.isFinite &&
          (y - lastY < spacing ||
              (y - unity).abs() < spacing ||
              floor - y < spacing)) {
        continue;
      }
      lastY = y;
      final labelTop = y - fontSize * .575;
      if (label == 'U') {
        // Barlow has no hollow-circle glyph. Paint the unity ring so a web
        // mixer never needs to fetch a fallback symbol font from the internet.
        c.drawCircle(
          Offset(x + fontSize * .25, y),
          fontSize * .2,
          Paint()
            ..color = palette.scaleTick
            ..style = PaintingStyle.stroke
            ..strokeWidth = math.max(.7, fontSize * .08),
        );
        mixerText(
          c,
          label,
          Offset(x + fontSize * .6, labelTop),
          fontSize,
          color: palette.scaleTick,
        );
      } else {
        final sign = mark.$1 > 0 ? '+' : '−';
        mixerText(
          c,
          '$sign$label',
          Offset(x, labelTop),
          fontSize,
          color: palette.scaleTick,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_ScalePainter old) =>
      old.palette != palette ||
      old.g.size != g.size ||
      old.g.compact != g.compact ||
      old.g.largeTargets != g.largeTargets ||
      old.showScale != showScale;
}

class _CapPainter extends CustomPainter {
  final ConsolePalette palette;

  /// Master cap: pale neutral body with dark grip and line.
  final bool pale;
  const _CapPainter({required this.palette, this.pale = false});
  @override
  void paint(Canvas c, Size s) {
    final grip = pale ? palette.panGrip : palette.capGrip;
    final gripLight = pale ? palette.keyHighlight : palette.capGripLight;
    // Ribbed grip zones frame the position line.
    mixerBox(
      c,
      Offset.zero & s,
      pale ? palette.keyPale : palette.cap,
      radius: math.min(AppDesign.actionRadius, s.width * .18),
      border: pale ? palette.keyPaleEdge : palette.capBorder,
    );
    // Ribbed grips: repeating dark slits across the top and bottom zones.
    // All insets are proportional so the small phone cap keeps the same
    // look as the large tablet one (design: 14px inset on an 84px cap).
    final ix = s.width * .17;
    final ribTop = s.height * .14;
    final ribGap = s.height * .08;
    for (var zone = 0; zone < 2; zone++) {
      final top = zone == 0 ? ribTop : s.height - ribTop - 2 * ribGap - 3;
      for (var row = 0; row < 3; row++) {
        mixerBox(
          c,
          Rect.fromLTWH(ix, top + row * ribGap, s.width - 2 * ix, 2),
          grip,
          radius: 1,
        );
        mixerBox(
          c,
          Rect.fromLTWH(ix, top + row * ribGap + 2, s.width - 2 * ix, 1),
          gripLight,
          radius: 1,
        );
      }
    }
    final lineH = (s.height * .06).clamp(3.0, 6.0);
    mixerBox(
      c,
      Rect.fromLTWH(ix, s.height / 2 - lineH / 2, s.width - 2 * ix, lineH),
      pale ? palette.onKeyPale : palette.faderAccent,
      radius: 3,
    );
  }

  @override
  bool shouldRepaint(_CapPainter old) =>
      old.palette != palette || old.pale != pale;
}
