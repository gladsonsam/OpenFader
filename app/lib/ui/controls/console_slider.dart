import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import 'console_drag_area.dart';
import 'value_entry.dart';

import '../../core/channel_views.dart' show ParameterStep;
import '../../core/control_reset.dart';
import '../../core/parameter_marks.dart';
import '../../design.dart';
import '../text/console_shrink.dart';
import '../../palette.dart';

/// Horizontal value slider with a fader cap on a recessed track. Drag the
/// cap, double-tap to reset to the range's neutral value. [pan] draws the
/// pan bowtie; a symmetric range fills from the centre.
class ConsoleSlider extends StatefulWidget {
  final String label, text;
  final double value, min, max;
  final double fontSize;
  final bool enabled, pan, showValue, inline, compact, solidFill, fillFromStart;
  final Widget? trailing;
  final Color? color;
  final VoidCallback? onFocus;
  final double? resetValue;
  final bool resetEnabled;
  final ValueChanged<double> onChanged;

  /// Called once when a drag, reset or step finishes.
  final ValueChanged<double>? onChangeEnd;

  /// The name at the left and the value at the right of one line, over a track
  /// as wide as the control.
  final bool headed;

  /// Numbers under the track.
  final ParameterStep? scale;

  /// The level this control sets, in dB full scale, along the track. NaN is
  /// not known.
  final ValueListenable<double>? level;

  /// Reads the value under the finger before it is sent.
  final String Function(double value)? format;

  /// The value is on its way to the mixer. It shows as it was left and cannot
  /// be moved until the mixer answers.
  final bool sent;
  const ConsoleSlider({
    super.key,
    required this.label,
    required this.value,
    required this.min,
    required this.max,
    required this.text,
    required this.onChanged,
    this.onChangeEnd,
    this.fontSize = 14,
    this.trailing,
    this.onFocus,
    this.resetValue,
    this.resetEnabled = true,
    this.enabled = true,
    this.pan = false,
    this.showValue = true,
    this.inline = false,
    this.compact = false,
    this.solidFill = false,
    this.fillFromStart = false,
    this.headed = false,
    this.scale,
    this.level,
    this.format,
    this.sent = false,
    this.color,
  });
  @override
  State<ConsoleSlider> createState() => _ConsoleSliderState();
}

class _ConsoleSliderState extends State<ConsoleSlider> {
  double? _drag;
  void _focusControl() => widget.onFocus?.call();

  void _commit(double value) {
    widget.onChanged(value);
    widget.onChangeEnd?.call(value);
  }

  void _endDrag() {
    final last = _drag;
    setState(() => _drag = null);
    if (last != null) widget.onChangeEnd?.call(last);
  }

