import '../../palette.dart';
import '../../ui/density.dart';
import 'dart:math' as math;
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import '../../u4law.dart';
import '../design.dart';
import 'meter.dart';
import '../../design.dart';

/// Cap-only vertical gestures coexist with horizontal channel scrolling.
/// Travel is in local logical points, with a stable start value per gesture.
class MixerFader extends StatefulWidget {
  final MixerChannel channel;
  final bool compact;
  final bool showMeter;
  final ValueChanged<double> onPosition;
  final VoidCallback onSelect;
  final VoidCallback? onUnity;
  final VoidCallback? onTouch;
  const MixerFader(
      {super.key,
      required this.channel,
      this.compact = false,
      this.showMeter = true,
      required this.onPosition,
      required this.onSelect,
      this.onTouch,
      required this.onUnity});
  @override
  State<MixerFader> createState() => _MixerFaderState();
}

class _MixerFaderState extends State<MixerFader> {
  double? _drag;
  bool _held = false;

  void _release() => setState(() {
        _held = false;
        _drag = null;
      });
  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, box) {
        final ch = widget.channel;
        final geometry = _FaderGeometry(
            box.biggest, widget.compact, ConsoleDensity.of(context).largeTargets);
        final position = _drag ?? MixerFaderScale.fromEngine(ch.fader);
        final y = geometry.top + (1 - position) * geometry.travel;
        // Enlarge only while held; selection keeps only its outline.
        final scale = _held ? geometry.heldScale : 1.0;
        return Semantics(
            label: '${ch.name} level',
            value: ch.levelLabel,
            hint: widget.onUnity == null
                ? null
                : 'Double-tap fader cap for unity',
            increasedValue: !ch.fader.isFinite
                ? null
                : '${fmtDb(MixerFaderScale.toEngine(position + .01))} dB',
            decreasedValue: !ch.fader.isFinite
                ? null
                : '${fmtDb(MixerFaderScale.toEngine(position - .01))} dB',
            slider: ch.fader.isFinite,
            onIncrease: ch.fader.isFinite
                ? () => widget.onPosition(position + .01)
                : null,
            onDecrease: ch.fader.isFinite
                ? () => widget.onPosition(position - .01)
                : null,
            child: Container(
                decoration: BoxDecoration(
                    color: ConsolePalette.of(context).well,
                    borderRadius: BorderRadius.circular(12)),
                foregroundDecoration: BoxDecoration(
                    borderRadius: BorderRadius.circular(12),
                    border: Border.all(
                        color: ch.selected
                            ? ConsolePalette.of(context).selectedLine
                            : ConsolePalette.of(context).line,
                        width: ch.selected ? 1.5 : 1)),
                child: Stack(clipBehavior: Clip.none, children: [
                  Positioned.fill(
                      child: CustomPaint(
                          painter: _ScalePainter(ConsolePalette.of(context),
                              geometry, ch.number, widget.showMeter))),
                  Positioned(
                      left: box.maxWidth *
                          (widget.compact ? 22 / 96.2 : 45 / 178.2),
                      top: geometry.top - MixerMeter.scaleInset,
                      width: box.maxWidth *
                          (widget.compact ? 20 / 96.2 : 36 / 178.2),
                      bottom: _FaderGeometry.meterBottom,
                      child: widget.showMeter
                          ? MixerMeter(
                              level: ch.meter,
                              stereo: ch.master,
                              extraTailHeight:
                                  geometry.bottom - _FaderGeometry.meterBottom)
                          : const SizedBox.shrink()),
                  if (ch.fader.isFinite)
                    Positioned(
                        left: geometry.x -
                            geometry.capWidth / 2 -
                            geometry.touchPad,
                        top: y - geometry.capHeight / 2 - geometry.touchPad,
                        width: geometry.capWidth + geometry.touchPad * 2,
                        height: geometry.capHeight + geometry.touchPad * 2,
                        child: Tooltip(
                            message: widget.onUnity == null
                                ? '${ch.levelLabel} · unity reset requires an unmuted level within 12 dB of 0'
                                : '${ch.levelLabel} · double-tap for unity',
                            triggerMode: TooltipTriggerMode.manual,
                            child: Listener(
                                onPointerDown: (_) {
                                  widget.onTouch?.call();
                                  setState(() => _held = true);
                                },
                                onPointerUp: (_) => _release(),
                                onPointerCancel: (_) => _release(),
                                child: GestureDetector(
                                    behavior: HitTestBehavior.opaque,
                                    onTapCancel: () {
                                      if (_drag == null) _release();
                                    },
                                    onTap: widget.onSelect,
                                    onDoubleTap: widget.onUnity,
                                    onVerticalDragStart: (_) {
                                      setState(() {
                                        _held = true;
                                        _drag = position;
                                      });
                                      widget.onSelect();
                                    },
                                    onVerticalDragUpdate: (d) {
                                      final next = ((_drag ?? position) -
                                              d.delta.dy / geometry.travel)
                                          .clamp(0.0, 1.0);
                                      setState(() => _drag = next);
                                      widget.onPosition(next);
                                    },
                                    onVerticalDragEnd: (_) => _release(),
                                    onVerticalDragCancel: _release,
                                    child: Padding(
                                        padding:
                                            EdgeInsets.all(geometry.touchPad),
                                        child: AnimatedScale(
                                            scale: scale,
                                            duration:
                                                MediaQuery.disableAnimationsOf(
                                                        context)
                                                    ? Duration.zero
                                                    : const Duration(
                                                        milliseconds: 40),
                                            curve: Curves.easeOutCubic,
                                            child: CustomPaint(
                                                painter: _CapPainter(
                                                    palette: ConsolePalette.of(
                                                        context),
                                                    pale: ch.master)))))))),
                ])));
      });
}

