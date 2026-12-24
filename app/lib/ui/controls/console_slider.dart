import 'dart:math' as math;

import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import 'console_drag_area.dart';
import 'console_focus.dart';
import 'console_value_bar.dart';
import 'value_entry.dart';

import '../../core/channel_views.dart' show ParameterStep;
import '../../core/control_reset.dart';
import '../../core/parameter_marks.dart';
import '../../core/steps.dart';
import '../../design.dart';
import '../density.dart';
import '../text/console_fit_text.dart';
import '../text/console_row_name.dart';
import '../text/console_shrink.dart';
import '../text/console_text.dart';
import '../../palette.dart';

/// Horizontal value slider with a fader cap on a recessed track. Drag the
/// cap, double-tap to reset to the range's neutral value. [pan] draws the
/// pan bowtie; a symmetric range fills from the centre.
class ConsoleSlider extends StatefulWidget {
  final String label, text;
  final double value, min, max;
  final bool enabled, pan, showValue, inline, compact, solidFill, fillFromStart;
  final Widget? trailing;
  final Color? color;
  final VoidCallback? onFocus;
  final double? resetValue;
  final bool resetEnabled;
  final ValueChanged<double> onChanged;

  /// Called once when a drag, reset or step finishes.
  final ValueChanged<double>? onChangeEnd;

  /// Called instead of [onChangeEnd] when the system takes a drag away or the
  /// control goes away under the finger. Without it the value is sent back.
  final VoidCallback? onChangeCancel;

  /// What one step of a screen reader moves, as a part of the travel.
  final double increment;

  /// A value row: the name at the left, the value at the right and a thin bar
  /// under both, as wide as the control. The whole row can be dragged.
  final bool headed;

  /// A value row on a single line, where its width allows that.
  final bool oneLine;

  /// A thick bar as tall as its place, with the value inside and the name in
  /// [nameWidth] at its left.
  final bool bar;

  /// Of a [bar]. Zero leaves the name out.
  final double nameWidth;

  /// A [bar] in a large window, with larger text.
  final bool large;

  /// A [bar] that is set but not heard.
  final bool dim;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;

  /// Numbers under the track.
  final ParameterStep? scale;

  /// The level this control sets, in dB full scale, along the track. NaN is
  /// not known.
  final ValueListenable<double>? level;

  /// Reads the value under the finger before it is sent.
  final String Function(double value)? format;

  /// A value as a screen reader says it, when [format] is not used.
  final String Function(double value)? spoken;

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
    this.onChangeCancel,
    this.increment = .01,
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
    this.oneLine = false,
    this.bar = false,
    this.nameWidth = AppDesign.inlineLabelWidth,
    this.large = false,
    this.dim = false,
    this.semanticLabel,
    this.scale,
    this.level,
    this.format,
    this.spoken,
    this.sent = false,
    this.color,
  });

  /// Of a [headed] row on two lines.
  static double rowHeight(BuildContext context) =>
      (ConsoleDensity.of(context).largeTargets
          ? AppDesign.space2xl
          : AppDesign.spaceXl) +
      MediaQuery.textScalerOf(context).scale(AppDesign.parameterValue) *
          AppDesign.textHeight +
      AppDesign.spaceMd;

  /// What a [bar] paints of a row this tall.
  static double barHeight(double row) => math.min(
    row - AppDesign.spaceSm,
    (row * .7).clamp(AppDesign.controlHeight, AppDesign.controlHeight * 1.5),
  );

  /// The name beside a [bar].
  static ConsoleTextRole nameRole(bool large) =>
      large ? ConsoleTextRole.controlLabel : ConsoleTextRole.body;

  @override
  State<ConsoleSlider> createState() => _ConsoleSliderState();
}

