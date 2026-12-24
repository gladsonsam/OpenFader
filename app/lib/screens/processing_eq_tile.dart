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

  /// A value with its unit, for a screen reader.
  final String Function(double value) spoken;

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
      {super.key,
      required this.name,
      required this.label,
      required this.text,
      required this.unit,
      required this.spoken,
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
  double _start = 0;
  _TileDrag? _motion;

  void _end({bool cancel = false}) {
    final motion = _motion;
    _motion = null;
    cancel ? motion?.cancel() : motion?.finish();
    setState(() => _drag = null);
  }

  /// The system took the drag away: the value goes back.
  void _putBack() {
    if (_drag == null) return;
    final motion = _motion;
    if (motion == null) widget.onChanged(_start);
    _end(cancel: motion?.move(_start) == false);
  }

  @override
  void didUpdateWidget(_EqValueTile oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The rest of the drag no longer comes in.
    if (_drag != null && !widget.enabled) {
      final motion = _motion;
      _motion = null;
      _drag = null;
      // Not while the page around it is being built.
      if (motion != null) {
        WidgetsBinding.instance.addPostFrameCallback((_) => motion.cancel());
      }
    }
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
    // A step is as long on the bar at every value.
    double step(bool right) =>
        scale.fromUnit(stepped(scale.toUnit(v), right ? .01 : -.01));
    void nudge(bool right) {
      widget.onFocus?.call();
      widget.onChanged(step(right));
    }
    // More of the value itself, for a screen reader.
    final up = !widget.reversed;

    return Semantics(
            slider: enabled,
            enabled: enabled,
            label: widget.label,
            value: enabled ? '${widget.text} ${widget.unit}'.trim() : null,
            increasedValue: enabled
                ? widget.spoken(step(up))
                : null,
            decreasedValue: enabled
                ? widget.spoken(step(!up))
                : null,
            hint: enabled ? null : widget.unavailableReason,
            customSemanticsActions: enabled && reset != null
                ? {
                    const CustomSemanticsAction(label: 'Reset'): () {
                      widget.onFocus?.call();
                      widget.onChanged(reset);
                    },
                  }
                : null,
            onIncrease: enabled ? () => nudge(up) : null,
            onDecrease: enabled ? () => nudge(!up) : null,
            child: ConsoleFocus(onTap: enabled ? widget.onFocus : null, onStep: enabled ? nudge : null, child: GestureDetector(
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
                          setState(() => _drag = _start = widget.value);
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
                      enabled ? _putBack : null,
                  child: Opacity(
                      opacity: enabled ? 1 : .4,
                      child: SizedBox(
                          height: _EqValueTile.heightOf(context,
                              inline: widget.inline),
                          child: ExcludeSemantics(child: _face(context, scale, v)))),
                )),));
  }

  Widget _face(BuildContext context, _TileScale scale, double v) {
    final p = ConsolePalette.of(context);
    final name = ConsoleText(widget.name,
        role: ConsoleTextRole.body, tone: ConsoleTextTone.muted, maxLines: 1,
        overflow: TextOverflow.ellipsis);
    final value = widget.enabled
        ? _value(context)
        : Text('–',
            style: consoleTextStyle(context, ConsoleTextRole.parameterValue,
                tone: ConsoleTextTone.muted));
    final track = CustomPaint(
        size: Size.infinite,
        painter: ConsoleValueBarPainter(
            track: p.linePanel,
            fill: widget.color,
            cap: p.panKnob,
            grip: p.sliderGrip,
            n: widget.enabled ? scale.toUnit(v) : 0,
            zero: widget.bipolar ? scale.toUnit(0) : null));
    if (widget.inline) {
      return LayoutBuilder(builder: (context, box) {
        // On a small phone the bar has a line of its own.
        if (box.maxWidth < AppDesign.touchTarget * 6) {
          return Column(children: [
            Expanded(
                child: Row(spacing: AppDesign.spaceSm, children: [
              Expanded(child: name),
              Flexible(
                  child:
                      Align(alignment: Alignment.centerRight, child: value)),
            ])),
            SizedBox(height: AppDesign.spaceXl, child: track),
          ]);
        }
        return Row(spacing: AppDesign.spaceMd, children: [
          SizedBox(width: AppDesign.touchTarget * 1.75, child: name),
          Expanded(child: track),
          SizedBox(
              width: AppDesign.touchTarget * 1.5,
              child: Align(alignment: Alignment.centerRight, child: value)),
        ]);
      });
    }
    return Column(children: [
      const SizedBox(height: AppDesign.spaceSm),
      Row(children: [
        Expanded(child: name),
        const SizedBox(width: AppDesign.spaceSm),
        value,
      ]),
      const SizedBox(height: AppDesign.spaceXs),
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
