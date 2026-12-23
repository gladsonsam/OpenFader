import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../../core/channel_views.dart'
    show ParameterStep, ParameterStepValues, parameterStep;
import '../../core/gain_fader.dart';
import '../../ui/console.dart';
import '../controller.dart';
import '../design.dart';
import 'fader.dart';

/// Puts the input gains on the faders of the mixer.
Future<void> showGainFaders(
  BuildContext context,
  MixerController controller,
) async => controller.startGain();

/// The scale of a gain, with zero and both limits on it. Positions follow the
/// steps of the input, even where the first of them is a fraction.
class GainMarks extends FaderMarks {
  final ParameterStep step;
  const GainMarks(this.step);

  static String number(ParameterStep step, double db) {
    final text = db
        .abs()
        .toStringAsFixed(step.decimals)
        .replaceFirst(RegExp(r'\.0+$'), '');
    return db > 0
        ? '+$text'
        : db < 0
        ? '−$text'
        : text;
  }

  @override
  Iterable<(double, String)> at(double travel, double spacing) sync* {
    final span = step.max - step.min;
    final gap = spacing * span / travel;
    // Twice the least distance, so that the numbers stay calm.
    final minimum = math.max(step.size, gap * 2);
    final base = math
        .pow(10, (math.log(minimum) / math.ln10).floor())
        .toDouble();
    final interval =
        const [
          1,
          2,
          5,
          10,
        ].firstWhere((unit) => unit * base >= minimum, orElse: () => 10) *
        base;
    (double, String) mark(double db) =>
        ((db - step.min) / span, number(step, db));
    yield mark(step.min);
    var last = step.min;
    for (var i = (step.min / interval).ceil(); i * interval < step.max; i++) {
      final db = step.snap(i * interval);
      if (db - last < gap || step.max - db < gap) continue;
      last = db;
      yield mark(db);
    }
    yield mark(step.max);
  }

  @override
  bool operator ==(Object other) => other is GainMarks && other.step == step;

  @override
  int get hashCode => step.hashCode;
}

/// The input gain in the place of the fader of a strip. The finger owns the
/// cap until it lets go; only then the mixer is told, once.
class GainFaderCell extends StatefulWidget {
  final MixerChannel channel;
  final MixerController controller;
  final bool compact, showMeter, showScale;

  /// Marks 48 V here, where no other row of the strip shows it.
  final bool markPhantom;
  const GainFaderCell({
    super.key,
    required this.channel,
    required this.controller,
    this.compact = false,
    this.showMeter = true,
    this.showScale = true,
    this.markPhantom = false,
  });

  /// Whether the strip has a gain that this device can use.
  static bool applies(MixerController controller, MixerChannel channel) {
    final ch = channel.channel;
    return ch != null &&
        !channel.master &&
        controller.store.gainFaderApplies(ch) &&
        !controller.store.controlLocked(ch, 'gain');
  }

  @override
  State<GainFaderCell> createState() => _GainFaderCellState();
}

class _GainFaderCellState extends State<GainFaderCell> {
  MixerController get controller => widget.controller;
  int get _ch => widget.channel.channel!;

  late ValueListenable<GainFaderState> _readings;

  /// Where the cap is, from 0 to 1. NaN is not known.
  final _position = ValueNotifier<double>(double.nan);
  ParameterStep? _step;
  GainFaderEdit? _edit;
  double? _dragged;

  @override
  void initState() {
    super.initState();
    _readings = controller.store.gainFaderOf(_ch)..addListener(_read);
    _read(first: true);
  }

  @override
  void didUpdateWidget(GainFaderCell old) {
    super.didUpdateWidget(old);
    if (old.channel.channel != _ch || old.controller != controller) {
      _drop();
      _readings.removeListener(_read);
      _readings = controller.store.gainFaderOf(_ch)..addListener(_read);
      _step = null;
      _position.value = double.nan;
    }
    _read(first: true);
  }

  @override
  void dispose() {
    _drop();
    _readings.removeListener(_read);
    _position.dispose();
    super.dispose();
  }

  void _drop() {
    _edit?.cancel();
    _edit = null;
    _dragged = null;
  }

  /// The range of an input whose gain cannot be moved now.
  ParameterStep? get _range {
    final range = controller.store.preampGainRangeFor(_ch);
    final meta = controller.store.gainPresentationFor(_ch);
    return range == null || meta == null
        ? null
        : parameterStep({...meta, 'min': range.first, 'max': range.last});
  }

