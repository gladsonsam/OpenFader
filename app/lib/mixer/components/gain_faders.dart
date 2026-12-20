import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../../core/channel_views.dart' show ParameterStep, ParameterStepValues;
import '../../core/gain_fader.dart';
import '../../ui/console.dart';
import '../controller.dart';
import '../design.dart';
import 'fader.dart';
import 'meter.dart';

/// A temporary surface. Keep the mix, selected channel and scroll position
/// behind it. No mix fader, mute shortcut or main master is repurposed.
Future<void> showGainFaders(
  BuildContext context,
  MixerController controller,
) async {
  final store = controller.store;
  final session = store.gainFaderContext;
  if (session == null || !store.gainFadersAvailable) return;
  store.setGainFadersActive(true);
  try {
    await showDialog<void>(
      context: context,
      useSafeArea: false,
      barrierDismissible: false,
      animationStyle: AnimationStyle.noAnimation,
      builder: (context) => ListenableBuilder(
        listenable: controller,
        builder: (context, _) {
          final current =
              session == store.gainFaderContext && controller.connected;
          final strips = current
              ? controller.gainStrips
              : const <MixerChannel>[];
          return Dialog.fullscreen(
            backgroundColor: ConsolePalette.of(context).background,
            child: SafeArea(child: _GainBank(store, strips, session)),
          );
        },
      ),
    );
  } finally {
    store.setGainFadersActive(false);
  }
}

class _GainBank extends StatefulWidget {
  final GainFaderStore store;
  final List<MixerChannel> strips;
  final Object session;

  const _GainBank(this.store, this.strips, this.session);
  @override
  State<_GainBank> createState() => _GainBankState();
}

class _GainBankState extends State<_GainBank> {
  int _first = 0;

