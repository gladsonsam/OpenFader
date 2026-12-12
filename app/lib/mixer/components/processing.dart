import '../../palette.dart';

import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../strip_layout.dart';
import '../design.dart';
import '../demo.dart';
import '../../design.dart';

const _compactPhantomLabelSize = 8.0;

/// Strip-level processing preview, sized by the strip's available height.
class MixerProcessingCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final Set<StripPreview> previews;
  final bool showPhantom;
  final bool roomy;
  final double dynamicsExtraHeight;
  final VoidCallback onOpen;
  const MixerProcessingCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.previews,
    required this.showPhantom,
    required this.roomy,
    required this.dynamicsExtraHeight,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    final phantomLabelSize = roomy
        ? AppDesign.caption
        : _compactPhantomLabelSize;
    return previews.length == 1 && previews.contains(StripPreview.eq)
        ? MixerEqPreview(
            channel: channel,
            compact: true,
            showPhantom: showPhantom && controller.hasPhantomOf(channel),
            phantomLabelSize: phantomLabelSize,
            onOpen: onOpen,
          )
        : MixerProcessingRack(
            channel: channel,
            dynamicsExtraHeight: dynamicsExtraHeight,
            previews: previews,
            gainRange: controller.gainRangeOf(channel),
            showPhantom: showPhantom && controller.hasPhantomOf(channel),
            phantomLabelSize: phantomLabelSize,
            demo: controller.demo,
            onOpen: onOpen,
            onGain: (v) => controller.setGain(channel, v),
          );
  }
}

/// Processing preview owns its rendering and gain gesture. Tapping its EQ
/// opens the existing channel editor; hardware curves use actual parameters.
class MixerProcessingRack extends StatefulWidget {
  static const _inset = AppDesign.spaceXs;
  static const _gainHeight = 20.0;
  static const _dynamicsHeight = AppDesign.spaceLg;
  static const dynamicsMinHeight =
      AppDesign.touchTarget + _dynamicsHeight + 3 * _inset;
  static const fullMinHeight = dynamicsMinHeight + _gainHeight + _inset;

  final MixerChannel channel;
  final bool demo;
  static double minimumHeight(Set<StripPreview> parts) {
    if (parts.length <= 1) return AppDesign.touchTarget;
    if (!parts.contains(StripPreview.eq)) {
      return AppDesign.touchTarget + _dynamicsHeight + _inset;
    }
    return AppDesign.touchTarget +
        2 * _inset +
        (parts.contains(StripPreview.gain) ? _gainHeight + _inset : 0) +
        (parts.contains(StripPreview.dynamics) ? _dynamicsHeight + _inset : 0);
  }

  final Set<StripPreview> previews;
  bool get showGain => previews.contains(StripPreview.gain);
  bool get showEq => previews.contains(StripPreview.eq);
  bool get showDynamics => previews.contains(StripPreview.dynamics);
  final double dynamicsExtraHeight;
  final List<double>? gainRange;
  final bool showPhantom;
  final double phantomLabelSize;
  final VoidCallback onOpen;
  final ValueChanged<double> onGain;
  const MixerProcessingRack({
    super.key,
    required this.channel,
    required this.demo,
    required this.previews,
    required this.dynamicsExtraHeight,
    this.gainRange,
    this.showPhantom = false,
    required this.phantomLabelSize,
    required this.onOpen,
    required this.onGain,
  });
  @override
  State<MixerProcessingRack> createState() => _MixerProcessingRackState();
}

class _MixerProcessingRackState extends State<MixerProcessingRack> {
  double? _gainDrag;