  /// While a change is on its way to the mixer the cap stays where it was put.
  void _read({bool first = false}) {
    final now = _readings.value;
    _step = now.step ?? _step ?? _range;
    final step = _step;
    final known = widget.channel.params['gain'];
    final db = now.pending
        ? null
        : now.db ?? (known is num && known.isFinite ? known.toDouble() : null);
    if (step != null && db != null && _edit == null) {
      _position.value = ((db - step.min) / (step.max - step.min)).clamp(0, 1);
    }
    if (!first && mounted) setState(() {});
  }

  double _db(ParameterStep step, double position) =>
      step.snap(step.min + position * (step.max - step.min));

  String _text(ParameterStep step, double position) {
    final db = _db(step, position);
    return '${db > 0 ? '+' : ''}${db.toStringAsFixed(step.decimals)} dB';
  }

  ValueChanged<double> _begin() {
    _drop();
    final edit = _edit = controller.store.beginGainFader(_ch);
    return (position) {
      if (edit == null || !identical(edit, _edit)) return;
      _dragged = position;
      controller.gainInHand.value = (
        key: widget.channel.key,
        text: _text(edit.step, position),
      );
    };
  }

  void _end(bool lifted) {
    final edit = _edit;
    final to = _dragged;
    _edit = null;
    _dragged = null;
    controller.gainInHand.value = null;
    if (edit == null) return _read();
    if (!lifted || to == null) {
      edit.cancel();
      return _read();
    }
    _release(edit, _db(edit.step, to));
  }

  void _release(GainFaderEdit edit, double db) {
    if (edit.release(db)) {
      _position.value = (db - edit.step.min) / (edit.step.max - edit.step.min);
    }
    _read();
  }

  void _adjust(bool up) {
    if (_edit != null) return;
    final edit = controller.store.beginGainFader(_ch);
    if (edit == null) return;
    controller.selectFader(widget.channel);
    _release(edit, edit.step.snap(edit.db + (up ? 1 : -1) * edit.step.size));
  }

  void _explain(String reason) => showConsoleNotice(
    context,
    ConsoleNotice(switch (reason) {
      'Shared' =>
        '${widget.channel.name} shares its gain. Change it on its Input page.',
      'Locked' => '${widget.channel.name} is locked by another device.',
      'Unconfirmed' =>
        'The mixer did not confirm the gain of ${widget.channel.name}.',
      _ => 'The gain of ${widget.channel.name} is being read.',
    }),
  );

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final channel = widget.channel;
    final now = _readings.value;
    final step = _step;
    final position = _position.value;
    final shown = step != null && position.isFinite;
    final ready =
        now.step != null &&
        now.db != null &&
        now.reason == null &&
        !now.pending;
    String? beside(bool up) {
      if (!ready || step == null) return null;
      final db = _db(step, position);
      final next = step.snap(db + (up ? step.size : -step.size));
      return (next - db).abs() < step.size / 2
          ? null
          : '${GainMarks.number(step, next)} dB';
    }

    final phantom =
        widget.markPhantom &&
        controller.preampReadingOf(channel, phantom: true)?.phantom == true;
    final reason = now.pending ? null : now.reason;
    return Stack(
      children: [
        if (shown)
          Opacity(
            opacity: ready || now.pending ? 1 : AppDesign.lastKnownOpacity,
            child: IgnorePointer(
              ignoring: !ready,
              child: MixerFader(
                channel: channel,
                compact: widget.compact,
                showMeter: widget.showMeter,
                showScale: widget.showScale,
                framed: false,
                level: _position,
                noun: 'gain',
                marks: GainMarks(step),
                line: p.phantom,
                nativeTrack: (
                  law: null,
                  value: _text(step, position),
                  higher: beside(true),
                  lower: beside(false),
                  adjust: _adjust,
                  describe: (at) => _text(step, at),
                ),
                onHeldChanged: controller.setFaderHeld,
                onTouch: () => controller.selectFader(channel),
                beginPositionEdit: _begin,
                onPosition: (_) {},
                onTouchEnd: _end,
                onSelect: () {},
                onUnity: null,
              ),
            ),
          ),
        if (phantom)
          Positioned(
            top: AppDesign.spaceXs / 2,
            right: AppDesign.spaceXs,
            child: Semantics(
              label: '48V on',
              excludeSemantics: true,
              child: Text(
                '48V',
                style: mixerType(
                  context,
                  AppDesign.microText,
                  weight: FontWeight.w700,
                  color: p.readable(p.phantom),
                ),
              ),
            ),
          ),
        if (!ready && !now.pending)
          Positioned.fill(
            child: Semantics(
              button: true,
              label: '${channel.name} gain, unavailable',
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: () => _explain(reason ?? ''),
              ),
            ),
          ),
      ],
    );
  }
}