  @override
  Widget build(BuildContext context) {
    final usable = widget.enabled && !widget.sent;
    final lit = widget.enabled || widget.sent;
    final color = widget.color ?? ConsolePalette.of(context).accentFill;
    final v = _drag ?? widget.value;
    final candidate =
        widget.resetValue ?? numericResetValue(widget.min, widget.max);
    final reset =
        widget.resetEnabled &&
            candidate != null &&
            candidate.isFinite &&
            candidate >= widget.min &&
            candidate <= widget.max
        ? candidate
        : null;
    final trailing = widget.trailing == null
        ? null
        : Padding(
            padding: const EdgeInsets.only(left: AppDesign.spaceSm),
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minWidth: AppDesign.touchTarget,
              ),
              child: widget.trailing,
            ),
          );
    final track = Row(
      children: [
        Expanded(
          child: LayoutBuilder(
            builder: (context, box) => Semantics(
              slider: true,
              enabled: usable,
              label: widget.label,
              value: widget.text,
              hint: usable && reset != null
                  ? 'Double-tap to reset to $reset'
                  : null,
              increasedValue: usable
                  ? (v + (widget.max - widget.min) / 100)
                        .clamp(widget.min, widget.max)
                        .toStringAsFixed(2)
                  : null,
              decreasedValue: usable
                  ? (v - (widget.max - widget.min) / 100)
                        .clamp(widget.min, widget.max)
                        .toStringAsFixed(2)
                  : null,
              onIncrease: usable
                  ? () {
                      widget.onFocus?.call();
                      _commit(
                        (v + (widget.max - widget.min) / 100)
                            .clamp(widget.min, widget.max)
                            .toDouble(),
                      );
                    }
                  : null,
              onDecrease: usable
                  ? () {
                      widget.onFocus?.call();
                      _commit(
                        (v - (widget.max - widget.min) / 100)
                            .clamp(widget.min, widget.max)
                            .toDouble(),
                      );
                    }
                  : null,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: usable ? _focusControl : null,
                onDoubleTap: usable && reset != null
                    ? () {
                        _focusControl();
                        _commit(reset);
                      }
                    : null,
                child: ConsoleDragArea(
                  onStart: usable
                      ? (_) {
                          widget.onFocus?.call();
                          setState(() => _drag = widget.value);
                        }
                      : null,
                  onUpdate: usable
                      ? (d) {
                          final next =
                              ((_drag ?? widget.value) +
                                      d.delta.dx /
                                          (box.maxWidth - 24).clamp(
                                            1,
                                            double.infinity,
                                          ) *
                                          (widget.max - widget.min))
                                  .clamp(widget.min, widget.max)
                                  .toDouble();
                          setState(() => _drag = next);
                          widget.onChanged(next);
                        }
                      : null,
                  onEnd: usable ? (_) => _endDrag() : null,
                  onCancel: usable ? _endDrag : null,
                  child: Opacity(
                    opacity: lit ? 1 : .45,
                    child: CustomPaint(
                      size: Size(box.maxWidth, 44),
                      painter: _ConsoleSliderPainter(
                        palette: ConsolePalette.of(context),
                        n: ((v - widget.min) / (widget.max - widget.min)).clamp(
                          0,
                          1,
                        ),
                        color: color,
                        solidFill: widget.solidFill,
                        bipolar:
                            !widget.fillFromStart && widget.min == -widget.max,
                        pan: widget.pan,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
    final type = usable && widget.onFocus != null
        ? ValueEntry.of(context)
        : null;
    Widget text(
      String text,
      Color color, [
      FontWeight weight = FontWeight.w400,
    ]) => ConsoleShrink(child: Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: AppDesign.type(widget.fontSize, color: color, weight: weight),
    ));
    final palette = ConsolePalette.of(context);
    final name = text(widget.label, palette.mutedText);
    final shown = switch ((_drag, widget.format)) {
      (final drag?, final format?) => format(drag),
      _ => widget.text,
    };
    final value = !widget.showValue
        ? null
        : text(
            shown,
            lit ? palette.text : palette.mutedText,
            FontWeight.w600,
          );
    Widget entry(Widget child) => Semantics(
      button: type != null,
      enabled: usable,
      label: '${widget.label}, $shown',
      hint: type == null ? null : 'Activate to type a value',
      excludeSemantics: true,
      child: InkWell(
        onTap: !usable
            ? null
            : () {
                _focusControl();
                type?.call();
              },
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
          child: child,
        ),
      ),
    );
    if (widget.headed) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: entry(
                  Row(
                    spacing: AppDesign.spaceSm,
                    children: [
                      Expanded(child: name),
                      ?value,
                    ],
                  ),
                ),
              ),
              ?trailing,
            ],
          ),
          track,
          if (widget.level case final level?)
            ExcludeSemantics(
              child: CustomPaint(
                size: const Size(double.infinity, AppDesign.spaceMd),
                painter: _LevelPainter(palette, level),
              ),
            ),
          if (widget.scale case final scale?)
            ExcludeSemantics(
              child: CustomPaint(
                size: Size(
                  double.infinity,
                  MediaQuery.textScalerOf(context).scale(AppDesign.microText) *
                          AppDesign.textHeight +
                      AppDesign.spaceXs,
                ),
                painter: _ScalePainter(
                  palette,
                  scale,
                  MediaQuery.textScalerOf(context),
                ),
              ),
            ),
        ],
      );
    }
    final heading = entry(
      Column(
        mainAxisSize: MainAxisSize.min,
        mainAxisAlignment: MainAxisAlignment.center,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [name, ?value],
      ),
    );
    return LayoutBuilder(
      builder: (context, box) {
        // The name and value go over the track where it would be too short.
        final stacked =
            !widget.inline ||
            box.maxWidth <
                AppDesign.inlineLabelWidth +
                    AppDesign.spaceSm +
                    AppDesign.touchTarget * (trailing == null ? 2 : 4);
        if (!stacked) {
          return Row(
            children: [
              SizedBox(width: AppDesign.inlineLabelWidth, child: heading),
              const SizedBox(width: AppDesign.spaceSm),
              Expanded(child: track),
              ?trailing,
            ],
          );
        }
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(child: heading),
                ?trailing,
              ],
            ),
            track,
          ],
        );
      },
    );
  }
}

/// The level under the track, over the same width.
class _LevelPainter extends CustomPainter {
  static const _floor = -60.0;
  static const _steps = [(-12.0, 0), (-6.0, 1), (0.0, 2)];
  final ConsolePalette palette;
  final ValueListenable<double> level;
  _LevelPainter(this.palette, this.level) : super(repaint: level);