class _ConsoleSliderState extends State<ConsoleSlider> {
  double? _drag;
  double _start = 0;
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
  void didUpdateWidget(ConsoleSlider oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The rest of a drag no longer comes in.
    if (_drag != null && (!widget.enabled || widget.sent)) {
      _drag = null;
      // Not while the page around it is being built.
      final cancel = widget.onChangeCancel;
      if (cancel != null) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) cancel();
        });
      }
    }
  }

  void _cancelDrag() {
    if (_drag == null) return;
    setState(() => _drag = null);
    final cancel = widget.onChangeCancel;
    cancel == null ? _commit(_start) : cancel();
  }

  @override
  Widget build(BuildContext context) {
    final span = widget.max - widget.min;
    // A wide range above zero, as of a frequency or a time, gives each octave
    // the same travel.
    final log =
        widget.headed &&
        widget.scale == null &&
        widget.min > 0 &&
        widget.max / widget.min >= 10;
    double position(double value) {
      final at = value.clamp(widget.min, widget.max).toDouble();
      return log
          ? math.log(at / widget.min) / math.log(widget.max / widget.min)
          : (at - widget.min) / span;
    }

    double at(double n) {
      final to = log
          ? widget.min * math.pow(widget.max / widget.min, n)
          : widget.min + span * n;
      return to.clamp(widget.min, widget.max).toDouble();
    }

    double moved(double from, double by) =>
        at((position(from) + by).clamp(0.0, 1.0));
    double step(double by) => at(stepped(position(_drag ?? widget.value), by));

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
    void nudge(double by) {
      widget.onFocus?.call();
      _commit(step(by));
    }

    final type = usable && widget.onFocus != null
        ? ValueEntry.of(context)
        : null;
    void enter() {
      _focusControl();
      type?.call();
    }

    String spoken(double value) =>
        (widget.spoken ?? widget.format)?.call(value) ??
        value.toStringAsFixed(2);
    Widget draggable(double travel, Widget child) => Semantics(
      slider: true,
      enabled: usable,
      label: widget.semanticLabel ?? widget.label,
      value: widget.text,
      increasedValue: usable ? spoken(step(widget.increment)) : null,
      decreasedValue: usable ? spoken(step(-widget.increment)) : null,
      customSemanticsActions: {
        if (type != null)
          const CustomSemanticsAction(label: 'Type a value'): enter,
        if (usable && reset != null)
          const CustomSemanticsAction(label: 'Reset'): () {
            _focusControl();
            _commit(reset);
          },
      },
      onIncrease: usable ? () => nudge(widget.increment) : null,
      onDecrease: usable ? () => nudge(-widget.increment) : null,
      child: ConsoleFocus(onTap: type == null ? null : enter, onStep: usable ? (up) => nudge(up ? widget.increment : -widget.increment) : null, child: GestureDetector(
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
                  setState(() => _drag = _start = widget.value);
                }
              : null,
          onUpdate: usable
              ? (d) {
                  final next = moved(
                    _drag ?? widget.value,
                    d.delta.dx / math.max(1, travel),
                  );
                  setState(() => _drag = next);
                  widget.onChanged(next);
                }
              : null,
          onEnd: usable ? (_) => _endDrag() : null,
          onCancel: usable ? _cancelDrag : null,
          child: Opacity(opacity: lit ? 1 : .45, child: child),
        ),
      ),),
    );
    final track = widget.headed
        ? const SizedBox.shrink()
        : LayoutBuilder(
            builder: (context, box) => draggable(
              box.maxWidth - 24,
              CustomPaint(
                size: Size(box.maxWidth, 44),
                painter: _ConsoleSliderPainter(
                  palette: ConsolePalette.of(context),
                  n: position(v),
                  color: color,
                  solidFill: widget.solidFill,
                  zero: !widget.fillFromStart && widget.min == -widget.max
                      ? .5
                      : null,
                  pan: widget.pan,
                ),
              ),
            ),
          );
    Widget text(
      String text,
      Color color, [
      FontWeight weight = FontWeight.w400,
    ]) => ConsoleShrink(child: Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: AppDesign.type(AppDesign.body, color: color, weight: weight),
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
    // The track tells the name and the value, and types one on Enter.
    Widget entry(Widget child) => ExcludeSemantics(
      child: InkWell(
        canRequestFocus: false,
        onTap: !usable
            ? null
            : enter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
          child: child,
        ),
      ),
    );
    if (widget.bar) {
      final row = LayoutBuilder(
        builder: (context, box) {
          final width = box.maxWidth;
          final height = ConsoleSlider.barHeight(
            box.hasBoundedHeight
                ? box.maxHeight
                : AppDesign.controlHeight + AppDesign.spaceSm,
          );
          final cut = shown.lastIndexOf(' ');
          final unit = cut > 0 && !shown.contains(RegExp(r'\d'), cut);
          final size = widget.large
              ? AppDesign.dialogTitle
              : AppDesign.controlLabel;
          final scaler = MediaQuery.textScalerOf(context);
          double wide(String text) => consoleTextWidth(
            context,
            text,
            AppDesign.type(size, weight: FontWeight.w600),
          );
          final ends = _ConsoleSliderPainter.endsOf(height);
          // Beside the cap, wherever it is. One that cannot move is at an end.
          final free =
              (usable ? width / 2 - ends : width - ends * 2) -
              AppDesign.spaceMd -
              AppDesign.spaceXs;
          // The same for every number, so that nothing jumps in a drag.
          final number = usable ? wide('-00.0') : 0.0;
          final label = !widget.showValue
              ? ''
              // The unit is left out of a short bar.
              : unit &&
                    (width < AppDesign.touchTarget * 4.5 || wide(shown) > free)
              ? shown.substring(0, cut)
              : shown;
          final needs = label.isEmpty ? 0.0 : math.max(number, wide(label));
          final fitted = label.isEmpty || needs <= free
              ? size
              : size * free / needs;
          // Too small to read there, so it stands over a lower bar.
          final above = label.isNotEmpty && fitted < AppDesign.caption;
          final line = scaler.scale(AppDesign.caption) * AppDesign.textHeight;
          final low = !above || !box.hasBoundedHeight
              ? height
              : math.max(
                  box.maxHeight / 2,
                  math.min(height, box.maxHeight - line),
                );
          return draggable(
            width - _ConsoleSliderPainter.endsOf(low) * 2,
            ExcludeSemantics(
              child: Stack(
                fit: StackFit.passthrough,
                alignment: Alignment.center,
                children: [
                  if (box.hasBoundedHeight) const SizedBox.expand(),
                  if (above)
                    Positioned(
                      top: 0,
                      left: 0,
                      right: 0,
                      height: box.hasBoundedHeight
                          ? box.maxHeight - low
                          : line,
                      child: FittedBox(
                        fit: BoxFit.scaleDown,
                        alignment: Alignment.bottomRight,
                        child: Text(
                          label,
                          maxLines: 1,
                          style: AppDesign.type(
                            AppDesign.caption,
                            color: lit ? palette.text : palette.mutedText,
                            weight: FontWeight.w600,
                          ).copyWith(height: AppDesign.textHeight),
                        ),
                      ),
                    ),
                  Padding(
                    padding: EdgeInsets.only(
                      top: !above
                          ? 0
                          : box.hasBoundedHeight
                          ? box.maxHeight - low
                          : line,
                    ),
                    child: Center(
                    heightFactor: box.hasBoundedHeight ? null : 1,
                    child: CustomPaint(
                      size: Size(width, low),
                      painter: _ConsoleSliderPainter(
                        palette: palette,
                        n: position(v),
                        color: widget.dim ? palette.panShape : color,
                        ownFill: true,
                        zero: widget.fillFromStart ||
                                widget.min >= 0 ||
                                widget.max <= 0
                            ? null
                            : position(0),
                        pan: widget.pan,
                        text: above ? '' : label,
                        textSize: fitted,
                        scaler: scaler,
                      ),
                    ),
                  )),
                  if (label.isNotEmpty && type != null)
                    Positioned(
                      top: 0,
                      bottom: 0,
                      right: 0,
                      width: AppDesign.touchTarget * 1.5,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: enter,
                      ),
                    ),
                ],
              ),
            ),
          );
        },
      );
      return Row(
        children: [
          if (widget.nameWidth > 0) ...[
            ConsoleRowName(
              widget.label,
              width: widget.nameWidth,
              role: ConsoleSlider.nameRole(widget.large),
            ),
            const SizedBox(width: AppDesign.spaceSm),
          ],
          Expanded(child: row),
          ?trailing,
        ],
      );
    }
    if (widget.headed) {
      final large = MediaQuery.textScalerOf(context);
      Widget row(double width) {
        const valueWidth = AppDesign.touchTarget * 1.5;
        final least =
            AppDesign.inlineLabelWidth +
            valueWidth +
            AppDesign.spaceMd * 2 +
            AppDesign.touchTarget * 2;
        final single = widget.oneLine && width >= least;
        final travel =
            (single ? width - least + AppDesign.touchTarget * 2 : width) -
            2 * ConsoleValueBarPainter.inset;
        final name = Align(
          alignment: Alignment.centerLeft,
          child: ConsoleText(
            widget.label,
            role: ConsoleTextRole.body,
            tone: ConsoleTextTone.muted,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        );
        final value = widget.showValue
            ? _RowValue(shown, muted: !lit)
            : const SizedBox.shrink();
        final bar = CustomPaint(
          size: Size.infinite,
          painter: ConsoleValueBarPainter(
            track: palette.linePanel,
            fill: color,
            cap: palette.panKnob,
            grip: palette.sliderGrip,
            n: position(v),
            zero: !widget.fillFromStart && widget.min < 0 && widget.max > 0
                ? position(0)
                : null,
          ),
        );
        final height = single
            ? AppDesign.touchTarget
            : ConsoleSlider.rowHeight(context);
        return SizedBox(
          height: height,
          child: draggable(
            travel,
            ExcludeSemantics(child: Stack(
              fit: StackFit.expand,
              children: [
                if (single)
                  Row(
                    spacing: AppDesign.spaceMd,
                    children: [
                      SizedBox(width: AppDesign.inlineLabelWidth, child: name),
                      Expanded(child: SizedBox.expand(child: bar)),
                      SizedBox(
                        width: valueWidth,
                        child: Align(
                          alignment: Alignment.centerRight,
                          child: value,
                        ),
                      ),
                    ],
                  )
                else
                  Column(
                    children: [
                      const SizedBox(height: AppDesign.spaceSm),
                      Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          Expanded(child: name),
                          value,
                        ],
                      ),
                      // The cap comes under the value at the end of the bar.
                      const SizedBox(height: AppDesign.spaceXs),
                      Expanded(child: SizedBox.expand(child: bar)),
                    ],
                  ),
                // Over the value, with room for a finger.
                if (widget.showValue && type != null)
                  Positioned(
                    top: 0,
                    right: 0,
                    width: valueWidth,
                    height: AppDesign.touchTarget,
                    child: entry(const SizedBox.expand()),
                  ),
              ],
            )),
          ),
        );
      }

      return LayoutBuilder(
        builder: (context, box) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (trailing == null)
              row(box.maxWidth)
            else
              Row(
                children: [
                  Expanded(
                    child: LayoutBuilder(
                      builder: (context, room) => row(room.maxWidth),
                    ),
                  ),
                  trailing,
                ],
              ),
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
                    large.scale(AppDesign.microText) * AppDesign.textHeight +
                        AppDesign.spaceXs,
                  ),
                  painter: _ScalePainter(palette, scale, large),
                ),
              ),
          ],
        ),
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

