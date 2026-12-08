import 'package:material_ui/material_ui.dart';

import '../../core/control_reset.dart';
import '../../design.dart';
import '../../palette.dart';

/// Horizontal value slider with a fader cap on a recessed track. Drag the
/// cap, double-tap to reset to the range's neutral value. [pan] draws the
/// pan bowtie; a symmetric range fills from the centre.
class ConsoleSlider extends StatefulWidget {
  final String label, text;
  final double value, min, max;
  final double fontSize;
  final bool enabled,
      pan,
      showLabel,
      showValue,
      inline,
      compact,
      solidFill,
      fillFromStart;
  final Widget? trailing;
  final Color? color;
  final VoidCallback? onFocus;
  final double? resetValue;
  final bool resetEnabled;
  final ValueChanged<double> onChanged;

  /// Called once when a drag, reset or step finishes.
  final ValueChanged<double>? onChangeEnd;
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
    this.showLabel = true,
    this.showValue = false,
    this.inline = false,
    this.compact = false,
    this.solidFill = false,
    this.fillFromStart = false,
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
    final color = widget.color ?? ConsolePalette.of(context).accent;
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
    final track = Row(
      children: [
        Expanded(
          child: LayoutBuilder(
            builder: (context, box) => Semantics(
              slider: true,
              enabled: widget.enabled,
              label: widget.label,
              value: widget.text,
              hint: widget.enabled && reset != null
                  ? 'Double-tap to reset to $reset'
                  : null,
              increasedValue: widget.enabled
                  ? (v + (widget.max - widget.min) / 100)
                        .clamp(widget.min, widget.max)
                        .toStringAsFixed(2)
                  : null,
              decreasedValue: widget.enabled
                  ? (v - (widget.max - widget.min) / 100)
                        .clamp(widget.min, widget.max)
                        .toStringAsFixed(2)
                  : null,
              onIncrease: widget.enabled
                  ? () {
                      widget.onFocus?.call();
                      _commit(
                        (v + (widget.max - widget.min) / 100)
                            .clamp(widget.min, widget.max)
                            .toDouble(),
                      );
                    }
                  : null,
              onDecrease: widget.enabled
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
                onTap: widget.enabled ? _focusControl : null,
                onDoubleTap: widget.enabled && reset != null
                    ? () {
                        _focusControl();
                        _commit(reset);
                      }
                    : null,
                onHorizontalDragStart: widget.enabled
                    ? (_) {
                        widget.onFocus?.call();
                        setState(() => _drag = widget.value);
                      }
                    : null,
                onHorizontalDragUpdate: widget.enabled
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
                onHorizontalDragEnd: widget.enabled ? (_) => _endDrag() : null,
                onHorizontalDragCancel: widget.enabled ? _endDrag : null,
                child: Opacity(
                  opacity: widget.enabled ? 1 : .45,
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
        if (widget.trailing != null) ...[
          const SizedBox(width: 6),
          ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 44),
            child: widget.trailing,
          ),
        ],
      ],
    );
    final label = InkWell(
      onTap: widget.enabled ? _focusControl : null,
      child: Align(
        alignment: Alignment.topCenter,
        child: Row(
          children: [
            Expanded(
              child: Text(
                widget.label,
                style: AppDesign.type(
                  widget.fontSize,
                  color: ConsolePalette.of(context).mutedText,
                ),
              ),
            ),
            if (widget.showValue)
              Text(
                widget.text,
                style: AppDesign.type(
                  widget.fontSize,
                  color: widget.enabled
                      ? color
                      : ConsolePalette.of(context).mutedText,
                  weight: FontWeight.w600,
                ),
              ),
          ],
        ),
      ),
    );
    if (!widget.showLabel) return track;
    // Inline: name on the left, track, then trailing key; no value text (the
    // page's top readout shows the focused value).
    if (widget.inline) {
      return Row(
        children: [
          InkWell(
            onTap: widget.enabled ? _focusControl : null,
            child: SizedBox(
              width: AppDesign.inlineLabelWidth,
              child: Text(
                widget.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: AppDesign.type(
                  widget.fontSize,
                  color: ConsolePalette.of(context).mutedText,
                ),
              ),
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Expanded(child: track),
        ],
      );
    }
    // Let scaled labels occupy their own space rather than overlapping the track.
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 44),
          child: label,
        ),
        track,
      ],
    );
  }
}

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
      Paint()..color = palette.panel,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(bounds.deflate(.5), const Radius.circular(12)),
      Paint()
        ..color = palette.linePanel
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
        Paint()..color = solidFill ? color : color.withValues(alpha: .34),
      );
    }
    final cap = RRect.fromRectAndRadius(
      Rect.fromCenter(center: Offset(x, 22), width: 22, height: 32),
      const Radius.circular(6),
    );
    canvas.drawShadow(Path()..addRRect(cap), palette.well, 3, false);
    canvas.drawRRect(cap, Paint()..color = palette.knob);
    for (var dx = -5.0; dx <= 5; dx += 4) {
      canvas.drawLine(
        Offset(x + dx, 13),
        Offset(x + dx, 31),
        Paint()
          ..color = palette.textSubtle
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
