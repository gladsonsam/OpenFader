import '../../design.dart';
import '../../palette.dart';

import 'package:material_ui/material_ui.dart';

import '../../u4law.dart';
import '../controller.dart';
import '../design.dart';

/// Strip-level pan row. Master strips and outputs without a channel identity
/// keep the control visible but inert; a channel follows its live pan notifier
/// and the provider readiness bit.
class MixerPanCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final int ready;
  final bool Function()? personalMixValid;
  final double faceHeight;
  final double leadingHitInset;
  final VoidCallback? onMeterTap;
  final ValueChanged<MixerReadoutControl>? onControlFocus;
  const MixerPanCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.ready,
    this.personalMixValid,
    required this.faceHeight,
    required this.leadingHitInset,
    this.onMeterTap,
    this.onControlFocus,
  });

  @override
  Widget build(BuildContext context) {
    final name = channel.name;
    final chIndex = channel.channel;
    if (channel.master || chIndex == null) {
      return MixerPan(
        name: name,
        value: 0,
        faceHeight: faceHeight,
        leadingHitInset: leadingHitInset,
        onMeterTap: onMeterTap,
      );
    }
    return ValueListenableBuilder<double>(
      valueListenable: controller.panNoteOf(chIndex),
      builder: (context, pan, _) => MixerPan(
        key: ValueKey((
          controller.store.engine.session,
          controller.store.mixerFaderDestination,
          channel.key,
        )),
        name: controller.sendsOnFadersBusName == null
            ? name
            : '$name send to ${controller.sendsOnFadersBusName}',
        value: pan,
        faceHeight: faceHeight,
        onTouch: () => onControlFocus?.call(MixerReadoutControl.pan),
        leadingHitInset: leadingHitInset,
        onMeterTap: onMeterTap,
        onChanged: ready & 4 != 0
            ? (v) {
                onControlFocus?.call(MixerReadoutControl.pan);
                if (personalMixValid?.call() != false) {
                  controller.setPan(channel, v);
                }
              }
            : null,
      ),
    );
  }
}

class MixerPan extends StatefulWidget {
  final String name;
  final double value;
  final double faceHeight;
  final double leadingHitInset;
  final ValueChanged<double>? onChanged;
  final VoidCallback? onTouch;
  final VoidCallback? onMeterTap;
  const MixerPan({
    super.key,
    required this.name,
    required this.value,
    required this.faceHeight,
    this.leadingHitInset = 0,
    this.onTouch,
    this.onMeterTap,
    this.onChanged,
  });
  @override
  State<MixerPan> createState() => _MixerPanState();
}

class _MixerPanState extends State<MixerPan> {
  double? _drag;
  double _snap(double value) => value.abs() < .03 ? 0 : value.clamp(-1, 1);
  void _release() => setState(() => _drag = null);
  void _send(double value) => widget.onChanged?.call(_snap(value));
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => Semantics(
      label: '${widget.name} pan',
      value: widget.onChanged == null
          ? 'Pan unavailable'
          : panText(widget.value),
      increasedValue: panText((widget.value + .05).clamp(-1.0, 1.0)),
      decreasedValue: panText((widget.value - .05).clamp(-1.0, 1.0)),
      slider: true,
      enabled: widget.onChanged != null,
      onIncrease: widget.onChanged == null
          ? null
          : () => _send(widget.value + .05),
      onDecrease: widget.onChanged == null
          ? null
          : () => _send(widget.value - .05),
      child: Tooltip(
        message: widget.onChanged == null
            ? 'Pan unavailable'
            : '${panText(widget.value)}, double-tap to centre',
        triggerMode: TooltipTriggerMode.manual,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onHorizontalDragStart: widget.onChanged == null
              ? null
              : (_) => setState(() => _drag = widget.value),
          onHorizontalDragUpdate: widget.onChanged == null
              ? null
              : (d) {
                  final next =
                      ((_drag ?? widget.value) +
                              d.delta.dx / ((box.maxWidth - 24) * .36))
                          .clamp(-1.0, 1.0);
                  setState(() => _drag = next);
                  _send(next);
                },
          onHorizontalDragEnd: (_) => _release(),
          onHorizontalDragCancel: _release,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (widget.leadingHitInset > 0)
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  excludeFromSemantics: true,
                  onTap: widget.onMeterTap,
                  child: SizedBox(height: widget.leadingHitInset),
                ),
              Expanded(child: _panFace(context)),
            ],
          ),
        ),
      ),
    ),
  );

  Widget _panFace(BuildContext context) => Listener(
    onPointerDown: widget.onChanged == null
        ? null
        : (_) => widget.onTouch?.call(),
    child: GestureDetector(
      behavior: HitTestBehavior.opaque,
      excludeFromSemantics: true,
      onDoubleTap: widget.onChanged == null ? null : () => _send(0),
      child: Center(
        child: SizedBox(
          width: double.infinity,
          height: widget.faceHeight,
          child: CustomPaint(
            painter: _PanPainter(
              ConsolePalette.of(context),
              _drag == null ? widget.value : _snap(_drag!),
              _drag != null,
            ),
          ),
        ),
      ),
    ),
  );
}

class _PanPainter extends CustomPainter {
  final ConsolePalette palette;
  final double value;
  final bool held;
  const _PanPainter(this.palette, this.value, this.held);
  @override
  void paint(Canvas c, Size s) {
    c.save();
    c.scale(1, s.height / AppDesign.touchTarget);
    s = Size(s.width, AppDesign.touchTarget);
    mixerBox(
      c,
      Offset.zero & s,
      palette.well,
      radius: AppDesign.actionRadius,
      border: held ? palette.selectedLine : null,
    );
    final left = MixerStripMetrics.contentInset,
        right = s.width - MixerStripMetrics.contentInset,
        center = s.width / 2;
    final bow = Path()
      ..moveTo(left, 8)
      ..quadraticBezierTo(center, 26, right, 8)
      ..lineTo(right, 36)
      ..quadraticBezierTo(center, 18, left, 36)
      ..close();
    c.drawPath(bow, Paint()..color = palette.panShape);
    final x = center + value * (s.width - 24) * .36;
    if (value.abs() > .001) {
      c.save();
      c.clipPath(bow);
      mixerBox(
        c,
        Rect.fromLTRB(x < center ? x : center, 8, x > center ? x : center, 36),
        palette.panFill,
      );
      c.restore();
    }
    const knobWidth = AppDesign.spaceLg;
    mixerBox(
      c,
      Rect.fromLTWH(x - knobWidth / 2, 5, knobWidth, 34),
      palette.panKnob,
      radius: 6,
    );
    for (var n = 0; n < 3; n++) {
      mixerBox(
        c,
        Rect.fromLTWH(x - 4 + n * 4, 11, 1, 22),
        palette.panGrip,
        radius: 1,
      );
    }
    c.restore();
  }

  @override
  bool shouldRepaint(_PanPainter old) =>
      old.palette != palette || old.value != value || old.held != held;
}
