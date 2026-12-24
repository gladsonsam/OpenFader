import '../../ui/controls/console_focus.dart';
import '../../palette.dart';
import '../../ui/controls/console_drag_area.dart';

import 'dart:math' as math;

import '../../core/output_meters.dart' show MeterReduction;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart' show LongPressGestureRecognizer;
import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../../core/channel_views.dart' show EqPreviewBand;
import '../../screens/channel.dart' show ChannelTab;
import '../strip_layout.dart';
import '../design.dart';
import '../demo.dart';
import '../../design.dart';
import '../../ui/text/console_fit_text.dart';
import 'hold_to_edit.dart';
import 'strip_parts.dart' show rowOutline, rowSurface;

const _compactPhantomLabelSize = 8.0;

/// Strip-level processing preview, sized by the strip's available height.
class MixerProcessingCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final Set<StripPreview> previews;
  final bool showPhantom;
  final bool showGainValue;
  final bool roomy;

  /// The height of this part on the strips beside the main one.
  final double? besideHeight;
  final ValueChanged<ChannelTab> onOpen;
  const MixerProcessingCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.previews,
    required this.showPhantom,
    this.showGainValue = false,
    required this.roomy,
    this.besideHeight,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    final phantomLabelSize = roomy
        ? AppDesign.caption
        : _compactPhantomLabelSize;
    final preamp = controller.preampReadingOf(channel, phantom: showPhantom);
    final phantom = preamp?.phantom;
    if (channel.master && controller.store.stripSendMaster) {
      return Center(
        child: ConsoleFitText(
          [controller.store.mixModeLabel],
          wrap: true,
          style: mixerType(
            context,
            AppDesign.controlLabel,
            color: ConsolePalette.of(context).accent,
            weight: FontWeight.w600,
          ),
        ),
      );
    }
    if (previews.length == 1 &&
        previews.contains(StripPreview.eq) &&
        !controller.hasProcessor(channel, ChannelTab.eq)) {
      return const SizedBox.shrink();
    }
    final gainContext = controller.gainContextOf(channel);
    return previews.length == 1 && previews.contains(StripPreview.eq)
        ? MixerEqPreview(
            channel: channel,
            controller: controller,
            compact: true,
            phantom: phantom,
            phantomLabelSize: phantomLabelSize,
            onOpen: () => onOpen(ChannelTab.eq),
          )
        : MixerProcessingRack(
            key: ValueKey(gainContext),
            channel: channel,
            controller: controller,
            previews: previews,
            gainRange: preamp?.range,
            gain: preamp?.gain,
            waiting: preamp?.waiting == true,
            phantom: phantom,
            phantomLabelSize: phantomLabelSize,
            showGainValue: showGainValue,
            besideHeight: besideHeight,
            demo: controller.demo,
            onOpen: onOpen,
            releaseGain: gainContext != null,
            onGain: (v) =>
                controller.setGain(channel, v, expected: gainContext),
          );
  }
}

/// Processing preview owns its rendering and gain gesture. Tapping its EQ
/// opens the existing channel editor; hardware curves use actual parameters.
class MixerProcessingRack extends StatefulWidget {
  final MixerChannel channel;
  final MixerController controller;
  final bool demo;
  /// Gain shares its target with the EQ below it: a drag there sets the gain,
  /// a tap opens what is drawn under the finger.
  static const fullMinHeight = AppDesign.touchTarget * 2 + AppDesign.spaceXl;

  /// Gate and compressor share one target.
  static double minimumHeight(Set<StripPreview> parts) {
    final targets = [
      parts.contains(StripPreview.gain),
      parts.contains(StripPreview.eq),
      parts.contains(StripPreview.gate) || parts.contains(StripPreview.comp),
    ].where((shown) => shown).length;
    return targets == 3 ? fullMinHeight : AppDesign.touchTarget * targets;
  }

  /// Below this each part no longer has its own target: the whole rack opens
  /// the channel.
  static bool isCompact(Set<StripPreview> parts, double height) =>
      parts.length > 1 && height < minimumHeight(parts) - .5;