  @override
  void didUpdateWidget(covariant MixerProcessingRack oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.channel.key != widget.channel.key ||
        widget.gainRange == null) {
      _gainDrag = null;
    }
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const insetY = MixerProcessingRack._inset;
      final gainHeight = !widget.showGain
          ? 0.0
          : widget.showEq
          ? MixerProcessingRack._gainHeight
          : widget.showDynamics
          ? (box.maxHeight - widget.dynamicsExtraHeight - 3 * insetY) / 2
          : box.maxHeight - 2 * insetY;
      final eqTop = widget.showGain ? insetY + gainHeight : 0.0;
      final dynamicsHeight = !widget.showDynamics
          ? 0.0
          : widget.showEq
          ? MixerProcessingRack._dynamicsHeight + widget.dynamicsExtraHeight
          : box.maxHeight -
                insetY -
                (widget.showGain ? eqTop + insetY : insetY);
      final dynamicsTop = box.maxHeight - insetY - dynamicsHeight;
      Widget place(
        double top,
        double height,
        Widget child, {
        double horizontalInset = AppDesign.spaceSm,
      }) => Positioned(
        left: horizontalInset,
        right: horizontalInset,
        top: top,
        height: height,
        child: child,
      );
      final palette = ConsolePalette.of(context);
      return Container(
        clipBehavior: Clip.antiAlias,
        decoration: BoxDecoration(
          color: palette.well,
          borderRadius: AppDesign.radius,
        ),
        foregroundDecoration: BoxDecoration(
          borderRadius: AppDesign.radius,
          border: Border.all(color: palette.line),
        ),
        child: Semantics(
          button: true,
          label: 'Open ${widget.channel.name} processing',
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: widget.onOpen,
            child: Stack(
              children: [
                if (widget.showEq)
                  place(
                    eqTop,
                    math.max(0, dynamicsTop - eqTop),
                    MixerEqPreview(
                      channel: widget.channel,
                      compact: !widget.showGain,
                      showPhantom: widget.showPhantom,
                      phantomLabelSize: widget.phantomLabelSize,
                      onOpen: widget.onOpen,
                    ),
                    horizontalInset: 0,
                  ),
                if (widget.showDynamics)
                  place(
                    dynamicsTop,
                    dynamicsHeight,
                    CustomPaint(
                      painter: _DynamicsPainter(
                        palette,
                        widget.channel.params,
                        widget.demo &&
                                !widget.channel.params.containsKey('gate_gr') &&
                                !widget.channel.params.containsKey('comp_gr')
                            ? mixerDemoStrips[widget.channel.artwork]
                                  .compression
                            : null,
                      ),
                    ),
                  ),
                if (widget.showGain)
                  place(
                    insetY,
                    gainHeight,
                    widget.channel.master || widget.gainRange == null
                        ? Center(
                            child: Text(
                              widget.channel.name.toUpperCase(),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: mixerType(
                                context,
                                AppDesign.caption,
                                color: palette.mutedText,
                                weight: FontWeight.w700,
                              ),
                            ),
                          )
                        : CustomPaint(
                            painter: _GainPainter(
                              palette,
                              widget.channel.params,
                              widget.demo,
                              widget.gainRange,
                              widget.showPhantom,
                              widget.phantomLabelSize,
                            ),
                          ),
                    horizontalInset: AppDesign.spaceXs,
                  ),
                // Gain has a full-height drag target even when its painted
                // track is compact. A tap still opens the channel editor.
                if (widget.showGain &&
                    !widget.channel.master &&
                    widget.gainRange != null &&
                    widget.channel.params['gain'] is num)
                  place(
                    0,
                    math.max(AppDesign.touchTarget, gainHeight + insetY),
                    Semantics(
                      container: true,
                      label: '${widget.channel.name} gain',
                      value: '${widget.channel.params['gain']} dB',
                      slider: true,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onHorizontalDragStart: (_) => _gainDrag =
                            (widget.channel.params['gain'] as num?)?.toDouble(),
                        onHorizontalDragUpdate: (d) {
                          final current = _gainDrag;
                          final range = widget.gainRange;
                          if (current == null || range == null) return;
                          final next =
                              (current +
                                      d.delta.dx /
                                          box.maxWidth *
                                          (range.last - range.first))
                                  .clamp(range.first, range.last);
                          _gainDrag = next;
                          widget.onGain(next);
                        },
                        onHorizontalDragEnd: (_) => _gainDrag = null,
                        onHorizontalDragCancel: () => _gainDrag = null,
                      ),
                    ),
                    horizontalInset: 0,
                  ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

/// Shared EQ entry point. The compact variant gives phones the same access to
/// channel processing without spending fader travel on gain/dynamics previews.
class MixerEqPreview extends StatelessWidget {
  final MixerChannel channel;
  final bool compact;
  final bool showPhantom;
  final double phantomLabelSize;
  final VoidCallback onOpen;
  const MixerEqPreview({
    super.key,
    required this.channel,
    required this.onOpen,
    this.compact = false,
    this.showPhantom = false,
    required this.phantomLabelSize,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: '${channel.name} EQ and processing',
    child: Tooltip(
      message: 'Open ${channel.name} processing',
      child: ClipRect(
        child: Stack(
          fit: StackFit.expand,
          children: [
            CustomPaint(
              painter: _EqPainter(
                ConsolePalette.of(context),
                channel.eqPreview,
                channel.eqBands,
              ),
            ),
            if (compact && showPhantom)
              Positioned(
                top: 3,
                right: 5,
                child: IgnorePointer(
                  child: ExcludeSemantics(
                    child: Text(
                      '48V',
                      style:
                          mixerType(
                            context,
                            phantomLabelSize,
                            color:
                                (channel.params['phantom'] == true ||
                                    channel.params['phantom'] == 1)
                                ? ConsolePalette.of(context).phantom
                                : ConsolePalette.of(context).mutedText,
                            weight: FontWeight.w700,
                          ).copyWith(
                            backgroundColor: ConsolePalette.of(context).eqBg,
                          ),
                    ),
                  ),
                ),
              ),
            Material(
              color: Colors.transparent,
              child: InkWell(
                onTap: onOpen,
                overlayColor: WidgetStateProperty.resolveWith(
                  (states) => states.contains(WidgetState.pressed)
                      ? ConsolePalette.of(context).text.withValues(alpha: .16)
                      : null,
                ),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

class _GainPainter extends CustomPainter {
  final ConsolePalette palette;
  final Map<String, Object> params;
  final bool demo;
  final List<double>? gainRange;
  final bool showPhantom;
  final double phantomLabelSize;
  _GainPainter(
    this.palette,
    this.params,
    this.demo,
    this.gainRange,
    this.showPhantom,
    this.phantomLabelSize,
  );
  @override
  void paint(Canvas c, Size s) {
    mixerBox(c, Offset.zero & s, palette.panel, radius: 6);
    const inset = AppDesign.spaceXs;
    final phantom = params['phantom'] == true || params['phantom'] == 1;
    final label = showPhantom
        ? (TextPainter(
            text: TextSpan(
              text: '48V',
              style: AppDesign.type(
                phantomLabelSize,
                color: phantom ? palette.phantom : palette.mutedText,
                weight: FontWeight.w700,
              ),
            ),
            textDirection: TextDirection.ltr,
            maxLines: 1,
          )..layout(maxWidth: math.max(0, s.width - 2 * inset)))
        : null;
    final labelX = s.width - inset - (label?.width ?? 0);
    final trackEnd = labelX - (label == null ? 0 : inset);
    final width = math.max(0.0, trackEnd - inset);
    final trackY = (s.height - 6) / 2;
    if (label != null) {
      // Align the lettering's ink with the centre of the track.
      const labelOpticalLift = 1.0;
      label.paint(
        c,
        Offset(labelX, (s.height - label.height) / 2 - labelOpticalLift),
      );
      label.dispose();
    }
    if (width < 3) return;
    mixerBox(
      c,
      Rect.fromLTWH(inset, trackY, width, 6),
      palette.control,
      radius: 3,
      border: palette.lineCtl,
    );
    final amount = gainRange == null
        ? 0.0
        : ((((params['gain'] as num?)?.toDouble() ?? gainRange!.first) -
                      gainRange!.first) /
                  (gainRange!.last - gainRange!.first))
              .clamp(0.0, 1.0);
    final travel = math.max(0.0, width - 5);
    mixerBox(
      c,
      Rect.fromLTWH(inset, trackY + 1, travel * amount, 4),
      palette.meterCover,
      radius: 2,
    );
    mixerBox(
      c,
      Rect.fromLTWH(inset + travel * amount, trackY, 3, 6),
      palette.textSecondary,
      radius: 1,
    );
  }

  @override
  bool shouldRepaint(_GainPainter old) =>
      old.palette != palette ||
      old.demo != demo ||
      old.showPhantom != showPhantom ||
      old.phantomLabelSize != phantomLabelSize ||
      !listEquals(old.gainRange, gainRange) ||
      !mapEquals(old.params, params);
}

class _DynamicsPainter extends CustomPainter {
  final ConsolePalette palette;
  final Map<String, Object> params;
  final List<double>? fixture;
  _DynamicsPainter(this.palette, this.params, this.fixture);
  @override
  void paint(Canvas c, Size s) {
    final trackHeight = s.height * 15 / 62;
    final gap = s.height * 8 / 62;
    final top = (s.height - trackHeight * 2 - gap) / 2;
    for (var i = 0; i < 2; i++) {
      final track = Rect.fromLTWH(
        0,
        top + i * (trackHeight + gap),
        s.width,
        trackHeight,
      );
      mixerBox(
        c,
        track,
        palette.well,
        radius: 3,
        border: palette.line,
        stroke: 1,
      );
      final value = fixture != null && i < fixture!.length
          ? fixture![i] / 100
          : ((params[i == 0 ? 'gate_gr' : 'comp_gr'] as num?)
                        ?.toDouble()
                        .abs() ??
                    0) /
                30;
      // Both meters use the same well and inset. Reduction stays inside the
      // well even at 100%, instead of spilling past its right/bottom edges.
      final inner = track.deflate((trackHeight / 4).clamp(0.0, 2.0));
      final width = inner.width * value.clamp(0.0, 1.0);
      if (width > 0) {
        c.save();
        c.clipRRect(RRect.fromRectAndRadius(inner, const Radius.circular(2)));
        mixerBox(
          c,
          Rect.fromLTWH(inner.right - width, inner.top, width, inner.height),
          palette.comp,
          radius: 2,
        );
        c.restore();
      }
    }
  }

  @override
  bool shouldRepaint(_DynamicsPainter old) =>
      old.palette != palette ||
      !listEquals(old.fixture, fixture) ||
      !mapEquals(old.params, params);
}

class _EqPainter extends CustomPainter {
  final ConsolePalette palette;
  final List<double>? response;
  final List<({int band, List<double> response})>? bands;
  _EqPainter(this.palette, this.response, this.bands);

  Path _curve(List<double> values, Size s) {
    final curve = Path();
    for (var i = 0; i < values.length; i++) {
      final x = s.width * i / (values.length - 1);
      final y = (s.height / 2 - values[i] * s.height / 36).clamp(0.0, s.height);
      if (i == 0) {
        curve.moveTo(x, y);
      } else {
        curve.lineTo(x, y);
      }
    }
    return curve;
  }

  @override
  void paint(Canvas c, Size s) {
    mixerBox(c, Offset.zero & s, palette.eqBg);
    final zeroY = s.height / 2;
    final values = response;
    if (values == null || values.length < 2) {
      // No response to draw: only the 0 dB baseline, muted.
      c.drawLine(
        Offset(0, zeroY),
        Offset(s.width, zeroY),
        Paint()..color = palette.mutedText.withValues(alpha: .35),
      );
      return;
    }
    // One tinted area per active band, so the preview reads like the EQ
    // page. No grid lines: a flat response is just the curve at zero.
    final contributions = bands;
    if (contributions != null) {
      for (final band in contributions) {
        if (band.response.length < 2) continue;
        final area = _curve(band.response, s)
          ..lineTo(s.width, zeroY)
          ..lineTo(0, zeroY)
          ..close();
        c.drawPath(
          area,
          Paint()..color = palette.bandColor(band.band).withValues(alpha: .34),
        );
      }
    }
    c.drawPath(
      _curve(values, s),
      Paint()
        ..color = palette.eqPreviewCurve
        ..style = PaintingStyle.stroke
        ..strokeJoin = StrokeJoin.round
        ..strokeWidth = 1.8,
    );
  }

  @override
  bool shouldRepaint(_EqPainter old) =>
      old.palette != palette ||
      !listEquals(old.response, response) ||
      old.bands != bands;
}
