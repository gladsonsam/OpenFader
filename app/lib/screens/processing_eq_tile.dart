part of 'channel.dart';

/// Maps a parameter range to 0..1 for the tile bar and drag. Wide positive
/// ranges (frequency, Q) are logarithmic so each octave takes equal travel.
class _TileScale {
  final double min, max;
  final bool log;
  _TileScale(this.min, this.max)
      : log = min > 0 && max / min >= 10;

  double toUnit(double v) {
    if (max <= min) return 0;
    final c = v.clamp(min, max).toDouble();
    return (log
            ? math.log(c / min) / math.log(max / min)
            : (c - min) / (max - min))
        .clamp(0.0, 1.0);
  }

  double fromUnit(double n) {
    final c = n.clamp(0.0, 1.0);
    return log ? min * math.pow(max / min, c) : min + (max - min) * c;
  }
}

/// One drag of a value tile. [move] returns false once the drag has ended.
typedef _TileDrag = ({
  bool Function(double) move,
  VoidCallback finish,
  VoidCallback cancel,
});

/// A value tile: icon, centred value with unit, and a bar that shows the value
/// within its range. A bipolar tile (gain) draws from zero outwards.
class _EqValueTile extends StatefulWidget {
  final Widget icon;
  final String label, text, unit;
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
      {required this.icon,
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
      this.enabled = true,
      this.unavailableReason,
      this.resetValue,
      this.onFocus});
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
    final p = ConsolePalette.of(context);
    final height = ConsoleDensity.of(context).largeTargets
        ? AppDesign.readoutHeight
        : AppDesign.touchTarget;
    final scale = _TileScale(widget.min, widget.max);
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
                onHorizontalDragStart: enabled
                    ? (_) {
                        widget.onFocus?.call();
                        _motion = widget.beginDrag?.call();
                        setState(() => _drag = widget.value);
                      }
                    : null,
                onHorizontalDragUpdate: enabled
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
                onHorizontalDragEnd:
                    enabled ? (_) => _end() : null,
                onHorizontalDragCancel:
                    enabled ? () => _end(cancel: true) : null,
                child: Opacity(
                    opacity: enabled ? 1 : .4,
                    child: SizedBox(
                        height: math.max(height, AppDesign.touchTarget),
                        child: DecoratedBox(
                            decoration: BoxDecoration(
                                color: p.well,
                                borderRadius: AppDesign.actionCorners,
                                border: Border.all(color: p.linePanel)),
                            child: ClipRRect(
                                borderRadius: AppDesign.actionCorners,
                                child: Stack(children: [
                                  Positioned.fill(
                                      child: CustomPaint(
                                          painter: _TileBarPainter(
                                              track: p.linePanel,
                                              fill: widget.color,
                                              n: enabled ? scale.toUnit(v) : 0,
                                              zero: widget.bipolar
                                                  ? scale.toUnit(0)
                                                  : null))),
                                  Padding(
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: AppDesign.spaceMd),
                                      child: Row(children: [
                                        IconTheme(
                                            data: IconThemeData(
                                                color: p.mutedText,
                                                size: AppDesign.iconSize),
                                            child: widget.icon),
                                        Expanded(
                                            child: Center(
                                                child: enabled
                                                    ? _value(context)
                                                    : Text('—',
                                                        style: consoleTextStyle(
                                                            context,
                                                            ConsoleTextRole
                                                                .parameterValue,
                                                            tone: ConsoleTextTone
                                                                .muted)))),
                                        // Mirrors the icon so the value stays
                                        // centred in the tile.
                                        const SizedBox(width: AppDesign.iconSize),
                                      ])),
                                ])))))));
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
  final Color track, fill;
  final double n;
  final double? zero;
  const _TileBarPainter(
      {required this.track, required this.fill, required this.n, this.zero});

  @override
  void paint(Canvas canvas, Size size) {
    final top = size.height - AppDesign.valueBarHeight;
    canvas.drawRect(
        Rect.fromLTWH(0, top, size.width, AppDesign.valueBarHeight),
        Paint()..color = track);
    final a = zero ?? 0;
    final lo = math.min(a, n) * size.width;
    final hi = math.max(a, n) * size.width;
    if (hi - lo > 0) {
      canvas.drawRect(Rect.fromLTRB(lo, top, hi, size.height),
          Paint()..color = fill);
    }
    if (zero != null) {
      // Zero mark: the bar grows left or right from here.
      canvas.drawRect(
          Rect.fromLTWH(a * size.width - .5, top, 1, AppDesign.valueBarHeight),
          Paint()..color = fill);
    }
  }

  @override
  bool shouldRepaint(_TileBarPainter o) =>
      o.track != track || o.fill != fill || o.n != n || o.zero != zero;
}
