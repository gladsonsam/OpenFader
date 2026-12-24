import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/output_processing.dart';
import '../core/store.dart' show lateMoveMs;
import '../ui/console.dart';
import 'inline_feedback.dart';
import 'number_entry.dart';

/// A narrow overview scrolls the actual band controls without changing audio.
/// Only a single vertical fader may hold an active gesture.
class OutputGeqBank extends StatefulWidget {
  final OutputProcessingStore store;
  final List<DestinationControlVm> bands;

  const OutputGeqBank({super.key, required this.store, required this.bands});

  @override
  State<OutputGeqBank> createState() => _OutputGeqBankState();
}

class _Move {
  final DestinationControlVm band;
  final OutputEqEdit send;
  final VoidCallback settled;
  final age = Stopwatch();
  double shown;
  double? next;
  bool busy = false;
  bool released = false;
  bool confirmed = false;

  _Move(this.band, this.send, this.settled) : shown = band.value!;
}

class _OutputGeqBankState extends State<OutputGeqBank> {
  final _scroll = ScrollController();
  _Move? _active;

  @override
  void dispose() {
    // The last position still goes to the mixer.
    _scroll.dispose();
    super.dispose();
  }

  _Move? _begin(DestinationControlVm band) {
    if (_active != null) return null;
    final edit = widget.store.captureOutputEqEdit(band);
    if (edit == null) {
      InlineFeedbackScope.show(context, 'EQ changed. Select again.');
      return null;
    }
    final move = _Move(band, edit, InlineFeedbackScope.clearOnSuccess(context));
    setState(() => _active = move);
    return move;
  }

  void _change(DestinationControlVm band, double value) {
    final move = _active;
    if (move == null || move.released || move.band.id != band.id) return;
    final next = move.band.wireValue(value);
    if (next == null || next == move.shown) return;
    setState(() => move.shown = next);
    move.next = next;
    move.age
      ..reset()
      ..start();
    if (!move.busy) unawaited(_flush(move));
  }

  void _release(DestinationControlVm band) {
    final move = _active;
    if (move == null || move.band.id != band.id) return;
    setState(() {
      move.released = true;
      if (!move.busy) _active = null;
    });
    // Clearing feedback resizes the fader. Keep its travel stable until up.
    if (!move.busy && move.confirmed) move.settled();
  }

  Future<void> _flush(_Move move) async {
    move.busy = true;
    final store = widget.store;
    // With the page closed only the last position is left to send.
    while (identical(_active, move) && move.next != null) {
      final value = move.next!;
      move.next = null;
      final error = move.age.elapsedMilliseconds > lateMoveMs
          ? 'The mixer answered late. Check the level.'
          : await move.send(value);
      if (!identical(_active, move)) return;
      if (error != null) {
        if (!mounted) {
          store.reportOutputEdit(error);
          return;
        }
        setState(() => _active = null);
        InlineFeedbackScope.show(context, error);
        return;
      }
      move.confirmed = true;
    }
    move.busy = false;
    if (mounted && move.released && identical(_active, move)) {
      setState(() => _active = null);
      if (move.confirmed) move.settled();
    }
  }

  Future<void> _enter(DestinationControlVm band) async {
    final move = _begin(band);
    if (move == null) return;
    final value = await showNumberEntry(
      context: context,
      title: '${band.label} · ${band.unit}',
      initial: move.shown.toStringAsFixed(band.decimals),
      min: band.min!,
      max: band.max!,
    );
    if (!mounted || !identical(_active, move)) return;
    if (value != null) {
      if (band.allowsValue(value)) {
        _change(band, value);
      } else {
        InlineFeedbackScope.show(
          context,
          band.step == null
              ? 'This gain is not available.'
              : 'Use ${band.step} ${band.unit} steps.',
        );
      }
    }
    _release(band);
  }