  void _page(int index) {
    widget.store.cancelGainFaders();
    setState(() => _first = index);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final strips = widget.strips;
        final count = math.max(1, (box.maxWidth / 94).floor());
        final first = _first < strips.length ? _first : 0;
        final end = math.min(first + count, strips.length);
        final canNext = end < strips.length;
        final prev = first > 0 ? () => _page(math.max(0, first - count)) : null;
        final next = canNext ? () => _page(end) : null;
        final compact = box.maxHeight < 480;
        return Column(
          children: [
            Row(
              children: [
                IconButton(
                  tooltip: 'Back to mix',
                  onPressed: () {
                    widget.store.cancelGainFaders();
                    Navigator.pop(context);
                  },
                  icon: const Icon(Icons.close),
                ),
                Icon(Icons.mic_none, color: p.phantom, size: 20),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    'Gain',
                    style: mixerType(context, 18, weight: FontWeight.w600),
                  ),
                ),
                if (prev != null || next != null) ...[
                  IconButton(
                    tooltip: 'Previous inputs',
                    onPressed: prev,
                    icon: const Icon(Icons.chevron_left),
                  ),
                  Text(
                    '${first + 1}–$end / ${strips.length}',
                    style: mixerType(context, 14),
                  ),
                  IconButton(
                    tooltip: 'Next inputs',
                    onPressed: next,
                    icon: const Icon(Icons.chevron_right),
                  ),
                ],
              ],
            ),
            Container(height: 3, color: p.phantom),
            if (strips.isEmpty)
              const Expanded(child: Center(child: Text('Gain unavailable')))
            else
              Expanded(
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onHorizontalDragEnd: (drag) {
                    final speed = drag.primaryVelocity ?? 0;
                    if (speed.abs() > 100) (speed < 0 ? next : prev)?.call();
                  },
                  child: Row(
                    key: ValueKey((first, count, box.maxHeight, box.maxWidth)),
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      for (final ch in strips.getRange(first, end))
                        SizedBox(
                          key: ValueKey(ch.key),
                          width: math.min(
                            142,
                            box.maxWidth / math.min(count, strips.length),
                          ),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 3,
                              vertical: 6,
                            ),
                            child: ValueListenableBuilder<GainFaderState>(
                              valueListenable: widget.store.gainFaderOf(
                                ch.channel!,
                              ),
                              builder: (_, state, _) => _GainLane(
                                key: ValueKey(state),
                                channel: ch,
                                value: state,
                                readings: widget.store.gainFaderOf(ch.channel!),
                                compact: compact,
                                begin: () =>
                                    widget.session ==
                                        widget.store.gainFaderContext
                                    ? widget.store.beginGainFader(ch.channel!)
                                    : null,
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

class _GainLane extends StatefulWidget {
  final MixerChannel channel;
  final GainFaderState value;
  final ValueListenable<GainFaderState> readings;
  final bool compact;
  final GainFaderEdit? Function() begin;

  const _GainLane({
    super.key,
    required this.channel,
    required this.value,
    required this.readings,
    required this.compact,
    required this.begin,
  });

  @override
  State<_GainLane> createState() => _GainLaneState();
}

class _GainLaneState extends State<_GainLane> {
  GainFaderEdit? _edit;
  double _travel = 0;
  bool _held = false;
  bool _changed = false;

  @override
  void dispose() {
    _edit?.cancel();
    super.dispose();
  }

  void _start() {
    if (_edit != null || ModalRoute.of(context)?.isCurrent != true) return;
    final edit = widget.begin();
    if (edit == null ||
        edit.db != widget.value.db ||
        edit.step != widget.value.step) {
      edit?.cancel();
      setState(() => _changed = true);
      return;
    }
    _edit = edit;
    _travel = 0;
    _changed = false;
  }

  void _finish(double? value) {
    final edit = _edit;
    if (edit == null) return;
    _edit = null;
    _held = false;
    if (value == null || ModalRoute.of(context)?.isCurrent != true) {
      edit.cancel();
    } else {
      _changed = !edit.release(value);
    }
    if (mounted) setState(() {});
  }

  void _adjust(double value) {
    if (_edit != null) return;
    _start();
    _finish(value);
  }

  Future<void> _fine() async {
    final edit = _edit;
    if (edit == null || _held) return;
    final state = widget.value;
    final name = widget.channel.name;
    final readings = widget.readings;
    final step = edit.step;
    var db = edit.db;
    final choice = await showDialog<double>(
      context: context,
      animationStyle: AnimationStyle.noAnimation,
      builder: (context) => StatefulBuilder(
        builder: (context, update) => ValueListenableBuilder(
          valueListenable: readings,
          builder: (context, current, _) {
            final valid = mounted && current == state && _edit == edit;
            Widget nudge(bool up) {
              final next = step.snap(db + (up ? step.size : -step.size));
              return IconButton.filledTonal(
                tooltip: up ? 'Increase gain' : 'Decrease gain',
                onPressed: valid && db != next
                    ? () => update(() => db = next)
                    : null,
                icon: Icon(up ? Icons.add : Icons.remove),
              );
            }

            return ConsoleDialog(
              title: '$name, Gain',
              content: Row(
                children: [
                  nudge(false),
                  Expanded(
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Text(
                        valid ? _gainText(step, db) : 'Changed',
                        style: mixerType(context, 24, weight: FontWeight.w600),
                      ),
                    ),
                  ),
                  nudge(true),
                ],
              ),
              actions: [
                TextButton(
                  onPressed: () => Navigator.pop(context),
                  child: const Text('Cancel'),
                ),
                FilledButton(
                  onPressed: valid && db != edit.db
                      ? () => Navigator.pop(context, db)
                      : null,
                  child: const Text('Apply'),
                ),
              ],
            );
          },
        ),
      ),
    );
    if (mounted && _edit == edit) _finish(choice);
  }

  /// This is an absolute dB scale from the physical head's own step grid.
  /// The mix fader law has no bearing on it.
  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final ch = widget.channel;
    final state = widget.value;
    final step = state.step;
    final db = state.db;
    final ready =
        db != null && step != null && state.reason == null && !state.pending;
    final level = ready ? step.snap(db + (_held ? _travel : 0)) : null;
    final label = state.pending
        ? 'Reading…'
        : state.reason ??
              (_changed
                  ? 'Changed'
                  : level == null
                  ? '—'
                  : _gainText(step!, level));
    final source = ch.params['source'];
    Widget fit(String text, double size, Color color) => FittedBox(
      fit: BoxFit.scaleDown,
      child: Text(
        text,
        maxLines: 1,
        style: mixerType(context, size, color: color, weight: FontWeight.w600),
      ),
    );
    return Column(
      children: [
        SizedBox(
          height: widget.compact ? 28 : 40,
          child: Semantics(
            button: ready,
            label: ready ? 'Adjust ${ch.name} gain' : null,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTapDown: ready && !_held ? (_) => _start() : null,
              onTapCancel: ready && !_held ? () => _finish(null) : null,
              onTap: ready && !_held ? _fine : null,
              child: Center(
                child: fit(
                  label,
                  18,
                  ready ? (_held ? p.phantom : p.text) : p.mutedText,
                ),
              ),
            ),
          ),
        ),
        Expanded(
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: p.well,
              borderRadius: AppDesign.radius,
              border: Border.all(color: _held ? p.phantom : p.line),
            ),
            child: ready
                ? _track(context, step, level!)
                : Center(
                    child: state.pending
                        ? const SizedBox.square(
                            dimension: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : Icon(
                            Icons.lock_outline,
                            color: p.mutedText,
                            size: 20,
                          ),
                  ),
          ),
        ),
        if (!widget.compact)
          SizedBox(
            height: 28,
            child: Center(
              child: fit(
                source is String ? source : ch.number,
                13,
                p.mutedText,
              ),
            ),
          ),
        SizedBox(
          height: widget.compact ? 25 : 36,
          child: Center(child: fit(ch.name, 15, p.text)),
        ),
      ],
    );
  }

  String _gainText(ParameterStep step, double db) =>
      '${db > 0 ? '+' : ''}${db.toStringAsFixed(step.decimals)} dB';

  Widget _track(BuildContext context, ParameterStep step, double level) {
    final p = ConsolePalette.of(context);
    final ch = widget.channel;
    final span = step.max - step.min;
    final higher = step.snap(level + step.size);
    final lower = step.snap(level - step.size);
    return Semantics(
      slider: true,
      enabled: true,
      excludeSemantics: true,
      label: '${ch.name} preamp gain',
      value: _gainText(step, level),
      increasedValue: higher > level ? _gainText(step, higher) : null,
      decreasedValue: lower < level ? _gainText(step, lower) : null,
      onIncrease: higher > level ? () => _adjust(higher) : null,
      onDecrease: lower < level ? () => _adjust(lower) : null,
      child: LayoutBuilder(
        builder: (context, box) {
          const hit = 54.0;
          final height = box.maxHeight - hit - 6;
          if (height < 44) return const SizedBox.expand();
          final x = box.maxWidth * .43;
          double y(double db) => 3 + hit / 2 + height * (step.max - db) / span;
          return Stack(
            children: [
              Positioned(
                left: 7,
                top: 6,
                bottom: 6,
                width: 12,
                child: MixerMeter(level: ch.meter),
              ),
              Positioned(
                left: x - 2,
                width: 4,
                top: y(step.max),
                height: height,
                child: ColoredBox(color: p.control),
              ),
              for (final db in _gainMarks(step, height))
                _mark(context, x, db, step, y),
              Positioned(
                left: x - hit / 2,
                width: hit,
                top: y(level) - hit / 2,
                height: hit,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onVerticalDragDown: (_) => _start(),
                  onVerticalDragStart: (_) {
                    if (_edit != null) setState(() => _held = true);
                  },
                  onVerticalDragUpdate: (drag) {
                    if (!_held) return;
                    setState(
                      () => _travel = (_travel - drag.delta.dy / height * span)
                          .clamp(
                            step.min - widget.value.db!,
                            step.max - widget.value.db!,
                          ),
                    );
                  },
                  onVerticalDragEnd: (_) => _finish(
                    _held ? step.snap(widget.value.db! + _travel) : null,
                  ),
                  onVerticalDragCancel: () => _finish(null),
                  child: Padding(
                    padding: const EdgeInsets.all(5),
                    child: CustomPaint(
                      painter: MixerCapPainter(palette: p, gain: true),
                    ),
                  ),
                ),
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _mark(
    BuildContext context,
    double x,
    double db,
    ParameterStep step,
    double Function(double) y,
  ) {
    final p = ConsolePalette.of(context);
    final text = db
        .toStringAsFixed(step.decimals)
        .replaceFirst(RegExp(r'\.0+$'), '');
    return Positioned(
      top: y(db) - 8,
      left: x + 6,
      right: 6,
      height: 16,
      child: Row(
        children: [
          SizedBox(
            width: 16,
            child: Divider(height: 1, color: db == 0 ? p.text : p.line),
          ),
          const SizedBox(width: 2),
          Expanded(
            child: FittedBox(
              alignment: Alignment.centerLeft,
              fit: BoxFit.scaleDown,
              child: Text(
                text,
                style: mixerType(
                  context,
                  12,
                  color: db == 0 ? p.text : p.mutedText,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

// Keep zero and both limits legible across heights. Positions refer to the
// actual input gain grid, even for a range whose first step is fractional.
Iterable<double> _gainMarks(ParameterStep step, double height) sync* {
  final span = step.max - step.min;
  final minimum = math.max(step.size, 48 * span / height);
  final base = math.pow(10, (math.log(minimum) / math.ln10).floor()).toDouble();
  final interval =
      const [
        1,
        2,
        5,
        10,
      ].firstWhere((unit) => unit * base >= minimum, orElse: () => 10) *
      base;
  yield step.min;
  var last = step.min;
  final gap = 24 * span / height;
  for (var i = (step.min / interval).ceil(); i * interval < step.max; i++) {
    final db = step.snap(i * interval);
    if (db - last < gap || step.max - db < gap) continue;
    last = db;
    yield db;
  }
  yield step.max;
}
