part of 'channel.dart';

/// Maps a parameter range to 0..1 for the tile bar and drag. Wide positive
/// ranges (frequency, Q) are logarithmic so each octave takes equal travel.
class _TileScale {
  final double min, max;
  final bool log, reversed;
  _TileScale(this.min, this.max, {this.reversed = false})
      : log = min > 0 && max / min >= 10;

  double toUnit(double v) {
    if (max <= min) return 0;
    final c = v.clamp(min, max).toDouble();
    final n = (log
            ? math.log(c / min) / math.log(max / min)
            : (c - min) / (max - min))
        .clamp(0.0, 1.0);
    return reversed ? 1 - n : n;
  }

  double fromUnit(double n) {
    final at = n.clamp(0.0, 1.0);
    final c = reversed ? 1 - at : at;
    return log ? min * math.pow(max / min, c) : min + (max - min) * c;
  }
}

/// One drag of a value tile. [move] returns false once the drag has ended.
typedef _TileDrag = ({
  bool Function(double) move,
  VoidCallback finish,
  VoidCallback cancel,
});

/// One value of a band: its name, the value, and a slider under both. A bipolar
/// one (gain) fills from zero outwards.
class _EqValueTile extends StatefulWidget {
  /// What it is called on the page, and in full for a screen reader.
  final String name;
  final String label, text, unit;

  /// The highest value is at the left.
  final bool reversed;

  /// Everything on one line, where the height is short.
  final bool inline;
  final double value, min, max;
  final bool bipolar;
  final bool enabled;
  final String? unavailableReason;
  final Color color;
  final double? resetValue;
  final VoidCallback? onFocus;
  final ValueChanged<double> onChanged;

  /// Set where a drag cannot send every step on its own. The mixer refuses an
  /// edit based on a value that an earlier step is still changing.
  final _TileDrag? Function()? beginDrag;
  const _EqValueTile(
      {required this.name,
      required this.label,
      required this.text,
      required this.unit,
      required this.value,
      required this.min,
      required this.max,
      required this.color,
      required this.onChanged,
      this.beginDrag,
      this.bipolar = false,
      this.reversed = false,
      this.inline = false,
      this.enabled = true,
      this.unavailableReason,
      this.resetValue,
      this.onFocus});
  static double heightOf(BuildContext context, {bool inline = false}) =>
      inline
          ? AppDesign.touchTarget
          : (ConsoleDensity.of(context).largeTargets
                  ? AppDesign.space2xl
                  : AppDesign.spaceXl) +
              MediaQuery.textScalerOf(context).scale(AppDesign.parameterValue) *
                  AppDesign.textHeight +
              AppDesign.spaceMd;

  @override
  State<_EqValueTile> createState() => _EqValueTileState();
}

class _EqValueTileState extends State<_EqValueTile> {
  double? _drag;
  _TileDrag? _motion;

  void _end({bool cancel = false}) {
    final motion = _motion;
    _motion = null;
    cancel ? motion?.cancel() : motion?.finish();
    setState(() => _drag = null);
  }

