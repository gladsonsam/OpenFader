import 'dart:async';

import 'package:flutter/services.dart' show HardwareKeyboard;
import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/gestures.dart';
import 'package:flutter/semantics.dart' show CustomSemanticsAction;

import '../../core/haptics.dart';
import '../../core/steps.dart';
import '../../ui/console.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../core/fader_law.dart' show FaderLaw;
import '../controller.dart';
import '../../u4law.dart';
import '../design.dart';
import 'meter.dart';
import 'not_live.dart';

/// A direct-send tile uses the provider's physical travel. Its adjustments
/// are exact adjacent settings, distinct from pointer drag updates.
typedef NativeFaderTrack = ({
  /// Null for a track with [FaderMarks] of its own.
  FaderLaw? law,
  String value,
  String? higher,
  String? lower,
  ValueChanged<bool> adjust,
  String Function(double) describe,
});

/// The scale of a track that is not a level. Equal scales compare equal.
abstract class FaderMarks {
  const FaderMarks();

  /// Places from 0 to 1 with their numbers, at least [spacing] apart.
  Iterable<(double, String)> at(double travel, double spacing);
}

/// Each cap owns its first pointer until release, independently of other caps.
/// Global pointer displacement keeps travel stable while the cap itself moves.
/// Holding the cap still starts a fine gesture when [beginFine] is given.
class MixerFader extends StatefulWidget {
  final MixerChannel channel;
  final bool shared;
  final bool compact;
  final bool showMeter;
  final bool showScale;
  final bool framed;
  final ValueChanged<double> onPosition;
  final ValueChanged<double> Function()? beginPositionEdit;
  final VoidCallback onSelect;

  /// Live level; defaults to the channel snapshot.
  final ValueListenable<double>? level;
  final bool Function()? canUnity;
  final VoidCallback? onUnity;
  final VoidCallback? onTouch;

  /// True only for a normal lift of the pointer that began this gesture.
  final ValueChanged<bool>? onTouchEnd;
  final void Function(int pointer, bool held)? onHeldChanged;
  final NativeFaderTrack? nativeTrack;
  final FineFaderMove? Function(double initial)? beginFine;

  /// What the track sets, as it is spoken.
  final String noun;
  final FaderMarks? marks;

  /// A thin line along the track below the cap, for a track that does not set
  /// the level.
  final Color? line;