  @override
  void paint(Canvas canvas, Size size) {
    const height = AppDesign.spaceXs;
    final bar = Rect.fromLTWH(
      _inset,
      (size.height - height) / 2,
      size.width - 2 * _inset,
      height,
    );
    canvas.clipRRect(
      RRect.fromRectAndRadius(bar, const Radius.circular(height / 2)),
    );
    canvas.drawRect(bar, Paint()..color = palette.groove(palette.panel));
    final now = level.value;
    if (!now.isFinite) return;
    final colors = [palette.meterGreen, palette.meterAmber, palette.meterRed];
    var from = _floor;
    double x(double db) => bar.left + bar.width * (1 - db / _floor);
    for (final (to, color) in _steps) {
      if (now <= from) break;
      canvas.drawRect(
        Rect.fromLTRB(x(from), bar.top, x(now < to ? now : to), bar.bottom),
        Paint()..color = colors[color],
      );
      from = to;
    }
  }

  @override
  bool shouldRepaint(_LevelPainter old) =>
      old.palette != palette || old.level != level;
}

class _ScalePainter extends CustomPainter {
  final ConsolePalette palette;
  final ParameterStep scale;
  final TextScaler scaler;
  const _ScalePainter(this.palette, this.scale, this.scaler);

  @override
  void paint(Canvas canvas, Size size) {
    final travel = size.width - 2 * _inset;
    if (travel <= 0) return;
    // Room for a sign, two digits and some air.
    final spacing = scaler.scale(AppDesign.microText) * 2.5;
    for (final (at, label) in parameterMarks(scale, travel, spacing)) {
      final text = TextPainter(
        text: TextSpan(
          text: label,
          style: AppDesign.type(AppDesign.microText, color: palette.mutedText),
        ),
        textDirection: TextDirection.ltr,
        textScaler: scaler,
        maxLines: 1,
      )..layout();
      final left = _inset + travel * at - text.width / 2;
      text.paint(
        canvas,
        Offset(
          left.clamp(0, math.max(0, size.width - text.width)).toDouble(),
          size.height - text.height,
        ),
      );
      text.dispose();
    }
  }

  @override
  bool shouldRepaint(_ScalePainter old) =>
      old.palette != palette || old.scale != scale || old.scaler != scaler;
}

/// From the end of a track to the middle of its cap there.
const _inset = 12.0;

class _ConsoleSliderPainter extends CustomPainter {
  final ConsolePalette palette;
  final double n;
  final Color color;
  final bool pan, solidFill, bipolar;
  const _ConsoleSliderPainter({
    required this.palette,
    required this.n,
    required this.color,
    this.pan = false,
    this.bipolar = false,
    this.solidFill = false,
  });
  @override
  void paint(Canvas canvas, Size size) {
    final bounds = Offset.zero & size;
    canvas.drawRRect(
      RRect.fromRectAndRadius(bounds, const Radius.circular(12)),
      Paint()..color = palette.groove(palette.panel),
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(bounds.deflate(.5), const Radius.circular(12)),
      Paint()
        ..color = palette.groove(palette.linePanel)
        ..style = PaintingStyle.stroke,
    );
    final x = 12 + (size.width - 24) * n;
    if (pan) {
      final p = Path()
        ..moveTo(6, 8)
        ..lineTo(size.width / 2, 19)
        ..lineTo(size.width - 6, 8)
        ..lineTo(size.width - 6, 36)
        ..lineTo(size.width / 2, 25)
        ..lineTo(6, 36)
        ..close();
      canvas.drawPath(p, Paint()..color = palette.panShape);
    } else {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTRB(
            bipolar ? (x < size.width / 2 ? x : size.width / 2) : 6,
            6,
            bipolar ? (x > size.width / 2 ? x : size.width / 2) : x,
            38,
          ),
          const Radius.circular(6),
        ),
        Paint()..color = palette.sliderFill(color, solid: solidFill),
      );
    }
    final cap = RRect.fromRectAndRadius(
      Rect.fromCenter(center: Offset(x, 22), width: 22, height: 32),
      const Radius.circular(6),
    );
    canvas.drawShadow(Path()..addRRect(cap), palette.well, 3, false);
    canvas.drawRRect(cap, Paint()..color = palette.panKnob);
    for (var dx = -5.0; dx <= 5; dx += 4) {
      canvas.drawLine(
        Offset(x + dx, 13),
        Offset(x + dx, 31),
        Paint()
          ..color = palette.sliderGrip
          ..strokeWidth = 2,
      );
    }
  }

  @override
  bool shouldRepaint(_ConsoleSliderPainter old) =>
      old.palette != palette ||
      old.n != n ||
      old.color != color ||
      old.pan != pan ||
      old.bipolar != bipolar ||
      old.solidFill != solidFill;
}