  @override
  void dispose() {
    _motion?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scale =
        _TileScale(widget.min, widget.max, reversed: widget.reversed);
    final v = _drag ?? widget.value;
    final enabled = widget.enabled;
    final reset = widget.resetValue;
    final step = (widget.max - widget.min) / 100;
    void nudge(double delta) {
      widget.onFocus?.call();
      widget.onChanged((v + delta).clamp(widget.min, widget.max).toDouble());
    }

    return Semantics(
            slider: enabled,
            enabled: enabled,
            label: widget.label,
            value: enabled ? '${widget.text} ${widget.unit}'.trim() : null,
            increasedValue: enabled
                ? (v + step).clamp(widget.min, widget.max).toStringAsPrecision(3)
                : null,
            decreasedValue: enabled
                ? (v - step).clamp(widget.min, widget.max).toStringAsPrecision(3)
                : null,
            hint: enabled
                ? (reset != null ? 'Double-tap to reset to $reset' : null)
                : widget.unavailableReason,
            onIncrease: enabled ? () => nudge(step) : null,
            onDecrease: enabled ? () => nudge(-step) : null,
            child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: enabled ? widget.onFocus : null,
                onDoubleTap: enabled && reset != null
                    ? () {
                        widget.onFocus?.call();
                        widget.onChanged(reset);
                      }
                    : null,
                child: ConsoleDragArea(
                  onStart: enabled
                      ? (_) {
                          widget.onFocus?.call();
                          _motion = widget.beginDrag?.call();
                          setState(() => _drag = widget.value);
                        }
                      : null,
                  onUpdate: enabled
                      ? (d) {
                          final from = _drag;
                          if (from == null) return;
                          final next = scale.fromUnit(
                              scale.toUnit(from) +
                                  d.delta.dx / math.max(1, context.size?.width ?? 1));
                          final motion = _motion;
                          if (motion != null && !motion.move(next)) {
                            return _end(cancel: true);
                          }
                          setState(() => _drag = next);
                          if (motion == null) widget.onChanged(next);
                        }
                      : null,
                  onEnd:
                      enabled ? (_) => _end() : null,
                  onCancel:
                      enabled ? () => _end(cancel: true) : null,
                  child: Opacity(
                      opacity: enabled ? 1 : .4,
                      child: SizedBox(
                          height: _EqValueTile.heightOf(context,
                              inline: widget.inline),
                          child: _face(context, scale, v))),
                )));
  }

  Widget _face(BuildContext context, _TileScale scale, double v) {
    final p = ConsolePalette.of(context);
    final name = ConsoleText(widget.name,
        role: ConsoleTextRole.body, tone: ConsoleTextTone.muted, maxLines: 1);
    final value = widget.enabled
        ? _value(context)
        : Text('–',
            style: consoleTextStyle(context, ConsoleTextRole.parameterValue,
                tone: ConsoleTextTone.muted));
    final track = CustomPaint(
        size: Size.infinite,
        painter: _TileBarPainter(
            track: p.linePanel,
            fill: widget.color,
            cap: p.panKnob,
            grip: p.sliderGrip,
            n: widget.enabled ? scale.toUnit(v) : 0,
            zero: widget.bipolar ? scale.toUnit(0) : null));
    if (widget.inline) {
      return Row(spacing: AppDesign.spaceMd, children: [
        SizedBox(width: AppDesign.touchTarget * 1.75, child: name),
        Expanded(child: track),
        SizedBox(
            width: AppDesign.touchTarget * 1.5,
            child: Align(alignment: Alignment.centerRight, child: value)),
      ]);
    }
    return Column(children: [
      const SizedBox(height: AppDesign.spaceMd),
      Row(children: [
        Expanded(child: name),
        const SizedBox(width: AppDesign.spaceSm),
        value,
      ]),
      Expanded(child: track),
    ]);
  }

  Widget _value(BuildContext context) => FittedBox(
      fit: BoxFit.scaleDown,
      child: Row(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            Text(widget.text,
                style: consoleTextStyle(
                    context, ConsoleTextRole.parameterValue)),
            if (widget.unit.isNotEmpty) ...[
              const SizedBox(width: AppDesign.spaceXs),
              Text(widget.unit,
                  style: consoleTextStyle(context, ConsoleTextRole.caption,
                      tone: ConsoleTextTone.muted)),
            ],
          ]));
}

class _TileBarPainter extends CustomPainter {
  static const _cap = Size(20, 24);
  final Color track, fill, cap, grip;
  final double n;
  final double? zero;
  const _TileBarPainter(
      {required this.track,
      required this.fill,
      required this.cap,
      required this.grip,
      required this.n,
      this.zero});

  @override
  void paint(Canvas canvas, Size size) {
    const inset = 10.0;
    final travel = math.max(0.0, size.width - 2 * inset);
    final y = size.height / 2;
    double x(double n) => inset + travel * n;
    void bar(double from, double to, Color color) => canvas.drawRRect(
        RRect.fromRectAndRadius(
            Rect.fromLTRB(from, y - AppDesign.valueBarHeight / 2, to,
                y + AppDesign.valueBarHeight / 2),
            const Radius.circular(AppDesign.valueBarHeight / 2)),
        Paint()..color = color);
    bar(0, size.width, track);
    if (zero case final zero?) {
      canvas.drawRect(
          Rect.fromCenter(
              center: Offset(x(zero), y), width: 2, height: _cap.height / 2),
          Paint()..color = track);
      bar(math.min(x(zero), x(n)), math.max(x(zero), x(n)), fill);
    } else {
      bar(0, x(n), fill);
    }
    final body = Rect.fromCenter(
        center: Offset(x(n), y), width: _cap.width, height: _cap.height);
    canvas.drawRRect(
        RRect.fromRectAndRadius(body, const Radius.circular(6)),
        Paint()..color = cap);
    canvas.drawRect(
        Rect.fromCenter(
            center: body.center, width: 2, height: _cap.height / 2),
        Paint()..color = grip);
  }

  @override
  bool shouldRepaint(_TileBarPainter o) =>
      o.track != track ||
      o.fill != fill ||
      o.cap != cap ||
      o.grip != grip ||
      o.n != n ||
      o.zero != zero;
}