  Widget _lane(DestinationControlVm band, double width, bool ready) {
    final palette = ConsolePalette.of(context);
    final move = _active;
    final active = move?.band.id == band.id;
    final value = active ? move!.shown : band.value;
    final enabled = move == null ? ready : active && !move.released;
    final number = value == null
        ? '—'
        : '${value > 0 ? '+' : ''}${value.toStringAsFixed(band.decimals)}';
    final reset = band.allowsValue(0);
    final changed = reset && value != null && value != 0;
    final clear = enabled && reset && move == null
        ? () {
            if (_begin(band) != null) {
              _change(band, 0);
              _release(band);
            }
          }
        : null;
    final color = active || changed ? palette.accent : palette.textSecondary;
    return SizedBox(
      width: width,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: active ? palette.selectionFill : palette.well,
          border: Border(right: BorderSide(color: palette.line)),
        ),
        child: Column(
          children: [
            ConsoleButton(
              label: number,
              size: ConsoleButtonSize.dense,
              variant: ConsoleButtonVariant.quiet,
              padding: ConsoleButtonPadding.none,
              selected: active,
              accent: color,
              onPressed: ready && move == null ? () => _enter(band) : null,
            ),
            Expanded(
              child: value == null
                  ? const SizedBox.shrink()
                  : Semantics(
                      label: band.label,
                      customSemanticsActions: clear == null
                          ? null
                          : {
                              const CustomSemanticsAction(label: 'Reset'):
                                  clear,
                            },
                      child: GestureDetector(
                        onDoubleTap: clear,
                        child: Stack(
                          alignment: Alignment.center,
                          children: [
                            Positioned.fill(
                              child: CustomPaint(
                                painter: _BandRail(
                                  palette,
                                  band.min!,
                                  band.max!,
                                  value,
                                ),
                              ),
                            ),
                            RotatedBox(
                              quarterTurns: 3,
                              child: Slider(
                                min: band.min!,
                                max: band.max!,
                                value: value.clamp(band.min!, band.max!),
                                allowedInteraction: SliderInteraction.slideOnly,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: _BandRail.inset,
                                ),
                                activeColor: palette.line.withValues(alpha: 0),
                                inactiveColor: palette.line.withValues(
                                  alpha: 0,
                                ),
                                thumbColor: color,
                                semanticFormatterCallback: (v) =>
                                    '${(band.wireValue(v) ?? v).toStringAsFixed(band.decimals)} ${band.unit}',
                                onChangeStart: enabled
                                    ? (_) => _begin(band)
                                    : null,
                                onChanged: enabled
                                    ? (v) => _change(band, v)
                                    : null,
                                onChangeEnd: enabled
                                    ? (_) => _release(band)
                                    : null,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
            ),
            SizedBox(
              height: 36,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 3),
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  child: Text(
                    band.label,
                    style: AppDesign.type(AppDesign.smallLabel, color: color),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final bands = widget.bands;
      final visible = (box.maxWidth / AppDesign.touchTarget).floor().clamp(
        1,
        bands.length,
      );
      final width = math.max(AppDesign.touchTarget, box.maxWidth / visible);
      final total = width * bands.length;
      final scrollable = total > box.maxWidth + .1;
      final ready =
          bands.every(
            (band) => band.available && band.authority == 'verified',
          ) &&
          widget.store.destinationControlIsCurrent(bands.first);
      final palette = ConsolePalette.of(context);
      void reveal(double x) {
        if (!_scroll.hasClients || _active != null) return;
        final desired = x / box.maxWidth * total - box.maxWidth / 2;
        _scroll.jumpTo(desired.clamp(0, _scroll.position.maxScrollExtent));
      }

      return SingleChildScrollView(
        child: SizedBox(
          height: math.max(scrollable ? 242.0 : 190.0, box.maxHeight),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (scrollable) ...[
                ConsoleScrollMap(
                  label: 'Shown bands',
                  controller: _scroll,
                  view: box.maxWidth,
                  total: total,
                  text: (from, to) {
                    final last = bands.length - 1;
                    final first = (from * bands.length).round().clamp(0, last);
                    final end = (to * bands.length).round() - 1;
                    return '${bands[first].label} to '
                        '${bands[end.clamp(first, last)].label}';
                  },
                  child: GestureDetector(
                    onTapUp: (details) => reveal(details.localPosition.dx),
                    onHorizontalDragUpdate: (details) =>
                        reveal(details.localPosition.dx),
                    child: SizedBox(
                      height: AppDesign.controlHeight,
                      child: CustomPaint(
                        painter: _Overview(
                          bands,
                          palette.display,
                          _scroll,
                          total,
                          _active?.band.id,
                          _active?.shown,
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: AppDesign.spaceSm),
              ],
              Expanded(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  controller: _scroll,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (final band in bands) _lane(band, width, ready),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    },
  );
}

/// Show boost or cut relative to unity. The interactive slider and this
/// scale use the same end padding and the individual band's own domain.
class _BandRail extends CustomPainter {
  static const inset = 20.0;
  final ConsolePalette palette;
  final double low, high, gain;
  const _BandRail(this.palette, this.low, this.high, this.gain);

  @override
  void paint(Canvas canvas, Size size) {
    final length = size.height - 2 * inset;
    if (length <= 0 || high <= low) return;
    final center = size.width / 2;
    double y(double value) =>
        inset + length * (high - value.clamp(low, high)) / (high - low);
    final pen = Paint()
      ..strokeCap = StrokeCap.round
      ..color = palette.line;
    for (var i = 0; i <= 10; i++) {
      final top = inset + i * length / 10;
      final radius = i.isEven ? 8.0 : 5.0;
      canvas.drawLine(
        Offset(center - radius, top),
        Offset(center + radius, top),
        pen,
      );
    }
    canvas.drawLine(
      Offset(center, inset),
      Offset(center, inset + length),
      pen..strokeWidth = 3,
    );
    if (low <= 0 && high >= 0) {
      final base = y(0);
      canvas.drawLine(
        Offset(0, base),
        Offset(size.width, base),
        pen
          ..color = palette.mutedText
          ..strokeWidth = 1,
      );
      canvas.drawLine(
        Offset(center, base),
        Offset(center, y(gain)),
        pen
          ..color = palette.accent
          ..strokeWidth = 4,
      );
    }
  }

  @override
  bool shouldRepaint(_BandRail old) =>
      palette != old.palette ||
      low != old.low ||
      high != old.high ||
      gain != old.gain;
}

class _Overview extends CustomPainter {
  final List<DestinationControlVm> bands;
  final ConsolePalette palette;
  final ScrollController scroll;
  final double total;
  final String? active;
  final double? preview;

  _Overview(
    this.bands,
    this.palette,
    this.scroll,
    this.total,
    this.active,
    this.preview,
  ) : super(repaint: scroll);

  @override
  void paint(Canvas canvas, Size size) {
    final low = bands.map((b) => b.min!).reduce(math.min);
    final high = bands.map((b) => b.max!).reduce(math.max);
    double y(double value) =>
        size.height * (high - value.clamp(low, high)) / (high - low);
    final step = size.width / bands.length;
    final pen = Paint();
    canvas.drawRect(Offset.zero & size, pen..color = palette.well);
    final offset = scroll.hasClients ? scroll.offset : 0;
    final view = Rect.fromLTWH(
      offset * size.width / total,
      0,
      size.width * size.width / total,
      size.height,
    );
    canvas.drawRect(view, pen..color = palette.selectionFill);
    pen.strokeWidth = math.max(2, step * .65);
    for (var i = 0; i < bands.length; i++) {
      final band = bands[i];
      final gain = active == band.id ? preview : band.value;
      if (gain == null) continue;
      final x = step * (i + .5);
      final top = y(gain);
      final base = y(0);
      canvas.drawLine(
        Offset(x, base),
        Offset(x, top == base ? top - 1 : top),
        pen
          ..color =
              active == band.id || view.contains(Offset(x, size.height / 2))
              ? palette.accent
              : palette.mutedText,
      );
    }
    canvas.drawRect(
      view.deflate(.5),
      pen
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1
        ..color = palette.accent,
    );
  }

  @override
  bool shouldRepaint(covariant _Overview old) =>
      bands != old.bands ||
      palette != old.palette ||
      scroll != old.scroll ||
      total != old.total ||
      active != old.active ||
      preview != old.preview;
}