  /// What a compact rack opens.
  static ChannelTab entry(
    MixerController controller,
    MixerChannel channel,
    Set<StripPreview> parts,
  ) =>
      [
        if (parts.contains(StripPreview.eq)) ChannelTab.eq,
        if (parts.contains(StripPreview.gate)) ChannelTab.gate,
        if (parts.contains(StripPreview.comp)) ChannelTab.comp,
      ].where((tab) => controller.hasProcessor(channel, tab)).firstOrNull ??
      ChannelTab.input;

  final Set<StripPreview> previews;
  bool get showGain => previews.contains(StripPreview.gain);
  final bool showGainValue;

  /// See [MixerProcessingCell.besideHeight].
  final double? besideHeight;
  final List<double>? gainRange;
  final num? gain;

  /// The preamp values are the last ones known, and are being read again.
  final bool waiting;
  final bool? phantom;
  final double phantomLabelSize;
  final bool releaseGain;
  final ValueChanged<ChannelTab> onOpen;
  final ValueChanged<double> onGain;
  const MixerProcessingRack({
    super.key,
    required this.channel,
    required this.demo,
    required this.controller,
    required this.previews,
    this.showGainValue = false,
    this.besideHeight,
    this.gainRange,
    this.gain,
    this.waiting = false,
    this.phantom,
    required this.phantomLabelSize,
    this.releaseGain = false,
    required this.onOpen,
    required this.onGain,
  });
  @override
  State<MixerProcessingRack> createState() => _MixerProcessingRackState();
}

class _MixerProcessingRackState extends State<MixerProcessingRack> {
  double? _gainDrag, _gainStart;

  /// How far a held finger has moved, or null without one.
  double? _held;