/// Strip-level fader cell. It owns the per-strip fader and mute notifiers and
/// the snapshot copy that carries the live fader position, so a drag wakes
/// this cell only. Readiness, unity and provider gating stay on the controller.
class MixerFaderCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final int ready;
  final bool compact;
  final bool showMeter;
  final ValueChanged<MixerReadoutControl>? onControlFocus;
  const MixerFaderCell(
      {super.key,
      required this.channel,
      required this.controller,
      required this.ready,
      this.compact = false,
      this.showMeter = true,
      this.onControlFocus});

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    final chIndex = ch.channel;
    final isMaster = ch.master;
    return ListenableBuilder(
        listenable: Listenable.merge([
          controller.faderNoteOf(chIndex, isMaster),
          controller.muteNoteOf(chIndex, isMaster),
        ]),
        builder: (context, _) {
          final fader = controller.faderNoteOf(chIndex, isMaster).value;
          return Stack(children: [
            ExcludeSemantics(
                excluding: ready & 1 == 0,
                child: IgnorePointer(
                    ignoring: ready & 1 == 0,
                    child: Opacity(
                        opacity: ready & 1 != 0 ? 1 : 0,
                        child: ValueListenableBuilder<String>(
                            valueListenable: controller.store
                                .controlGroupNoteOf(chIndex ?? -1),
                            builder: (context, group, _) => Tooltip(
                                message: group,
                                child: MixerFader(
                                    channel: _withFader(ch, fader),
                                    compact: compact,
                                    showMeter: showMeter,
                                    onTouch: () => onControlFocus
                                        ?.call(MixerReadoutControl.volume),
                                    onPosition: (v) {
                                      onControlFocus?.call(
                                          MixerReadoutControl.volume);
                                      controller.setPosition(ch, v);
                                    },
                                    onSelect: () {
                                      onControlFocus?.call(
                                          MixerReadoutControl.volume);
                                      controller.select(ch);
                                    },
                                    onUnity: controller.canUnity(ch)
                                        ? () {
                                            onControlFocus?.call(
                                                MixerReadoutControl.volume);
                                            controller.unity(ch);
                                          }
                                        : null)))))),
            if (ready & 1 == 0)
              Center(
                  child: Text('-',
                      style: AppDesign.type(AppDesign.body,
                          color: ConsolePalette.of(context).mutedText))),
          ]);
        });
  }

  /// Snapshot copy carrying the live fader value for [MixerFader] (level
  /// label + cap position). Identity/selection/meter stay from the snapshot.
  static MixerChannel _withFader(MixerChannel ch, double fader) => MixerChannel(
      key: ch.key,
      name: ch.name,
      number: ch.number,
      channel: ch.channel,
      artwork: ch.artwork,
      colorChoice: ch.colorChoice,
      icon: ch.icon,
      fader: fader,
      pan: ch.pan,
      muted: ch.muted,
      solo: ch.solo,
      selected: ch.selected,
      master: ch.master,
      meter: ch.meter,
      params: ch.params,
      eqPreview: ch.eqPreview,
      eqBands: ch.eqBands);
}