/// A number with its unit smaller beside it.
class _RowValue extends StatelessWidget {
  final String text;
  final bool muted;
  const _RowValue(this.text, {required this.muted});

  @override
  Widget build(BuildContext context) {
    // Only a unit follows the last space: "12.0 dB", not "4 : 1".
    final cut = text.lastIndexOf(' ');
    final unit = cut < 0 ? '' : text.substring(cut + 1);
    final split = unit.isNotEmpty && !unit.contains(RegExp(r'\d'));
    return FittedBox(
      fit: BoxFit.scaleDown,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.baseline,
        textBaseline: TextBaseline.alphabetic,
        spacing: AppDesign.spaceXs,
        children: [
          Text(
            split ? text.substring(0, cut) : text,
            maxLines: 1,
            style: consoleTextStyle(
              context,
              ConsoleTextRole.parameterValue,
              tone: muted ? ConsoleTextTone.muted : ConsoleTextTone.normal,
            ),
          ),
          if (split)
            Text(
              unit,
              maxLines: 1,
              style: consoleTextStyle(
                context,
                ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
            ),
        ],
      ),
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
    final now = level.value;
    // Without a signal an empty groove looks like a second track.
    if (!now.isFinite || now <= _floor) return;
    canvas.drawRect(bar, Paint()..color = palette.groove(palette.panel));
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

const _inset = ConsoleValueBarPainter.inset;

class _ConsoleSliderPainter extends CustomPainter {
  static const _air = 6.0;

  /// The cap widens with a bar that is taller than usual.
  static double _capOf(double height) =>
      (height * .46).clamp(22, 34).toDouble();

  /// From the end of the bar to the middle of the cap there.
  static double endsOf(double height) => _capOf(height) / 2 + 1;
  final ConsolePalette palette;
  final double n;

  /// Where the fill starts, if not at the left end.
  final double? zero;
  final Color color;

  /// [ownFill] keeps [color] in every theme.
  final bool pan, solidFill, ownFill;

  /// Written in the bar, on the side the cap leaves free.
  final String text;
  final double textSize;
  final TextScaler scaler;
  const _ConsoleSliderPainter({
    required this.palette,
    required this.n,
    required this.color,
    this.pan = false,
    this.zero,
    this.solidFill = false,
    this.ownFill = false,
    this.text = '',
    this.textSize = AppDesign.controlLabel,
    this.scaler = TextScaler.noScaling,
  });
  @override
  void paint(Canvas canvas, Size size) {
    final bounds = Offset.zero & size;
    final middle = size.height / 2;
    final width = _capOf(size.height);
    final ends = endsOf(size.height);
    final groove = palette.groove(palette.panel);
    canvas.drawRRect(
      RRect.fromRectAndRadius(bounds, const Radius.circular(AppDesign.spaceMd)),
      Paint()..color = groove,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(bounds.deflate(.5), const Radius.circular(AppDesign.spaceMd)),
      Paint()
        ..color = palette.groove(palette.linePanel)
        ..style = PaintingStyle.stroke,
    );
    double at(double n) => ends + (size.width - ends * 2) * n;
    final x = at(n);
    final fill = ownFill ? color : palette.sliderFill(color, solid: solidFill);
    final zero = this.zero;
    if (pan) {
      final p = Path()
        ..moveTo(_air, 8)
        ..lineTo(size.width / 2, middle - 3)
        ..lineTo(size.width - _air, 8)
        ..lineTo(size.width - _air, size.height - 8)
        ..lineTo(size.width / 2, middle + 3)
        ..lineTo(_air, size.height - 8)
        ..close();
      canvas.drawPath(p, Paint()..color = palette.panShape);
    } else {
      final from = zero == null ? _air : at(zero);
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTRB(
            math.min(from, x),
            _air,
            math.max(from, x),
            size.height - _air,
          ),
          const Radius.circular(_air),
        ),
        Paint()..color = fill,
      );
    }
    if (text.isNotEmpty) {
      TextPainter write(Color ink) => TextPainter(
        text: TextSpan(
          text: text,
          style: AppDesign.type(
            textSize,
            color: ink,
            weight: FontWeight.w600,
          ),
        ),
        textDirection: TextDirection.ltr,
        textScaler: scaler,
        maxLines: 1,
      )..layout(maxWidth: size.width);
      var label = write(palette.inkOn(groove));
      var left = size.width - AppDesign.spaceMd - label.width;
      if (x + width / 2 + AppDesign.spaceXs > left) {
        left = AppDesign.spaceMd;
        if (zero == null && !pan) {
          label.dispose();
          label = write(palette.inkOn(fill));
        }
      }
      label.paint(canvas, Offset(left, middle - label.height / 2));
      label.dispose();
    }
    final cap = RRect.fromRectAndRadius(
      Rect.fromCenter(
        center: Offset(x, middle),
        width: width,
        height: size.height - _air * 2,
      ),
      const Radius.circular(_air),
    );
    canvas.drawShadow(Path()..addRRect(cap), palette.well, 3, false);
    canvas.drawRRect(cap, Paint()..color = palette.panKnob);
    for (var dx = -5.0; dx <= 5; dx += 4) {
      canvas.drawLine(
        Offset(x + dx, middle - 9),
        Offset(x + dx, middle + 9),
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
      old.zero != zero ||
      old.solidFill != solidFill ||
      old.ownFill != ownFill ||
      old.text != text ||
      old.textSize != textSize ||
      old.scaler != scaler;
}