  @override
  void didUpdateWidget(covariant MixerProcessingRack oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.channel.key != widget.channel.key ||
        widget.gainRange == null) {
      _gainDrag = null;
    }
  }

  void _openCompact() => widget.onOpen(
    MixerProcessingRack.entry(
      widget.controller,
      widget.channel,
      widget.previews,
    ),
  );

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final channel = widget.channel;
      // Keep the row height shared across strips, even when it paints nothing.
      final gain = widget.releaseGain && _gainDrag != null
          ? _gainDrag!
          : widget.gain;
      final waiting = widget.waiting;
      final range = widget.gainRange;
      final hasGain =
          range != null &&
          gain is num &&
          gain.isFinite &&
          range.last > range.first;
      final amount = hasGain
          ? ((gain - range.first) / (range.last - range.first)).clamp(0.0, 1.0)
          : null;
      final palette = ConsolePalette.of(context);
      bool available(ChannelTab tab) =>
          widget.controller.hasProcessor(channel, tab);
      // The main strip has no channels beside it to line up with, so what it
      // has takes the whole block.
      bool shows(StripPreview part) =>
          widget.previews.contains(part) &&
          (!channel.master ||
              switch (part) {
                StripPreview.gain => hasGain || widget.phantom != null,
                StripPreview.eq => available(ChannelTab.eq),
                StripPreview.gate => available(ChannelTab.gate),
                StripPreview.comp => available(ChannelTab.comp),
              });
      if (!StripPreview.values.any(shows)) return const SizedBox.shrink();
      Widget reduction(ChannelTab tab, {bool scale = false}) {
        final gate = tab == ChannelTab.gate;
        final measured = channel.params[gate ? 'gate_gr' : 'comp_gr'];
        final fixture =
            widget.demo &&
                !channel.params.containsKey('gate_gr') &&
                !channel.params.containsKey('comp_gr')
            ? mixerDemoStrips[channel.artwork].compression
            : null;
        final index = gate ? 0 : 1;
        final fraction = fixture != null && index < fixture.length
            ? fixture[index] / 100
            : ((measured as num?)?.abs() ?? 0) / 30;
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceSm),
          child: Center(
            child: SizedBox(
              height:
                  AppDesign.spaceMd +
                  (scale ? _DynamicsPainter.scaleHeight : 0),
              width: double.infinity,
              // It moves all the time. Alone, it leaves the strip as it is.
              child: RepaintBoundary(
                child: CustomPaint(
                  painter: _DynamicsPainter(
                    palette,
                    fraction,
                    reduction: fixture == null ? channel.reduction : null,
                    gate: gate,
                    scale: scale,
                  ),
                ),
              ),
            ),
          ),
        );
      }

      Widget meterTarget(ChannelTab tab) {
        if (!available(tab)) return const SizedBox.shrink();
        final name = tab == ChannelTab.gate ? 'Gate' : 'Compressor';
        return Semantics(
          button: true,
          label: '${channel.name} $name',
          child: Tooltip(
            message: name,
            excludeFromSemantics: true,
            child: ConsoleFocus(onTap: () => widget.onOpen(tab), child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () => widget.onOpen(tab),
              child: const SizedBox.expand(),
            ),),
          ),
        );
      }

      if (MixerProcessingRack.isCompact(widget.previews, box.maxHeight)) {
        final meters = [
          for (final (part, tab) in const [
            (StripPreview.gate, ChannelTab.gate),
            (StripPreview.comp, ChannelTab.comp),
          ])
            if (shows(part))
              Expanded(
                child: available(tab)
                    ? reduction(tab)
                    : const SizedBox.shrink(),
              ),
        ];
        return Semantics(
          button: true,
          label: 'Open ${channel.name} processing',
          excludeSemantics: true,
          onTap: _openCompact,
          child: Tooltip(
            message: 'Open ${channel.name} processing',
            excludeFromSemantics: true,
            child: ConsoleFocus(onTap: _openCompact, child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: _openCompact,
              child: Container(
                clipBehavior: Clip.antiAlias,
                decoration: rowSurface(context),
                foregroundDecoration: rowOutline(context),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (shows(StripPreview.gain))
                      Expanded(
                        child: Opacity(
                          opacity: waiting ? .4 : 1,
                          child: CustomPaint(
                            painter: _GainPainter(
                              palette,
                              amount,
                              widget.phantom,
                              _compactPhantomLabelSize,
                            ),
                          ),
                        ),
                      ),
                    if (shows(StripPreview.eq))
                      Expanded(
                        flex: 2,
                        child: available(ChannelTab.eq)
                            ? MixerEqCurve(
                                channel: channel,
                                controller: widget.controller,
                              )
                            : const SizedBox.shrink(),
                      ),
                    if (meters.isNotEmpty)
                      Expanded(child: Row(children: meters)),
                  ],
                ),
              ),
            ),),
          ),
        );
      }
      // The parts are drawn right next to each other. A target is taller than
      // what it is for, and reaches over the edge of the EQ.
      final withGain =
          shows(StripPreview.gain) && (hasGain || widget.phantom != null);
      final withEq = shows(StripPreview.eq);
      final dynamics = [
        for (final (part, tab) in const [
          (StripPreview.gate, ChannelTab.gate),
          (StripPreview.comp, ChannelTab.comp),
        ])
          if (shows(part)) tab,
      ];
      final gainHeight = !shows(StripPreview.gain)
          ? 0.0
          : dynamics.isEmpty && !withEq
          ? box.maxHeight
          : withEq
          ? AppDesign.spaceXl + (widget.showGainValue ? AppDesign.spaceMd : 0)
          : AppDesign.touchTarget;
      double under(int meters) =>
          meters == 0 ? 0 : AppDesign.spaceLg * meters + AppDesign.spaceSm;
      final beside = widget.besideHeight;
      final dynamicsHeight = dynamics.isEmpty
          ? 0.0
          : withEq
          ? math.max(
              under(dynamics.length),
              // The EQ of the main strip ends where the ones beside it end.
              beside == null
                  ? 0.0
                  : box.maxHeight -
                        beside +
                        under(
                          widget.previews
                              .intersection({
                                StripPreview.gate,
                                StripPreview.comp,
                              })
                              .length,
                        ),
            )
          : box.maxHeight - gainHeight;
      final scale =
          dynamicsHeight / math.max(1, dynamics.length) >=
          AppDesign.touchTarget;
      return Container(
        clipBehavior: Clip.antiAlias,
        decoration: rowSurface(context),
        foregroundDecoration: rowOutline(context),
        child: Stack(
          fit: StackFit.expand,
          children: [
            if (withEq && available(ChannelTab.eq))
              Positioned(
                left: 0,
                right: 0,
                top: gainHeight,
                bottom: dynamicsHeight,
                child: MixerEqPreview(
                  channel: channel,
                  controller: widget.controller,
                  compact: !widget.showGain,
                  phantom: widget.phantom,
                  phantomLabelSize: widget.phantomLabelSize,
                  onOpen: () => widget.onOpen(ChannelTab.eq),
                ),
              ),
            if (dynamics.isNotEmpty) ...[
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                height: dynamicsHeight,
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    vertical: AppDesign.spaceXs,
                  ),
                  child: Column(
                    children: [
                      for (final tab in dynamics)
                        Expanded(
                          child: available(tab)
                              ? reduction(tab, scale: scale)
                              : const SizedBox.shrink(),
                        ),
                    ],
                  ),
                ),
              ),
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                height: math.max(AppDesign.touchTarget, dynamicsHeight),
                child: Column(
                  children: [
                    for (final tab in dynamics)
                      Expanded(child: meterTarget(tab)),
                  ],
                ),
              ),
            ],
            if (withGain)
              Positioned(
                left: 0,
                right: 0,
                top: 0,
                height: math.max(AppDesign.touchTarget, gainHeight),
                child: _gainTarget(
                  box.maxWidth,
                  hasGain ? range : null,
                  gain,
                  withEq && available(ChannelTab.eq)
                      ? gainHeight
                      : double.infinity,
                  Align(
                    alignment: Alignment.topCenter,
                    child: SizedBox(
                      height: gainHeight,
                      width: double.infinity,
                      child: Opacity(
                        opacity: waiting ? .4 : 1,
                        child: CustomPaint(
                          painter: _GainPainter(
                            palette,
                            amount,
                            widget.phantom,
                            widget.phantomLabelSize,
                            value: widget.showGainValue && hasGain
                                ? '${gain.toStringAsFixed(1)} dB'
                                : null,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
          ],
        ),
      );
    },
  );

  /// [range] is null when there is no gain to set. A tap below [edge] is for
  /// the EQ.
  Widget _gainTarget(
    double width,
    List<double>? range,
    num? gain,
    double edge,
    Widget child,
  ) {
    final waiting = widget.waiting;
    final moves = range != null && gain != null && !waiting;
    void begin() => _gainDrag = _gainStart = gain?.toDouble();
    void move(double dx) {
      final current = _gainDrag;
      if (current == null || range == null) return;
      final next = (current + dx / width * (range.last - range.first)).clamp(
        range.first,
        range.last,
      );
      if (widget.releaseGain) {
        setState(() => _gainDrag = next);
      } else {
        _gainDrag = next;
        widget.onGain(next);
      }
    }

    void end() {
      final gain = _gainDrag;
      setState(() => _gainDrag = null);
      if (widget.releaseGain && gain != null) widget.onGain(gain);
    }

    void cancel() {
      final start = _gainStart;
      final moved = _gainDrag != start;
      setState(() => _gainDrag = null);
      if (!widget.releaseGain && moved && start != null) widget.onGain(start);
    }

    double stepped(double by) =>
        (gain!.toDouble() + by).clamp(range!.first, range.last).toDouble();
    return Semantics(
      label: '${widget.channel.name} input',
      increasedValue: moves ? '${stepped(1).toStringAsFixed(1)} dB' : null,
      decreasedValue: moves ? '${stepped(-1).toStringAsFixed(1)} dB' : null,
      onIncrease: moves ? () => widget.onGain(stepped(1)) : null,
      onDecrease: moves ? () => widget.onGain(stepped(-1)) : null,
      value: waiting
          ? 'Reading the preamp'
          : range != null
          ? gain == null
                ? 'not reported'
                : '${gain.toStringAsFixed(1)} dB'
          : null,
      slider: range != null,
      enabled: range != null ? !waiting : null,
      child: ConsoleFocus(onTap: () => widget.onOpen(ChannelTab.input), onStep: moves ? (up) => widget.onGain(stepped(up ? 1 : -1)) : null, child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapUp: (tap) => widget.onOpen(
          tap.localPosition.dy > edge ? ChannelTab.eq : ChannelTab.input,
        ),
        child: ConsoleDragArea(
          onStart: !moves ? null : (_) => begin(),
          onUpdate: !moves ? null : (d) => move(d.delta.dx),
          onEnd: !moves ? null : (_) => end(),
          onCancel: !moves ? null : cancel,
          // A slow drag starts as a hold. It still sets the gain, so it has to
          // win from holding the strip to edit its layout.
          child: RawGestureDetector(
            excludeFromSemantics: true,
            gestures: {
              if (moves)
                LongPressGestureRecognizer:
                    GestureRecognizerFactoryWithHandlers<
                      LongPressGestureRecognizer
                    >(
                      () => LongPressGestureRecognizer(
                        duration: HoldToEdit.delay ~/ 2,
                      ),
                      (hold) => hold
                        ..onLongPressStart = ((_) {
                          _held = 0;
                          begin();
                        })
                        ..onLongPressMoveUpdate = ((d) {
                          move(d.offsetFromOrigin.dx - (_held ?? 0));
                          _held = d.offsetFromOrigin.dx;
                        })
                        ..onLongPressEnd = ((_) {
                          final moved = (_held ?? 0) != 0;
                          _held = null;
                          moved ? end() : cancel();
                        })
                        ..onLongPressCancel = () {
                          if (_held == null) return;
                          _held = null;
                          cancel();
                        },
                    ),
            },
            child: Tooltip(
              message: waiting ? 'Reading the preamp' : '',
              child: child,
            ),
          ),
        ),
      ),),
    );
  }
}