  /// At the top of the track and over the cap, without taking input.
  final Widget? sign;
  const MixerFader({
    super.key,
    required this.channel,
    this.shared = false,
    this.compact = false,
    this.showMeter = true,
    this.showScale = true,
    this.framed = true,
    required this.onPosition,
    this.beginPositionEdit,
    required this.onSelect,
    this.onTouch,
    this.onTouchEnd,
    this.onHeldChanged,
    this.level,
    this.canUnity,
    required this.onUnity,
    this.nativeTrack,
    this.beginFine,
    this.noun = 'level',
    this.marks,
    this.line,
    this.sign,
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
    widget.level?.addListener(_levelChanged);
  }

  static final _unity = MixerFaderScale.positionForDb(0);

  double get _level => widget.level?.value ?? widget.channel.fader;
  bool get _canUnity =>
      widget.onUnity != null && (widget.canUnity?.call() ?? true);
  double _positionOf(double level) =>
      widget.nativeTrack == null ? MixerFaderScale.fromEngine(level) : level;

  void _levelChanged() {
    // While held, the finger owns the cap. The toolbar still follows the
    // live note. Release rebuilds once with the latest confirmed/pending value.
    if (_held && _level.isFinite) {
      // A fine move sets the level itself; the cap follows it.
      if (_fine != null) _drag.value = _positionOf(_level);
      return;
    }
    setState(() {
      if (_held) _endHold();
    });
  }

  bool _steps = false;
  FineFaderMove? _fine;
  Timer? _fineTimer;
  final _contacts = <int>{};

  double? _pendingPosition;
  ValueChanged<double>? _positionWriter;
  bool _positionScheduled = false;
  int _positionGeneration = 0;
  Offset? _origin;
  Duration? _downAt;
  Offset? _lastPosition;
  double _start = 0;
  double _travel = 1;
  bool _moved = false;

  /// It left the place it was put down, so it is no tap.
  bool _strayed = false;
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
    _fineTimer?.cancel();
    _fineTimer = null;
    _fine = null;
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
    if (event.buttons != kPrimaryButton) return;
    // A reviewed native move belongs to one pointer for its whole lifetime.
    if (widget.nativeTrack != null &&
        _contacts.add(event.pointer) &&
        _contacts.length > 1) {
      if (_held) {
        widget.onTouchEnd?.call(false);
        setState(_endHold);
      }
      return;
    }
    if (_held) return;
    _positionWriter = widget.beginPositionEdit?.call() ?? widget.onPosition;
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
      _drag.value = _start = position;
      _moved = false;
      _strayed = false;
    });
    widget.onHeldChanged?.call(event.pointer, true);
    widget.onTouch?.call();
    if (widget.nativeTrack == null) widget.onSelect();
    if (widget.beginFine != null && _level.isFinite) {
      final level = _level;
      _fineTimer = Timer(kLongPressTimeout, () => _startFine(level));
    }
  }

  void _startFine(double level) {
    _fineTimer = null;
    if (!mounted || !_held || _moved) return;
    final move = widget.beginFine?.call(level);
    if (move == null) return;
    setState(() => _fine = move);
    widget.onSelect();
  }

  void _nudge(bool increase) {
    widget.beginFine
        ?.call(_level)
        ?.call(increase ? .01 : -.01, nudge: increase);
  }

  void _move(PointerMoveEvent event) {
    if (event.pointer != _pointer || _origin == null) return;
    final displacement = event.position - _origin!;
    final fine = _fine;
    if (fine == null && !_moved && !_strayed) {
      // A resting finger drifts a little. That is still a tap or a hold.
      final distance = displacement.distance;
      final slop = event.kind == PointerDeviceKind.mouse
          ? AppDesign.spaceXs
          : AppDesign.spaceSm;
      if (distance <= slop) return;
      _fineTimer?.cancel();
      _fineTimer = null;
      _strayed = true;
      // The cap follows from here on, without a leap over that drift.
      _lastPosition = _origin! + displacement * (slop / distance);
    }
    final delta = event.position - (_lastPosition ?? event.position);
    if (fine != null) {
      _lastPosition = event.position;
      if (fine(-delta.dy / _travel) == null) setState(_endHold);
      return;
    }
    _lastPosition = event.position;
    // A finger that leaves sideways was not meant for the level. It moves the
    // level only once it goes up or down further than it went aside.
    if (!_moved && displacement.dx.abs() > displacement.dy.abs()) return;
    if (!_moved && widget.nativeTrack != null) setState(() => _steps = false);
    _moved = true;
    // Clamp each movement, so reversing at an end stop responds immediately
    // rather than requiring the finger to undo an off-track overshoot.
    final next = (_drag.value - delta.dy / _travel).clamp(0.0, 1.0);
    if (next == _drag.value) return;
    if (widget.nativeTrack == null &&
        (_drag.value < _unity) != (next < _unity)) {
      hapticTick();
    }
    _drag.value = next;
    _queuePosition(next);
  }

  void _up(PointerUpEvent event) {
    _contacts.remove(event.pointer);
    if (event.pointer != _pointer) return;
    final tap =
        !_moved &&
        !_strayed &&
        _fine == null &&
        _downAt != null &&
        event.timeStamp - _downAt! <= kDoubleTapTimeout;
    if (tap && widget.nativeTrack != null) _steps = !_steps;
    final unity = tap && _secondTap && _canUnity ? widget.onUnity : null;
    if (tap && !_secondTap) {
      _lastTapUp = event.timeStamp;
      _lastTapPosition = event.position;
    }
    // Release can precede the frame callback: send the final sample before
    // dropping the local cap or applying a deliberate double-tap unity reset.
    _flushPosition();
    setState(_endHold);
    widget.onTouchEnd?.call(true);
    if (unity != null) {
      hapticTick();
      unity();
    }
  }

  void _cancel(PointerCancelEvent event) {
    _contacts.remove(event.pointer);
    if (event.pointer != _pointer) return;
    _lastTapUp = null;
    _lastTapPosition = null;
    // Taken by the system right away, as for a swipe from the edge of the
    // screen: the level goes back. A longer ride keeps what is heard.
    final early =
        _downAt != null && event.timeStamp - _downAt! < ConsoleDragArea.taken;
    if (early && widget.nativeTrack == null) {
      _pendingPosition = null;
      // The lowest place stands for more than one level.
      if ((_moved || _fine != null) && _start > 0) {
        _positionWriter?.call(_start);
      }
    }
    _flushPosition();
    setState(_endHold);
    widget.onTouchEnd?.call(false);
  }

  @override
  void didUpdateWidget(covariant MixerFader oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.level != oldWidget.level) {
      oldWidget.level?.removeListener(_levelChanged);
      widget.level?.addListener(_levelChanged);
    }
    if (widget.channel.key != oldWidget.channel.key ||
        widget.level != oldWidget.level ||
        !_level.isFinite) {
      // A bank/provider change cannot redirect an existing finger to a new strip.
      final oldNotify = oldWidget.onHeldChanged;
      final pointer = _pointer;
      _pointer = null;
      _fineTimer?.cancel();
      _fineTimer = null;
      _fine = null;
      _contacts.clear();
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
    widget.level?.removeListener(_levelChanged);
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
      final level = _level;
      final native = widget.nativeTrack;
      final palette = ConsolePalette.of(context);
      final fineEnabled = widget.beginFine != null && level.isFinite;
      final position = _held ? _drag.value : _positionOf(level);
      final label = native?.value ?? '${fmtDb(level)} dB';
      final canUnity = _canUnity;
      String? adjacent(bool up) {
        if (!level.isFinite) return null;
        if (native != null) return up ? native.higher : native.lower;
        return '${fmtDb(MixerFaderScale.toEngine(stepped(position, up ? .01 : -.01)))} dB';
      }

      void adjust(bool up) {
        if (native == null) {
          widget.onSelect();
          widget.onPosition(stepped(position, up ? .01 : -.01));
        } else if (_contacts.isEmpty) {
          native.adjust(up);
        }
      }

      final y = geometry.top + (1 - position) * geometry.travel;
      final capEdge = geometry.capHeight / 2 + geometry.touchPad;
      final above = y - capEdge;
      final below = box.maxHeight - y - capEdge;
      // Keep both step targets off the cap, including in a short tile.
      final stackSteps = math.max(above, below) >= AppDesign.touchTarget * 2;
      final splitSteps = math.min(above, below) >= AppDesign.touchTarget;
      final track = ConsoleFocus(axis: Axis.vertical, onTap: level.isFinite && native == null ? widget.onSelect : null, onStep: !level.isFinite ? null : (up) { if (adjacent(up) == null) return; if (HardwareKeyboard.instance.isShiftPressed && fineEnabled && native == null) { _nudge(up); } else { adjust(up); } }, child: Semantics(
        label: widget.shared
            ? '${ch.name}, linked level ${ch.number}'
            : '${ch.name} ${widget.noun}',
        value: label,
        hint: native != null ? 'Tap for single steps' : null,
        customSemanticsActions: native != null
            ? null
            : {
                if (fineEnabled) ...{
                  const CustomSemanticsAction(label: 'Fine increase'): () =>
                      _nudge(true),
                  const CustomSemanticsAction(label: 'Fine decrease'): () =>
                      _nudge(false),
                },
                if (canUnity)
                  const CustomSemanticsAction(label: 'Set to unity'): () {
                    if (_canUnity) widget.onUnity?.call();
                  },
              },
        increasedValue: adjacent(true),
        decreasedValue: adjacent(false),
        slider: level.isFinite,
        onTap: level.isFinite && native == null ? widget.onSelect : null,
        onIncrease: adjacent(true) == null ? null : () => adjust(true),
        onDecrease: adjacent(false) == null ? null : () => adjust(false),
        child: Container(
          decoration: widget.framed ? MixerPanel.surface(palette) : null,
          foregroundDecoration: widget.framed
              ? MixerPanel.outline(palette, selected: ch.selected || _held)
              : null,
          // A tap beside the cap selects. The cap takes its own touches, and a
          // swipe goes to what scrolls.
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: true,
            onTap: level.isFinite && native == null ? widget.onSelect : null,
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
                        native?.law,
                        widget.marks,
                      ),
                    ),
                  ),
                ),
                if (widget.line case final line? when level.isFinite)
                  Positioned(
                    left: geometry.x - AppDesign.spaceXs / 4,
                    top: geometry.top,
                    width: AppDesign.spaceXs / 2,
                    height: geometry.travel,
                    child: IgnorePointer(
                      child: CustomPaint(
                        painter: _TrackLinePainter(
                          line,
                          _held ? _drag : AlwaysStoppedAnimation(position),
                        ),
                      ),
                    ),
                  ),
                Positioned(
                  left: geometry.meterLeft,
                  top: geometry.top - MixerMeter.scaleInset,
                  width:
                      box.maxWidth * (widget.compact ? 20 / 96.2 : 36 / 178.2),
                  bottom: geometry.bottom,
                  child: widget.showMeter && ch.metered
                      ? MixerMeter(
                          level: ch.meter,
                          stereo: ch.master,
                          clip: geometry.clip,
                        )
                      : const SizedBox.shrink(),
                ),
                if (_fine != null || native != null && _held)
                  Positioned(
                    top: position < .5 ? AppDesign.spaceSm : null,
                    bottom: position >= .5 ? AppDesign.spaceSm : null,
                    left: AppDesign.spaceXs,
                    right: AppDesign.spaceXs,
                    child: IgnorePointer(
                      child: ExcludeSemantics(
                        child: FittedBox(
                          fit: BoxFit.scaleDown,
                          child: DecoratedBox(
                            decoration: BoxDecoration(
                              color: palette.accentFill,
                              borderRadius: AppDesign.radius,
                            ),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: AppDesign.spaceXs,
                                vertical: 3,
                              ),
                              child: ValueListenableBuilder<double>(
                                valueListenable: _drag,
                                builder: (context, drag, _) => Text(
                                  native?.describe(drag) ??
                                      'Fine  ${fmtDb(_level)} dB',
                                  style: AppDesign.type(
                                    AppDesign.caption,
                                    color: palette.onAccent,
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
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
                        message: native != null
                            ? label
                            : !canUnity
                            ? '$label, unity reset requires an unmuted level within 12 dB of 0'
                            : '$label, double-tap for unity',
                        excludeFromSemantics: true,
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
                              // Enlarge only while held; selection keeps only
                              // its outline.
                              child: TweenAnimationBuilder<double>(
                                tween: Tween(end: _held ? 1 : 0),
                                duration:
                                    MediaQuery.disableAnimationsOf(context)
                                    ? Duration.zero
                                    : const Duration(milliseconds: 40),
                                curve: Curves.easeOutCubic,
                                builder: (_, held, cap) =>
                                    ValueListenableBuilder<double>(
                                      valueListenable: _drag,
                                      builder: (_, drag, cap) =>
                                          Transform.scale(
                                            scale:
                                                1 +
                                                held *
                                                    (geometry.heldScaleAt(
                                                          _held
                                                              ? drag
                                                              : position,
                                                        ) -
                                                        1),
                                            child: cap,
                                          ),
                                      child: cap,
                                    ),
                                child: RepaintBoundary(
                                  child: CustomPaint(
                                    painter: MixerCapPainter(
                                      palette: ConsolePalette.of(context),
                                      pale: ch.master,
                                      live: !NotLive.of(context),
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
                // The level of a fine move takes this place.
                if (widget.sign case final sign?
                    when _fine == null || position >= .5)
                  Positioned(
                    top: AppDesign.spaceSm,
                    left: AppDesign.spaceXs,
                    right: AppDesign.spaceXs,
                    child: IgnorePointer(child: sign),
                  ),
                if (native != null &&
                    _steps &&
                    !_held &&
                    (stackSteps || splitSteps))
                  for (final up in [true, false])
                    Positioned(
                      top: stackSteps
                          ? above >= below
                                ? (up ? 2 : AppDesign.touchTarget + 2)
                                : null
                          : up
                          ? 2
                          : null,
                      bottom: stackSteps
                          ? above < below
                                ? (up ? AppDesign.touchTarget + 2 : 2)
                                : null
                          : up
                          ? null
                          : 2,
                      left: 0,
                      right: 0,
                      child: Center(
                        child: SizedBox.square(
                          dimension: AppDesign.touchTarget,
                          child: ConsoleIconButton(
                            label: '${up ? 'Raise' : 'Lower'} ${ch.name}',
                            onPressed: adjacent(up) == null
                                ? null
                                : () => adjust(up),
                            child: Container(
                              width: AppDesign.touchTarget - 10,
                              height: AppDesign.touchTarget - 10,
                              decoration: BoxDecoration(
                                color: palette.control,
                                border: Border.all(color: palette.line),
                                borderRadius: AppDesign.radius,
                              ),
                              child: Icon(
                                up ? Icons.add : Icons.remove,
                                size: AppDesign.sectionTitle,
                                color: adjacent(up) != null
                                    ? palette.text
                                    : palette.mutedText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
              ],
            ),
          ),),
        ),
      ),);
      if (native == null) return track;
      return TapRegion(
        enabled: _steps,
        onTapOutside: (_) => setState(() => _steps = false),
        child: track,
      );
    },
  );
}

/// Tells a musician that nothing comes from the channel, where their own Mute
/// key does not show it: it is muted on the mixer or by a group.
class _MutedSign extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  final int ready;
  const _MutedSign(this.controller, this.channel, this.ready);

  @override
  Widget build(BuildContext context) {
    final index = channel.channel, store = controller.store;
    final own = controller.muteNoteOf(index, channel.master);
    final group = store.controlGroupNoteOf(channel.master ? -1 : index ?? -1);
    // The key mutes the send, if the mix has mutes of its own.
    final muted =
        !channel.master &&
            index != null &&
            store.sendsOnFaders &&
            store.surfaceMuteOffered(index)
        ? store.channelMuteOf(index)
        : null;
    return ListenableBuilder(
      listenable: Listenable.merge([own, group, muted]),
      builder: (context, _) {
        final by = group.value.mutedBy;
        if (by == null &&
            muted?.value != true &&
            (ready & 2 != 0 || !own.value)) {
          return const SizedBox.shrink();
        }
        final palette = ConsolePalette.of(context);
        return Semantics(
          container: true,
          label: by ?? '${channel.name} is muted',
          excludeSemantics: true,
          child: Center(
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: palette.mute,
                borderRadius: AppDesign.radius,
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceXs,
                  vertical: AppDesign.spaceXs / 2,
                ),
                child: Text(
                  'Muted',
                  maxLines: 1,
                  style: AppDesign.type(
                    AppDesign.caption,
                    color: palette.onDanger,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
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

  /// Whether the fader draws its own surface, not the strip around it.
  final bool framed;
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
    this.framed = true,
    this.onControlFocus,
  });

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    final chIndex = ch.channel;
    final isMaster = ch.master;
    final layer = controller.stripLayer;
    final faderScope = controller.faderScope(ch);
    final members = controller.linkedMembers(ch);
    bool current() =>
        controller.onStripLayer(layer) && personalMixValid?.call() != false;
    final enabled = ready & 1 != 0 && faderScope != null;
    // A level that was read stays in view while it cannot be moved.
    final shown = enabled || ready & 16 != 0;
    final locked = enabled
        ? null
        : controller.store.faderLockedReason(isMaster ? -1 : chIndex ?? -1);
    return ListenableBuilder(
      listenable: controller.muteNoteOf(chIndex, isMaster),
      builder: (context, _) {
        return Stack(
          children: [
            ExcludeSemantics(
              excluding: !enabled,
              child: ExcludeFocus(excluding: !enabled, child: IgnorePointer(
                ignoring: !enabled,
                child: Opacity(
                  opacity: enabled
                      ? 1
                      : !shown
                      ? 0
                      : locked == null && !NotLive.of(context)
                      ? AppDesign.lastKnownOpacity
                      : 1,
                  child: ValueListenableBuilder(
                    valueListenable: controller.store.controlGroupNoteOf(
                      isMaster ? -1 : chIndex ?? -1,
                    ),
                    builder: (context, group, _) => Tooltip(
                      message: group.detail,
                      child: MixerFader(
                        key: ValueKey((faderScope, ready & 1)),
                        channel: ch,
                        shared: members.isNotEmpty,
                        level: controller.faderNoteOf(chIndex, isMaster),
                        sign: personalMixValid == null
                            ? null
                            : _MutedSign(controller, ch, ready),
                        compact: compact,
                        showMeter: showMeter,
                        showScale: showScale,
                        framed: framed,
                        beginFine:
                            faderScope == null
                            ? null
                            : (initial) {
                                if (!current()) return null;
                                final move = controller.beginFineFader(
                                  ch,
                                  faderScope,
                                  initial,
                                );
                                return move == null
                                    ? null
                                    : (travel, {nudge}) => current()
                                          ? move(travel, nudge: nudge)
                                          : null;
                              },
                        beginPositionEdit: () {
                          final write = controller.beginPositionEdit(ch);
                          return (value) {
                            if (current()) write(value);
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
                          if (current()) {
                            controller.setPosition(
                              ch,
                              v,
                              scope: faderScope,
                              selectChannel: false,
                            );
                          }
                        },
                        onSelect: () {
                          if (!current()) return;
                          onControlFocus?.call(MixerReadoutControl.volume);
                          if (personalMixValid == null) {
                            controller.selectFader(ch);
                          } else {
                            controller.selectMonitorSource(ch);
                          }
                        },
                        canUnity: () =>
                            personalMixValid == null && controller.canUnity(ch),
                        onUnity: () {
                          if (!current()) return;
                          onControlFocus?.call(MixerReadoutControl.volume);
                          controller.unity(ch, scope: faderScope);
                        },
                      ),
                    ),
                  ),
                ),
              )),
            ),
            if (!enabled)
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                excludeFromSemantics: true,
                onTap: locked == null
                    ? null
                    : () => showConsoleNotice(
                        context,
                        ConsoleNotice.noAccess('The level of ${ch.name}'),
                      ),
                child: shown && locked != null
                    ? ValueListenableBuilder(
                        valueListenable: controller.faderNoteOf(
                          chIndex,
                          isMaster,
                        ),
                        builder: (context, level, _) => Semantics(
                          label: '${ch.name} level, locked',
                          value: '${fmtDb(level)} dB',
                          child: const SizedBox.expand(),
                        ),
                      )
                    : Center(
                        child: Text(
                          shown || locked != null ? '' : '-',
                          textAlign: TextAlign.center,
                          semanticsLabel: locked == null
                              ? null
                              : '${ch.name} $locked',
                          style: AppDesign.type(
                            AppDesign.body,
                            color: ConsolePalette.of(context).mutedText,
                          ),
                        ),
                      ),
              ),
          ],
        );
      },
    );
  }
}

/// The surface a fader sits on, alone or with the keys of its strip.
abstract final class MixerPanel {
  static const corner = Radius.circular(AppDesign.spaceMd);

  static BoxDecoration surface(
    ConsolePalette palette, {
    bool master = false,
  }) => BoxDecoration(
    color: master ? palette.masterWell : palette.well,
    borderRadius: const BorderRadius.all(corner),
  );

  static BoxDecoration outline(
    ConsolePalette palette, {
    required bool selected,
  }) => BoxDecoration(
    borderRadius: const BorderRadius.all(corner),
    border: Border.all(
      color: selected ? palette.selectedLine : palette.panelLine,
      width: selected ? palette.selectedWidth : 1,
    ),
  );
}

/// Around a row that is a section of the strip's panel. It needs no surface or
/// outline of its own.
class PanelSection extends InheritedWidget {
  const PanelSection({super.key, required super.child});

  static bool of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<PanelSection>() != null;

  @override
  bool updateShouldNotify(PanelSection oldWidget) => false;
}

class _FaderGeometry {
  final Size size;
  final bool compact;
  final bool largeTargets;
  const _FaderGeometry(this.size, this.compact, this.largeTargets);

  /// Distance from the well edge to the cap centre at the first/last dB. The
  /// resting cap reaches almost to the edge there; see [heldScaleAt].
  double get bottom => capHeight / 2 + AppDesign.spaceXs / 2;
  double get top => math.max(bottom, MixerMeter.scaleInset);

  /// Enlargement of a held cap. It grows with the distance from an end, so it
  /// covers neither the well edge nor the clip light and always marks its level.
  double heldScaleAt(double position) {
    final room = math.min(
      (1 - position) * travel + top - clipBottom,
      position * travel + bottom,
    );
    return ((room - AppDesign.spaceXs / 2) * 2 / capHeight).clamp(
      1.0,
      compact ? 1.5 : 1.55,
    );
  }

  double get clipBottom =>
      top - MixerMeter.scaleInset + MixerMeter.clipHeight;

  /// Room for the clip light, from the left of the meter: beside the cap at the
  /// top of its travel.
  (double, double) get clip => (
    AppDesign.spaceXs - meterLeft,
    x - capWidth / 2 - AppDesign.spaceXs / 2 - meterLeft,
  );
  double get meterLeft => size.width * (compact ? 22 / 96.2 : 45 / 178.2);
  double get travel => math.max(1, size.height - top - bottom);
  double get x => math.min(
    size.width * (compact ? 57 / 96.2 : 101 / 178.2),
    scaleX - slotWidth / 2 - AppDesign.spaceXs / 2,
  );
  static const slotWidth = 6.0;

  /// Left edge of the scale numbers. A narrow strip moves them, and the slot
  /// with them, so that the widest number stays inside the well.
  double get scaleX => math.min(
    size.width * (compact ? 66 / 96.2 : 127 / 178.2),
    size.width - scaleLabelWidth - AppDesign.spaceXs,
  );
  static const scaleLabelWidth = AppDesign.minorText * 1.7;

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
  final FaderLaw? native;
  final FaderMarks? marks;
  const _ScalePainter(
    this.palette,
    this.g,
    this.showScale,
    this.native,
    this.marks,
  );
  double _position(double db) {
    final law = native;
    if (law == null) return MixerFaderScale.positionForDb(db);
    return db.isFinite ? law.fromDb(db) : 0.0;
  }

  @override
  void paint(Canvas c, Size s) {
    mixerBox(
      c,
      Rect.fromLTWH(
        g.x - _FaderGeometry.slotWidth / 2,
        g.top - 3,
        _FaderGeometry.slotWidth,
        g.travel + 6,
      ),
      palette.faderSlot,
      radius: 3,
      border: palette.faderSlotBorder,
    );
    if (!showScale) return;
    const fontSize = AppDesign.minorText;
    if (marks case final marks?) {
      for (final (at, label) in marks.at(
        g.travel,
        fontSize + AppDesign.spaceMd,
      )) {
        mixerText(
          c,
          label,
          Offset(g.scaleX, g.top + (1 - at) * g.travel - fontSize * .575),
          fontSize,
          color: palette.scaleTick,
          weight: palette.weight(FontWeight.w400),
        );
      }
      return;
    }
    final unity = g.top + (1 - _position(0)) * g.travel;
    final floor = g.top + g.travel;
    var lastY = double.negativeInfinity;
    for (final mark in MixerFaderScale.marks) {
      final law = native;
      if (law != null &&
          mark.$1.isFinite &&
          (mark.$1 <= law.floorDb || mark.$1 > law.topDb)) {
        continue;
      }
      // Silence shares the meter floor and minimum cap position.
      final y = g.top + (1 - _position(mark.$1)) * g.travel;
      final x = g.scaleX;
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
          weight: palette.weight(FontWeight.w400),
        );
      } else {
        final sign = mark.$1 > 0 ? '+' : '−';
        mixerText(
          c,
          '$sign$label',
          Offset(x, labelTop),
          fontSize,
          color: palette.scaleTick,
          weight: palette.weight(FontWeight.w400),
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
      old.showScale != showScale ||
      old.native != native ||
      old.marks != marks;
}

class _TrackLinePainter extends CustomPainter {
  final Color color;
  final ValueListenable<double> position;
  _TrackLinePainter(this.color, this.position) : super(repaint: position);

  @override
  void paint(Canvas c, Size s) => c.drawRect(
    Rect.fromLTRB(0, (1 - position.value) * s.height, s.width, s.height),
    Paint()..color = color,
  );

  @override
  bool shouldRepaint(_TrackLinePainter old) =>
      old.color != color || old.position != position;
}

class MixerCapPainter extends CustomPainter {
  final ConsolePalette palette;

  /// Master cap: pale neutral body with dark grip and line.
  final bool pale;

  /// Without the bright line of a cap that moves the mixer.
  final bool live;
  const MixerCapPainter({
    required this.palette,
    this.pale = false,
    this.live = true,
  });
  @override
  void paint(Canvas c, Size s) {
    final corner = math.min(AppDesign.actionRadius, s.width * .18);
    c.drawRRect(
      RRect.fromRectAndRadius(
        (Offset.zero & s).translate(0, 2).inflate(1),
        Radius.circular(corner),
      ),
      Paint()
        ..color = palette.capShadow
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 2),
    );
    final grip = pale ? palette.panGrip : palette.capGrip;
    final gripLight = pale ? palette.keyHighlight : palette.capGripLight;
    // Ribbed grip zones frame the position line.
    mixerBox(
      c,
      Offset.zero & s,
      pale ? palette.keyPale : palette.cap,
      radius: corner,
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
    if (!live) return;
    final lineH = (s.height * .06).clamp(3.0, 6.0);
    mixerBox(
      c,
      Rect.fromLTWH(ix, s.height / 2 - lineH / 2, s.width - 2 * ix, lineH),
      pale ? palette.onKeyPale : palette.faderAccent,
      radius: 3,
    );
  }

  @override
  bool shouldRepaint(MixerCapPainter old) =>
      old.palette != palette || old.pale != pale || old.live != live;
}