class _FaderGeometry {
  static const meterBottom = AppDesign.spaceSm;
  final Size size;
  final bool compact;
  final bool largeTargets;
  const _FaderGeometry(this.size, this.compact, this.largeTargets);

  /// Held enlargement. The end clearance reserves the scaled cap, not just the
  /// resting one, so the feedback stays inside the well at both limits.
  double get heldScale => compact ? 1.25 : 1.4;

  /// Distance from the well edge to the cap centre at the first/last dB.
  /// Reserve the held cap, not the resting cap plus a row gap: that extra gap
  /// was dead space above and below the scale on short strips.
  double get endClearance => math.max(
      capHeight * heldScale / 2 + AppDesign.spaceXs, capHeight / 2 + touchPad);

  double get top =>
      math.max(endClearance, MixerMeter.scaleInset + AppDesign.spaceXs);
  double get bottom => endClearance;
  double get travel => math.max(1, size.height - top - bottom);
  double get x => size.width * (compact ? 57 / 96.2 : 101 / 178.2);

  /// Painted cap size. Width alone made the cap oversized on wide-but-short
  /// cells and its clearance ate most of the travel. Cap the paint by the cell
  /// height too; the touch padding still supplies the full target.
  double get capWidth {
    final paintedWidth = size.width *
        (compact ? 54 / 96.2 : 84 / 178.2) *
        (!compact && largeTargets ? 1.08 : 1);
    final paintedHeight = size.height * .14;
    return math.min(
        math.max(34, paintedWidth), math.max(34, paintedHeight));
  }

  double get capHeight => capWidth + AppDesign.spaceXs;

  double get touchPad => largeTargets ? 10 : 6;
}

class _ScalePainter extends CustomPainter {
  final ConsolePalette palette;
  final _FaderGeometry g;
  final String number;
  final bool showMeter;
  const _ScalePainter(this.palette, this.g, this.number, this.showMeter);
  @override
  void paint(Canvas c, Size s) {
    mixerBox(c, Rect.fromLTWH(g.x - 3, g.top - 3, 6, g.travel + 6),
        palette.faderSlot,
        radius: 3, border: palette.faderSlotBorder);
    for (final mark in MixerFaderScale.marks) {
      final y = showMeter && !mark.$1.isFinite
          ? s.height - _FaderGeometry.meterBottom
          : g.top + (1 - MixerFaderScale.positionForDb(mark.$1)) * g.travel;
      final x = s.width * (g.compact ? 66 / 96.2 : 127 / 178.2);
      final label = mark.$2;
      const fontSize = AppDesign.minorText;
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
              ..strokeWidth = math.max(.7, fontSize * .08));
        mixerText(c, label, Offset(x + fontSize * .6, labelTop), fontSize,
            color: palette.scaleTick);
      } else {
        final sign = mark.$1 > 0 ? '+' : '−';
        mixerText(c, '$sign$label', Offset(x, labelTop), fontSize,
            color: palette.scaleTick);
      }
    }
  }

  @override
  bool shouldRepaint(_ScalePainter old) =>
      old.palette != palette ||
      old.g.size != g.size ||
      old.g.compact != g.compact ||
      old.g.largeTargets != g.largeTargets ||
      old.showMeter != showMeter ||
      old.number != number;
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
    mixerBox(c, Offset.zero & s, pale ? palette.keyPale : palette.cap,
        radius: math.min(AppDesign.actionRadius, s.width * .18),
        border: pale ? palette.keyPaleEdge : palette.capBorder);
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
            grip,
            radius: 1);
        mixerBox(
            c,
            Rect.fromLTWH(ix, top + row * ribGap + 2, s.width - 2 * ix, 1),
            gripLight,
            radius: 1);
      }
    }
    final lineH = (s.height * .06).clamp(3.0, 6.0);
    mixerBox(
        c,
        Rect.fromLTWH(ix, s.height / 2 - lineH / 2, s.width - 2 * ix, lineH),
        pale ? palette.onKeyPale : palette.faderAccent,
        radius: 3);
  }

  @override
  bool shouldRepaint(_CapPainter old) =>
      old.palette != palette || old.pale != pale;
}