/// Shared EQ entry point. The compact variant gives phones the same access to
/// channel processing without spending fader travel on gain/dynamics previews.
class MixerEqPreview extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final bool compact;
  final bool? phantom;
  final double phantomLabelSize;
  final VoidCallback onOpen;
  const MixerEqPreview({
    super.key,
    required this.channel,
    required this.controller,
    required this.onOpen,
    this.compact = false,
    this.phantom,
    required this.phantomLabelSize,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: '${channel.name} EQ',
    value: compact && phantom == true ? '48V on' : null,
    child: Tooltip(
      message: 'Open ${channel.name} EQ',
      excludeFromSemantics: true,
      child: ClipRect(
        child: Stack(
          fit: StackFit.expand,
          children: [
            MixerEqCurve(channel: channel, controller: controller),
            if (compact && phantom != null)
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
                            color: phantom == true
                                ? ConsolePalette.of(context).display.phantom
                                : ConsolePalette.of(context).display.mutedText,
                            weight: FontWeight.w700,
                          ).copyWith(
                            backgroundColor: ConsolePalette.of(context).display.eqBg,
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

/// The drawn response of a channel.
class MixerEqCurve extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  const MixerEqCurve({
    super.key,
    required this.channel,
    required this.controller,
  });

  @override
  Widget build(BuildContext context) {
    final ch = channel.eqStrip;
    Widget paint(BuildContext context) => CustomPaint(
      painter: _EqPainter(
        ConsolePalette.of(context).display,
        ch == null ? null : controller.store.eqPreviewFor(ch),
        ch == null ? null : controller.store.eqPreviewBandsFor(ch),
      ),
    );
    return ch == null
        ? Builder(builder: paint)
        : ListenableBuilder(
            listenable: controller.store.eqChangesOf(ch),
            builder: (context, _) => paint(context),
          );
  }
}

class _GainPainter extends CustomPainter {
  final ConsolePalette palette;
  final double? amount;
  final bool? phantom;
  final double phantomLabelSize;

  /// Written above the track.
  final String? value;
  _GainPainter(
    this.palette,
    this.amount,
    this.phantom,
    this.phantomLabelSize, {
    this.value,
  });
  @override
  void paint(Canvas c, Size s) {
    const inset = AppDesign.spaceSm, track = AppDesign.spaceSm;
    final label = phantom != null
        ? (TextPainter(
            text: TextSpan(
              text: '48V',
              style: AppDesign.type(
                phantomLabelSize,
                color: phantom == true ? palette.phantom : palette.offMark,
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
    final reading = value;
    if (reading != null) {
      mixerText(
        c,
        reading,
        const Offset(inset, AppDesign.spaceXs),
        AppDesign.caption,
        color: palette.text,
        weight: FontWeight.w600,
      );
    }
    // The track stays centred in what the value leaves.
    final top = reading == null ? 0.0 : AppDesign.caption + AppDesign.spaceXs;
    final trackY = top + (s.height - top - track) / 2;
    if (label != null) {
      label.paint(c, Offset(labelX, trackY + track / 2 - label.height / 2));
      label.dispose();
    }
    final level = amount;
    if (level == null || width < 3) return;
    mixerBox(
      c,
      Rect.fromLTWH(inset, trackY, width, track),
      palette.control,
      radius: 3,
      border: palette.lineCtl,
    );
    final travel = math.max(0.0, width - 5);
    mixerBox(
      c,
      Rect.fromLTWH(inset, trackY + 1, travel * level, track - 2),
      palette.meterCover,
      radius: 2,
    );
    mixerBox(
      c,
      Rect.fromLTWH(inset + travel * level, trackY, 3, track),
      palette.textSecondary,
      radius: 1,
    );
  }

  @override
  bool shouldRepaint(_GainPainter old) =>
      old.palette != palette ||
      old.amount != amount ||
      old.value != value ||
      old.phantom != phantom ||
      old.phantomLabelSize != phantomLabelSize;
}

class _DynamicsPainter extends CustomPainter {
  final ConsolePalette palette;
  final double fallback;
  final ValueListenable<MeterReduction?>? reduction;
  final bool gate;

  /// Marks the decibels under the bar, where there is room.
  final bool scale;
  _DynamicsPainter(
    this.palette,
    this.fallback, {
    this.reduction,
    this.gate = false,
    this.scale = false,
  }) : super(repaint: reduction);
  double get value {
    final measurement = reduction?.value;
    if (measurement == null) return fallback;
    return (gate ? measurement.gate : measurement.comp).abs() / _most;
  }

  static const _most = 30;
  static const scaleHeight =
      AppDesign.spaceSm + AppDesign.spaceXs + _compactPhantomLabelSize;

  void _scale(Canvas c, Size s, double top) {
    for (var db = 0; db <= _most; db += 10) {
      final x = (s.width - 1) * (1 - db / _most) + .5;
      c.drawLine(
        Offset(x, top + AppDesign.spaceXs),
        Offset(x, top + AppDesign.spaceSm),
        Paint()..color = palette.scaleTick,
      );
      final label = TextPainter(
        text: TextSpan(
          text: '$db',
          style: AppDesign.type(
            _compactPhantomLabelSize,
            color: palette.mutedText,
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      label.paint(
        c,
        Offset(
          (x - label.width / 2).clamp(0, math.max(0, s.width - label.width)),
          top + AppDesign.spaceSm + AppDesign.spaceXs / 2,
        ),
      );
      label.dispose();
    }
  }

  @override
  void paint(Canvas c, Size s) {
    final trackHeight = scale ? s.height - scaleHeight : s.height;
    final track = Offset.zero & Size(s.width, trackHeight);
    if (scale) _scale(c, s, trackHeight);
    mixerBox(
      c,
      track,
      palette.groove(palette.well),
      radius: 3,
      border: palette.line,
      stroke: 1,
    );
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

  @override
  bool shouldRepaint(_DynamicsPainter old) =>
      old.palette != palette ||
      old.fallback != fallback ||
      old.reduction != reduction ||
      old.scale != scale ||
      old.gate != gate;
}

class _EqPainter extends CustomPainter {
  final ConsolePalette palette;
  final List<double>? response;
  final List<EqPreviewBand>? bands;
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
          Paint()..color = palette.bandColor(band.band).withValues(alpha: .58),
        );
      }
    }
    c.drawPath(
      _curve(values, s),
      Paint()
        ..color = palette.eqPreviewCurve
        ..style = PaintingStyle.stroke
        ..strokeJoin = StrokeJoin.round
        ..strokeWidth = 1.5,
    );
  }

  @override
  bool shouldRepaint(_EqPainter old) =>
      old.palette != palette ||
      !listEquals(old.response, response) ||
      !_sameBands(old.bands, bands);

  static bool _sameBands(List<EqPreviewBand>? a, List<EqPreviewBand>? b) {
    if (a == null || b == null) return a == b;
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (a[i].band != b[i].band || !listEquals(a[i].response, b[i].response)) {
        return false;
      }
    }
    return true;
  }
}
